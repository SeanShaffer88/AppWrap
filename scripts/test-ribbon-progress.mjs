import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import ribbon from '../ui/ribbon-progress.js';

test('replay the Setup phase order without wrapping to 100 before success', () => {
  // Live WebView2 showed 27,773,724 "entries" for the integration event.
  // The runtime actually reports bytes here. Complete phases, not a timer.
  const events = [
    { type: 'step_started', step: 'extract' },
    { type: 'progress', stage: 'extracting', completed: 100, total: 200 },
    { type: 'progress', stage: 'extracted', completed: 200, total: 200 },
    { type: 'step_completed', step: 'extract' },
    { type: 'step_started', step: 'files' },
    { type: 'step_completed', step: 'files' },
    { type: 'progress', stage: 'integrating', completed: 27773724, total: 27773724 },
    { type: 'step_started', step: 'integration' },
    { type: 'step_completed', step: 'integration' },
    { type: 'step_completed', step: 'actions' },
    { type: 'step_completed', step: 'receipt' },
  ];
  let state = ribbon.begin();
  const percents = events.map((event) => (state = ribbon.advance(state, event)).percent);
  assert.deepEqual(percents, [0, 32, 64, 64, 64, 80, 80, 80, 91, 96, 99]);
  const integration = events.slice(0, 8).reduce(ribbon.advance, ribbon.begin());
  assert.deepEqual(integration.detail, { kind: 'installed', done: 27773724, total: 27773724 });
  assert.equal(ribbon.finish(state, false).percent, 99);
  const success = ribbon.finish(state, true);
  assert.equal(success.percent, 100);
  assert.equal(success.completion, true);
  assert.equal(ribbon.advance(success, events[0]), success);
});

test('late, unrelated, and malformed events do not rewind or finish the ribbon', () => {
  const state = { ...ribbon.begin(), percent: 91, phase: 'integration' };
  const stale = { type: 'progress', stage: 'extracted', completed: 10, total: 10 };
  const health = { type: 'health', progress: { percent: 1 } };
  assert.equal(ribbon.advance(state, stale), state);
  assert.equal(ribbon.advance(state, health), state);
  assert.equal(ribbon.advance(state, { ...stale, total: 0 }), state);
  assert.equal(ribbon.advance(state, { ...stale, completed: Infinity }), state);
  assert.equal(ribbon.advance(state, { ...stale, completed: -2 }), state);
});

test('the same accessible rail reverses the decoration, not the actual percent', () => {
  assert.deepEqual(ribbon.geometry(25, false), { percent: 25, fraction: .25 });
  assert.deepEqual(ribbon.geometry(25, true), { percent: 25, fraction: .75 });
  assert.deepEqual(ribbon.geometry(0, true), { percent: 0, fraction: 1 });
  assert.deepEqual(ribbon.geometry(100, true), { percent: 100, fraction: 0 });
  const wrap = ribbon.markup('qa-wrap', { percent: 25 });
  const unwrap = ribbon.markup('qa-unwrap', { percent: 25, direction: 'unwrap', label: 'Removal progress' });
  assert.match(wrap, /--ribbon-fill:0.25/);
  assert.match(unwrap, /--ribbon-fill:0.75/);
  assert.match(unwrap, /<progress[^>]+value="25" aria-label="Removal progress"/);
  assert.match(unwrap, /class="ribbon-progress ribbon-reverse"/);
  const openBoxPath = 'M13 32 32 21 51 32 32 43Z';
  const wrappedBoxPath = 'M32 20C14 17 13 7';
  assert.ok(wrap.indexOf(openBoxPath) < wrap.indexOf(wrappedBoxPath));
  assert.ok(unwrap.indexOf(wrappedBoxPath) < unwrap.indexOf(openBoxPath));
});

test('reduced motion and forced colors retain the progress value', () => {
  const css = readFileSync(new URL('../ui/ribbon-progress.css', import.meta.url), 'utf8');
  const reduced = css.slice(css.indexOf('@media (prefers-reduced-motion: reduce)'), css.indexOf('@media (forced-colors: active)'));
  const forced = css.slice(css.indexOf('@media (forced-colors: active)'));
  assert.ok(reduced.includes('.ribbon-reveal { transition: none; }'));
  assert.ok(forced.includes('.ribbon-progress .ribbon-art { display: none; }'));
  assert.ok(forced.includes('opacity: 1'));
});
