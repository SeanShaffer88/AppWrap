import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const code = readFileSync(new URL('../ui/portable-review.js', import.meta.url), 'utf8');
const html = readFileSync(new URL('../ui/index.html', import.meta.url), 'utf8');
const keys = [
  'paf-folder', 'paf-previous', 'paf-status', 'paf-results', 'paf-choose',
  'paf-choose-previous', 'paf-review', 'paf-clear-previous', 'paf-current-report',
  'paf-previous-report', 'paf-previous-panel',
];

class Element {
  listeners = {};
  children = [];
  value = '';
  textContent = '';
  hidden = false;
  disabled = false;
  addEventListener(name, fn) { this.listeners[name] = fn; }
  replaceChildren() { this.children = []; }
  append(...elements) { this.children.push(...elements); }
}

function setup(handler) {
  const nodes = Object.fromEntries(keys.map((key) => [key, new Element()]));
  const calls = [];
  vm.runInNewContext(code, {
    document: { getElementById: (id) => nodes[id], createElement: () => new Element() },
    __TAURI__: { core: { invoke: async (command, args) => {
      calls.push([command, JSON.parse(JSON.stringify(args))]);
      return handler(command, args);
    } } },
  });
  return { nodes, calls, click: (id) => nodes[id].listeners.click() };
}

test('the live read-only controls, labels, and results belong to the PortableApps panel', () => {
  const panel = html.slice(html.indexOf('id="portableapps-step"'), html.indexOf('aria-label="Wizard controls"'));
  for (const id of keys) assert.ok(panel.includes('id="' + id + '"'), id);
  assert.match(panel, /for="paf-folder"/);
  assert.match(panel, /for="paf-previous"/);
  assert.match(panel, /id="paf-status" class="help" role="status"/);
  assert.match(panel, /does not change the selected folders/);
  assert.doesNotMatch(panel, /id="paf-banner"|Illustrative|Keep user data on upgrade/);
});

test('cancel keeps the existing selection and review runs only when requested', async () => {
  const paths = ['E:\\New Portable', null, 'E:\\Earlier Portable'];
  const fixture = setup((command) => {
    if (command === 'choose_portable_review_directory') return paths.shift();
    assert.equal(command, 'studio_review_portable_folders');
    return {
      schema_version: 1,
      current: { name: '<img src=malicious>', app_id: 'Demo', findings: ['missing_appinfo'] },
      previous: { name: 'Old Demo', findings: [] },
      comparison: 'different_app_ids',
    };
  });
  const { nodes, calls, click } = fixture;
  assert.equal(nodes['paf-review'].disabled, true);
  await click('paf-choose');
  await click('paf-choose');
  assert.equal(nodes['paf-folder'].value, 'E:\\New Portable');
  assert.deepEqual(calls.map(([command]) => command), ['choose_portable_review_directory', 'choose_portable_review_directory']);
  await click('paf-choose-previous');
  await click('paf-review');
  assert.deepEqual(calls.at(-1), ['studio_review_portable_folders', { current: 'E:\\New Portable', previous: 'E:\\Earlier Portable' }]);
  assert.equal(nodes['paf-results'].hidden, false);
  assert.equal(nodes['paf-previous-panel'].hidden, false);
  assert.match(nodes['paf-status'].textContent, /app IDs differ/);
  assert.equal(nodes['paf-current-report'].children[0].children[1].textContent, '<img src=malicious>');
  click('paf-clear-previous');
  assert.equal(nodes['paf-previous'].value, '');
  assert.equal(nodes['paf-results'].hidden, true);
  assert.equal(nodes['paf-current-report'].children.length, 0);
});

test('a review in progress blocks a second browse or review and allows retry after failure', async () => {
  let fail;
  const fixture = setup((command) => {
    if (command === 'choose_portable_review_directory') return 'E:\\New Portable';
    return new Promise((_, reject) => { fail = reject; });
  });
  const { nodes, calls, click } = fixture;
  await click('paf-choose');
  const pending = click('paf-review');
  assert.equal(nodes['paf-review'].disabled, true);
  await click('paf-choose-previous');
  await click('paf-review');
  assert.equal(calls.length, 2);
  fail(new Error('internal details not shown'));
  await pending;
  assert.equal(nodes['paf-review'].disabled, false);
  assert.equal(nodes['paf-results'].hidden, true);
  assert.match(nodes['paf-status'].textContent, /check the folder and try again/i);
  assert.doesNotMatch(nodes['paf-status'].textContent, /internal details/);
});
