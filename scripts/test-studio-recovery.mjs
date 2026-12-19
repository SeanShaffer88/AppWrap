import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const script = readFileSync(new URL('../ui/project.js', import.meta.url), 'utf8');
const initial = { format: 'toml', text: 'old' };
const path = 'C:\\Fixture\\one.awproj';
const fingerprint = { sha256: 'a'.repeat(64), bytes: 10, modifiedMs: 1 };
const tick = () => new Promise((resolve) => setImmediate(resolve));

function hold() {
  let resolve;
  let reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

function studio(overrides = {}) {
  const nodes = new Map();
  const messages = [];
  const calls = [];
  const choices = [];
  const events = {};
  const host = {
    'studio_open_project': ({ path }) => ({
      path, kind: 'project', fingerprint, project: { manifest: initial },
    }),
    'studio_write_draft': ({ draft }) => ({ ...draft, updatedAtMs: 3600 }),
    'studio_save_project': ({ path }) => ({
      path, kind: 'project', fingerprint, savedAtMs: 1000, warnings: [],
    }),
    'choose_save_file': () => path,
    'studio_discard_draft': () => {},
    ...overrides,
  };
  const invoke = async (command, args) => {
    calls.push({ command, args });
    assert.ok(host[command], 'Unexpected command: ' + command);
    return host[command](args);
  };
  const handlers = new Map();
  let timer = 0;
  const modal = {
    innerHTML: '',
    addEventListener() {},
    removeEventListener() {},
    querySelector() { return null; },
    querySelectorAll() {
      const click = new Map();
      const buttons = [...this.innerHTML.matchAll(/data-choice="([^"]+)"/g)].map(([, choice]) => ({
        dataset: { choice },
        addEventListener(_event, handler) { click.set(choice, handler); },
      }));
      choices.push({ decide(value) { assert.ok(click.has(value)); click.get(value)(); } });
      return buttons;
    },
  };
  const get = (id) => {
    if (id === 'modal-root') return modal;
    if (!nodes.has(id)) nodes.set(id, { value: id === 'manifest-format' ? 'toml' : '', classList: { toggle() {} }, addEventListener() {} });
    return nodes.get(id);
  };
  const context = {
    __TAURI__: { core: { invoke } }, invoke,
    $: get,
    window: {
      addEventListener() {},
      AppWrapStudio: { setPortableConfiguration(value) { this.portableConfiguration = value; } },
    },
    document: { addEventListener(name, fn) { events[name] = fn; } },
    state: { busy: false },
    clone: (v) => JSON.parse(JSON.stringify(v)),
    toast: (text) => messages.push(text),
    escapeHtml: (text) => text,
    errorMessage: (error) => error.message || String(error),
    console: { warn() {} },
    setTimeout: (fn) => { handlers.set(++timer, fn); return timer; },
    clearTimeout: (id) => { handlers.delete(id); },
    setEditorMode() {},
    syncVisualFromEditor() {},
    updatePreview() {},
    validateManifest: async () => {},
  };
  vm.runInNewContext(script, context, { filename: 'project.js' });
  return {
    project: context.window.AppWrapProject, editor: context.window.AppWrapStudio, get, calls, choices, messages, events,
    edit(text) { get('manifest-editor').value = text; context.window.AppWrapProject.markDirty(); },
    runTimer() { const queued = [...handlers]; handlers.clear(); for (const [, fn] of queued) fn(); },
  };
}

test('opening an empty project does not keep prior build or signing paths', async () => {
  const app = studio({
    studio_open_project: ({ path: requested }) => ({
      path: requested, kind: 'project', fingerprint,
      project: {
        manifest: initial,
        build: requested === path ? { sourceRoot: 'C:\\Other\\payload', signingKey: 'C:\\Other\\key', outputPath: 'C:\\Other\\Setup.exe', keyId: 'other-key' } : {},
      },
    }),
  });
  await app.project.openPath(path);
  assert.equal(app.get('signing-key').value, 'C:\\Other\\key');
  await app.project.openPath('C:\\Fixture\\second.awproj');
  assert.equal(app.get('source-root').value, '');
  assert.equal(app.get('output-path').value, '');
  assert.equal(app.get('signing-key').value, '');
  assert.equal(app.get('key-id').value, 'release');
});

const portable = {
  outputMode: 'both', appId: 'FixturePortable', name: 'USB Fixture', licenseFreeware: 'yes', sourceRoot: 'C:/Fixture/App', output: 'C:/Fixture/App.paf.exe',
  launcherIni: '[Launch]', toolchainRoot: 'C:/untrusted', toolPins: '{"installerToolchain":{"root":"C:/untrusted"}}',
};
const retained = { draftId: 'other-editor', updatedAtMs: 100, project: { manifest: initial, studio: { portable } } };
const recovery = () => ({ drafts: [{ draft: retained, state: 'unnamed' }] });

