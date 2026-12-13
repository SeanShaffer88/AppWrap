/* Pure, bounded recovery comparison. No file access or editor mutations. */
(() => {
  'use strict';
  const MAX_TEXT = 4 * 1024 * 1024;
  const MAX_FIELDS = 1000;
  const PAGE_LINES = 80;
  const PAGE_CHARACTERS = 64000;

  function definition(document) {
    const text = document?.manifest?.text;
    if (typeof text !== 'string' || text.length > MAX_TEXT) throw new Error('Recovery definition is missing or exceeds the comparison limit.');
    return text;
  }
  function sameValue(left, right) {
    // Compare object content independently of JSON property order.
    const pending = [[left, right]];
    let compared = 0;
    while (pending.length) {
      if (++compared > 100000) throw new Error('Recovery settings exceed the bounded comparison budget.');
      const [first, second] = pending.pop();
      if (first === second) continue;
      if (!first || !second || typeof first !== 'object' || typeof second !== 'object') return false;
      if (Array.isArray(first) !== Array.isArray(second)) return false;
      const a = Object.keys(first).sort(), b = Object.keys(second).sort();
      if (a.length !== b.length || a.some((key, index) => key !== b[index])) return false;
      for (const key of a) pending.push([first[key], second[key]]);
    }
    return true;
  }
  function summarize(saved, draft) {
    const a = saved ? definition(saved).split(/\r?\n/) : [];
    const b = definition(draft).split(/\r?\n/);
    let changedLines = 0, firstChangedLine = null;
    for (let index = 0; index < Math.max(a.length, b.length); index += 1) {
      if (a[index] !== b[index]) { changedLines += 1; firstChangedLine ??= index + 1; }
    }
    const fields = [];
    for (const section of ['build', 'studio']) {
      const before = saved?.[section] || {}, after = draft?.[section] || {};
      const keys = [...new Set([...Object.keys(before), ...Object.keys(after)])].sort();
      if (keys.length > MAX_FIELDS) throw new Error('Recovery settings exceed the comparison limit.');
      for (const key of keys) {
        if (!sameValue(before[key], after[key])) fields.push({ section, key, before: before[key], after: after[key] });
      }
    }
    return { savedLines: a.length, draftLines: b.length, changedLines, firstChangedLine, formatChanged: saved ? saved.manifest.format !== draft.manifest.format : false, fields };
  }
  function page(document, start = 0) {
    const lines = document ? definition(document).split(/\r?\n/) : [];
    start = Number.isSafeInteger(start) && start >= 0 ? start : 0;
    let text = '', count = 0, clippedLine = false;
    for (let index = start; index < Math.min(lines.length, start + PAGE_LINES); index += 1) {
      const line = `${index + 1}  ${lines[index]}`;
      const remaining = PAGE_CHARACTERS - text.length;
      if (line.length + 1 > remaining) {
        if (count) break;
        text += line.slice(0, Math.max(0, remaining - 40)) + '\n[Long line clipped in this view only]';
        clippedLine = true; count = 1; break;
      }
      text += `${line}\n`; count += 1;
    }
    return { text, start, count, next: start + count, total: lines.length, clippedLine };
  }
  globalThis.AppWrapRecoveryDiff = Object.freeze({ summarize, page, pageLines: PAGE_LINES });
})();
