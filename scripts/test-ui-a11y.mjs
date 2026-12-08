#!/usr/bin/env node
// Static accessibility checks for the shipped UI (ui/*.html).
// The contrast matrix lives in test-ui-contrast.mjs; this script covers the
// structural side WCAG 2.1 expects of the static document: lang/title, skip
// links, alt text, accessible names for controls and buttons, resolvable
// id references, and sane tabindex values. Dynamic (JS-rendered) markup is
// out of scope here and is covered by review plus the contrast gate.
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

const failures = [];
const fail = (rule, detail) => failures.push([rule, detail]);

function attrs(tag) {
  const map = new Map();
  const attrPattern = /([a-zA-Z-]+)(?:\s*=\s*"([^"]*)")?/g;
  const body = tag.replace(/^<\/?[a-zA-Z][a-zA-Z0-9-]*/, '').replace(/>$/, '');
  let match;
  while ((match = attrPattern.exec(body)) !== null) {
    map.set(match[1].toLowerCase(), match[2] ?? '');
  }
  return map;
}

function stripTags(markup) {
  return markup.replace(/<[^>]+>/g, ' ').replace(/&[a-z]+;|&#\d+;/g, ' ').trim();
}

for (const file of readdirSync('ui').filter((name) => name.endsWith('.html'))) {
  const path = join('ui', file);
  const html = readFileSync(path, 'utf8');
  const ids = [...html.matchAll(/\sid="([^"]+)"/g)].map((match) => match[1]);
  const idSet = new Set(ids);
  const duplicates = [...new Set(ids.filter((id, index) => ids.indexOf(id) !== index))];
  if (duplicates.length) fail('duplicate-id', `${path}: duplicate ids: ${duplicates.join(', ')}`);

  // Document-level requirements.
  if (!/<html[^>]*\slang="[^"]+"/.test(html)) fail('lang', `${path}: <html> must declare lang`);
  if (!/<title>[^<]+<\/title>/.test(html)) fail('title', `${path}: document must have a title`);
  const mainId = html.match(/<main[^>]*\sid="([^"]+)"/);
  if (!/href="#main-content"/.test(html)) fail('skip-link', `${path}: skip link to #main-content is missing`);
  if (!mainId && !html.includes('id="main-content"')) fail('main', `${path}: id="main-content" is missing`);

  // <img> alt text.
  for (const match of html.matchAll(/<img\b[^>]*>/g)) {
    const attr = attrs(match[0]);
    if (!attr.has('alt')) fail('img-alt', `${path}: <img> without alt: ${match[0].slice(0, 120)}`);
  }

  // Accessible name for form controls.
  const labelFor = new Set([...html.matchAll(/<label\b[^>]*\sfor="([^"]+)"/g)].map((match) => match[1]));
  const labelRanges = [...html.matchAll(/<label\b[^>]*>[\s\S]*?<\/label>/g)].map((match) => [match.index, match.index + match[0].length]);
  const withinLabel = (index) => labelRanges.some(([start, end]) => index >= start && index < end);
  for (const match of html.matchAll(/<(input|select|textarea)\b[^>]*>/g)) {
    const attr = attrs(match[0]);
    const type = (attr.get('type') || 'text').toLowerCase();
    if (type === 'hidden') continue;
    const id = attr.get('id');
    const named = attr.has('aria-label') || attr.has('aria-labelledby') || attr.has('title')
      || (id && labelFor.has(id)) || withinLabel(match.index);
    if (!named) fail('control-name', `${path}: <${match[1]}> without an accessible name: ${match[0].slice(0, 120)}`);
  }

  // Discernible text for buttons.
  for (const match of html.matchAll(/<button\b[^>]*>[\s\S]*?<\/button>/g)) {
    const attr = attrs(match[0].slice(0, match[0].indexOf('>') + 1));
    const labelled = attr.has('aria-label') || attr.has('aria-labelledby') || attr.has('title');
    const inner = stripTags(match[0].slice(match[0].indexOf('>') + 1, match[0].lastIndexOf('</button>')));
    if (!labelled && inner.length === 0) fail('button-name', `${path}: <button> without discernible text: ${match[0].slice(0, 120)}`);
  }

  // References must resolve.
  const referenceIds = [];
  for (const match of html.matchAll(/\aria-labelledby="([^"]+)"/g)) referenceIds.push(...match[1].split(/\s+/));
  for (const match of html.matchAll(/\saria-describedby="([^"]+)"/g)) referenceIds.push(...match[1].split(/\s+/));
  for (const match of html.matchAll(/\saria-owns="([^"]+)"/g)) referenceIds.push(...match[1].split(/\s+/));
  for (const value of referenceIds) {
    if (value && !idSet.has(value)) fail('reference', `${path}: aria reference '${value}' has no matching id`);
  }
  for (const match of html.matchAll(/<label\b[^>]*\sfor="([^"]+)"/g)) {
    if (!idSet.has(match[1])) fail('label-for', `${path}: label for='${match[1]}' has no matching control id`);
  }
  for (const match of html.matchAll(/\shref="#([^"]+)"/g)) {
    if (!idSet.has(match[1])) fail('anchor', `${path}: href='#${match[1]}' has no matching id`);
  }

  // No positive tabindex (keyboard order must follow the document).
  for (const match of html.matchAll(/\stabindex="(\d+)"/g)) {
    const value = Number(match[1]);
    if (value > 0) fail('tabindex', `${path}: tabindex="${value}" disrupts keyboard order (use 0 or -1)`);
  }

  // Progress and role=img carry accessible names.
  for (const match of html.matchAll(/<progress\b[^>]*>/g)) {
    const attr = attrs(match[0]);
    if (!attr.has('aria-label') && !attr.has('aria-labelledby')) fail('progress-name', `${path}: <progress> without aria-label/labelledby`);
  }
  for (const match of html.matchAll(/<[^>]*\srole="img"[^>]*>/g)) {
    const attr = attrs(match[0]);
    if (!attr.has('aria-label') && !attr.has('aria-labelledby')) fail('role-img-name', `${path}: role="img" without an accessible name: ${match[0].slice(0, 120)}`);
  }
}

if (failures.length) {
  for (const [rule, detail] of failures) console.error(`::error::[${rule}] ${detail}`);
  console.error(`a11y: ${failures.length} violation(s)`);
  process.exit(1);
}
console.log('a11y: all static accessibility checks pass.');
