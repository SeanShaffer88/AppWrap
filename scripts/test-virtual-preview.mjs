import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../ui/app.js', import.meta.url), 'utf8');
const markup = readFileSync(new URL('../ui/index.html', import.meta.url), 'utf8');
// Use the real preview and validation functions without running the desktop
// bootstrap, installer, or any filesystem operations from the UI.
const app = source.slice(0, source.lastIndexOf('\ninitWindowChrome();'));
assert.ok(app.length > 0 && app.length < source.length);

function fixture() {
  const nodes = new Map(['preview-tree', 'preview-summary', 'validation-result',
    'preview-validation', 'compiler-status', 'manifest-editor', 'manifest-format', 'recommendations'].map(id => {
    const handlers = new Map();
    let content = '';
    return [id, {
      addEventListener(type, handler) { handlers.set(type, handler); },
      dispatch(type) { assert.ok(handlers.has(type), `missing real event handler: ${type}`); handlers.get(type)(); },
      get innerHTML() { return content; }, set innerHTML(value) { content = value; },
      get textContent() { return content; }, set textContent(value) { content = value; },
    }];
  }));
  nodes.get('manifest-editor').value = 'fixture'; nodes.get('manifest-format').value = 'json';
  const pending = { validate_manifest: [], recommendations: [] };
  const timers = new Map();
  let nextTimer = 0;
  const context = vm.createContext({
    window: {}, document: { getElementById: id => nodes.get(id) ?? null },
    __TAURI__: { core: { invoke: (command, args) => {
      assert.ok(pending[command], `unexpected desktop command ${command}`);
      return new Promise((resolve, reject) => pending[command].push({args, resolve, reject}));
    } } },
    setTimeout(fn, delay) { const id = ++nextTimer; timers.set(id, {fn, delay}); return id; },
    clearTimeout(id) { timers.delete(id); },
  });
  vm.runInContext(app, context);
  // Exercise the actual input/change listener and scheduler, while omitting
  // unrelated visual controls and project persistence from this fixture.
  vm.runInContext('markUnsaved = () => {}; syncVisualFromEditor = () => {}; wireManifestValidation()', context);
  const manifest = {
    package: { id: 'preview-fixture', name: 'Fixture', version: '1.2.3' },
    install: { default_scope: 'per_user', default_dir: '{localappdata}\\Programs\\{app.id}\\{version}' },
    components: [
      { id: 'core', required: true, default: true, depends_on: ['shared'] },
      { id: 'shared', required: false, default: false, depends_on: ['core'] },
      { id: 'extra', required: false, default: false },
      { id: 'default-addon', required: false, default: true, condition: 'arch == x64' },
    ],
    files: [
      { source: 'core.txt', destination: '{app}\\core.txt', component: 'core', size: 3 },
      { source: 'shared.txt', destination: '{app}/lib/shared.txt', component: 'shared', size: 0 },
      { source: 'extra.txt', destination: '{app}/extra.txt', component: 'extra', size: 4 },
      { source: 'common.txt', destination: '{app}/common.txt' },
      { source: 'addon.txt', destination: '{app}/addon.txt', component: 'default-addon', condition: false },
      { source: 'local.txt', destination: '{localappdata}\\Fixture\\local.txt', component: 'core', size: 7 },
      { source: 'global.txt', destination: '{programdata}/Fixture/global.txt', component: null, size: 9 },
    ],
    actions: [],
  };
  function show(value = manifest) {
    context.manifest = value;
    vm.runInContext('state.virtualPreview = buildVirtualPreview(manifest); renderPreview()', context);
    // Convert cross-realm objects and Map entries to normal test data.
    return JSON.parse(vm.runInContext(`JSON.stringify({
      components: state.virtualPreview.components,
      unresolved: state.virtualPreview.unresolved,
      roots: state.virtualPreview.roots.map(root => ({...root, directories: [...root.directories.values()]}))
    })`, context));
  }
  const validate = (text, format = 'json') => {
    nodes.get('manifest-editor').value = text;
    nodes.get('manifest-format').value = format;
    return vm.runInContext('validateManifest(true)', context);
  };
  const tick = () => new Promise(resolve => setImmediate(resolve));
  const version = (name) => ({
    ...manifest, package: {...manifest.package, id:name, name},
    files: [{destination: `{app}/${name}.txt`, component:'core'}],
  });
  const finish = async (index, name, recommendations = []) => {
    pending.validate_manifest[index].resolve(version(name));
    await tick();
    const request = pending.recommendations.find(r => r.args.manifestText === name);
    assert.ok(request, 'current validation requested recommendations');
    request.resolve(recommendations);
  };
  return { context, manifest, show, nodes, pending, validate, tick, version, finish, timers,
    runTimer() {
      assert.equal(timers.size, 1, 'one debounced validation');
      const [id, timer] = [...timers][0]; timers.delete(id); timer.fn();
      return timer.delay;
    },
  };
}

