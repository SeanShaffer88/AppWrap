// Local UI contract only. Native transactions require an isolated Windows guest.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const read = (file) => readFileSync(new URL('../ui/' + file, import.meta.url), 'utf8');
const markup = read('msi-setup.html');
const ui = read('msi-setup.js');
const ribbon = read('ribbon-progress.js');

async function fixture(installed = false, { animate = false, reduced = false, forced = false, fallback = false } = {}) {
  const nodes = new Map();
  const calls = [];
  const work = {};
  const frames = new Map();
  const media = new Map();
  let clock = 0;
  let sequence = 0;
  const frameAt = (time) => {
    assert.equal(frames.size, 1);
    clock = time;
    const [id, callback] = frames.entries().next().value;
    frames.delete(id);
    callback(time);
  };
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
        if (fallback) throw new Error('Artwork unavailable');
        assert.match(html, /class="ribbon-marker"/);
        assert.match(html, /ribbon-bow/);
        assert.equal(html.includes('ribbon-reverse'), installed);
        const meter = { setAttribute(key, value) { this[key] = value; } };
        this.firstElementChild = {
          style: { setProperty(key, value) { this[key] = value; } },
          classList: { contains: (name) => installed && name === 'ribbon-reverse', toggle() {} },
          querySelector: () => meter,
        };
      },
    });
  }
  for (const [, id] of ui.matchAll(/get\('([^']+)'\)/g)) assert(nodes.has(id), 'Missing ' + id);
  const get = (name) => nodes.get('setup-' + name);
  const context = vm.createContext({
    document: { getElementById: (id) => nodes.get(id) },
    matchMedia(query) {
      const pref = {
        matches: query.includes('forced-colors') ? forced : reduced,
        addEventListener(type, callback) { this[type] = callback; },
      };
      media.set(query, pref);
      return pref;
    },
    performance: { now: () => clock },
    requestAnimationFrame: animate ? (callback) => {
      frames.set(++sequence, callback);
      return sequence;
    } : undefined,
    cancelAnimationFrame: (id) => frames.delete(id),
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
  return { calls, get, work, frames, frameAt, media };
}

test('wrapper does not animate the bow or fill independently of its percent', () => {
  assert.match(read('msi-setup.css'), /#setup-ribbon \.ribbon-marker,\s*#setup-ribbon \.ribbon-reveal\s*\{\s*transition:\s*none;/);
});

for (const remove of [false, true]) {
  test('one animation retargets the label, bow and native value together, reverse=' + remove, async () => {
    const { calls, get, work, frames, frameAt } = await fixture(remove, { animate: true });
    const pending = get('install').click();
    const report = calls[1].args.onProgress.onmessage;
    const meter = get('ribbon').firstElementChild;
    function check(value) {
      const fill = (remove ? 100 - value : value) / 100;
      const caption = remove ? (100 - value) + '% remaining' : value + '% complete';
      assert.equal(get('percent').textContent, caption);
      assert.equal(get('native').value, value);
      assert.equal(meter.querySelector('progress').value, value);
      assert.equal(meter.querySelector('progress')['aria-valuetext'], caption);
      assert.equal(Number(meter.style['--ribbon-fill']), fill);
      assert.equal(Number(meter.style['--ribbon-position']), .015 + .97 * fill);
    }
    report(40);
    check(0);
    frameAt(80);
    check(20);
    const target = remove ? 53 : 72;
    report(target);
    report(32);
    check(20);
    frameAt(160);
    check(target);
    assert.equal(frames.size, 0);
    report(99);
    const stale = frames.values().next().value;
    work.resolve({ code: 0 });
    await pending;
    assert.equal(frames.size, 0);
    stale(200);
    report(99);
    check(100);
  });
}

test('reduced motion snaps to the latest report and forced colors show forward progress', async () => {
  const { calls, get, work, frames, media } = await fixture(true, { animate: true });
  const pending = get('install').click();
  calls[1].args.onProgress.onmessage(53);
  const motion = media.get('(prefers-reduced-motion: reduce)');
  motion.matches = true;
  motion.change();
  assert.equal(frames.size, 0);
  assert.equal(get('percent').textContent, '47% remaining');
  const colors = media.get('(forced-colors: active)');
  colors.matches = true;
  colors.change();
  assert.equal(get('percent').textContent, '53% removed');
  assert.equal(get('ribbon').firstElementChild.querySelector('progress').value, 53);
  work.resolve({ code: 0 });
  await pending;
  assert.equal(get('percent').textContent, '100% removed');
});

test('native fallback matches the forward removal bar without animation support', async () => {
  const { calls, get, work } = await fixture(true, { fallback: true });
  const pending = get('install').click();
  calls[1].args.onProgress.onmessage(53);
  assert.equal(get('native').hidden, false);
  assert.equal(get('native').value, 53);
  assert.equal(get('native')['aria-valuetext'], '53% removed');
  assert.equal(get('percent').textContent, '53% removed');
  work.resolve({ code: 0 });
  await pending;
});

for (const code of [1602, 1603]) {
  test('a stale frame cannot repaint after cancellation or failure ' + code, async () => {
    const { calls, get, work, frames, frameAt } = await fixture(false, { animate: true });
    const pending = get('install').click();
    calls[1].args.onProgress.onmessage(72);
    frameAt(80);
    const stale = frames.values().next().value;
    if (code === 1602) {
      await get('cancel').click();
      assert.equal(frames.size, 0);
      stale(160);
      assert.equal(get('native').value, 36);
    }
    work.resolve({ code });
    await pending;
    assert.equal(frames.size, 0);
    stale(160);
    assert.equal(get('native').value, 36);
    assert.equal(get('progress').hidden, true);
  });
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

test('welcome identifies the setup, location, and current-user scope', async () => {
  assert.match(markup, /class="setup-eyebrow">AppWrap Setup</);
  assert.match(markup, /class="location-label">Install location</);
  const { get, calls } = await fixture();
  assert.match(get('status').textContent, /this Windows account only/);
  assert.equal(get('install').disabled, false);
  assert.deepEqual(calls.map(call => call.name), ['setup_identity']);
});
