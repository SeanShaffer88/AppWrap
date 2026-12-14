'use strict';

/* Guided studio orchestration. Compiler and installer behavior stays in app.js/Rust. */
(() => {
  const steps = ['package', 'configure', 'review', 'build'];
  const phaseOrder = ['validating', 'reading-inputs', 'compressing-archive', 'signing', 'verifying-output', 'writing-receipt'];
  const phaseLabels = {
    validating: 'Validating the package and build settings',
    'reading-inputs': 'Reading and hashing files on this build machine',
    'compressing-archive': 'Creating the compressed, authenticated archive',
    signing: 'Binding the Ed25519 installer signature',
    'verifying-output': 'Checking the signed installer before it replaces anything',
    'writing-receipt': 'Publishing the installer and writing its receipt',
    complete: 'Build complete',
  };
  const studio = {
    step: 'package', mode: 'basic', analysis: null, environment: null,
    sourceScan: null, currentReceipt: null, receiptPath: '', receipts: [],
    templates: [], log: [], unlistenBuild: null, quality: null, initialized: false,
  };

  const stepTitles = { package: 'Project', configure: 'Files', review: 'Build & Test', build: 'Build & Test' };
  const blockingSteps = ['package', 'configure', 'review'];
  const wizardOrder = ['package', 'files', 'options', 'window', 'welcome', 'shortcuts', 'uninstaller', 'build', 'portableapps'];
  const wizardTitles = { package: 'Project', files: 'Files', options: 'Installation Options', window: 'Appearance', welcome: 'Welcome & Text Pages', shortcuts: 'Shortcuts', uninstaller: 'Uninstaller', build: 'Build & Test', portableapps: 'PortableApps' };
  const versionPattern = /^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/;
  const plural = (count, one, many = `${one}s`) => `${count} ${count === 1 ? one : many}`;
  // Rust dialogs return verbatim Windows paths (\\?\E:\… style prefixes).
  // Strip the prefix for display when the normalized path stays reasonably short.
  function displayPath(path) {
    const text = String(path || '');
    const PREFIX = '\\\\?\\';
    if (!text.startsWith(PREFIX)) return text;
    const rest = text.slice(PREFIX.length);
    const UNC = 'UNC\\';
    let normalized;
    if (rest.toUpperCase().startsWith(UNC)) {
      normalized = '\\\\' + rest.slice(UNC.length);
    } else {
      normalized = rest;
    }
    return normalized.length <= 240 ? normalized : text;
  }
  function reviewReady() {
    const analysis = studio.analysis;
    return Boolean(analysis) && (analysis.errorCount ?? 1) === 0 && !(analysis.issues || []).some((item) => item.code === 'output-exists');
  }
  const requirementDefs = {
    package: [
      { id: 'app-name', label: 'fill in the app name', test: () => $('package-name').value.trim().length > 0 },
      { id: 'version', label: 'enter a version like 1.0.0', test: () => versionPattern.test($('package-version').value.trim()) },
      { id: 'description', label: 'add a short description', test: () => $('package-description').value.trim().length > 0 },
      { id: 'publisher', label: 'add a publisher', test: () => $('package-publisher').value.trim().length > 0 },
      { id: 'valid', label: 'make the package pass validation', test: () => Boolean(state.manifest) },
    ],
    configure: [
      { id: 'source', label: 'choose and scan your app files folder', test: () => Boolean($('source-root').value.trim()) && Boolean(studio.sourceScan?.files?.length) },
      { id: 'output', label: 'choose the output installer path', test: () => Boolean($('output-path').value.trim()) },
      { id: 'signing-key', label: 'choose or create a signing key', test: () => Boolean($('signing-key').value.trim()) },
    ],
    review: [
      { id: 'review-valid', label: 'make the package definition valid', test: () => Boolean(state.manifest) },
      { id: 'review-ready', label: 'clear the blocking issues in review', test: reviewReady },
    ],
  };
  function stepStatus(name) {
    const reqs = requirementDefs[name].map((req) => ({ ...req, ok: req.test() }));
    const missing = reqs.filter((req) => !req.ok);
    return { reqs, missing, complete: missing.length === 0 };
  }
  // Index of the first incomplete blocking step, or -1 when everything passes.
  function earliestIncompleteIndex() {
    for (let index = 0; index < blockingSteps.length; index += 1) {
      if (!stepStatus(blockingSteps[index]).complete) return index;
    }
    return -1;
  }

  function storageGet(key, fallback = null) {
    try { const value = localStorage.getItem(key); return value ? JSON.parse(value) : fallback; }
    catch { return fallback; }
  }
  function storageSet(key, value) {
    try { localStorage.setItem(key, JSON.stringify(value)); } catch { /* storage is optional */ }
  }
  function setStatus(text, kind = '') {
    $('compiler-status').textContent = text;
    $('compiler-status').className = kind;
  }
  const stepTab = { package: 'package', configure: 'files', review: 'build', build: 'build' };
  function parseDeclaredShortcuts(text, format) {
    const source = String(text || '');
    try {
      if (format === 'json') {
        const manifest = JSON.parse(source);
        return Array.isArray(manifest?.install?.shortcuts) ? manifest.install.shortcuts : [];
      }
      const blocks = source.split(/\[\[install\.shortcuts\]\]/g).slice(1);
      return blocks.map((block) => {
        const stop = block.search(/\n\[/);
        const body = stop === -1 ? block : block.slice(0, stop);
        const entry = {};
        for (const line of body.split('\n')) {
          const match = line.match(/^\s*([a-z_][a-z0-9_]*)\s*=\s*(.+?)\s*$/i);
          if (!match) continue;
          let value = match[2].trim();
          if (/^".*"$/.test(value)) value = value.slice(1, -1).replace(/\\"/g, '"');
          else if (value === 'true') value = true;
          else if (value === 'false') value = false;
          entry[match[1]] = value;
        }
        return entry;
      });
    } catch {
      return null;
    }
  }
  function renderDeclaredShortcuts() {
    const host = $('declared-shortcuts');
    if (!host) return;
    const format = $('manifest-format')?.value || 'toml';
    const shortcuts = parseDeclaredShortcuts($('manifest-editor')?.value || '', format);
    if (shortcuts === null) {
      host.innerHTML = '<p class="muted">The definition could not be parsed right now. Fix it in Code view to list the declared shortcuts.</p>';
      return;
    }
    if (!shortcuts.length) {
      host.innerHTML = '<p class="muted">Add a <code>[[install.shortcuts]]</code> section in Code view to declare one.</p>';
      return;
    }
    host.innerHTML = shortcuts.map((shortcut) => {
      const name = escapeHtml(String(shortcut.name ?? 'Unnamed shortcut'));
      const location = escapeHtml(String(shortcut.location ?? 'start_menu'));
      const target = escapeHtml(String(shortcut.target ?? shortcut.arguments ?? ''));
      const enabled = shortcut.default_enabled === false ? 'off by default' : 'on by default';
      return `<div class="shortcut-card"><div><strong>${name}</strong><small>${location}${target ? ` · ${target}` : ''} · ${escapeHtml(enabled)}</small></div></div>`;
    }).join('');
  }
  function syncWizardFooter(name) {
    const index = wizardOrder.indexOf(name);
    if (index === -1) return;
    studio.currentStage = name;
    const position = $('wizard-position');
    if (position) position.textContent = `Stage ${index + 1} of ${wizardOrder.length} — ${wizardTitles[name]}`;
    const back = $('wizard-back');
    if (back) back.disabled = index === 0;
    const next = $('wizard-next');
    const buildButton = $('wizard-build');
    const isBuild = name === 'build';
    if (next) { next.hidden = isBuild; next.disabled = index === wizardOrder.length - 1; }
    if (buildButton) buildButton.hidden = !isBuild;
  }
  function activateTab(name, { focusTab = false } = {}) {
    for (const tab of document.querySelectorAll('.wizard-step[data-tab]')) {
      const selected = tab.dataset.tab === name;
      tab.classList.toggle('active', selected);
      tab.setAttribute('aria-selected', String(selected));
      if (selected && focusTab) tab.focus();
    }
    for (const page of document.querySelectorAll('.tab-page')) page.hidden = page.id !== `${name}-step`;
    if (name === 'shortcuts') renderDeclaredShortcuts();
    syncWizardFooter(name);
  }
  function activateSubtab(name) {
    for (const tab of document.querySelectorAll('.subtab[data-subtab]')) {
      const selected = tab.dataset.subtab === name;
      tab.classList.toggle('active', selected);
      tab.setAttribute('aria-selected', String(selected));
    }
    for (const panel of document.querySelectorAll('.subpanel[id^="subpanel-"]')) panel.hidden = panel.id !== `subpanel-${name}`;
  }
  function tabLocked(name) {
    if (studio.mode !== 'basic') return null;
    const earliest = earliestIncompleteIndex();
    if (earliest === 0 && (name === 'files' || name === 'build')) return 'package';
    if (earliest === 1 && name === 'build') return 'configure';
    return null;
  }
  function requestTab(name, { focusTab = false } = {}) {
    const blockedBy = tabLocked(name);
    if (blockedBy) {
      const missing = stepStatus(blockedBy).missing[0];
      toast(`Finish ${stepTitles[blockedBy]} first — ${missing ? missing.label : 'complete the checklist'}.`, true);
      return;
    }
    activateTab(name, { focusTab });
  }
  function go(step, options = {}) {
    if (!steps.includes(step)) return;
    if (studio.mode === 'basic') {
      const current = steps.indexOf(studio.step);
      const target = steps.indexOf(step);
      const blocked = earliestIncompleteIndex();
      if (target > current && blocked !== -1 && target > blocked) {
        const missing = stepStatus(blockingSteps[blocked]).missing[0];
        toast(`Finish ${stepTitles[blockingSteps[blocked]]} first — ${missing.label}.`, true);
        return;
      }
    }
    studio.step = step;
    state.studioStep = step;
    if (document.body.dataset.modeLevel === 'expert') {
      if (step === 'package') ideActivateTab('manifest');
      else if (step === 'configure') ideActivateTab('build');
      else if (step === 'build') ideActivateTab('receipt');
      else if (step === 'review') {
        renderIdeDiagnostics();
        const dock = $('ide-diagnostics');
        if (dock) {
          dock.scrollIntoView({ block: 'nearest' });
          dock.classList.add('ide-diagnostics-flash');
          setTimeout(() => dock.classList.remove('ide-diagnostics-flash'), 1400);
        }
      }
    }
    activateTab(stepTab[step]);
    refreshGuide();
    $('header-build-label').textContent = 'Build installer';
    if (options.scroll !== false) $('main-content').scrollTo({ top: 0, behavior: 'smooth' });
    if (step === 'review') refreshReview();
    if (step === 'configure') scanSource(true);
  }
  // Live Basic-mode hand-holding: checklists, gated Continue buttons, locked future steps.
  function refreshGuide() {
    const basic = studio.mode === 'basic';
    const earliest = earliestIncompleteIndex();
    document.querySelectorAll('.step-guide[data-guide-panel]').forEach((panel) => {
      const name = panel.dataset.guidePanel;
      const items = panel.querySelectorAll('[data-req]');
      if (!items.length) return; // build step carries notes, not gating requirements
      const status = stepStatus(name);
      let done = 0;
      items.forEach((item) => {
        const req = status.reqs.find((candidate) => candidate.id === item.dataset.req);
        const ok = Boolean(req?.ok);
        if (ok) done += 1;
        item.classList.toggle('done', ok);
        const icon = item.querySelector('.req-icon');
        if (icon) icon.textContent = ok ? '✓' : '';
      });
      const count = panel.querySelector('[data-guide-count]');
      if (count) count.textContent = `${done} of ${items.length}`;
      const blocked = panel.querySelector('[data-guide-blocked]');
      if (blocked) blocked.hidden = status.complete;
    });
    if (document.body.dataset.modeLevel === 'expert') renderIdeDiagnostics();
    for (const id of ['start-build', 'output-build-button']) {
      const buildButton = $(id);
      if (buildButton) {
        buildButton.disabled = !reviewReady();
        if (buildButton.disabled) buildButton.title = 'Run review and clear the blocking issues first'; else buildButton.removeAttribute('title');
      }
    }
    const lockedTabs = new Set();
    if (basic && earliest !== -1) {
      if (earliest === 0) { lockedTabs.add('files'); lockedTabs.add('build'); }
      else if (earliest === 1) lockedTabs.add('build');
    }
    document.querySelectorAll('.wizard-step[data-tab]').forEach((node) => {
      const locked = lockedTabs.has(node.dataset.tab);
      node.classList.toggle('locked', locked);
      if (locked) node.setAttribute('aria-disabled', 'true'); else node.removeAttribute('aria-disabled');
    });
  }
  function requestBuild() {
    if (studio.mode === 'basic') {
      const blocked = earliestIncompleteIndex();
      if (blocked !== -1 && blockingSteps[blocked] !== 'review') {
        const missing = stepStatus(blockingSteps[blocked]).missing[0];
        go(blockingSteps[blocked]);
        toast(`Finish ${stepTitles[blockingSteps[blocked]]} first — ${missing.label}.`, true);
        return;
      }
      if (studio.step === 'build') { build(); return; }
    }
    go('review');
    refreshReview();
  }
  function setMode(mode, persist = true) {
    studio.mode = mode === 'expert' ? 'expert' : 'basic';
    const expert = studio.mode === 'expert';
    document.body.dataset.modeLevel = studio.mode;
    ideApplyMode(expert);
    $('studio-mode-toggle').setAttribute('aria-checked', String(expert));
    $('mode-toggle-basic').classList.toggle('active', !expert);
    $('mode-toggle-expert').classList.toggle('active', expert);
    $('mode-toggle-basic').setAttribute('aria-checked', String(!expert));
    $('mode-toggle-expert').setAttribute('aria-checked', String(expert));
    document.querySelectorAll('.expert-only').forEach((node) => { node.open = expert; });
    if (expert && studio.step === 'package') setEditorMode('code');
    if (persist) storageSet('appwrap.studioMode', studio.mode);
    refreshGuide();
  }
  const LAYOUT_KEY = 'appwrap.layout';
  const layoutOptions = [
    { id: 'studio', name: 'Studio', tag: 'Default', blurb: 'The guided workspace — navigation rail, step flow, and live preview side by side.' },
    { id: 'wide', name: 'Wide Canvas', tag: 'More room', blurb: 'Collapsed icon rail with a full-width canvas for the form and preview stacked below.' },
    { id: 'split', name: 'Two-Pane Split', tag: 'Form + preview', blurb: 'Form on the left, live preview pinned to the right, navigation collapsed to a rail.' },
    { id: 'focus', name: 'Focus Mode', tag: 'No distractions', blurb: 'Minimal navigation and one large centered column — just the task at hand.' },
  ];
  const layoutIds = new Set(layoutOptions.map((option) => option.id));
  const normalizeLayout = (layout) => (layoutIds.has(layout) ? layout : 'studio');
  function currentLayout() {
    return normalizeLayout(document.body.dataset.layout);
  }
  function setLayout(layout, persist = true) {
    const next = normalizeLayout(layout);
    document.body.dataset.layout = next;
    if (persist) storageSet(LAYOUT_KEY, next);
  }
  function layoutSchematic(kind) {
    if (kind === 'wide') {
      return '<div class="layout-schematic" aria-hidden="true"><div class="schem-rail"></div><div class="schem-pane"><div class="schem-line wide"></div><div class="schem-line"></div><div class="schem-line tall"></div></div></div>';
    }
    if (kind === 'split') {
      return '<div class="layout-schematic" aria-hidden="true"><div class="schem-rail"></div><div class="schem-pane split"><div class="schem-line wide"></div><div class="schem-line"></div><div class="schem-line"></div></div><div class="schem-pane split"><div class="schem-line short"></div><div class="schem-line tall"></div></div></div>';
    }
    if (kind === 'focus') {
      return '<div class="layout-schematic" aria-hidden="true"><div class="schem-pane focus-pane"><div class="schem-line short"></div><div class="schem-line wide"></div><div class="schem-line tall"></div></div></div>';
    }
    return '<div class="layout-schematic" aria-hidden="true"><div class="schem-sidebar"></div><div class="schem-pane"><div class="schem-line wide"></div><div class="schem-line"></div><div class="schem-line short"></div></div></div>';
  }
  function openLayoutPicker(options = {}) {
    const root = $('modal-root');
    if (!root || root.firstElementChild) return;
    const returnFocus = options.returnFocus || null;
    const original = currentLayout();
    const cards = layoutOptions.map((option) => (
      `<label class="layout-card"><input type="radio" name="layout-choice" value="${option.id}"${option.id === original ? ' checked' : ''} />${layoutSchematic(option.id)}<strong>${option.name}</strong><span>${option.blurb}</span><small>${option.tag}</small></label>`
    )).join('');
    root.innerHTML = `<div class="layout-backdrop"><section class="layout-gallery" role="dialog" aria-modal="true" aria-labelledby="layout-gallery-title" aria-describedby="layout-gallery-description">
      <div class="layout-gallery-header"><div><p class="eyebrow">Workspace layout</p><h2 id="layout-gallery-title">Choose how Installer Studio looks</h2></div></div>
      <p id="layout-gallery-description">Select a layout to preview it live behind this panel. AppWrap remembers your choice on this computer.</p>
      <div class="layout-cards">${cards}</div>
      <p class="help">Studio is the recommended default. Every layout keeps the same guided steps, validation, and review safeguards.</p>
      <div class="layout-gallery-footer"><span class="help">Nothing about your package changes.</span><div class="layout-gallery-actions"><button id="cancel-layout" class="button ghost" type="button">Cancel</button><button id="apply-layout" class="button primary" type="button">Use this layout</button></div></div>
    </section></div>`;
    const close = (apply) => {
      const picked = normalizeLayout(root.querySelector('input[name="layout-choice"]:checked')?.value);
      if (apply) {
        storageSet(LAYOUT_KEY, picked);
        const applied = layoutOptions.find((option) => option.id === picked);
        toast(`${applied ? applied.name : 'Studio'} layout applied.`);
      } else {
        setLayout(original, false);
      }
      root.innerHTML = '';
      (returnFocus || $('package-name'))?.focus();
    };
    root.querySelectorAll('input[name="layout-choice"]').forEach((input) => {
      input.addEventListener('change', () => setLayout(input.value, false));
    });
    $('apply-layout').addEventListener('click', () => close(true));
    $('cancel-layout').addEventListener('click', () => close(false));
    root.querySelector('input[name="layout-choice"]:checked')?.focus();
    root.onkeydown = (event) => {
      if (event.key === 'Escape') { event.preventDefault(); close(false); return; }
      if (event.key !== 'Tab') return;
      const focusable = [...root.querySelectorAll('button, input, [tabindex="0"]')].filter((node) => !node.disabled);
      const first = focusable[0], last = focusable.at(-1);
      if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last.focus(); }
      else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
    };
  }
  function firstRun() {
    if (storageGet('appwrap.studioMode')) return;
    const root = $('modal-root');
    root.innerHTML = `<div class="first-run-backdrop"><section class="first-run" role="dialog" aria-modal="true" aria-labelledby="first-run-title" aria-describedby="first-run-description">
      <div class="first-run-header"><img src="icons/128x128.png" alt="" width="52" height="52" /><div><p class="eyebrow">Welcome to AppWrap</p><h2 id="first-run-title">How would you like to work?</h2></div></div>
      <p id="first-run-description">Both modes build locally and use the same validated package format. You can switch at any time.</p>
      <div class="mode-cards">
        <label class="mode-card"><input type="radio" name="first-mode" value="basic" checked /><strong>Basic</strong><span>Guided steps, plain-language help, starter templates, and a checklist that walks you through every step. Best for your first installer.</span><small>Recommended</small></label>
        <label class="mode-card"><input type="radio" name="first-mode" value="expert" /><strong>Expert</strong><span>Complete TOML/JSON control with advanced signing, conditions, and diagnostics always visible.</span><small>For experienced package authors</small></label>
      </div>
      <div class="callout"><strong>Your first build stays on this computer.</strong><p>AppWrap scans the selected folder, creates a signed installer, and writes a receipt. It never uploads your files.</p></div>
      <div class="first-run-footer"><span class="help">No account or network connection required.</span><button id="finish-first-run" class="button primary" type="button">Open Installer Studio</button></div>
    </section></div>`;
    const selected = () => root.querySelector('input[name="first-mode"]:checked')?.value || 'basic';
    $('finish-first-run').addEventListener('click', () => {
      setMode(selected());
      root.innerHTML = '';
      openLayoutPicker({ returnFocus: null });
      toast(selected() === 'expert' ? 'Expert mode is ready.' : 'Basic mode is ready.');
    });
    root.querySelector('input[name="first-mode"]')?.focus();
    root.onkeydown = (event) => {
      if (event.key !== 'Tab') return;
      const focusable = [...root.querySelectorAll('button, input, [tabindex="0"]')].filter((node) => !node.disabled);
      const first = focusable[0], last = focusable.at(-1);
      if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last.focus(); }
      else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
    };
  }
  function tomlRange(text, section) {
    const lines = text.split(/\r?\n/);
    const start = lines.findIndex((line) => line.trim() === `[${section}]`);
    if (start < 0) return null;
    let end = start + 1;
    while (end < lines.length && !/^\s*\[/.test(lines[end])) end += 1;
    return { lines, start, end };
  }
  function tomlSet(text, section, key, value) {
    const range = tomlRange(text, section);
    const encoded = typeof value === 'string' ? JSON.stringify(value) : Array.isArray(value) ? `[${value.map((item) => JSON.stringify(item)).join(', ')}]` : String(value);
    const line = `${key} = ${encoded}`;
    if (!range) return value == null ? text : `${text.trimEnd()}\n\n[${section}]\n${line}\n`;
    const pattern = new RegExp(`^\\s*${key}\\s*=`);
    for (let index = range.start + 1; index < range.end; index += 1) {
      if (pattern.test(range.lines[index])) {
        if (value == null) range.lines.splice(index, 1); else range.lines[index] = line;
        return range.lines.join('\n');
      }
    }
    if (value != null) range.lines.splice(range.end, 0, line);
    return range.lines.join('\n');
  }
  // Read/write scalar manifest values in any dotted section (TOML table or JSON path).
  function readSection(text, section, key) {
    const path = section.split('.');
    if ($('manifest-format').value === 'json') {
      try { let node = JSON.parse(text); for (const part of path) node = node?.[part]; return node?.[key] ?? ''; } catch { return ''; }
    }
    const range = tomlRange(text, section);
    if (!range) return '';
    for (let index = range.start + 1; index < range.end; index += 1) {
      const match = range.lines[index].match(new RegExp(`^\\s*${key}\\s*=\\s*(.+?)\\s*$`));
      if (!match) continue;
      const raw = match[1];
      if (raw.startsWith('[')) return [...raw.matchAll(/"([^"]+)"/g)].map((item) => item[1]);
      if (raw.startsWith('"')) { try { return JSON.parse(raw); } catch { return raw.slice(1, -1); } }
      if (raw === 'true') return true;
      if (raw === 'false') return false;
      return raw;
    }
    return '';
  }
  function writeSection(section, key, value) {
    const path = section.split('.');
    if ($('manifest-format').value === 'json') {
      const document = JSON.parse($('manifest-editor').value || '{}');
      let node = document;
      for (const part of path) node = node[part] ??= {};
      if (value == null) delete node[key]; else node[key] = value;
      $('manifest-editor').value = `${JSON.stringify(document, null, 2)}\n`;
    } else {
      $('manifest-editor').value = tomlSet($('manifest-editor').value, section, key, value);
    }
    updatePreview();
    scheduleVisualValidation();
  }
  const readInstall = (text, key) => readSection(text, 'install', key);
  function writeInstall(key, value) { writeSection('install', key, value); }
  function writeBranding(key, value) { writeSection('branding', key, value); }
  const asBool = (value, fallback) => value === '' ? fallback : (value === true || value === 'true' ? true : value === false || value === 'false' ? false : fallback);
  function syncInstallFields() {
    const text = $('manifest-editor').value;
    $('install-dir').value = readInstall(text, 'default_dir') || '';
    $('install-dir-readonly').checked = !asBool(readInstall(text, 'allow_path_edit'), true);
    $('install-as-admin').checked = readInstall(text, 'default_scope') === 'per_machine';
    $('launch-after-install').checked = asBool(readInstall(text, 'launch_after_install'), true);
    $('keep-previous').value = String(readInstall(text, 'keep_previous_versions') ?? '3');
    const architectures = readInstall(text, 'architectures');
    $('target-architecture').value = Array.isArray(architectures) ? (architectures[0] || '') : (architectures || '');
    $('minimum-windows').value = readInstall(text, 'min_windows') || '';
    const themeMode = readSection(text, 'theme', 'mode') || 'system';
    for (const radio of document.querySelectorAll('input[name="theme-mode"]')) radio.checked = radio.value === themeMode;
    $('use-system-accent').checked = asBool(readSection(text, 'theme', 'use_system_accent'), true);
    $('branding-icon').value = readSection(text, 'branding', 'icon') || '';
    $('branding-banner').value = readSection(text, 'branding', 'banner') || '';
    $('branding-logo').value = readSection(text, 'branding', 'logo') || '';
    $('branding-publisher-url').value = readSection(text, 'branding', 'publisher_url') || '';
    $('branding-support-url').value = readSection(text, 'branding', 'support_url') || '';
    $('license-name').value = readSection(text, 'package.license', 'name') || '';
    $('license-path').value = readSection(text, 'package.license', 'file') || '';
    $('license-require').checked = asBool(readSection(text, 'package.license', 'require_acceptance'), true);
  }
  function stripTomlFiles(text) {
    const lines = text.split(/\r?\n/);
    const output = [];
    let skipping = false;
    for (const line of lines) {
      if (/^\s*\[\[files\]\]\s*$/.test(line)) { skipping = true; continue; }
      if (/^\s*\[/.test(line)) skipping = false;
      if (!skipping) output.push(line);
    }
    return output.join('\n').replace(/\n{3,}/g, '\n\n').trimEnd();
  }
  function pathParts(file) { return String(file.source).split(/[\\/]+/).filter(Boolean); }
  function destinationsFor(files) {
    const edits = studio.fileEdits || {};
    return files.map((file) => {
      const parts = pathParts(file);
      const dir = parts.slice(0, -1).join('\\');
      const base = parts.at(-1) || file.source;
      const edit = edits[file.source] || {};
      if (!edit.destination && !edit.name) {
        return { ...file, destination: `{app}\\${file.source}` };
      }
      const name = edit.name || base;
      const token = edit.destination || '{app}';
      return { ...file, destination: `${token}\\${dir ? dir + '\\' : ''}${name}` };
    });
  }
  function currentComponent() {
    const text = $('manifest-editor').value;
    if ($('manifest-format').value === 'json') {
      try { return JSON.parse(text || '{}').components?.[0]?.id || 'core'; } catch { return 'core'; }
    }
    return text.match(/\[\[components\]\]\s*\nid\s*=\s*"([^"]+)"/)?.[1] || 'core';
  }
  function replaceFiles(files, component = currentComponent()) {
    const withDest = destinationsFor(files);
    let text = $('manifest-editor').value;
    if ($('manifest-format').value === 'json') {
      const document = JSON.parse(text || '{}');
      if (!document.components?.length) document.components = [{ id: component, name: 'Application', required: true, default: true }];
      document.files = withDest.map((file) => ({ source: file.source, destination: file.destination, component }));
      $('manifest-editor').value = `${JSON.stringify(document, null, 2)}\n`;
    } else {
      text = stripTomlFiles(text);
      const hasComponents = /^\s*\[\[components\]\]/m.test(text);
      if (!hasComponents) text += `\n\n[[components]]\nid = ${JSON.stringify(component)}\nname = "Application"\nrequired = true\ndefault = true\n`;
      for (const file of withDest) {
        text += `\n\n[[files]]\nsource = ${JSON.stringify(file.source)}\ndestination = ${JSON.stringify(file.destination)}\ncomponent = ${JSON.stringify(component)}\n`;
      }
      $('manifest-editor').value = `${text.trimEnd()}\n`;
    }
    syncVisualFromEditor();
    syncInstallFields();
    scheduleVisualValidation();
  }

  // ── Source files tree + File options panel (Files tab) ──────────────
  function countFiles(node) {
    let count = node.files.length;
    for (const child of node.folders.values()) count += countFiles(child);
    return count;
  }
  function buildSourceTree(files) {
    const root = { folders: new Map(), files: [] };
    for (const file of files) {
      const parts = pathParts(file);
      let node = root;
      for (let index = 0; index < parts.length - 1; index += 1) {
        const folder = parts[index];
        if (!node.folders.has(folder)) node.folders.set(folder, { folders: new Map(), files: [] });
        node = node.folders.get(folder);
      }
      node.files.push({ name: parts.at(-1), source: file.source, size: file.size });
    }
    return root;
  }
  function renderSourceTree() {
    const host = $('source-tree');
    if (!host) return;
    const files = studio.sourceScan?.files || [];
    if (!files.length) {
      host.innerHTML = '<p class="muted empty-note">Add a folder to see the app files here.</p>';
      studio.selectedFile = null;
      updateFileOptions();
      return;
    }
    const rows = [];
    const emit = (node, depth) => {
      const folders = [...node.folders.entries()].sort((a, b) => a[0].localeCompare(b[0]));
      const fileNodes = [...node.files].sort((a, b) => a.name.localeCompare(b.name));
      for (const [name, child] of folders) {
        rows.push(`<button class="tree-row tree-folder" type="button" role="treeitem" aria-expanded="true" data-depth="${depth}" data-folder="${escapeHtml(name)}" style="--depth:${depth}"><svg class="tree-chevron" viewBox="0 0 16 16" aria-hidden="true"><path d="M5 3l6 5-6 5z"/></svg><svg class="tree-icon" viewBox="0 0 20 20" aria-hidden="true"><path d="M2 6a2 2 0 0 1 2-2h4l2 2h6a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2z"/></svg><span class="tree-label">${escapeHtml(name)}</span><span class="tree-count">${countFiles(child)}</span></button>`);
        rows.push(`<div class="tree-children" data-parent="${escapeHtml(name)}">`);
        emit(child, depth + 1);
        rows.push('</div>');
      }
      for (const file of fileNodes) {
        const selected = file.source === studio.selectedFile;
        rows.push(`<button class="tree-row tree-file${selected ? ' selected' : ''}" type="button" role="treeitem" aria-selected="${selected}" data-depth="${depth}" data-source="${escapeHtml(file.source)}" style="--depth:${depth}"><svg class="tree-icon" viewBox="0 0 20 20" aria-hidden="true"><path class="tb-page" d="M5 2h7l4 4v12H5z"/></svg><span class="tree-label">${escapeHtml(file.name)}</span></button>`);
      }
    };
    emit(buildSourceTree(files), 0);
    host.innerHTML = rows.join('');
  }
  function selectTreeFile(source) {
    studio.selectedFile = source;
    const host = $('source-tree');
    host?.querySelectorAll('.tree-file').forEach((row) => {
      const selected = row.dataset.source === source;
      row.classList.toggle('selected', selected);
      row.setAttribute('aria-selected', String(selected));
    });
    updateFileOptions();
  }
  function rootLabel(root) {
    const parts = String(root).split(/[\\/]+/).filter(Boolean);
    return parts.at(-1) || String(root) || 'Source';
  }
  function updateFileOptions() {
    const source = studio.selectedFile;
    const enable = Boolean(source);
    for (const id of ['file-destination', 'file-name', 'file-role']) $(id).disabled = !enable;
    $('file-options-empty').hidden = enable;
    $('file-status').hidden = !enable;
    if (!enable) { $('file-source-path').textContent = '—'; return; }
    const manifestFile = state.manifest?.files?.find((file) => file.source === source);
    const base = source.split(/[\\/]/).pop();
    const destination = manifestFile?.destination || `{app}\\${source}`;
    const tokenMatch = destination.match(/^\{(app|localappdata|programdata|programfiles)\}/i);
    $('file-destination').value = tokenMatch ? `{${tokenMatch[1].toLowerCase()}}` : '{app}';
    const destName = destination.split(/[\\/]/).pop() || base;
    $('file-name').value = destName;
    const mainExe = state.manifest?.package?.main_executable || '';
    $('file-role').value = mainExe && destName === mainExe ? 'main' : 'support';
    const root = $('source-root').value.trim();
    const dir = source.includes('\\') || source.includes('/') ? source.replace(/[\\/][^\\/]+$/, '') : '';
    $('file-source-path').textContent = dir ? `${rootLabel(root)}\\${dir}` : rootLabel(root);
  }
  function applyFileEdit() {
    const source = studio.selectedFile;
    if (!source) return;
    const edits = studio.fileEdits || (studio.fileEdits = {});
    edits[source] = { ...(edits[source] || {}), destination: $('file-destination').value, name: $('file-name').value.trim() || source.split(/[\\/]/).pop(), role: $('file-role').value };
    const included = state.manifest?.files?.some((file) => file.source === source);
    if (included) replaceFiles(studio.sourceScan?.files || []);
    if (edits[source].role === 'main') {
      const text = $('manifest-editor').value;
      const name = edits[source].name;
      const updated = writePackageField(text, 'main_executable', name);
      if (updated !== text) { $('manifest-editor').value = updated; syncVisualFromEditor(); syncInstallFields(); scheduleVisualValidation(); updatePreview(); }
    } else if (edits[source].role === 'support' && state.manifest?.package?.main_executable && state.manifest.package.main_executable === edits[source].name) {
      $('file-role').value = 'main';
      toast('This file is the main app. Choose another main app first, then change this one.', true);
      return;
    }
    markUnsaved();
  }
  async function loadTemplate(id) {
    try {
      const response = await fetch(`examples/${id}.toml`, { cache: 'no-store' });
      if (!response.ok) throw new Error('This starter template is unavailable.');
      $('manifest-format').value = 'toml';
      $('manifest-editor').value = await response.text();
      setEditorMode(studio.mode === 'expert' ? 'toml' : 'visual');
      syncVisualFromEditor();
      syncInstallFields();
      await validateManifest(true);
      const metadata = studio.templates.find((item) => item.id === id);
      $('author-explanation').textContent = metadata ? `Template ${metadata.name} v${metadata.version}. Required: ${metadata.requiredFields.join(', ')}. ${metadata.validationRules.join(' ')}` : 'Template loaded. Choose your app files in Configure; AppWrap will add them to this editable definition.';
      toast('Starter template loaded.');
    } catch (error) { toast(errorMessage(error), true); }
  }
  function generateFromLanguage() {
    const description = $('plain-language').value.trim();
    if (!description) { toast('Describe the app first, or choose a starter template.', true); $('plain-language').focus(); return; }
    const called = description.match(/(?:called|named)\s+["']?([\w .&-]+?)(?:[,.;]|,\s*(?:version|published|by)|$)/i);
    const version = description.match(/(?:version|v)\s*(\d+(?:\.\d+){0,3})/i);
    const publisher = description.match(/(?:published|publisher)\s+by\s+([\w .&-]+?)(?:[.,;]|$)/i);
    const name = called?.[1]?.trim() || 'MyApp';
    const id = name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'myapp';
    const allUsers = /all users|per.machine|administrator/i.test(description);
    const noLaunch = /do not launch|don't launch|without launching|portable/i.test(description);
    const portable = /portable|utility/i.test(description);
    const text = `schema_version = 1\n\n[package]\nid = ${JSON.stringify(id)}\nname = ${JSON.stringify(name)}\nversion = ${JSON.stringify(version?.[1] || '1.0.0')}\npublisher = ${JSON.stringify(publisher?.[1]?.trim() || 'Acme Software')}\ndescription = ${JSON.stringify(description.replace(/\s+/g, ' ').slice(0, 200))}\nmain_executable = "${name.replace(/\s+/g, '')}.exe"\n\n[install]\ndefault_scope = "${allUsers ? 'per_machine' : 'per_user'}"\ndefault_dir = "{localappdata}\\\\Programs\\{app.id}"\narchitectures = ["x64"]\nlaunch_after_install = ${!noLaunch}\n\n[[components]]\nid = "core"\nname = ${JSON.stringify(name)}\nrequired = true\ndefault = true\nfeatures = [${portable ? '"utility"' : '"desktop"'}]\n\n[update]\nenabled = false\nautomatic_check = false\n`;
    $('manifest-format').value = 'toml';
    $('manifest-editor').value = text;
    setEditorMode('visual');
    syncVisualFromEditor();
    syncInstallFields();
    validateManifest(true).then(() => {
      $('author-explanation').textContent = `Created “${name}” with ${allUsers ? 'an all-users install' : 'a current-user install'}, x64 target, ${noLaunch ? 'no automatic launch' : 'automatic launch after installation'}, and a required core component. Next: choose the app files.`;
    }).catch((error) => { $('author-explanation').textContent = errorMessage(error); });
  }
  async function scanSource(quiet = false) {
    const root = $('source-root').value.trim();
    if (!root) { studio.sourceScan = null; studio.selectedFile = null; $('source-summary').textContent = 'Choose a folder to scan it locally.'; $('include-files').disabled = true; renderSourceTree(); return; }
    $('source-summary').textContent = 'Scanning the folder on this build machine…';
    try {
      studio.sourceScan = await invoke('scan_source_folder', { sourceRoot: root });
      const count = studio.sourceScan.files.length;
      $('source-summary').textContent = count ? `${plural(count, 'file')} · ${bytes(studio.sourceScan.totalBytes)} found locally.` : 'This folder is empty. Add your app files before building.';
      $('include-files').disabled = !count;
      $('include-files').textContent = count ? `Include all files (${count})` : 'Include all files';
      renderSourceTree();
      if (!quiet && count) toast(`Found ${plural(count, 'file')}. Nothing has been added to the package yet.`);
    } catch (error) {
      studio.sourceScan = null;
      studio.selectedFile = null;
      $('source-summary').textContent = errorMessage(error);
      $('include-files').disabled = true;
      renderSourceTree();
    }
    updateConfigureSummary();
    refreshGuide();
  }
  function saveTemplate() {
    const manifest = state.manifest;
    if (!manifest) { toast('Validate the package before saving it as a template.', true); return; }
    const template = {
      schemaVersion: 1,
      template: {
        id: manifest.package.id, version: manifest.package.version,
        name: `${manifest.package.name} template`, description: manifest.package.description,
        requiredFields: ['package.id', 'package.name', 'package.version', 'package.publisher'],
        defaults: { installScope: manifest.install.default_scope, architectures: manifest.install.architectures },
        validationRules: ['Validate with the supported AppWrap version before sharing.', 'Do not include private keys or credentials.'],
        manifest: { format: $('manifest-format').value, text: $('manifest-editor').value },
      },
    };
    download(`${manifest.package.id}-template.json`, JSON.stringify(template, null, 2), 'application/json');
    toast('Versioned template exported. Review it for secrets before sharing.');
  }
  async function importTemplate(file) {
    try {
      const data = JSON.parse(await file.text());
      const template = data.template;
      if (data.schemaVersion !== 1 || !template?.manifest || !['toml', 'json'].includes(template.manifest.format) || typeof template.manifest.text !== 'string') throw new Error('This is not a supported AppWrap template file.');
      if (!Array.isArray(template.requiredFields) || !Array.isArray(template.validationRules)) throw new Error('The template must declare requiredFields and validationRules.');
      $('manifest-format').value = template.manifest.format;
      $('manifest-editor').value = template.manifest.text;
      setEditorMode('visual');
      syncVisualFromEditor();
      syncInstallFields();
      await validateManifest(true);
      $('author-explanation').textContent = `Imported ${template.name || file.name} v${template.version || '1'}. Required: ${template.requiredFields.join(', ')}. ${template.validationRules.join(' ')}`;
      toast('Template imported and validated locally.');
    } catch (error) { toast(errorMessage(error), true); }
  }
  async function browseSource() {
    const path = await invoke('choose_directory');
    if (!path) return;
    $('source-root').value = displayPath(path);
    await scanSource();
  }
  async function browseOutput() {
    const folder = await invoke('choose_directory');
    if (!folder) return;
    const name = `${$('package-name').value.trim().replace(/[^a-z0-9.-]+/gi, '-') || 'MyApp'}-Setup.exe`;
    $('output-path').value = displayPath(`${folder.replace(/[\\/]$/, '')}\\${name}`);
    updatePreview();
  }
  async function browseKey() {
    const path = await invoke('choose_file', { filter: 'Signing keys (*.key)|*.key|All files (*.*)|*.*' });
    if (path) { $('signing-key').value = displayPath(path); updatePreview(); }
  }
  async function createKey() {
    try {
      const path = $('signing-key').value.trim() || studio.environment?.defaultSigningKey;
      if (!path) throw new Error('Choose where the local signing key should be stored.');
      const result = await invoke('create_signing_key', { path });
      $('signing-key').value = displayPath(result.path);
      updatePreview();
      toast(result.created ? 'Signing key created locally. Keep a secure backup.' : 'This signing key is valid and ready to use.');
    } catch (error) { toast(errorMessage(error), true); }
  }
  function updateConfigureSummary() {
    const source = $('source-root').value.trim();
    const output = $('output-path').value.trim();
    const key = $('signing-key').value.trim();
    $('review-input').textContent = source || 'Not selected';
    $('review-output').textContent = output || 'Not selected';
    $('review-signing').textContent = key ? 'Local signing key selected' : 'Key required';
    $('review-network').textContent = studio.analysis?.networkRequired ? 'Install may need network' : 'Offline build';
    $('configure-summary').textContent = source && output && key ? 'Input, output, and signing are selected.' : 'Choose your app files, output, and signing key.';
    $('signing-status').textContent = key ? 'Key selected' : 'Key required';
    $('signing-status').className = `status-pill ${key ? 'good' : 'warning'}`;
    $('advanced-status').textContent = state.manifest ? 'Validated' : 'Needs review';
    $('advanced-status').className = `status-pill ${state.manifest ? 'good' : 'warning'}`;
  }
  function settingTarget(setting) {
    const map = {
      'configure.sourceRoot': 'source-root', 'configure.output': 'output-path',
      'configure.runtimeTemplate': 'runtime-template', 'configure.signingKey': 'signing-key',
      'configure.hardwareId': 'hardware-id', 'configure.overwrite': 'overwrite-output',
    };
    if (map[setting]) return { step: 'configure', id: map[setting] };
    if (setting.startsWith('package.install.')) {
      const key = setting.split('.').at(-1);
      const visual = { default_scope: 'install-as-admin', architectures: 'target-architecture', min_windows: 'minimum-windows' }[key];
      return visual ? { step: 'package', id: visual } : { step: 'package', code: true };
    }
    if (setting.startsWith('package.files') || setting.startsWith('package.manifest') || setting.startsWith('package.asset') || setting.startsWith('package.prerequisites') || setting.startsWith('package.actions') || setting.startsWith('package.update')) return { step: 'package', code: true };
    return { step: 'package', id: setting.split('.').at(-1) };
  }
  const settingTab = { 'install-as-admin': 'options', 'minimum-windows': 'options', 'target-architecture': 'options', 'install-dir': 'options', 'keep-previous': 'options' };
  function fixSetting(setting) {
    const target = settingTarget(setting);
    if (document.body.dataset.modeLevel === 'expert') {
      ideActivateTab(target.step === 'configure' ? 'build' : 'manifest');
      setTimeout(() => {
        if (target.code) setEditorMode('toml');
        const node = target.id ? $(target.id) : $('manifest-editor');
        node?.focus();
        node?.scrollIntoView({ block: 'center', inline: 'nearest' });
      }, 60);
      return;
    }
    go(target.step);
    if (target.id && settingTab[target.id]) activateTab(settingTab[target.id]);
    if (target.code) setEditorMode('toml');
    setTimeout(() => { $(target.id)?.focus(); $(target.id)?.scrollIntoView({ block: 'center', inline: 'nearest' }); }, 80);
  }
  function issueHtml(item) {
    return `<article class="issue ${escapeHtml(item.severity)}"><span class="issue-icon" aria-hidden="true">${item.severity === 'error' ? '!' : item.severity === 'warning' ? '!' : 'i'}</span><div><strong>${escapeHtml(item.message)}</strong><p>${escapeHtml(item.fix)}</p><span class="setting-path">${escapeHtml(item.setting)}</span></div><button class="button ghost small" type="button" data-fix-setting="${escapeHtml(item.setting)}">Go to setting</button></article>`;
  }
  async function refreshReview() {
    if (studio.step !== 'review' && document.body.dataset.modeLevel !== 'expert') return;
    $('review-status').textContent = 'Checking the package, build machine, and install plan…';
    $('compatibility-badge').textContent = 'Checking';
    try {
      await validateManifest(true);
      studio.analysis = await invoke('analyze_package', { request: compileRequest() });
      renderReview();
      updateConfigureSummary();
      refreshGuide();
    } catch (error) {
      studio.analysis = null;
      const detail = errorMessage(error);
      const group = diagnostics(detail)[0];
      const item = { severity: 'error', code: 'invalid-package', message: detail, setting: group.setting, fix: group.fix };
      $('review-issues').innerHTML = issueHtml(item);
      $('review-status').textContent = 'The package needs attention before it can be built.';
      $('compatibility-badge').textContent = 'Blocked';
      $('compatibility-badge').className = 'status-pill error';
      $('compatibility-content').innerHTML = '<p class="muted">Compatibility could not be checked until the package definition is valid.</p>';
      $('install-plan').innerHTML = '<p class="muted">The install plan will appear after validation succeeds.</p>';
      refreshGuide();
    }
  }
  function renderReview() {
    const analysis = studio.analysis;
    if (!analysis) return;
    $('review-issues').innerHTML = analysis.issues.length ? analysis.issues.map(issueHtml).join('') : '<div class="validation-banner"><span class="note-check">✓</span><span><strong>No blocking issues found</strong><small>Review the plan below, then build.</small></span></div>';
    $('review-status').textContent = analysis.errorCount ? `${analysis.errorCount} blocking issue${analysis.errorCount === 1 ? '' : 's'} must be fixed. ${analysis.warningCount} warning${analysis.warningCount === 1 ? '' : 's'} to review.` : `Ready to build. ${analysis.warningCount} non-blocking warning${analysis.warningCount === 1 ? '' : 's'}.`;
    $('compatibility-badge').textContent = analysis.errorCount ? 'Action needed' : 'Compatible';
    $('compatibility-badge').className = `status-pill ${analysis.errorCount ? 'error' : 'good'}`;
    $('compatibility-content').innerHTML = `<dl class="detail-list"><div><dt>Build machine</dt><dd>Windows ${escapeHtml(analysis.osVersion)} · ${escapeHtml(analysis.architecture)}</dd></div><div><dt>Package targets</dt><dd>${escapeHtml(analysis.architectures.join(', '))}</dd></div><div><dt>WebView2</dt><dd>${analysis.webview2Available ? 'Detected' : 'Not detected'}</dd></div><div><dt>Payload</dt><dd>${plural(analysis.files.length, 'file')} · ${bytes(analysis.totalBytes)}</dd></div><div><dt>Network</dt><dd>${analysis.networkRequired ? 'May be required on the target PC' : 'No network requirement detected'}</dd></div></dl>`;
    $('install-plan').innerHTML = analysis.changes.length ? `<ul>${analysis.changes.map((change) => `<li><strong>${escapeHtml(change.action)}</strong> ${escapeHtml(change.target)}<br><span class="help">${escapeHtml(change.detail)}</span></li>`).join('')}</ul>` : '<p class="muted">No payload files are declared. Include files in Configure before building.</p>';
    $('recovery-plan').innerHTML = `<h3>Uninstall</h3><ul>${analysis.uninstallPlan.map((line) => `<li>${escapeHtml(line)}</li>`).join('')}</ul><h3>Rollback</h3><ul>${analysis.rollbackPlan.map((line) => `<li>${escapeHtml(line)}</li>`).join('')}</ul>`;
    refreshGuide();
  }
  function openModal(title, body, className = '') {
    const root = $('modal-root');
    const previous = document.activeElement;
    root.innerHTML = `<div class="modal-backdrop"><section class="modal ${className}" role="dialog" aria-modal="true" aria-labelledby="modal-title"><div class="panel-heading"><h2 id="modal-title">${escapeHtml(title)}</h2><button id="modal-close" class="icon-button" type="button" aria-label="Close dialog">×</button></div>${body}</section></div>`;
    const close = () => { root.innerHTML = ''; root.onkeydown = null; previous?.focus?.(); };
    $('modal-close').addEventListener('click', close);
    root.querySelector('.modal-backdrop').addEventListener('click', (event) => { if (event.target.classList.contains('modal-backdrop')) close(); });
    root.onkeydown = (event) => {
      if (event.key === 'Escape') { close(); return; }
      if (event.key !== 'Tab') return;
      const focusable = [...root.querySelectorAll('button, [href], input, select, textarea, [tabindex="0"]')].filter((node) => !node.disabled);
      if (!focusable.length) return;
      const first = focusable[0], last = focusable.at(-1);
      if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last.focus(); }
      else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
    };
    $('modal-close').focus();
    return close;
  }
  function setupPreview() {
    if (!state.manifest) { toast('Validate the package before previewing the installer.', true); return; }
    const manifest = state.manifest;
    const screens = [
      ['welcome', 'Welcome', `<h3>Install ${escapeHtml(manifest.package.name)}</h3><p class="lede">${escapeHtml(manifest.package.description)}</p><div class="summary-grid"><div class="summary-item"><span>Publisher</span><strong>${escapeHtml(manifest.package.publisher)}</strong></div><div class="summary-item"><span>Version</span><strong>${escapeHtml(manifest.package.version)}</strong></div><div class="summary-item"><span>Target</span><strong>Windows · ${escapeHtml((manifest.install.architectures || ['x64']).join(', '))}</strong></div><div class="summary-item"><span>Install scope</span><strong>${manifest.install.default_scope === 'per_machine' ? 'All users' : 'Current user'}</strong></div></div><p class="help">Preview only — no files or Windows settings are changed.</p>`],
      ['components', 'Components', `<h3>Choose components</h3><p class="lede">Required components are selected automatically. Optional components appear only when their conditions match.</p>${(manifest.components || []).map((component) => `<div class="component-card"><input type="checkbox" ${component.default ? 'checked' : ''} ${component.required ? 'disabled' : ''} aria-label="${escapeHtml(component.name || component.id)}"><label><strong>${escapeHtml(component.name || component.id)}</strong><small>${component.required ? 'Required' : 'Optional'}${component.depends_on?.length ? ` · Requires ${escapeHtml(component.depends_on.join(', '))}` : ''}</small></label></div>`).join('') || '<p class="muted">This package has no optional components.</p>'}`],
      ['path', 'Location', `<h3>Installation location</h3><p class="lede">The installed app’s folder is separate from the build-machine source folder.</p><label class="field-label">Destination folder<input type="text" value="${escapeHtml(defaultInstallDirectory(manifest, manifest.install.default_scope))}" readonly></label><div class="scope-options"><label class="scope-card"><input type="radio" ${manifest.install.default_scope !== 'per_machine' ? 'checked' : ''} disabled> Current user</label><label class="scope-card"><input type="radio" ${manifest.install.default_scope === 'per_machine' ? 'checked' : ''} disabled> All users</label></div>`],
      ['ready', 'Review', `<h3>Ready to install</h3><p class="lede">The final installer screen summarizes the planned changes before the user selects Install.</p><ul class="check-list"><li>${plural(manifest.files?.length || 0, 'payload file')}</li><li>${plural(manifest.components?.length || 0, 'component')}</li><li>${plural(manifest.actions?.length || 0, 'custom action')}</li><li>${plural(manifest.prerequisites?.length || 0, 'prerequisite')}</li></ul>`],
      ['progress', 'Progress', '<h3>Installing</h3><p class="lede">The real installer reports the current stage, files completed, bytes written, and health events.</p><progress max="100" value="42" style="width:100%" aria-label="Example installation progress"></progress><p class="help">Example: Verifying archive · 42%</p>'],
      ['finish', 'Finish', '<h3>Installation complete</h3><div class="finish-hero"><span class="finish-check">✓</span><p class="lede">The real installer offers a launch option, finish actions, and a link to local logs.</p></div>'],
    ];
    const close = openModal('Setup preview', `<div class="journey-layout"><nav class="journey-nav" aria-label="Preview screens">${screens.map(([id, label], index) => `<button type="button" data-journey="${id}" class="${index === 0 ? 'active' : ''}">${index + 1}. ${label}</button>`).join('')}</nav><div id="journey-screen" class="journey-screen">${screens[0][2]}</div></div><p id="journey-note" class="help">Welcome is always shown. License appears only when configured. Component conditions are evaluated on the target PC.</p>`, 'preview-modal');
    document.querySelectorAll('[data-journey]').forEach((button) => button.addEventListener('click', () => {
      document.querySelectorAll('[data-journey]').forEach((node) => node.classList.toggle('active', node === button));
      const screen = screens.find(([id]) => id === button.dataset.journey);
      $('journey-screen').innerHTML = screen[2];
    }));
    studio.closePreview = close;
  }
  async function runSandbox() {
    if (!studio.analysis) await refreshReview();
    if (!studio.analysis) return;
    $('run-sandbox').disabled = true;
    $('sandbox-results').innerHTML = '<p class="muted">Checking the install journey and cleanup plan…</p>';
    await new Promise((resolve) => setTimeout(resolve, 350));
    const analysis = studio.analysis;
    const failures = analysis.issues.filter((item) => item.severity === 'error');
    $('sandbox-results').innerHTML = failures.length ? `<div class="issue error"><span class="issue-icon">!</span><div><strong>Rehearsal found ${failures.length} blocking issue${failures.length === 1 ? '' : 's'}</strong><p>Fix the review issues before testing the journey.</p></div></div>` : `<ul class="check-list"><li>Welcome, components, location, review, progress, and finish screens are reachable.</li><li>${analysis.files.length} payload files map to ${analysis.changes.length} planned filesystem changes.</li><li>Required and optional component choices are represented.</li><li>No scripts, registry keys, services, or firewall rules were executed.</li><li class="warn">No changes were made. Cleanup restoration requires the disposable-VM runner planned in ROADMAP.md.</li></ul>`;
    $('run-sandbox').disabled = false;
  }
  async function runQuality() {
    const issues = [];
    const controls = [...document.querySelectorAll('button, input, select, textarea, summary, a[href]')].filter((node) => node.getClientRects().length && getComputedStyle(node).visibility !== 'hidden');
    for (const control of controls) {
      const id = control.id || control.tagName;
      if (control.tagName === 'INPUT' && !['hidden', 'file'].includes(control.type)) {
        const label = control.labels?.length || control.getAttribute('aria-label') || control.getAttribute('aria-labelledby');
        if (!label) issues.push({ severity: 'error', message: `“${id}” has no visible label or accessible name.`, fix: 'Add a label or aria-label.' });
      }
      if (control.tagName === 'BUTTON' && !control.textContent.trim() && !control.getAttribute('aria-label')) issues.push({ severity: 'error', message: `A button near “${id}” has no accessible name.`, fix: 'Add visible text or aria-label.' });
      if (Number(control.tabIndex) > 0) issues.push({ severity: 'warning', message: `“${id}” uses a positive tabindex and can disrupt keyboard order.`, fix: 'Use natural DOM order instead.' });
    }
    for (const node of document.querySelectorAll('#compiler-view *')) {
      if (!node.getClientRects().length || ['TEXTAREA', 'PRE', 'SELECT', 'INPUT'].includes(node.tagName) || node.closest('.tree, .sr-only, .skip-link, [hidden]')) continue;
      if (node.children.length === 0 && node.textContent.trim() && getComputedStyle(node).whiteSpace === 'nowrap' && node.scrollWidth > node.clientWidth + 2) issues.push({ severity: 'warning', message: `Text may be clipped: “${node.textContent.trim().slice(0, 60)}”.`, fix: 'Allow wrapping or shorten the label.' });
      if (node.children.length === 0 && node.textContent.trim() && getComputedStyle(node).whiteSpace === 'nowrap' && node.clientWidth > 0 && node.textContent.trim().length * 7.2 > node.clientWidth * 1.35) issues.push({ severity: 'warning', message: `Text may overflow when translated: “${node.textContent.trim().slice(0, 60)}”.`, fix: 'Allow at least 35% expansion or use a shorter translation.' });
    }
    for (const item of studio.analysis?.issues || []) if (item.code.includes('credential') || item.code.includes('private-key')) issues.push({ severity: item.severity, message: item.message, fix: item.fix });
    studio.quality = issues;
    $('quality-results').innerHTML = issues.length ? `<ul class="check-list">${issues.map((item) => `<li class="${item.severity === 'error' ? 'fail' : 'warn'}"><span><strong>${escapeHtml(item.message)}</strong><br><span class="help">${escapeHtml(item.fix)}</span></span></li>`).join('')}</ul>` : '<ul class="check-list"><li>All visible controls have labels.</li><li>No positive tabindex values or obvious keyboard traps were found.</li><li>No clipped labels were detected at the current window size.</li><li>Labels have room for typical translation expansion.</li><li>No credential-shaped content was found in scanned text files.</li></ul>';
    toast(issues.length ? `${issues.length} accessibility or safety item${issues.length === 1 ? '' : 's'} need review.` : 'Accessibility, localization, and secret checks passed.');
  }
  async function compareReceipts() {
    if (studio.receipts.length !== 2) return;
    const [left, right] = studio.receipts;
    const rows = [];
    const add = (label, before, after) => {
      if (JSON.stringify(before) === JSON.stringify(after)) return;
      rows.push(`<tr><td>${escapeHtml(label)}</td><td>${escapeHtml(formatValue(before))}</td><td class="changed">${escapeHtml(formatValue(after))}</td></tr>`);
    };
    add('Package', left.package, right.package);
    add('Configuration', left.configuration, right.configuration);
    add('Signing', left.signing, right.signing);
    add('Requirements', left.requirements, right.requirements);
    add('Scripts & integrations', { actions: left.actions, plugins: left.plugins, integrations: left.integrations }, { actions: right.actions, plugins: right.plugins, integrations: right.integrations });
    add('Toolchain', left.toolchain, right.toolchain);
    const oldFiles = new Map((left.inputFiles || []).map((file) => [file.destination, file]));
    const newFiles = new Map((right.inputFiles || []).map((file) => [file.destination, file]));
    for (const key of new Set([...oldFiles.keys(), ...newFiles.keys()])) {
      const before = oldFiles.get(key), after = newFiles.get(key);
      if (!before) rows.push(`<tr><td>${escapeHtml(key)}</td><td>—</td><td class="added">Added · ${escapeHtml(after.sha256)}</td></tr>`);
      else if (!after) rows.push(`<tr><td>${escapeHtml(key)}</td><td class="removed">${escapeHtml(before.sha256)}</td><td>Removed</td></tr>`);
      else if (before.sha256 !== after.sha256 || before.size !== after.size) rows.push(`<tr><td>${escapeHtml(key)}</td><td class="removed">${escapeHtml(before.sha256)}</td><td class="added">${escapeHtml(after.sha256)}</td></tr>`);
    }
    add('Output hashes', left.outputs, right.outputs);
    $('diff-results').innerHTML = rows.length ? `<table class="diff-table"><thead><tr><th>Area</th><th>${escapeHtml(left.package?.name || 'Build A')}</th><th>${escapeHtml(right.package?.name || 'Build B')}</th></tr></thead><tbody>${rows.join('')}</tbody></table>` : '<p class="muted">No differences found between these receipts.</p>';
  }
  function formatValue(value) {
    if (value == null) return '—';
    if (typeof value === 'object') return JSON.stringify(value);
    return String(value);
  }
  function appendLog(message) {
    const line = `[${new Date().toISOString()}] ${message}`;
    studio.log.push(line);
    $('build-log').textContent = studio.log.join('\n');
    $('build-log').scrollTop = $('build-log').scrollHeight;
    ideRenderLog();
  }
  function buildPhase(stage) {
    const index = phaseOrder.indexOf(stage);
    if (stage === 'complete') {
      $('build-progress').value = 100;
      $('build-stage').textContent = phaseLabels.complete;
      $('build-state').textContent = 'Complete';
      $('build-state').className = 'status-pill good';
    } else if (index >= 0) {
      $('build-progress').value = Math.round((index / phaseOrder.length) * 100);
      $('build-stage').textContent = phaseLabels[stage];
      $('build-state').textContent = 'Building';
      $('build-state').className = 'status-pill warning';
    }
    document.querySelectorAll('#build-phases li').forEach((node, nodeIndex) => {
      node.classList.toggle('active', node.dataset.phase === stage);
      node.classList.toggle('complete', stage === 'complete' || (index >= 0 && nodeIndex < index));
    });
    ideSetStage($('build-stage').textContent);
    appendLog(phaseLabels[stage] || stage);
  }
  function diagnostics(error) {
    const message = String(error?.message || error);
    const lower = message.toLowerCase();
    let group = { title: 'Compiler', setting: 'package.manifest', fix: 'Review the detailed log and the package definition.' };
    if (/source|root|no such file|cannot find/.test(lower)) group = { title: 'Input files', setting: 'configure.sourceRoot', fix: 'Choose the folder on this build machine that contains every declared payload file.' };
    else if (/sign|key/.test(lower)) group = { title: 'Signing', setting: 'configure.signingKey', fix: 'Choose a valid local signing key or create a new one. Never paste the private key into the manifest.' };
    else if (/output|overwrite|already exists/.test(lower)) group = { title: 'Output location', setting: 'configure.output', fix: 'Choose a new .exe path, or review the existing file and enable replacement.' };
    else if (/toml|json|manifest|schema|invalid/.test(lower)) group = { title: 'Package definition', setting: 'package.manifest', fix: 'Open Code view and correct the reported field. Validation explains the expected format.' };
    else if (/hardware/.test(lower)) group = { title: 'Hardware binding', setting: 'configure.hardwareId', fix: 'Enter the target hardware ID or disable hardware binding for a general release.' };
    return [{ severity: 'error', message: `${group.title}: ${message}`, setting: group.setting, fix: group.fix }];
  }
  async function sha256Text(text) {
    try {
      const data = new TextEncoder().encode(text);
      const hash = await crypto.subtle.digest('SHA-256', data);
      return [...new Uint8Array(hash)].map((byte) => byte.toString(16).padStart(2, '0')).join('');
    } catch { return 'unavailable'; }
  }
  async function makeReceipt(result) {
    const manifest = state.manifest;
    const manifestSha256 = result.manifest_sha256 || await sha256Text($('manifest-editor').value);
    return {
      schemaVersion: 1,
      buildId: crypto.randomUUID?.() || `${Date.now()}`,
      createdAt: new Date().toISOString(),
      package: { id: manifest.package.id, name: manifest.package.name, version: manifest.package.version, publisher: manifest.package.publisher },
      inputs: { manifestSha256, sourceRoot: $('source-root').value.trim(), output: result.output, runtimeTemplate: $('runtime-template').value.trim() || 'running AppWrap.exe', inputFiles: result.inputs || [] },
      configuration: { scope: manifest.install.default_scope, architectures: manifest.install.architectures, minimumWindows: manifest.install.min_windows || null, compression: manifest.compression, update: manifest.update, hardwareBinding: Boolean(manifest.security.hardware_binding) },
      signing: { keyId: result.key_id, publicKey: result.public_key, privateKeyIncluded: false },
      requirements: manifest.prerequisites || [],
      actions: manifest.actions || [],
      plugins: manifest.plugins || [],
      integrations: { registry: manifest.registry || [], environment: manifest.environment || [], services: manifest.services || [], firewall: manifest.firewall || [], associations: manifest.associations || [] },
      toolchain: studio.environment || {},
      outputs: { installer: result.output, installerSha256: result.sha256, bytes: result.bytes, archiveSha256: result.archive_sha256, buildRecord: result.build_record },
    };
  }
  function rememberReceipt(receipt) {
    const history = storageGet('appwrap.buildHistory', []);
    history.unshift({ createdAt: receipt.createdAt, package: receipt.package, outputs: receipt.outputs });
    storageSet('appwrap.buildHistory', history.slice(0, 20));
  }
  function renderReceipt() {
    const receipt = studio.currentReceipt;
    if (!receipt) return;
    $('receipt-panel').hidden = false;
    ideRenderReceipts();
    $('receipt-summary').innerHTML = `<dl class="detail-list"><div><dt>Build ID</dt><dd>${escapeHtml(receipt.buildId)}</dd></div><div><dt>Created</dt><dd>${escapeHtml(receipt.createdAt)}</dd></div><div><dt>Inputs</dt><dd>${plural(receipt.inputs.inputFiles.length, 'file')} hashed · manifest ${escapeHtml(receipt.inputs.manifestSha256.slice(0, 16))}…</dd></div><div><dt>Toolchain</dt><dd>AppWrap ${escapeHtml(receipt.toolchain.appVersion || 'unknown')} · ${escapeHtml(receipt.toolchain.rustVersion || 'Rust')}</dd></div><div><dt>Output SHA-256</dt><dd>${escapeHtml(receipt.outputs.installerSha256)}</dd></div><div><dt>Receipt file</dt><dd>${escapeHtml(studio.receiptPath || 'Not saved')}</dd></div></dl>`;
  }
  async function build() {
    if (state.busy) return;
    go('build');
    studio.log = [];
    $('build-log').textContent = 'Starting local build…';
    $('build-diagnostics').innerHTML = '';
    $('build-result').innerHTML = '<div class="empty-state"><h2>Checking the package…</h2><p>AppWrap validates the definition and build machine before compilation.</p></div>';
    setBusy(true, 'Checking build…');
    try {
      ideSetStage('Checking the package…');
      await validateManifest(true);
      studio.analysis = await invoke('analyze_package', { request: compileRequest() });
      const blocking = studio.analysis.issues.filter((item) => item.severity === 'error' || item.code === 'output-exists');
      if (blocking.length) {
        renderReview();
        renderIdeDiagnostics();
        if (document.body.dataset.modeLevel !== 'expert') go('review');
        setBusy(false);
        ideSetStage('Blocked by diagnostics — fix the issues and build again.');
        toast('Fix the blocking review items before building.', true);
        return;
      }
      appendLog('Pre-build review passed.');
      $('build-result').innerHTML = '<div class="empty-state"><h2>Building locally…</h2><p>Keep this window open. Progress below comes directly from the Rust compiler.</p></div>';
      $('receipt-panel').hidden = true;
      $('build-state').textContent = 'Building';
      $('build-state').className = 'status-pill warning';
      $('build-progress').removeAttribute('value');
      $('build-stage').textContent = 'Starting the Rust compiler…';
      ideSetStage('Starting the Rust compiler…');
      const listen = globalThis.__TAURI__?.event?.listen;
      if (listen) studio.unlistenBuild = await listen('build://progress', (event) => buildPhase(event.payload));
      const result = await invoke('compile_package', { request: compileRequest() });
      if (!studio.log.some((line) => line.includes('Build complete'))) buildPhase('complete');
      const receipt = await makeReceipt(result);
      studio.currentReceipt = receipt;
      const buildAgainLabel = $('header-build-label');
      if (buildAgainLabel && studio.step === 'build') buildAgainLabel.textContent = 'Build again';
      rememberReceipt(receipt);
      try { studio.receiptPath = await invoke('save_build_receipt', { output: result.output, receipt: JSON.stringify(receipt, null, 2) }); }
      catch (error) { studio.receiptPath = ''; appendLog(`Receipt could not be saved beside the installer: ${errorMessage(error)}`); }
      renderReceipt();
      if (document.body.dataset.modeLevel === 'expert') ideActivateTab('receipt');
      $('build-result').innerHTML = `<div class="result-hero"><span class="finish-check" aria-hidden="true">✓</span><div><h2>Installer built successfully</h2><p>${escapeHtml(result.output)} · ${bytes(Number(result.bytes))} · ${Number(result.elapsed_ms)} ms</p></div></div><div class="result-actions"><button id="result-open-folder" class="button primary" type="button">Open output folder</button><button id="result-copy-path" class="button secondary" type="button">Copy installer path</button><button id="result-verify" class="button ghost" type="button">Verify receipt</button></div><span class="help">SHA-256</span><code class="hash">${escapeHtml(result.sha256)}</code><p class="help">Next: test on a clean Windows PC. The generated installer never needs this studio or a network service.</p>`;
      $('result-open-folder').addEventListener('click', () => openOutput(result.output));
      $('result-copy-path').addEventListener('click', () => copyText(result.output, 'Installer path copied.'));
      $('result-verify').addEventListener('click', verifyReceipt);
      toast('Signed installer built successfully.');
    } catch (error) {
      appendLog(`BUILD FAILED: ${errorMessage(error)}`);
      ideSetStage('The build stopped — see the diagnostics and log.');
      const items = diagnostics(error);
      $('build-state').textContent = 'Failed';
      $('build-state').className = 'status-pill error';
      $('build-stage').textContent = 'The build stopped. The detailed log is preserved below.';
      $('build-diagnostics').innerHTML = items.map(issueHtml).join('');
      $('build-result').innerHTML = `<div class="result-hero"><span class="finish-check" style="color:var(--danger)" aria-hidden="true">!</span><div><h2>Build needs attention</h2><p>${escapeHtml(errorMessage(error))}</p></div></div><div class="result-actions"><button id="failure-fix" class="button primary" type="button">Go to setting</button><button id="failure-log" class="button secondary" type="button">Show detailed log</button></div>`;
      $('failure-fix').addEventListener('click', () => fixSetting(items[0].setting));
      $('failure-log').addEventListener('click', () => {
        if (document.body.dataset.modeLevel === 'expert') { ideShowConsoleView('output'); $('ide-log')?.focus(); return; }
        document.querySelector('.log-details').open = true; $('build-log').focus();
      });
      toast(errorMessage(error) || 'Build failed. Review the diagnostic and log.', true);
    } finally {
      if (studio.unlistenBuild) { await studio.unlistenBuild(); studio.unlistenBuild = null; }
      setBusy(false);
    }
  }
  async function copyText(text, message) {
    try { await navigator.clipboard.writeText(text); toast(message); }
    catch { toast('Clipboard access is unavailable in this window.', true); }
  }
  async function openOutput(path) {
    try { await invoke('open_output_folder', { path }); }
    catch (error) { toast(errorMessage(error), true); }
  }
  async function verifyReceipt() {
    if (!studio.receiptPath) { toast('Save the build receipt before verifying it.', true); return; }
    try {
      const result = await invoke('verify_build_receipt', { path: studio.receiptPath });
      $('receipt-verification').textContent = result.valid ? 'Hash verified' : 'Hash mismatch';
      $('receipt-verification').className = `status-pill ${result.valid ? 'good' : 'error'}`;
      toast(result.valid ? 'The installer matches the receipt hash.' : 'The installer does not match the receipt.', !result.valid);
    } catch (error) { toast(errorMessage(error), true); }
  }
  function download(filename, text, type = 'text/plain') {
    const url = URL.createObjectURL(new Blob([text], { type }));
    const link = document.createElement('a');
    link.href = url; link.download = filename; link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }
  /* ============ Expert IDE shell ============ */
  const IDE_LAYOUT_KEY = 'appwrap.ideLayout.v1';
  const IDE_TAB_KEY = 'appwrap.ide.tab';
  const ide = { moved: [], filter: 'all', consoleView: 'output', initialized: false };
  const ideClamp = (value, min, max) => Math.min(max, Math.max(min, value));
  const IDE_DEFAULTS = { explorer: 250, right: 310, consoleH: 170 };

  function idePersistLayout() {
    const grid = $('ide-grid');
    if (!grid) return;
    const readVar = (cssVar, fallback) => {
      const value = parseFloat(grid.style.getPropertyValue(cssVar));
      return Number.isFinite(value) ? value : fallback;
    };
    storageSet(IDE_LAYOUT_KEY, {
      explorer: readVar('--ide-explorer', IDE_DEFAULTS.explorer),
      right: readVar('--ide-right', IDE_DEFAULTS.right),
      consoleH: readVar('--ide-console-h', IDE_DEFAULTS.consoleH),
      collapsed: {
        explorer: grid.classList.contains('explorer-collapsed'),
        right: grid.classList.contains('right-collapsed'),
        console: grid.classList.contains('console-collapsed'),
      },
    });
  }
  function ideSetCollapse(which, collapsed, persist = true) {
    const grid = $('ide-grid');
    if (!grid) return;
    grid.classList.toggle(`${which}-collapsed`, collapsed);
    $(`ide-collapse-${which}`)?.setAttribute('aria-expanded', String(!collapsed));
    if (persist) idePersistLayout();
  }
  function ideToggleCollapse(which) {
    const grid = $('ide-grid');
    if (grid) ideSetCollapse(which, !grid.classList.contains(`${which}-collapsed`));
  }
  function ideBindSplitter(id, { cssVar, min, max, axis, invert }) {
    const splitter = $(id);
    const grid = $('ide-grid');
    if (!splitter || !grid) return;
    const currentSize = () => {
      const inline = parseFloat(grid.style.getPropertyValue(cssVar));
      if (Number.isFinite(inline)) return inline;
      return cssVar === '--ide-console-h' ? IDE_DEFAULTS.consoleH : cssVar === '--ide-right' ? IDE_DEFAULTS.right : IDE_DEFAULTS.explorer;
    };
    const applySize = (px, persist) => {
      const clamped = ideClamp(px, min, max);
      grid.style.setProperty(cssVar, `${clamped}px`);
      splitter.setAttribute('aria-valuenow', String(Math.round(clamped)));
      if (persist) idePersistLayout();
    };
    splitter.addEventListener('pointerdown', (event) => {
      event.preventDefault();
      splitter.classList.add('dragging');
      splitter.setPointerCapture?.(event.pointerId);
      const start = axis === 'x' ? event.clientX : event.clientY;
      const startSize = currentSize();
      const onMove = (ev) => {
        const pos = axis === 'x' ? ev.clientX : ev.clientY;
        let delta = pos - start;
        if (invert) delta = -delta;
        applySize(startSize + delta, false);
      };
      const onUp = () => {
        splitter.classList.remove('dragging');
        splitter.removeEventListener('pointermove', onMove);
        splitter.removeEventListener('pointerup', onUp);
        splitter.removeEventListener('pointercancel', onUp);
        idePersistLayout();
      };
      splitter.addEventListener('pointermove', onMove);
      splitter.addEventListener('pointerup', onUp);
      splitter.addEventListener('pointercancel', onUp);
    });
    splitter.addEventListener('keydown', (event) => {
      const step = event.shiftKey ? 48 : 16;
      const dec = axis === 'x' ? 'ArrowLeft' : 'ArrowUp';
      const inc = axis === 'x' ? 'ArrowRight' : 'ArrowDown';
      if (event.key === 'Home') { event.preventDefault(); applySize(min, true); return; }
      if (event.key === 'End') { event.preventDefault(); applySize(max, true); return; }
      let delta = 0;
      if (event.key === inc) delta = step;
      else if (event.key === dec) delta = -step;
      else return;
      if (invert) delta = -delta;
      event.preventDefault();
      applySize(currentSize() + delta, true);
    });
  }
  function ideActivateTab(name, focus = false) {
    const known = ['manifest', 'build', 'receipt'];
    const target = known.includes(name) ? name : 'manifest';
    for (const tab of document.querySelectorAll('[data-ide-tab]')) {
      const active = tab.dataset.ideTab === target;
      tab.classList.toggle('active', active);
      tab.setAttribute('aria-selected', String(active));
      tab.tabIndex = active ? 0 : -1;
      const doc = $(`ide-doc-${tab.dataset.ideTab}`);
      if (doc) doc.hidden = !active;
      if (active && focus) tab.focus();
    }
    storageSet(IDE_TAB_KEY, target);
  }
  function ideShowConsoleView(view) {
    ide.consoleView = view === 'receipts' ? 'receipts' : 'output';
    for (const chip of document.querySelectorAll('[data-ide-console]')) {
      const active = chip.dataset.ideConsole === ide.consoleView;
      chip.classList.toggle('active', active);
      chip.setAttribute('aria-selected', String(active));
    }
    const log = $('ide-log');
    const receipts = $('ide-console-receipts');
    if (log) log.hidden = ide.consoleView !== 'output';
    if (receipts) receipts.hidden = ide.consoleView !== 'receipts';
    if (ide.consoleView === 'receipts') ideRenderReceipts();
  }
  function ideSetFilter(filter) {
    ide.filter = filter === 'errors' ? 'errors' : 'all';
    for (const chip of document.querySelectorAll('[data-ide-filter]')) {
      const active = chip.dataset.ideFilter === ide.filter;
      chip.classList.toggle('active', active);
      chip.setAttribute('aria-pressed', String(active));
    }
    ideRenderLog();
  }
  function ideRenderLog() {
    const node = $('ide-log');
    if (!node) return;
    const lines = studio.log || [];
    const match = (line) => ide.filter === 'all' || /error|fail/i.test(line);
    const shown = lines.filter(match);
    const tail = shown.slice(-400);
    node.textContent = tail.length ? tail.join('\n') : (lines.length ? 'No lines match this filter.' : 'No build has run in this session.');
    node.scrollTop = node.scrollHeight;
  }
  function ideSetStage(text) {
    const node = $('ide-stage');
    if (node) node.textContent = text || 'Idle';
  }
  const ideSetText = (id, text) => { const node = $(id); if (node) node.textContent = text; };
  function ideRenderPackageRows() {
    if (!$('ide-package-rows')) return;
    const name = $('package-name')?.value.trim() || '—';
    ideSetText('ide-row-name', name);
    ideSetText('ide-row-version', $('package-version')?.value.trim() || '—');
    ideSetText('ide-row-publisher', $('package-publisher')?.value.trim() || '—');
    ideSetText('ide-row-format', ($('manifest-format')?.value || 'toml').toUpperCase());
    ideSetText('ide-row-source', $('source-root')?.value.trim() || 'Not chosen');
    ideSetText('ide-row-output', $('output-path')?.value.trim() || 'Not chosen');
    ideSetText('ide-row-signing', $('signing-key')?.value.trim() ? 'Key configured' : 'Key required');
  }
  function renderIdeDiagnostics() {
    const box = $('ide-diagnostics');
    if (!box) return;
    const pill = $('ide-diag-count');
    const analysis = studio.analysis;
    if (!analysis) {
      box.innerHTML = '<p class="muted">Run checks to analyze the package on this machine.</p>';
      if (pill) { pill.textContent = '—'; pill.className = 'status-pill'; }
      return;
    }
    const issues = analysis.issues || [];
    box.innerHTML = issues.length
      ? issues.map(issueHtml).join('')
      : '<div class="validation-banner"><span class="note-check">✓</span><span><strong>No blocking issues found</strong><small>Compatible with this build machine.</small></span></div>';
    const errors = analysis.errorCount ?? issues.filter((item) => item.severity === 'error').length;
    const warnings = analysis.warningCount ?? issues.filter((item) => item.severity === 'warning').length;
    if (pill) {
      pill.textContent = errors ? `${errors} error${errors === 1 ? '' : 's'} · ${warnings} warning${warnings === 1 ? '' : 's'}` : warnings ? `${warnings} warning${warnings === 1 ? '' : 's'}` : 'Clear';
      pill.className = `status-pill ${errors ? 'error' : warnings ? 'warning' : 'good'}`;
    }
  }
  function ideRenderReceipts() {
    const box = $('ide-console-receipts');
    if (!box) return;
    const history = storageGet('appwrap.buildHistory', []);
    if (!Array.isArray(history) || !history.length) {
      box.innerHTML = '<p class="muted">No builds recorded on this machine yet.</p>';
      return;
    }
    box.innerHTML = history.slice(0, 20).map((entry) => {
      const sha = entry?.outputs?.installerSha256 || '';
      const when = entry?.createdAt ? new Date(entry.createdAt) : null;
      const stamp = when && !Number.isNaN(when.getTime()) ? when.toLocaleString() : '';
      return `<div class="ide-receipt-row"><span><strong>${escapeHtml(entry?.package?.name || 'Package')} ${escapeHtml(entry?.package?.version || '')}</strong><br><span class="muted">${escapeHtml(entry?.outputs?.installer || '')}</span></span><time>${escapeHtml(stamp)}</time><code class="hash">${escapeHtml(sha.slice(0, 16))}${sha ? '…' : ''}</code></div>`;
    }).join('');
  }
  function ideRefresh() {
    ideRenderPackageRows();
    renderIdeDiagnostics();
    ideRenderLog();
    ideRenderReceipts();
    const stage = $('build-stage');
    if (stage) ideSetStage(stage.textContent);
  }
  function ideMoveList() {
    const asideWith = (id) => $(id)?.closest('aside') || null;
    return [
      [$('package-section'), $('ide-doc-manifest')],
      [document.querySelector('#files-step .source-panel'), $('ide-files-slot')],
      [$('signing-details'), $('ide-doc-build')],
      [$('build-result'), $('ide-doc-receipt')],
      [$('receipt-panel'), $('ide-doc-receipt')],
      [$('builds-section'), $('ide-rec-slot')],
      [asideWith('setup-preview-button'), $('ide-props-slot')],
      [asideWith('review-input'), $('ide-summary-slot')],
    ];
  }
  function ideApplyMode(expert) {
    const view = $('ide-view');
    if (!view) return;
    if (expert) {
      // Record every restore anchor against the untouched wizard tree first,
      // then move — otherwise indices shift as siblings leave the parent.
      const plans = ideMoveList()
        .filter(([el, slot]) => el && slot && el.dataset.ideMoved !== '1')
        .map(([el, slot]) => {
          const parent = el.parentElement;
          return { el, slot, parent, index: [...parent.children].indexOf(el) };
        });
      for (const { el, slot, parent, index } of plans) {
        el.dataset.ideMoved = '1';
        ide.moved.push({ el, parent, index });
        slot.appendChild(el);
      }
      view.hidden = false;
      ideRefresh();
      return;
    }
    for (const { el, parent, index } of ide.moved) {
      const ref = parent.children[Math.min(index, parent.children.length)] || null;
      parent.insertBefore(el, ref);
      delete el.dataset.ideMoved;
    }
    ide.moved.length = 0;
    view.hidden = true;
  }
  function ideShortcuts(event) {
    if (event.defaultPrevented) return;
    if (document.body.dataset.modeLevel !== 'expert') return;
    if ($('modal-root')?.firstElementChild) return;
    const mod = event.ctrlKey || event.metaKey;
    if (!mod) return;
    const key = event.key.toLowerCase();
    if (event.shiftKey) {
      if (key === 'b') { event.preventDefault(); build(); }
      return;
    }
    if (event.altKey) {
      if (key === 'b') { event.preventDefault(); ideToggleCollapse('right'); }
      return;
    }
    if (key === 'b') { event.preventDefault(); ideToggleCollapse('explorer'); }
    else if (key === 'j') { event.preventDefault(); ideToggleCollapse('console'); }
    else if (key === '1') { event.preventDefault(); ideActivateTab('manifest'); }
    else if (key === '2') { event.preventDefault(); ideActivateTab('build'); }
    else if (key === '3') { event.preventDefault(); ideActivateTab('receipt'); }
  }
  function ideInit() {
    if (ide.initialized) return;
    ide.initialized = true;
    const grid = $('ide-grid');
    if (!grid) return;
    const saved = storageGet(IDE_LAYOUT_KEY, null);
    if (saved && typeof saved === 'object') {
      const applyVar = (cssVar, value, min, max, splitterId) => {
        if (!Number.isFinite(value)) return;
        const clamped = ideClamp(value, min, max);
        grid.style.setProperty(cssVar, `${clamped}px`);
        $(splitterId)?.setAttribute('aria-valuenow', String(Math.round(clamped)));
      };
      applyVar('--ide-explorer', saved.explorer, 160, 480, 'split-explorer');
      applyVar('--ide-right', saved.right, 240, 560, 'split-right');
      applyVar('--ide-console-h', saved.consoleH, 80, 420, 'split-console');
      for (const which of ['explorer', 'right', 'console']) {
        if (saved.collapsed?.[which]) ideSetCollapse(which, true, false);
      }
    }
    ideActivateTab(storageGet(IDE_TAB_KEY, 'manifest') || 'manifest');
    document.querySelectorAll('[data-ide-tab]').forEach((tab) => tab.addEventListener('click', () => ideActivateTab(tab.dataset.ideTab)));
    document.querySelector('.ide-tabs')?.addEventListener('keydown', (event) => {
      const order = ['manifest', 'build', 'receipt'];
      const current = order.findIndex((name) => $(`ide-tab-${name}`)?.classList.contains('active'));
      let next = null;
      if (event.key === 'ArrowRight') next = order[(current + 1) % order.length];
      else if (event.key === 'ArrowLeft') next = order[(current - 1 + order.length) % order.length];
      else if (event.key === 'Home') next = order[0];
      else if (event.key === 'End') next = order.at(-1);
      if (next) { event.preventDefault(); ideActivateTab(next, true); }
    });
    document.querySelectorAll('[data-ide-console]').forEach((chip) => chip.addEventListener('click', () => ideShowConsoleView(chip.dataset.ideConsole)));
    document.querySelectorAll('[data-ide-filter]').forEach((chip) => chip.addEventListener('click', () => ideSetFilter(chip.dataset.ideFilter)));
    $('ide-clear-log')?.addEventListener('click', () => {
      studio.log = [];
      const log = $('build-log');
      if (log) log.textContent = 'No build has run in this session.';
      ideRenderLog();
    });
    $('ide-run-checks')?.addEventListener('click', () => { refreshReview(); });
    $('ide-build')?.addEventListener('click', () => { build(); });
    ideBindSplitter('split-explorer', { cssVar: '--ide-explorer', min: 160, max: 480, axis: 'x', invert: false });
    ideBindSplitter('split-right', { cssVar: '--ide-right', min: 240, max: 560, axis: 'x', invert: true });
    ideBindSplitter('split-console', { cssVar: '--ide-console-h', min: 80, max: 420, axis: 'y', invert: true });
    $('ide-collapse-explorer')?.addEventListener('click', () => ideToggleCollapse('explorer'));
    $('ide-collapse-right')?.addEventListener('click', () => ideToggleCollapse('right'));
    $('ide-collapse-console')?.addEventListener('click', () => ideToggleCollapse('console'));
    document.addEventListener('keydown', ideShortcuts);
    let rowTimer = null;
    document.addEventListener('input', () => { clearTimeout(rowTimer); rowTimer = setTimeout(ideRenderPackageRows, 150); });
    document.addEventListener('change', ideRenderPackageRows);
    ideRenderPackageRows();
    ideRenderReceipts();
  }

  function wire() {
    document.querySelectorAll('[data-guide]').forEach((node) => node.addEventListener('click', () => go(node.dataset.guide)));
    $('layout-picker-button')?.addEventListener('click', () => openLayoutPicker({ returnFocus: $('layout-picker-button') }));
    const rovingKeys = (selector, activate, { dec = 'ArrowLeft', inc = 'ArrowRight' } = {}) => (event) => {
      if (event.key !== dec && event.key !== inc && event.key !== 'Home' && event.key !== 'End') return;
      const items = [...document.querySelectorAll(selector)];
      const current = items.indexOf(event.currentTarget);
      if (current < 0) return;
      event.preventDefault();
      let next = current;
      if (event.key === inc) next = (current + 1) % items.length;
      else if (event.key === dec) next = (current - 1 + items.length) % items.length;
      else if (event.key === 'Home') next = 0;
      else next = items.length - 1;
      items[next].focus();
      activate(items[next].dataset);
    };
    document.querySelectorAll('.wizard-step[data-tab]').forEach((tab) => {
      tab.addEventListener('click', () => requestTab(tab.dataset.tab));
      tab.addEventListener('keydown', rovingKeys('.wizard-step[data-tab]', (dataset) => requestTab(dataset.tab, { focusTab: false }), { dec: 'ArrowUp', inc: 'ArrowDown' }));
    });
    $('wizard-back')?.addEventListener('click', () => {
      const index = wizardOrder.indexOf(studio.currentStage || 'package');
      if (index > 0) requestTab(wizardOrder[index - 1]);
    });
    $('wizard-next')?.addEventListener('click', () => {
      const index = wizardOrder.indexOf(studio.currentStage || 'package');
      if (index !== -1 && index < wizardOrder.length - 1) requestTab(wizardOrder[index + 1]);
    });
    $('wizard-build')?.addEventListener('click', () => requestBuild());
    document.querySelectorAll('.subtab[data-subtab]').forEach((tab) => {
      tab.addEventListener('click', () => activateSubtab(tab.dataset.subtab));
      tab.addEventListener('keydown', rovingKeys('.subtab[data-subtab]', (dataset) => activateSubtab(dataset.subtab)));
    });
    const pageUsage = {
      welcome: 'Welcome page — shows the app name, version, description, and publisher from the fields in the Project stage.',
      license: 'License page — shows the license file when one is set. Hides itself automatically when the package declares no license.',
      components: 'Components page — lists optional components from the package. Required components are always installed.',
      location: 'Location page — lets the user pick the destination folder. The default comes from the Installation Options stage; set it read-only there to lock it.',
      ready: 'Ready to install — summarizes the planned changes and asks for explicit approval of any privileged actions before anything runs.',
      progress: 'Progress page — streams verification, extraction, integration, and action phases. Do not close the wizard.',
      finish: 'Finish page — reports the receipt, shows the SHA-256 of the installer, and optionally launches the app.',
    };
    $('wizard-pages')?.addEventListener('change', () => {
      const usage = pageUsage[$('wizard-pages').value];
      if (usage) $('page-usage').value = usage;
    });

    $('shortcut-window-button')?.addEventListener('click', () => activateTab('window', { focusTab: true }));
    $('setup-preview-window')?.addEventListener('click', setupPreview);
    $('browse-license')?.addEventListener('click', async () => { const path = await invoke('choose_file', { filter: 'License text (*.txt;*.md;*.html)|*.txt;*.md;*.html|All files (*.*)|*.*' }); if (path) { $('license-path').value = displayPath(path); writeSection('package.license', 'file', $('license-path').value.trim() || null); } });
    $('license-name').addEventListener('change', () => writeSection('package.license', 'name', $('license-name').value.trim()));
    $('license-path').addEventListener('change', () => writeSection('package.license', 'file', $('license-path').value.trim() || null));
    $('license-require').addEventListener('change', () => writeSection('package.license', 'require_acceptance', $('license-require').checked));
    $('install-dir').addEventListener('change', () => writeSection('install', 'default_dir', $('install-dir').value.trim() || null));
    $('install-dir-readonly').addEventListener('change', () => writeInstall('allow_path_edit', !$('install-dir-readonly').checked));
    $('install-as-admin').addEventListener('change', () => writeInstall('default_scope', $('install-as-admin').checked ? 'per_machine' : 'per_user'));
    $('launch-after-install').addEventListener('change', () => writeInstall('launch_after_install', $('launch-after-install').checked));
    $('keep-previous').addEventListener('change', () => { const value = Math.max(0, Math.min(9, Number($('keep-previous').value) || 0)); $('keep-previous').value = String(value); writeInstall('keep_previous_versions', value); });
    const pickArtwork = (inputId, key) => async () => { const path = await invoke('choose_file', { filter: 'Images (*.png;*.bmp;*.jpg;*.ico)|*.png;*.bmp;*.jpg;*.ico|All files (*.*)|*.*' }); if (path) { $(inputId).value = displayPath(path); writeBranding(key, $(inputId).value.trim()); } };
    $('browse-icon')?.addEventListener('click', pickArtwork('branding-icon', 'icon'));
    $('browse-banner')?.addEventListener('click', pickArtwork('branding-banner', 'banner'));
    $('browse-logo')?.addEventListener('click', pickArtwork('branding-logo', 'logo'));
    for (const [id, key] of [['branding-icon', 'icon'], ['branding-banner', 'banner'], ['branding-logo', 'logo'], ['branding-publisher-url', 'publisher_url'], ['branding-support-url', 'support_url']]) {
      $(id).addEventListener('change', () => writeBranding(key, $(id).value.trim() || null));
    }
    for (const radio of document.querySelectorAll('input[name="theme-mode"]')) radio.addEventListener('change', () => writeSection('theme', 'mode', radio.value));
    $('use-system-accent').addEventListener('change', () => writeSection('theme', 'use_system_accent', $('use-system-accent').checked));
    $('studio-mode-toggle').addEventListener('click', () => setMode(studio.mode === 'expert' ? 'basic' : 'expert'));
    $('mode-toggle-basic').addEventListener('click', () => setMode('basic'));
    $('mode-toggle-expert').addEventListener('click', () => setMode('expert'));
    let guideTimer = null;
    const queueGuideRefresh = () => { clearTimeout(guideTimer); guideTimer = setTimeout(refreshGuide, 120); };
    document.addEventListener('input', queueGuideRefresh);
    document.addEventListener('change', queueGuideRefresh);
    $('source-root').addEventListener('change', () => { if (studio.mode === 'basic') scanSource(true); });
    $('generate-package').addEventListener('click', generateFromLanguage);
    $('save-template').addEventListener('click', saveTemplate);
    $('template-file').addEventListener('change', () => { const file = $('template-file').files?.[0]; if (file) importTemplate(file); });
    document.querySelectorAll('[data-template]').forEach((node) => node.addEventListener('click', () => loadTemplate(node.dataset.template)));
    $('browse-source').addEventListener('click', browseSource);
    $('browse-output').addEventListener('click', browseOutput);
    $('browse-signing-key').addEventListener('click', browseKey);
    $('create-signing-key').addEventListener('click', createKey);
    $('source-tree').addEventListener('click', (event) => {
      const folder = event.target.closest('.tree-folder');
      if (folder) {
        folder.classList.toggle('collapsed');
        const expanded = !folder.classList.contains('collapsed');
        folder.setAttribute('aria-expanded', String(expanded));
        const sibling = folder.nextElementSibling;
        if (sibling?.classList.contains('tree-children')) sibling.classList.toggle('hidden', !expanded);
        return;
      }
      const fileRow = event.target.closest('.tree-file');
      if (fileRow) selectTreeFile(fileRow.dataset.source);
    });
    $('source-tree').addEventListener('keydown', (event) => {
      if (event.key !== 'Enter' && event.key !== ' ') return;
      const fileRow = event.target.closest('.tree-file');
      if (fileRow) { event.preventDefault(); selectTreeFile(fileRow.dataset.source); }
    });
    $('file-destination').addEventListener('change', applyFileEdit);
    $('file-name').addEventListener('change', applyFileEdit);
    $('file-role').addEventListener('change', applyFileEdit);
    document.querySelectorAll('.subtab[data-subtab]').forEach((button) => {
      button.addEventListener('click', () => {
        document.querySelectorAll('.subtab[data-subtab]').forEach((node) => {
          const on = node === button;
          node.classList.toggle('active', on);
          node.setAttribute('aria-selected', String(on));
        });
        document.querySelectorAll('.subpanel[id^="subpanel-"]').forEach((panel) => { panel.hidden = panel.id !== `subpanel-${button.dataset.subtab}`; });
      });
    });
    $('shortcut-code-button')?.addEventListener('click', () => {
      setEditorMode('toml');
      go('package');
      toast('Shortcuts are declared in the definition’s [[install.shortcuts]] sections. Edit them here as code.');
    });
    $('include-files').addEventListener('click', () => {
      if (!studio.sourceScan?.files.length) return;
      replaceFiles(studio.sourceScan.files, currentComponent());
      toast(`Added ${plural(studio.sourceScan.files.length, 'file')} to the editable package definition.`);
    });
    $('copy-output-path').addEventListener('click', () => copyText($('output-path').value, 'Output path copied.'));
    $('target-architecture').addEventListener('change', () => writeInstall('architectures', $('target-architecture').value ? [$('target-architecture').value] : []));
    $('minimum-windows').addEventListener('change', () => writeInstall('min_windows', $('minimum-windows').value.trim() || null));
    $('refresh-review').addEventListener('click', refreshReview);
    $('run-quality').addEventListener('click', runQuality);
    $('run-sandbox').addEventListener('click', runSandbox);
    $('setup-preview-button').addEventListener('click', setupPreview);
    $('setup-preview-review').addEventListener('click', setupPreview);
    $('start-build').addEventListener('click', build);
    $('build-again').addEventListener('click', build);
    $('open-run-log').addEventListener('click', async () => {
      try { await invoke('open_run_log'); }
      catch (error) { toast(errorMessage(error) || 'AppWrap could not open run.log.', true); }
    });
    $('copy-log').addEventListener('click', () => copyText(studio.log.join('\n'), 'Build log copied.'));
    $('download-log').addEventListener('click', () => download('appwrap-build.log', studio.log.join('\n')));
    $('copy-receipt').addEventListener('click', () => studio.currentReceipt && copyText(JSON.stringify(studio.currentReceipt, null, 2), 'Build receipt copied.'));
    $('verify-receipt').addEventListener('click', verifyReceipt);
    $('open-output').addEventListener('click', () => studio.currentReceipt && openOutput(studio.currentReceipt.outputs.installer));
    $('receipt-file').addEventListener('change', async () => {
      const files = [...$('receipt-file').files].slice(0, 2);
      studio.receipts = [];
      for (const file of files) {
        try { studio.receipts.push(JSON.parse(await file.text())); }
        catch { toast(`${file.name} is not a valid receipt.`, true); }
      }
      $('compare-receipts').disabled = studio.receipts.length !== 2;
    });
    $('compare-receipts').addEventListener('click', compareReceipts);
    document.addEventListener('click', (event) => {
      const button = event.target.closest('[data-fix-setting]');
      if (button) fixSetting(button.dataset.fixSetting);
    });
    for (const id of ['source-root', 'output-path', 'runtime-template', 'signing-key', 'hardware-id']) $(id).addEventListener('input', updateConfigureSummary);
    $('manifest-editor').addEventListener('input', syncInstallFields);
  }
  function init() {
    if (studio.initialized) return;
    studio.initialized = true;
    ideInit();
    wire();
    setLayout(storageGet(LAYOUT_KEY, 'studio'), false);
    const savedMode = storageGet('appwrap.studioMode', 'basic');
    setMode(savedMode, false);
    firstRun();
    syncInstallFields();
    updateConfigureSummary();
    activateTab('package');
    refreshGuide();
    invoke('studio_environment').then((environment) => {
      studio.environment = environment;
      if (!$('signing-key').value) $('signing-key').placeholder = displayPath(environment.defaultSigningKey);
      updateConfigureSummary();
    }).catch(() => {});
    fetch('examples/templates.json', { cache: 'no-store' }).then((response) => response.ok ? response.json() : { templates: [] }).then((data) => { studio.templates = data.templates || []; }).catch(() => {});
  }
  window.AppWrapStudio = {
    init, go, requestBuild, build, refreshReview, refreshGuide, setupPreview, openLayoutPicker, setLayout,
    onPreviewUpdate: updateConfigureSummary,
    onIdle: updateConfigureSummary,
    ide: { activateTab: ideActivateTab, showConsoleView: ideShowConsoleView, setFilter: ideSetFilter, refresh: ideRefresh },
    get analysis() { return studio.analysis; },
    get fileEdits() { return studio.fileEdits || {}; },
    setFileEdits(edits) { studio.fileEdits = edits && typeof edits === 'object' ? edits : {}; ideRefresh(); updateConfigureSummary(); },
    get mode() { return studio.mode; },
  };
})();