test('real Studio preview projects singular component and default/required dependency declarations', () => {
  const f = fixture();
  const result = f.show();
  assert.deepEqual([...result.components].sort(), ['core','default-addon','shared']);
  const files = result.roots.flatMap(root => root.files);
  assert.equal(files.length, 6);
  assert.ok(!files.some(file => file.name === 'extra.txt'));
  assert.ok(files.some(file => file.name === 'shared.txt' && file.size === 0));
  assert.ok(files.some(file => file.name === 'common.txt' && file.component === null && file.size === null));
  // This is explicitly a declaration view, not a second condition evaluator.
  assert.ok(files.some(file => file.name === 'addon.txt'));
  assert.match(markup, /Target conditions and actual file availability are not evaluated here/);
  assert.match(f.nodes.get('preview-summary').textContent, /^6 files · 3 folders$/);
});

test('actual render separates symbolic roots, expands known app identity, and preserves depth and declared sizes', () => {
  const f = fixture();
  const { roots } = f.show();
  assert.equal(roots[0].path, '{localappdata}\\Programs\\preview-fixture\\1.2.3');
  assert.deepEqual(roots[0].directories.map(d => d.relative), ['lib']);
  assert.deepEqual(roots[1].files.map(file => file.relative), ['Fixture\\local.txt']);
  assert.deepEqual(roots[2].files.map(file => file.relative), ['Fixture\\global.txt']);
  const html = f.nodes.get('preview-tree').innerHTML;
  assert.equal((html.match(/aria-level="1"/g) || []).length, 3);
  assert.match(html, /title="\{localappdata\}\\Fixture\\local.txt"/);
  assert.match(html, /title="\{programdata\}\\Fixture\\global.txt"/);
  assert.match(html, /aria-level="3"[^>]*><div class="tree-row" style="--depth:2"/);
  assert.match(html, /<span class="tree-size">0 B<\/span>/);
  assert.match(html, /<span class="tree-size">7 B<\/span>/);
  assert.doesNotMatch(html, /\\\{app\}\\|preview-fixture\\1\.2\.3\\\{(?:localappdata|programdata)\}\\|extra\.txt/);
});

test('compiler-unsupported destination shapes stay unresolved, not fabricated install paths; values are escaped', () => {
  const f = fixture();
  f.manifest.files = [
    { source: 'bad', destination: '{app}', component: 'core' },
    { source: 'bad2', destination: '{app}foo.txt', component: 'core' },
    { source: 'bad3', destination: 'lib/shared.txt', component: 'core' },
    { source: 'name', destination: '{app}/a&b.txt', component: 'core' },
    { source: 'plain', destination: 'plain.txt', component: 'core' },
  ];
  const result = f.show();
  assert.deepEqual(result.unresolved, ['{app}', '{app}foo.txt', 'lib/shared.txt']);
  assert.equal(result.roots[0].files.length, 2);
  assert.match(f.nodes.get('preview-summary').textContent, /2 files · 0 folders · 3 unresolved destinations/);
  assert.match(f.nodes.get('preview-tree').innerHTML, /Unresolved compiler destination: \{app\}foo\.txt/);
  assert.match(f.nodes.get('preview-tree').innerHTML, /a&amp;b\.txt/);
});

