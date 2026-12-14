import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const page = readFileSync(new URL('../ui/uninstall.html', import.meta.url), 'utf8');
const script = readFileSync(new URL('../ui/uninstall.js', import.meta.url), 'utf8');
const tick = () => new Promise((resolve) => setImmediate(resolve));

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

function windowFixture(handlers = {}) {
  const calls = [];
  const nodes = new Map([...page.matchAll(/<([a-z0-9-]+) id="([^"]+)"([^>]*)>/g)].map(
    ([, , id, rest]) => [id, {
      textContent: '', hidden: /\bhidden\b/.test(rest), disabled: /\bdisabled\b/.test(rest),
      addEventListener(_event, fn) { this.click = fn; },
      focus() { this.focused = true; },
    }],
  ));
  const api = {
    uninstall_window_target: () => ({
      name: '<b>Trusted fixture name as text</b>',
      version: '1.0.0',
      installRoot: 'C:\\Fixture With Spaces',
    }),
    close_uninstall_window: () => {},
    ...handlers,
  };
  vm.runInNewContext(script, {
    __TAURI__: { core: { invoke: async (method, args) => {
      calls.push({ method, args });
      assert.equal(typeof api[method], 'function');
      return api[method](args);
    } } },
    document: { getElementById: (id) => nodes.get(id) },
  });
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

test('only a user click starts one removal, progress stays indeterminate, and the native result decides success', async () => {
  const worker = deferred();
  const bus = windowFixture({ confirm_uninstall: () => worker.promise });
  await tick();
  await bus.get('confirm-uninstall').click({ isTrusted: false });
  assert.deepEqual(bus.calls.map((entry) => entry.method), ['uninstall_window_target']);

  const removing = bus.get('confirm-uninstall').click({ isTrusted: true });
  await tick();
  assert.equal(bus.get('removal-progress-slot').hidden, false);
  assert.doesNotMatch(page, /<progress\b[^>]*\bvalue=/);
  assert.equal(bus.get('close-uninstaller').disabled, true);
  assert.equal(bus.get('confirm-uninstall').disabled, true);
  await bus.get('confirm-uninstall').click({ isTrusted: true });
  await bus.get('close-uninstaller').click({ isTrusted: true });
  assert.deepEqual(bus.calls.map((entry) => entry.method), ['uninstall_window_target', 'confirm_uninstall']);
  assert.equal(bus.calls[1].args, undefined, 'the UI cannot pick a different path or app');
  worker.resolve({ removed_files: 3, is_dry_run: false });
  await removing;
  assert.equal(bus.get('remove-status').textContent, 'Uninstall complete. Removed 3 files.');
  assert.equal(bus.get('removal-progress-slot').hidden, true);
  assert.equal(bus.get('close-uninstaller').focused, true);
});

test('a removal failure displays the runtime refusal and cannot retry in the same window', async () => {
  const bus = windowFixture({ confirm_uninstall: () => { throw 'No files were removed. Use Installed Apps.'; } });
  await tick();
  await bus.get('confirm-uninstall').click({ isTrusted: true });
  await bus.get('confirm-uninstall').click({ isTrusted: true });
  assert.equal(bus.get('remove-status').textContent, 'Removal did not finish.');
  assert.equal(bus.get('remove-error').textContent, 'No files were removed. Use Installed Apps.');
  assert.equal(bus.get('removal-progress-slot').hidden, true);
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
