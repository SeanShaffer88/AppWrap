import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const page = readFileSync(new URL('../ui/uninstall.html', import.meta.url), 'utf8');
const script = readFileSync(new URL('../ui/uninstall.js', import.meta.url), 'utf8');
const sharedRibbon = readFileSync(new URL('../ui/ribbon-progress.js', import.meta.url), 'utf8');
const tick = () => new Promise((resolve) => setImmediate(resolve));

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

function fakeNode(rest = '') {
  return {
    textContent: '', hidden: /\bhidden\b/.test(rest), disabled: /\bdisabled\b/.test(rest),
    attrs: new Map(),
    addEventListener(_event, fn) { this.click = fn; },
    focus() { this.focused = true; },
    removeAttribute(name) { this.attrs.delete(name); },
    setAttribute(name, value) { this.attrs.set(name, value); },
  };
}

function windowFixture(handlers = {}, { withRibbon = true, withChannel = true } = {}) {
  const calls = [];
  const nodes = new Map([...page.matchAll(/<([a-z0-9-]+) id="([^"]+)"([^>]*)>/g)].map(
    ([, , id, rest]) => [id, fakeNode(rest)],
  ));
  Object.defineProperty(nodes.get('removal-ribbon-mount'), 'innerHTML', {
    set(markup) {
      const [, id, classNames] = markup.match(/<div id="([^"]+)" class="([^"]+)"/);
      const classes = new Set(classNames.split(' '));
      const progress = fakeNode();
      nodes.set(id, {
        attrs: new Map(),
        classList: {
          contains: (value) => classes.has(value),
          toggle(value, enabled) { if (enabled) classes.add(value); else classes.delete(value); },
        },
        style: { setProperty(name, value) { this[name] = value; } },
        querySelector(tag) { assert.equal(tag, 'progress'); return progress; },
      });
    },
  });
  const api = {
    uninstall_window_target: () => ({
      name: '<b>Trusted fixture name as text</b>',
      version: '1.0.0',
      installRoot: 'C:\\Fixture With Spaces',
    }),
    close_uninstall_window: () => {},
    ...handlers,
  };
  const context = vm.createContext({
    __TAURI__: { core: {
      Channel: withChannel ? class Channel { deliver(value) { this.onmessage(value); } } : undefined,
      invoke: async (method, args) => {
      calls.push({ method, args });
      assert.equal(typeof api[method], 'function');
      return api[method](args);
    } } },
    document: { getElementById: (id) => nodes.get(id) },
  });
  if (withRibbon) vm.runInContext(sharedRibbon, context);
  vm.runInContext(script, context);
  return { get: (id) => nodes.get(id), calls };
}

test('opening the window does not remove anything; Cancel only closes', async () => {
  const bus = windowFixture();
  await tick();
  assert.equal(bus.get('remove-heading').textContent, 'Uninstall <b>Trusted fixture name as text</b>');
  assert.equal(bus.get('target-location').textContent, 'C:\\Fixture With Spaces');
  assert.equal(bus.get('removal-progress-slot').hidden, true);
  assert.deepEqual(bus.calls.map((entry) => entry.method), ['uninstall_window_target']);
  await bus.get('close-uninstaller').click({ isTrusted: true });
  assert.deepEqual(bus.calls.map((entry) => entry.method), ['uninstall_window_target', 'close_uninstall_window']);
});

test('only a user click starts one removal; actual counts unwind the ribbon and only the result completes it', async () => {
  const worker = deferred();
  const bus = windowFixture({ confirm_uninstall: () => worker.promise });
  await tick();
  await bus.get('confirm-uninstall').click({ isTrusted: false });
  assert.deepEqual(bus.calls.map((entry) => entry.method), ['uninstall_window_target']);

  const removing = bus.get('confirm-uninstall').click({ isTrusted: true });
  await tick();
  assert.equal(bus.get('removal-progress-slot').hidden, false);
  assert.equal(bus.get('removal-ribbon-mount').hidden, true);
  assert.doesNotMatch(page, /<progress\b[^>]*\bvalue=/);
  assert.equal(bus.get('close-uninstaller').disabled, true);
  assert.equal(bus.get('confirm-uninstall').disabled, true);
  await bus.get('confirm-uninstall').click({ isTrusted: true });
  await bus.get('close-uninstaller').click({ isTrusted: true });
  assert.deepEqual(bus.calls.map((entry) => entry.method), ['uninstall_window_target', 'confirm_uninstall']);
  assert.deepEqual(Object.keys(bus.calls[1].args), ['onProgress'], 'the UI cannot pick a different path or app');
  const channel = bus.calls[1].args.onProgress;
  channel.deliver({ type: 'files', removed: 0, total: 3 });
  const ribbon = bus.get('removal-ribbon');
  assert.equal(ribbon.classList.contains('ribbon-reverse'), true);
  assert.equal(ribbon.style['--ribbon-fill'], '1');
  channel.deliver({ type: 'files', removed: 1, total: 3 });
  assert.equal(ribbon.querySelector('progress').value, 33);
  assert.equal(ribbon.style['--ribbon-fill'], '0.67');
  for (const event of [
    { type: 'files', removed: 0, total: 3 },
    { type: 'files', removed: 100, total: 3 },
    { type: 'files', removed: 1, total: 2 },
    { type: 'complete', removed: 3, total: 3 },
  ]) channel.deliver(event);
  assert.equal(ribbon.querySelector('progress').value, 33);
  channel.deliver({ type: 'files', removed: 3, total: 3 });
  channel.deliver({ type: 'finalizing', removed: 3, total: 3 });
  channel.deliver({ type: 'files', removed: 3, total: 3 });
  assert.equal(ribbon.querySelector('progress').value, 98);
  assert.equal(ribbon.classList.contains('ribbon-complete'), false);
  assert.match(bus.get('remove-status').textContent, /Finishing removal/);
  worker.resolve({ removed_files: 3, is_dry_run: false, cleanup_warnings: ['Private paths belong in the log.'] });
  await removing;
  assert.equal(bus.get('remove-status').textContent, 'Uninstall complete. Removed 3 files.');
  assert.equal(bus.get('remove-note').hidden, true);
  assert.equal(bus.get('removal-progress-slot').hidden, false);
  assert.equal(ribbon.querySelector('progress').value, 100);
  channel.deliver({ type: 'files', removed: 1, total: 3 });
  assert.equal(ribbon.querySelector('progress').value, 100);
  assert.equal(bus.get('close-uninstaller').focused, true);
});