for (const fromDraft of [false, true]) {
  test('portable settings survive without authorizing compiler paths or pins, recovery=' + fromDraft, async () => {
    const app = studio({
      studio_open_project: () => ({ path, kind: 'project', fingerprint, project: retained.project }),
      studio_recovery_status: recovery,
    });
    if (fromDraft) {
      await app.project.checkRecovery();
      app.choices[0].decide('reopen');
      await tick();
      assert.notEqual(app.project.state.draftId, retained.draftId);
    } else await app.project.openPath(path);
    const restored = app.editor.portableConfiguration;
    assert.equal(restored.outputMode, 'both');
    assert.equal(restored.launcherIni, portable.launcherIni);
    assert.equal(restored.appId, portable.appId);
    assert.equal(restored.licenseFreeware, 'yes');
    assert.equal(restored.toolchainRoot, undefined);
    assert.equal(restored.toolPins, undefined);
    restored.toolPins = 'local pins';
    restored.toolchainRoot = 'local tools';
    app.edit('updated');
    app.runTimer();
    await tick();
    assert.equal(await app.project.save(), true);
    const written = app.calls.find((call) => call.command === 'studio_save_project').args.project.studio.portable;
    assert.equal(written.output, portable.output);
    assert.equal(written.toolPins, undefined);
    assert.equal(written.toolchainRoot, undefined);
    assert.ok(!app.calls.some((call) => call.command === 'studio_discard_draft' && call.args.draftId === retained.draftId));
  });
}

test('recovery copy is create-only and leaves the current project and original draft untouched', async () => {
  const app = studio({ studio_recovery_status: recovery });
  await app.project.checkRecovery();
  app.choices[0].decide('copy');
  await tick();
  const { args } = app.calls.find((call) => call.command === 'studio_save_project');
  assert.equal(args.expected, null);
  assert.equal(Object.hasOwn(args, 'overwriteChanged'), false);
  assert.equal(args.project.studio.portable.toolPins, undefined);
  assert.equal(args.project.studio.portable.launcherIni, portable.launcherIni);
  assert.equal(app.project.state.path, null);
  assert.ok(!app.calls.some((call) => call.command === 'studio_discard_draft'));
});

test('discard requires a second explicit decision', async () => {
  const app = studio({ studio_recovery_status: recovery });
  await app.project.checkRecovery();
  app.choices[0].decide('discard');
  assert.equal(app.calls.length, 1);
  app.choices[1].decide('keep');
  app.choices[2].decide('discard');
  app.choices[3].decide('discard');
  await tick();
  assert.equal(app.calls.length, 2);
  assert.equal(app.calls[1].command, 'studio_discard_draft');
  assert.equal(app.calls[1].args.draftId, retained.draftId);
});

test('continue without saving requires a recovery copy of the latest revision', async () => {
  const gate = hold();
  let writes = 0;
  const app = studio({ studio_write_draft: ({ draft }) => {
    if (++writes === 1) return gate.promise;
    if (writes === 2) throw new Error('Disk unavailable');
    return { ...draft, updatedAtMs: 200 };
  } });
  app.edit('first');
  app.runTimer();
  app.edit('second');
  const choice = app.project.confirmDiscardEdits();
  app.choices[0].decide('continue');
  gate.resolve({ draftId: app.project.state.draftId, updatedAtMs: 100 });
  assert.equal(await choice, false);
  const retry = app.project.confirmDiscardEdits();
  app.choices[1].decide('continue');
  assert.equal(await retry, true);
  assert.equal(app.project.state.draftAt, 200);
});

test('edits made during a verified save remain dirty and get the new base', async () => {
  const gate = hold();
  const next = { ...fingerprint, sha256: 'b'.repeat(64) };
  const app = studio({ studio_save_project: () => gate.promise });
  await app.project.openPath(path);
  app.edit('first edit');
  const saving = app.project.save();
  await tick();
  app.edit('later edit');
  app.runTimer();
  gate.resolve({ path, kind: 'project', fingerprint: next, savedAtMs: 1000, warnings: [] });
  assert.equal(await saving, false);
  await tick();
  assert.equal(app.calls.find((x) => x.command === 'studio_save_project').args.project.manifest.text, 'first edit');
  const draft = app.calls.find((x) => x.command === 'studio_write_draft').args.draft;
  assert.equal(draft.project.manifest.text, 'later edit');
  assert.equal(draft.base.sha256, next.sha256);
  assert.equal(app.project.state.dirty, true);
  assert.match(app.project.statusText(), /^Unsaved changes/);
  assert.ok(app.messages.some((m) => m.includes('New changes are not saved yet.')));
});