test('failed actual validation clears the previously displayed virtual preview', async () => {
  const f = fixture();
  f.show();
  assert.match(f.nodes.get('preview-tree').innerHTML, /core\.txt/);
  const invalid = f.validate('invalid');
  const rejected = assert.rejects(invalid, /invalid manifest/);
  f.pending.validate_manifest[0].reject(new Error('invalid manifest'));
  await rejected;
  assert.equal(vm.runInContext('state.virtualPreview', f.context), null);
  assert.doesNotMatch(f.nodes.get('preview-tree').innerHTML, /core\.txt/);
  assert.match(f.nodes.get('preview-tree').innerHTML, /Validate a manifest/);
  assert.equal(f.nodes.get('preview-summary').textContent, '');
});

test('late older successful validation cannot revive the old preview over a new valid result', async () => {
  const f = fixture();
  const old = f.validate('old');
  const oldRejected = assert.rejects(old, /definition changed during validation/);
  const fresh = f.validate('new');
  await f.finish(1, 'new');
  await fresh;
  f.pending.validate_manifest[0].resolve(f.version('old'));
  await oldRejected;
  assert.match(f.nodes.get('preview-tree').innerHTML, /new\.txt/);
  assert.doesNotMatch(f.nodes.get('preview-tree').innerHTML, /old\.txt/);
  assert.match(f.nodes.get('validation-result').textContent, /^new /);
  assert.equal(f.pending.recommendations.length, 1);
});

test('late older failure cannot clear a newer valid preview or overwrite its banner', async () => {
  const f = fixture();
  const old = f.validate('old');
  const oldRejected = assert.rejects(old, /definition changed during validation/);
  const fresh = f.validate('new');
  await f.finish(1, 'new');
  await fresh;
  f.pending.validate_manifest[0].reject(new Error('old invalid input'));
  await oldRejected;
  assert.match(f.nodes.get('preview-tree').innerHTML, /new\.txt/);
  assert.equal(f.nodes.get('validation-result').className, 'validation-result');
});

test('new invalid result stays cleared when an older valid result arrives later', async () => {
  const f = fixture();
  const old = f.validate('old');
  const oldRejected = assert.rejects(old, /definition changed during validation/);
  const invalid = f.validate('new-invalid');
  const rejected = assert.rejects(invalid, /invalid definition/);
  f.pending.validate_manifest[1].reject(new Error('invalid definition'));
  await rejected;
  f.pending.validate_manifest[0].resolve(f.version('old'));
  await oldRejected;
  assert.equal(vm.runInContext('state.virtualPreview', f.context), null);
  assert.match(f.nodes.get('validation-result').textContent, /invalid definition/);
});

test('late recommendations cannot replace the newer snapshot recommendations or validation result', async () => {
  const f = fixture();
  const old = f.validate('old');
  const oldRejected = assert.rejects(old, /definition changed during validation/);
  f.pending.validate_manifest[0].resolve(f.version('old'));
  await f.tick();
  const fresh = f.validate('new');
  await f.finish(1, 'new', [{name:'new suggestion'}]);
  await fresh;
  f.pending.recommendations[0].resolve([{name:'old suggestion'}]);
  await oldRejected;
  assert.match(f.nodes.get('recommendations').innerHTML, /new suggestion/);
  assert.doesNotMatch(f.nodes.get('recommendations').innerHTML, /old suggestion/);
  assert.match(f.nodes.get('preview-tree').innerHTML, /new\.txt/);
  assert.match(f.nodes.get('validation-result').textContent, /^new /);
});

test('identical overlapping validations share one invocation, but project invalidation defeats old same-input response', async () => {
  const f = fixture();
  const one = f.validate('same');
  const two = f.validate('same');
  assert.equal(f.pending.validate_manifest.length, 1);
  await f.finish(0, 'same');
  await Promise.all([one, two]);
  assert.equal(f.pending.recommendations.length, 1);
  const old = f.validate('same');
  const oldRejected = assert.rejects(old, /definition changed during validation/);
  vm.runInContext('invalidateManifestValidation(); state.virtualPreview = null; renderPreview()', f.context);
  const fresh = f.validate('same');
  assert.equal(f.pending.validate_manifest.length, 3);
  f.pending.validate_manifest[2].resolve(f.version('fresh'));
  await f.tick();
  f.pending.recommendations[1].resolve([]);
  await fresh;
  f.pending.validate_manifest[1].resolve(f.version('stale'));
  await oldRejected;
  assert.match(f.nodes.get('preview-tree').innerHTML, /fresh\.txt/);
  assert.doesNotMatch(f.nodes.get('preview-tree').innerHTML, /stale\.txt/);
});