test('completed removal displays retained-entry warnings as text, not failure or markup', async () => {
  const warning = 'An old <b>sign-in</b> entry may remain.';
  const bus = windowFixture({
    confirm_uninstall: () => ({ removed_files: 1, is_dry_run: false, legacy_startup_notice: warning, cleanup_warnings: ['Private paths belong in the log.'] }),
  });
  await tick();
  await bus.get('confirm-uninstall').click({ isTrusted: true });
  assert.equal(bus.get('remove-status').textContent, 'Uninstall complete. Removed 1 file.');
  assert.equal(bus.get('remove-note').textContent, warning);
  assert.equal(bus.get('remove-note').hidden, false);
  assert.equal(bus.get('remove-error').hidden, true);
  assert.equal(bus.get('close-uninstaller').focused, true);
});

test('a removal failure displays the runtime refusal and cannot retry in the same window', async () => {
  const bus = windowFixture({ confirm_uninstall: ({ onProgress }) => {
    onProgress.deliver({ type: 'finalizing', removed: 3, total: 3 });
    throw 'Could not remove the Windows uninstall entry.';
  } });
  await tick();
  await bus.get('confirm-uninstall').click({ isTrusted: true });
  await bus.get('confirm-uninstall').click({ isTrusted: true });
  assert.equal(bus.get('remove-status').textContent, 'Removal did not finish.');
  assert.equal(bus.get('remove-error').textContent, 'Could not remove the Windows uninstall entry.');
  assert.equal(bus.get('removal-progress-slot').hidden, true);
  assert.equal(bus.get('removal-ribbon').querySelector('progress').value, 98);
  assert.equal(bus.calls.filter((entry) => entry.method === 'confirm_uninstall').length, 1);
});

test('a failed identity read never exposes an enabled removal action', async () => {
  const bus = windowFixture({ uninstall_window_target: () => { throw 'This is not the registered uninstaller.'; } });
  await tick();
  assert.equal(bus.get('confirm-uninstall').disabled, true);
  await bus.get('confirm-uninstall').click({ isTrusted: true });
  assert.equal(bus.calls.filter((entry) => entry.method === 'confirm_uninstall').length, 0);
});

test('a dry-run result cannot be presented as actual removal', async () => {
  const bus = windowFixture({ confirm_uninstall: () => ({ removed_files: 0, is_dry_run: true }) });
  await tick();
  await bus.get('confirm-uninstall').click({ isTrusted: true });
  assert.equal(bus.get('remove-status').textContent, 'Removal did not finish.');
  assert.equal(bus.get('removal-progress-slot').hidden, true);
});

test('without shared art the native progress remains exact; without the channel no removal starts', async () => {
  const bus = windowFixture({
    confirm_uninstall: ({ onProgress }) => {
      onProgress.deliver({ type: 'files', removed: 2, total: 4 });
      assert.equal(bus.get('removal-progress').value, 50);
      return { removed_files: 4, is_dry_run: false };
    },
  }, { withRibbon: false });
  await tick();
  await bus.get('confirm-uninstall').click({ isTrusted: true });
  assert.equal(bus.get('removal-progress').value, 100);

  const withoutChannel = windowFixture({}, { withChannel: false });
  await tick();
  await withoutChannel.get('confirm-uninstall').click({ isTrusted: true });
  assert.equal(withoutChannel.calls.some((step) => step.method === 'confirm_uninstall'), false);
  assert.match(withoutChannel.get('remove-error').textContent, /Windows Settings/);
});