test('Save waits for a draft already writing and discards only that editor’s ID', async () => {
  const gate = hold();
  const app = studio({ studio_write_draft: () => gate.promise });
  app.edit('unnamed draft');
  app.runTimer();
  const original = app.calls.find((x) => x.command === 'studio_write_draft').args.draft;
  const pending = app.project.save();
  await tick();
  assert.equal(app.calls.some((x) => x.command === 'studio_save_project'), false);
  gate.resolve({ ...original, updatedAtMs: 1 });
  assert.equal(await pending, true);
  const calls = app.calls.map((x) => x.command);
  assert.ok(calls.indexOf('studio_discard_draft') > calls.indexOf('studio_save_project'));
  assert.equal(app.calls.find((x) => x.command === 'studio_discard_draft').args.draftId, original.draftId);
  assert.equal(app.project.state.dirty, false);
});

test('Ctrl+S from the editor saves and never starts the compiler', async () => {
  const app = studio();
  await app.project.openPath(path);
  app.edit('save me');
  let consumed = 0;
  app.events.keydown({
    key: 's', ctrlKey: true, preventDefault: () => consumed++, stopPropagation: () => consumed++,
  });
  await tick();
  assert.equal(consumed, 2);
  assert.deepEqual(app.calls.map((x) => x.command), ['studio_open_project', 'studio_save_project']);
  assert.equal(app.project.state.dirty, false);
});


test('Save As requests create-only publication before seeking overwrite approval', async () => {
  const app = studio();
  app.edit('new draft');
  assert.equal(await app.project.save(), true);
  const args = app.calls.find((call) => call.command === 'studio_save_project').args;
  assert.equal(args.expected, null);
  assert.equal(Object.hasOwn(args, 'overwriteChanged'), false);
});



test('a Save As conflict preserves the draft and approves only the reported file version', async () => {
  const first = { ...fingerprint, sha256: 'b'.repeat(64) };
  const newer = { ...fingerprint, sha256: 'c'.repeat(64) };
  const saved = { ...fingerprint, sha256: 'd'.repeat(64) };
  let attempts = 0;
  const app = studio({
    studio_save_project: (args) => {
      attempts += 1;
      if (attempts === 1) {
        assert.equal(args.expected, null);
        throw { kind: 'conflict', current: first };
      }
      if (attempts === 2) {
        assert.equal(args.expected.sha256, first.sha256);
        throw { kind: 'conflict', current: newer };
      }
      assert.equal(args.expected.sha256, newer.sha256);
      return { path, kind: 'project', fingerprint: saved, savedAtMs: 1000, warnings: [] };
    },
  });
  app.edit('keep my draft');
  app.runTimer();
  await tick();
  const draft = app.calls.find((x) => x.command === 'studio_write_draft').args.draft;
  const saving = app.project.save();
  await tick();
  assert.equal(app.choices.length, 1);
  assert.equal(app.project.state.dirty, true);
  assert.equal(app.calls.some((x) => x.command === 'studio_discard_draft'), false);

  app.choices[0].decide('overwrite');
  await tick();
  assert.equal(app.choices.length, 2);
  assert.equal(app.calls.some((x) => x.command === 'studio_discard_draft'), false);
  app.choices[1].decide('overwrite');
  assert.equal(await saving, true);
  assert.equal(attempts, 3);
  assert.equal(app.calls.find((x) => x.command === 'studio_discard_draft').args.draftId, draft.draftId);
});

test('a stale overwrite dialog cannot save a different project draft to the old path', async () => {
  const app = studio({
    studio_save_project: () => { throw { kind: 'conflict', current: fingerprint }; },
  });
  app.edit('draft for first path');
  const pending = app.project.save();
  await tick();
  assert.equal(app.choices.length, 1);

  await app.project.openPath('C:\\Fixture\\another.awproj');
  app.edit('second project draft');
  app.choices[0].decide('overwrite');
  assert.equal(await pending, false);
  assert.equal(app.calls.filter((x) => x.command === 'studio_save_project').length, 1);
  assert.equal(app.project.state.dirty, true);
  assert.equal(app.get('manifest-editor').value, 'second project draft');
});

test('an uncertain Windows replacement keeps the draft, shows the recovery path, and offers no overwrite', async () => {
  const backup = 'C:\\Fixture\\.appwrap-recovery-fixture\\one.awproj';
  const app = studio({
    studio_save_project: () => {
      throw { kind: 'publication_conflict', message: `The previous file is at ${backup}`, previousIntact: false };
    },
  });
  await app.project.openPath(path);
  app.edit('keep this edit');
  app.runTimer();
  await tick();
  const pending = app.project.save();
  await tick();
  const markup = app.get('modal-root').innerHTML;
  assert.ok(markup.includes(backup));
  assert.match(markup, /Save as a copy/);
  assert.doesNotMatch(markup, /data-choice="overwrite"/);
  app.choices[0].decide('cancel');
  assert.equal(await pending, false);
  assert.equal(app.get('manifest-editor').value, 'keep this edit');
  assert.equal(app.project.state.dirty, true);
  assert.equal(app.calls.some((x) => x.command === 'studio_discard_draft'), false);
  assert.equal(app.calls.filter((x) => x.command === 'studio_save_project').length, 1);
});
