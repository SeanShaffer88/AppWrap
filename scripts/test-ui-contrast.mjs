// WCAG 2.1 AA contrast gate for the studio UI.
//
// Classic Desktop and AMOLED are built-in; custom JSON/CSS themes restyle
// the workspace for individual users and are their responsibility. This gate
// parses the light and dark tokens in ui/house-theme.css and asserts a minimum contrast
// ratio of 4.5:1 (normal text) for the pairs the UI relies on:
//   body text on every surface level, muted help text on surfaces,
//   button label on both endpoints of the primary gradient, accent and success colors.
//
// Run with: node scripts/test-ui-contrast.mjs
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const css = readFileSync(join(root, 'ui', 'house-theme.css'), 'utf8');

function parseBlock(selector) {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  // Allow comma-separated alias selectors, e.g. :root[data-theme="dracula"],:root[data-theme="graphite"]
  const match = css.match(new RegExp(`${escaped}(\\s*,\\s*:root\\[data-theme="[a-z-]+"\])*\\s*\\{([^}]*)\\}`, 'm'));
  if (!match) {
    return null;
  }
  const tokens = {};
  for (const pair of match[2].matchAll(/(--[a-z0-9-]+)\s*:\s*([^;]+);/g)) {
    tokens[pair[1]] = pair[2].trim();
  }
  return tokens;
}

const light = parseBlock(':root');
const darkOverrides = parseBlock(':root[data-color-mode="dark"]');
const amoled = parseBlock(':root[data-theme="amoled"]');
const themes = { light, dark: light && darkOverrides ? { ...light, ...darkOverrides } : null, amoled };

function luminance(hex) {
  const value = hex.replace('#', '');
  const full = value.length === 3 ? value.split('').map((c) => c + c).join('') : value;
  const number = parseInt(full, 16);
  const channel = (shift) => {
    const component = ((number >> shift) & 255) / 255;
    return component <= 0.04045
      ? component / 12.92
      : Math.pow((component + 0.055) / 1.055, 2.4);
  };
  return 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0);
}

function ratio(a, b) {
  const first = luminance(a);
  const second = luminance(b);
  const hi = Math.max(first, second);
  const lo = Math.min(first, second);
  return (hi + 0.05) / (lo + 0.05);
}

const MINIMUM = 4.5;
const pairs = [
  ['--text', '--bg'],
  ['--text', '--panel'],
  ['--text', '--panel-2'],
  ['--text', '--sunken'],
  ['--text-muted', '--panel'],
  ['--text-muted', '--panel-2'],
  ['--text-muted', '--sunken'],
  ['--amber-text', '--primary-top'],
  ['--amber-text', '--primary-bottom'],
  ['--text', '--control-top'],
  ['--text', '--control-bottom'],
  ['--amber', '--panel'],
  ['--amber', '--sunken'],
  ['--teal', '--panel'],
  ['--teal', '--sunken'],
  ['--selection-text', '--row-selected'],
  ['--stage-active-text', '--stage-active-bg'],
  ['--stage-active-desc', '--stage-active-bg'],
];

let failures = 0;
for (const [name, tokens] of Object.entries(themes)) {
  if (!tokens) {
    console.error(`FAIL theme ${name}: token block missing`);
    failures += 1;
    continue;
  }
  if (name === 'amoled') {
    for (const key of ['--text', '--text-muted', '--text-faint', '--amber-text', '--terminal-text',
      '--selection-text', '--stage-active-text', '--stage-active-desc']) {
      if (tokens[key] !== '#ffffff') { console.error(`FAIL ${key} is not pure white`); failures += 1; }
    }
    if (tokens['--bg'] !== '#000000') { console.error('FAIL AMOLED background is not pure black'); failures += 1; }
    for (const background of ['--bg', '--panel', '--primary-top', '--row-selected']) {
      if (ratio(tokens['--focus'], tokens[background]) < 3) {
        console.error(`FAIL keyboard focus vs ${background} is below 3:1`); failures += 1;
      }
    }
  }
  for (const [foreground, background] of pairs) {
    const fg = tokens[foreground];
    const bg = tokens[background];
    if (!fg || !bg) {
      console.error(`FAIL theme ${name}: missing token ${!fg ? foreground : background}`);
      failures += 1;
      continue;
    }
    if (!/^#[0-9a-f]{3,8}$/i.test(fg) || !/^#[0-9a-f]{3,8}$/i.test(bg)) {
      console.error(`FAIL theme ${name}: ${foreground}/${background} is not a literal color (${fg} / ${bg})`);
      failures += 1;
      continue;
    }
    const value = ratio(fg, bg);
    const status = value >= MINIMUM ? 'pass' : 'FAIL';
    if (value < MINIMUM) failures += 1;
    console.log(`${status} ${name} ${foreground} on ${background}: ${value.toFixed(2)}:1`);
  }
}

if (!css.includes('forced-colors: active')) {
  console.error('FAIL house-theme.css does not honor forced-colors (Windows high contrast)');
  failures += 1;
}

if (failures > 0) {
  console.error(`${failures} contrast check(s) failed`);
  process.exit(1);
}
console.log('All contrast checks pass.');