test('an editor format change supersedes a response even before debounced validation starts', async () => {
  const f = fixture();
  const old = f.validate('same', 'json');
  const oldRejected = assert.rejects(old, /definition changed during validation/);
  f.nodes.get('manifest-format').value = 'toml';
  f.pending.validate_manifest[0].resolve(f.version('old'));
  await oldRejected;
  assert.equal(vm.runInContext('state.virtualPreview', f.context), null);
  assert.equal(f.pending.recommendations.length, 0);
});

test('real format change clears painted preview, banner and recommendations then validates exactly once', async () => {
  const f = fixture();
  const previous = f.validate('old', 'json');
  await f.finish(0, 'old', [{name:'old suggestion'}]);
  await previous;
  assert.match(f.nodes.get('preview-validation').innerHTML, /definition is valid/);
  f.nodes.get('manifest-format').value = 'toml';
  f.nodes.get('manifest-format').dispatch('change');
  assert.equal(vm.runInContext('state.virtualPreview', f.context), null);
  assert.doesNotMatch(f.nodes.get('preview-tree').innerHTML, /old\.txt/);
  assert.doesNotMatch(f.nodes.get('validation-result').textContent, /^old /);
  assert.match(f.nodes.get('preview-validation').textContent, /Validate again/);
  assert.doesNotMatch(f.nodes.get('recommendations').innerHTML, /old suggestion/);
  assert.equal(f.runTimer(), 700);
  assert.equal(f.pending.validate_manifest.length, 2);
  assert.equal(f.pending.validate_manifest[1].args.format, 'toml');
  f.pending.validate_manifest[1].reject(new Error('invalid TOML'));
  await f.tick();
  assert.match(f.nodes.get('validation-result').textContent, /invalid TOML/);
  assert.equal(vm.runInContext('state.virtualPreview', f.context), null);
});

test('successive text and visual edits share one debounce; immediate manual validation cancels it', async () => {
  const f = fixture();
  const old = f.validate('old');
  await f.finish(0, 'old', [{name:'old recommendation'}]); await old;
  f.nodes.get('manifest-editor').value = 'new';
  f.nodes.get('manifest-editor').dispatch('input');
  f.nodes.get('manifest-editor').value = 'latest';
  vm.runInContext('scheduleVisualValidation()', f.context);
  assert.equal(f.timers.size, 1);
  assert.doesNotMatch(f.nodes.get('recommendations').innerHTML, /old recommendation/);
  const manual = f.validate('latest');
  assert.equal(f.timers.size, 0);
  await f.finish(1, 'latest'); await manual;
  assert.match(f.nodes.get('preview-tree').innerHTML, /latest\.txt/);
  assert.equal(f.pending.validate_manifest.length, 2);
});

test('reset invalidates a painted document, and direct validated folder adopts only its own file preview', async () => {
  const f = fixture();
  const old = f.validate('old');
  await f.finish(0, 'old', [{name:'old recommendation'}]); await old;
  vm.runInContext('scheduleVisualValidation(); invalidateManifestValidation(); state.manifest = null', f.context);
  assert.equal(f.timers.size, 0);
  assert.equal(vm.runInContext('state.virtualPreview', f.context), null);
  assert.match(f.nodes.get('preview-validation').textContent, /Validate again/);
  assert.doesNotMatch(f.nodes.get('recommendations').innerHTML, /old recommendation/);
  f.context.folderManifest = f.version('folder');
  f.nodes.get('manifest-editor').value = 'folder';
  vm.runInContext('invalidateManifestValidation(); setValidatedManifestPreview(folderManifest)', f.context);
  assert.match(f.nodes.get('preview-tree').innerHTML, /folder\.txt/);
  assert.match(f.nodes.get('validation-result').textContent, /^folder /);
  assert.doesNotMatch(f.nodes.get('recommendations').innerHTML, /old recommendation/);
});
