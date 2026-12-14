'use strict';
(function (root) {
  const OPEN_BOX = "<svg viewBox=\"0 0 64 64\" aria-hidden=\"true\" focusable=\"false\"><g stroke=\"#294961\" stroke-width=\"1.7\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M13 32 32 21 51 32 32 43Z\" fill=\"#c0cbd0\"/><path d=\"M16 33 32 25 48 33 32 41Z\" fill=\"#597386\"/><path d=\"M13 32 32 43V57L13 46Z\" fill=\"#eef2f2\"/><path d=\"M32 43 51 32V46L32 57Z\" fill=\"#94aabc\"/><path d=\"m13 32-8-8 19-10 8 7zm38 0 8-6-19-11-8 6z\" fill=\"#f7f4e9\"/><path d=\"m41 38 4-3v16l-4 2z\" fill=\"#cfac65\" stroke=\"#81622f\"/></g></svg>";
  const WRAPPED_BOX = "<svg viewBox=\"0 0 64 64\" aria-hidden=\"true\" focusable=\"false\"><g stroke=\"#294961\" stroke-width=\"1.7\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"m12 31 20-10 20 10-20 11z\" fill=\"#e5ecf0\"/><path d=\"M12 31 32 42V57L12 46Z\" fill=\"#e7edf1\"/><path d=\"M32 42 52 31V46L32 57Z\" fill=\"#b0c7d6\"/><path d=\"M9 27 32 15 55 27 32 40Z\" fill=\"#f8faf7\"/><path d=\"M9 27 32 40v7L9 34ZM32 40 55 27v7L32 47Z\" fill=\"#d1dce0\"/><path d=\"m23 20 24 13-6 3-24-13zm14-2 6 3-25 13-6-3z\" fill=\"#1c6ba6\"/><path d=\"m21 34 6 3v17l-6-3zm20 2 6-3v16l-6 3z\" fill=\"#1b5c8e\"/><path d=\"M32 20C14 17 13 7 21 8c5 0 8 4 11 12Zm0 0C51 17 51 7 43 8c-5 0-8 4-11 12Z\" fill=\"#4f9dc8\"/><path d=\"m33 21 6 8m-8-8-8 7\" fill=\"none\" stroke=\"#205f8d\"/></g></svg>";
  const BACK = "<path d=\"M4 52 C19 55 28 29 46 29 L46 43 C32 43 23 68 4 66 Z\"/><path class=\"ribbon-stitch ribbon-back-stitch\" d=\"M6 58 C21 62 29 35 46 35\"/><path d=\"M88 52 C103 55 112 29 130 29 L130 43 C116 43 107 68 88 66 Z\"/><path class=\"ribbon-stitch ribbon-back-stitch\" d=\"M90 58 C105 62 113 35 130 35\"/><path d=\"M172 52 C187 55 196 29 214 29 L214 43 C200 43 191 68 172 66 Z\"/><path class=\"ribbon-stitch ribbon-back-stitch\" d=\"M174 58 C189 62 197 35 214 35\"/><path d=\"M256 52 C271 55 280 29 298 29 L298 43 C284 43 275 68 256 66 Z\"/><path class=\"ribbon-stitch ribbon-back-stitch\" d=\"M258 58 C273 62 281 35 298 35\"/><path d=\"M340 52 C355 55 364 29 382 29 L382 43 C368 43 359 68 340 66 Z\"/><path class=\"ribbon-stitch ribbon-back-stitch\" d=\"M342 58 C357 62 365 35 382 35\"/><path d=\"M424 52 C439 55 448 29 466 29 L466 43 C452 43 443 68 424 66 Z\"/><path class=\"ribbon-stitch ribbon-back-stitch\" d=\"M426 58 C441 62 449 35 466 35\"/><path d=\"M508 52 C523 55 532 29 550 29 L550 43 C536 43 527 68 508 66 Z\"/><path class=\"ribbon-stitch ribbon-back-stitch\" d=\"M510 58 C525 62 533 35 550 35\"/>";
  const FRONT = "<path d=\"M46 29 C63 27 70 57 88 52 L88 66 C68 70 60 41 46 43 Z\"/><path class=\"ribbon-stitch\" d=\"M46 34 C61 32 69 62 87 58\"/><path d=\"M130 29 C147 27 154 57 172 52 L172 66 C152 70 144 41 130 43 Z\"/><path class=\"ribbon-stitch\" d=\"M130 34 C145 32 153 62 171 58\"/><path d=\"M214 29 C231 27 238 57 256 52 L256 66 C236 70 228 41 214 43 Z\"/><path class=\"ribbon-stitch\" d=\"M214 34 C229 32 237 62 255 58\"/><path d=\"M298 29 C315 27 322 57 340 52 L340 66 C320 70 312 41 298 43 Z\"/><path class=\"ribbon-stitch\" d=\"M298 34 C313 32 321 62 339 58\"/><path d=\"M382 29 C399 27 406 57 424 52 L424 66 C404 70 396 41 382 43 Z\"/><path class=\"ribbon-stitch\" d=\"M382 34 C397 32 405 62 423 58\"/><path d=\"M466 29 C483 27 490 57 508 52 L508 66 C488 70 480 41 466 43 Z\"/><path class=\"ribbon-stitch\" d=\"M466 34 C481 32 489 62 507 58\"/><path d=\"M550 29 C567 27 574 57 592 52 L592 66 C572 70 564 41 550 43 Z\"/><path class=\"ribbon-stitch\" d=\"M550 34 C565 32 573 62 591 58\"/>";
  const BOW = '<svg class="ribbon-bow" viewBox="0 0 40 32" focusable="false" aria-hidden="true"><g stroke="#153d61" stroke-width="1.4" stroke-linejoin="round"><path d="M16 15 12 29l6-3 4 3 2-14zM21 14l5 15 4-4 5 1-9-12z" fill="#286f9c"/><path d="M20 16C5 20 2 12 5 7c3-6 10-4 15 9Zm0 0c15 4 18-4 15-9-3-6-10-4-15 9Z" fill="#54a2cc"/><path d="M17 15C10 11 8 10 6 12c1 3 5 5 11 3Zm6 0c7-4 9-5 11-3-1 3-5 5-11 3Z" fill="#1d5e8f"/><path d="M17 12h6l2 7-5 2-5-2z" fill="#bbd9e8"/></g></svg>';
  // These are fractions of workflow milestones, not elapsed time. Only a
  // successful install result can complete the final milestone.
  const EXTRACT_END = 64;
  const COMPLETED = Object.freeze({ extract: EXTRACT_END, files: 80, integration: 91, actions: 96, receipt: 99 });
  const validCount = (done, total) => typeof done === 'number' && Number.isFinite(done)
    && typeof total === 'number' && Number.isFinite(total) && total > 0 && done >= 0;

  function begin() {
    return { percent: 0, phase: '', detail: null, completion: false };
  }
  function advance(previous, event) {
    if (!event || previous.completion) return previous;
    if (event.type === 'step_started') {
      return previous.phase === event.step ? previous : { ...previous, phase: event.step, detail: null };
    }
    if (event.type === 'step_completed' && Object.hasOwn(COMPLETED, event.step)) {
      return { ...previous, percent: Math.max(previous.percent, COMPLETED[event.step]), detail: null };
    }
    if (event.type !== 'progress' || !validCount(event.completed, event.total)) return previous;
    if ((event.stage === 'extracting' || event.stage === 'extracted') && (!previous.phase || previous.phase === 'extract')) {
      const percent = Math.floor(EXTRACT_END * Math.min(1, event.completed / event.total));
      return {
        ...previous,
        percent: Math.max(previous.percent, percent),
        detail: { kind: 'extract', done: Math.min(event.completed, event.total), total: event.total },
      };
    }
    if (event.stage === 'integrating') {
      return {
        ...previous, phase: 'integration', percent: Math.max(previous.percent, COMPLETED.files),
        detail: { kind: 'installed', done: Math.min(event.completed, event.total), total: event.total },
      };
    }
    return previous;
  }
  function finish(previous, success) {
    return success === true ? { ...previous, percent: 100, completion: true } : previous;
  }
  function geometry(value, reverse) {
    const percent = Number.isFinite(value) ? Math.max(0, Math.min(100, value)) : 0;
    // At complementary percentages, Setup and Uninstall use the same frame.
    const fraction = (reverse ? 100 - percent : percent) / 100;
    return { percent, fraction, marker: .015 + .97 * fraction };
  }
  function markup(id, { direction = 'wrap', percent = 0, complete = false, label = 'Installation progress' } = {}) {
    if (!/^[a-z][a-z0-9-]*$/.test(id)) throw new Error('Invalid ribbon ID');
    const reverse = direction === 'unwrap';
    const shown = geometry(percent, reverse);
    const caption = label === 'Removal progress' ? 'Removal progress'
      : label === 'Simulation progress' ? 'Simulation progress' : 'Installation progress';
    const firstBox = OPEN_BOX;
    const lastBox = WRAPPED_BOX;
    return `<div id="${id}" class="ribbon-progress${reverse ? ' ribbon-reverse' : ''}${complete ? ' ribbon-complete' : ''}" style="--ribbon-fill:${shown.fraction};--ribbon-position:${shown.marker}"><progress class="ribbon-native" max="100" value="${shown.percent}" aria-label="${caption}"></progress><div class="ribbon-art" aria-hidden="true"><span class="ribbon-box ribbon-box-open">${firstBox}</span><span class="ribbon-lane"><svg class="ribbon-track" viewBox="0 16 600 62" preserveAspectRatio="none" focusable="false"><defs><linearGradient id="${id}-silk" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#83b9d8"/><stop offset=".32" stop-color="#3592c4"/><stop offset=".63" stop-color="#1d6b9c"/><stop offset="1" stop-color="#123c61"/></linearGradient><linearGradient id="${id}-metal" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#f2f4f5"/><stop offset="1" stop-color="#c8d3db"/></linearGradient><clipPath id="${id}-reveal"><rect class="ribbon-reveal" width="600" height="86"/></clipPath></defs><g clip-path="url(#${id}-reveal)" fill="#366784" stroke="#254d68">${BACK}</g><rect x="6" y="37" width="588" height="19" rx="6" fill="url(#${id}-metal)" stroke="#647f91"/><g clip-path="url(#${id}-reveal)" fill="url(#${id}-silk)" stroke="#153d61">${FRONT}</g></svg><span class="ribbon-marker">${BOW}</span></span><span class="ribbon-box ribbon-box-wrapped">${lastBox}</span></div></div>`;
  }
  function paint(element, percent) {
    if (!element) return;
    const hasReverse = element.classList.contains('ribbon-reverse');
    const shown = geometry(percent, hasReverse);
    element.style.setProperty('--ribbon-fill', String(shown.fraction));
    element.style.setProperty('--ribbon-position', String(shown.marker));
    element.querySelector('progress').value = shown.percent;
    element.classList.toggle('ribbon-complete', shown.percent === 100);
  }
  const api = Object.freeze({ begin, advance, finish, geometry, markup, paint });
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.AppWrapRibbon = api;
})(globalThis);
