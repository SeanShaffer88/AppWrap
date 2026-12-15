// Local UI contract only. Native transactions require an isolated Windows guest.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const read = (file) => readFileSync(new URL('../ui/' + file, import.meta.url), 'utf8');
const markup = read('msi-setup.html');
const ui = read('msi-setup.js');
const ribbon = read('ribbon-progress.js');

async function fixture(installed = false) {
  const nodes = new Map();
  const calls = [];
  const work = {};
  work.promise = new Promise((resolve) => { work.resolve = resolve; });
  for (const [, tag, id] of markup.matchAll(/<([a-z][a-z0-9]*)\b[^>]* id="([^"]+)"/g)) {
    assert(!nodes.has(id), 'Duplicate ' + id);
    nodes.set(id, {
      tag, checked: id === 'setup-desktop',
      addEventListener(name, callback) { this[name] = (trusted = true) => callback({ isTrusted: trusted }); },
      setAttribute(key, value) { this[key] = value; },
      focus() {},
      set innerHTML(html) {
        assert.equal(id, 'setup-ribbon');
        assert.match(html, /class="ribbon-marker"/);
        assert.match(html, /ribbon-bow/);
        assert.equal(html.includes('ribbon-reverse'), installed);
        this.firstElementChild = {
          style: { setProperty(key, value) { this[key] = value; } },
          classList: { contains: (name) => installed && name === 'ribbon-reverse', toggle() {} },
          querySelector: () => nodes.get('setup-native'),
        };
      },
    });
  }
  for (const [, id] of ui.matchAll(/get\('([^']+)'\)/g)) assert(nodes.has(id), 'Missing ' + id);
  const get = (name) => nodes.get('setup-' + name);
  const context = vm.createContext({
    document: { getElementById: (id) => nodes.get(id) },
    __TAURI__: { core: { Channel: class {}, async invoke(name, args) {
      calls.push({ name, args });
      if (name === 'setup_identity') return ['1.14.0', installed];
      if (name === 'confirm_setup') return work.promise;
      assert(['cancel_setup', 'close_setup'].includes(name));
    } } },
  });
  vm.runInContext(ribbon, context);
  vm.runInContext(ui, context);
  await new Promise(setImmediate);
  return { calls, get, work };
}

test('one confirmation, no command arguments from paths, cancel before staging', async () => {
  const { calls, get } = await fixture();
  assert.match(markup, /id="setup-desktop" checked/);
  await get('install').click(false);
  await get('cancel').click();
  assert.deepEqual(calls.map(({ name }) => name), ['setup_identity', 'close_setup']);
});

for (const remove of [false, true]) {
  test('Windows Installer owns progress and outcome, reverse=' + remove, async () => {
    const { calls, get, work } = await fixture(remove);
    if (remove) assert.equal(get('install').textContent, 'Uninstall');
    const pending = get('install').click();
    await get('install').click();
    assert.equal(calls.length, 2);
    const { name, args } = calls[1];
    assert.equal(name, 'confirm_setup');
    assert.deepEqual(Object.keys(args).sort(), ['desktop', 'onProgress', 'remove']);
    assert.equal(args.remove, remove);
    assert.equal(args.desktop, !remove);
    for (const n of [24, 64, -1, 3, 100, NaN, 68.5]) args.onProgress.onmessage(n);
    const meter = get('ribbon').firstElementChild;
    assert.equal(meter.style['--ribbon-fill'], remove ? '0.36' : '0.64');
    assert.equal(get('native').value, 64);
    work.resolve({ code: 3010 });
    await pending;
    assert.equal(meter.style['--ribbon-fill'], remove ? '0' : '1');
    assert.match(get('status').textContent, /Restart/);
  });
}
for (const code of [1602, 1603, 0, 1641, undefined]) {
  test('late cancellation respects actual result ' + code, async () => {
    const { calls, get, work } = await fixture();
    get('desktop').checked = false;
    const pending = get('install').click();
    assert.equal(calls[1].args.desktop, false);
    await get('cancel').click();
    await get('cancel').click();
    assert.equal(calls.length, 3);
    assert.equal(calls[2].name, 'cancel_setup');
    work.resolve({ code });
    await pending;
    const success = code === 0 || code === 1641;
    assert.equal(get('native').value === 100, success);
    assert.equal(get('progress').hidden, !success);
    assert.equal(get('cancel').textContent, 'Close');
    assert.match(get('heading').textContent, success ? /installed/ : code === 1602 ? /cancelled/ : /failed/);
  });
}
