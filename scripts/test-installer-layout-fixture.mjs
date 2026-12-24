import assert from 'node:assert/strict';
import test from 'node:test';
import { localizedWizardFixture } from './installer-layout-fixture.mjs';

test('exact seed is deterministic and fresh objects cannot mutate later runs', () => {
  for (const seed of [0, 7, 23, 42, 65535]) {
    const fixture = localizedWizardFixture(seed);
    const copy = localizedWizardFixture(seed);
    assert.deepEqual(copy, fixture);
    fixture.components[0].name = 'changed';
    assert.deepEqual(localizedWizardFixture(seed), copy);
    assert.equal(copy.components.length, 8 + seed % 5);
    assert.equal(new Set(copy.components.map(item => item.id)).size, copy.components.length);
    assert.equal(new Set(copy.shortcutNames).size, copy.shortcutNames.length);
  }
  assert.notDeepEqual(localizedWizardFixture(7), localizedWizardFixture(23));
});

test('invalid seeds fail rather than silently changing the fixture', () => {
  for (const seed of [-1, 65536, NaN, Infinity, 1.5, '23', null, undefined]) {
    assert.throws(() => localizedWizardFixture(seed), RangeError);
  }
});

test('fixture actually contains mixed scripts and wrapping stress cases', () => {
  const fixture = localizedWizardFixture(23);
  assert.match(fixture.description, /[\u3040-\u30ff]/u);
  assert.match(fixture.description, /[A-Za-z]/u);
  assert.match(fixture.description, /[^\x00-\x7f]/u);
  assert.ok(fixture.destination.split('/').at(-1).length >= 50);
  assert.ok(fixture.shortcutNames.every(name => name.length >= 50));
});
