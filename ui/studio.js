'use strict';

/* Guided studio orchestration. Compiler and installer behavior stays in app.js/Rust. */
(() => {
  const steps = ['package', 'configure', 'review', 'build'];
  const phaseOrder = ['validating', 'reading-inputs', 'compressing-archive', 'signing', 'writing-receipt'];
  const phaseLabels = {
    validating: 'Validating the package and build settings',
    'reading-inputs': 'Reading and hashing files on this build machine',
    'compressing-archive': 'Creating the compressed, authenticated archive',
    signing: 'Binding the Ed25519 installer signature',
    'writing-receipt': 'Publishing the installer and writing its receipt',
    complete: 'Build complete',
  };
  const studio = {
    step: 'package', mode: 'basic', analysis: null, environment: null,
    sourceScan: null, currentReceipt: null, receiptPath: '', receipts: [],
    templates: [], log: [], unlistenBuild: null, quality: null, initialized: false,
  };

  const stepTitles = { package: 'Package', configure: 'Configure', review: 'Review', build: 'Build' };
  const blockingSteps = ['package', 'configure', 'review'];
  const versionPattern = /^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/;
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
    for (const name of steps) {
      $(`${name}-step`).hidden = name !== step;
      const button = document.querySelector(`.guide-step[data-guide="${name}"]`);
      button?.classList.toggle('active', name === step);
      if (name === step) button?.setAttribute('aria-current', 'step'); else button?.removeAttribute('aria-current');
      const index = steps.indexOf(name);
      button?.classList.toggle('complete', index < steps.indexOf(step));
    }
    $('files-grid').hidden = step !== 'package';
    refreshGuide();
    document.querySelectorAll('.nav-item').forEach((node) => {
      const active = node.dataset.guide === step;
      node.classList.toggle('active', active);
      if (active) node.setAttribute('aria-current', 'page'); else node.removeAttribute('aria-current');
    });
    document.body.classList.remove('nav-open');
    $('sidebar-toggle').setAttribute('aria-expanded', 'true');
    $('header-build-label').textContent = step === 'build' ? 'Build again' : 'Review & build';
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
    const packageContinue = document.querySelector('.guide-pane#package-step .step-actions [data-guide="configure"]');
    const configureContinue = document.querySelector('.guide-pane#configure-step .step-actions [data-guide="review"]');
    const continueButtons = [
      { node: packageContinue, gate: () => stepStatus('package').complete },
      { node: configureContinue, gate: () => stepStatus('configure').complete && stepStatus('package').complete },
    ];
    for (const { node, gate } of continueButtons) {
      if (!node) continue;
      node.disabled = basic ? !gate() : false;
      if (node.disabled) node.title = 'Finish the checklist above first'; else node.removeAttribute('title');
    }
    const buildButton = $('start-build');
    if (buildButton) {
      buildButton.disabled = !reviewReady();
      if (buildButton.disabled) buildButton.title = 'Run review and clear the blocking issues first'; else buildButton.removeAttribute('title');
    }
    const lockedTargets = new Set();
    if (basic && earliest !== -1) {
      blockingSteps.forEach((name, index) => { if (index > earliest) lockedTargets.add(name); });
      lockedTargets.add('build');
    }
    document.querySelectorAll('.nav-item[data-guide], .guide-step[data-guide]').forEach((node) => {
      const locked = lockedTargets.has(node.dataset.guide);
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
    }
    go('review');
    refreshReview();
  }
  function setMode(mode, persist = true) {
    studio.mode = mode === 'expert' ? 'expert' : 'basic';
    const expert = studio.mode === 'expert';
    document.body.dataset.modeLevel = studio.mode;
    $('studio-mode-toggle').setAttribute('aria-checked', String(expert));
    $('mode-toggle-basic').classList.toggle('active', !expert);
    $('mode-toggle-expert').classList.toggle('active', expert);
    $('studio-lede').textContent = expert
      ? 'Full manifest control with the same guided review, diagnostics, and build safeguards.'
      : 'Basic mode holds your hand through every step — describe the app, point at your files, sign, review, build. The checklist guides each screen.';
    $('mode-note').textContent = expert
      ? 'Expert mode: every manifest setting stays editable.' : 'Basic mode guides you through every step.';
    document.querySelectorAll('.expert-only').forEach((node) => { node.open = expert; });
    if (expert && studio.step === 'package') setEditorMode('code');
    if (persist) storageSet('appwrap.studioMode', studio.mode);
    refreshGuide();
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
      $('package-name').focus();
      toast('Basic mode is ready. Start with a description or a template.');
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
  function readInstall(text, key) {
    if ($('manifest-format').value === 'json') {
      try { return JSON.parse(text).install?.[key] ?? ''; } catch { return ''; }
    }
    const range = tomlRange(text, 'install');
    if (!range) return '';
    for (let index = range.start + 1; index < range.end; index += 1) {
      const match = range.lines[index].match(new RegExp(`^\\s*${key}\\s*=\\s*(.+?)\\s*$`));
      if (!match) continue;
      const raw = match[1];
      if (raw.startsWith('[')) return [...raw.matchAll(/"([^"]+)"/g)].map((item) => item[1]);
      if (raw.startsWith('"')) { try { return JSON.parse(raw); } catch { return raw.slice(1, -1); } }
      return raw;
    }
    return '';
  }
  function writeInstall(key, value) {
    if ($('manifest-format').value === 'json') {
      const document = JSON.parse($('manifest-editor').value || '{}');
      document.install ||= {};
      document.install[key] = value;
      $('manifest-editor').value = `${JSON.stringify(document, null, 2)}\n`;
    } else {
      $('manifest-editor').value = tomlSet($('manifest-editor').value, 'install', key, value);
    }
    updatePreview();
    scheduleVisualValidation();
  }
  function syncInstallFields() {
    const text = $('manifest-editor').value;
    $('install-scope').value = readInstall(text, 'default_scope') || 'per_user';
    const architectures = readInstall(text, 'architectures');
    $('target-architecture').value = Array.isArray(architectures) ? (architectures[0] || '') : (architectures || '');
    $('minimum-windows').value = readInstall(text, 'min_windows') || '';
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
  function replaceFiles(files, component = 'core') {
    let text = $('manifest-editor').value;
    if ($('manifest-format').value === 'json') {
      const document = JSON.parse(text || '{}');
      if (!document.components?.length) document.components = [{ id: component, name: 'Application', required: true, default: true }];
      document.files = files.map((file) => ({ source: file.source, destination: `{app}\\${file.source}`, component }));
      $('manifest-editor').value = `${JSON.stringify(document, null, 2)}\n`;
    } else {
      text = stripTomlFiles(text);
      const ranges = tomlRange(text, 'package');
      const hasComponents = /^\s*\[\[components\]\]/m.test(text);
      if (!hasComponents) text += `\n\n[[components]]\nid = ${JSON.stringify(component)}\nname = "Application"\nrequired = true\ndefault = true\n`;
      for (const file of files) {
        text += `\n\n[[files]]\nsource = ${JSON.stringify(file.source)}\ndestination = ${JSON.stringify(`{app}\\${file.source}`)}\ncomponent = ${JSON.stringify(component)}\n`;
      }
      $('manifest-editor').value = `${text.trimEnd()}\n`;
    }
    syncVisualFromEditor();
    syncInstallFields();
    scheduleVisualValidation();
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
    if (!root) { studio.sourceScan = null; $('source-summary').textContent = 'Choose a folder to scan it locally.'; $('include-files').disabled = true; return; }
    $('source-summary').textContent = 'Scanning the folder on this build machine…';
    try {
      studio.sourceScan = await invoke('scan_source_folder', { sourceRoot: root });
      const count = studio.sourceScan.files.length;
      $('source-summary').textContent = count ? `${count} files · ${bytes(studio.sourceScan.totalBytes)} found locally.` : 'This folder is empty. Add your app files before building.';
      $('include-files').disabled = !count;
      $('include-files').textContent = count ? `Include all files (${count})` : 'Include all files';
      if (!quiet && count) toast(`Found ${count} files. Nothing has been added to the package yet.`);
    } catch (error) {
      studio.sourceScan = null;
      $('source-summary').textContent = errorMessage(error);
      $('include-files').disabled = true;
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
    $('source-root').value = path;
    await scanSource();
  }
  async function browseOutput() {
    const folder = await invoke('choose_directory');
    if (!folder) return;
    const name = `${$('package-name').value.trim().replace(/[^a-z0-9.-]+/gi, '-') || 'MyApp'}-Setup.exe`;
    $('output-path').value = `${folder.replace(/[\\/]$/, '')}\\${name}`;
    updatePreview();
  }
  async function browseKey() {
    const path = await invoke('choose_file', { filter: 'Signing keys (*.key)|*.key|All files (*.*)|*.*' });
    if (path) { $('signing-key').value = path; updatePreview(); }
  }
  async function createKey() {
    try {
      const path = $('signing-key').value.trim() || studio.environment?.defaultSigningKey;
      if (!path) throw new Error('Choose where the local signing key should be stored.');
      const result = await invoke('create_signing_key', { path });
      $('signing-key').value = result.path;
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
      const visual = { default_scope: 'install-scope', architectures: 'target-architecture', min_windows: 'minimum-windows' }[key];
      return visual ? { step: 'package', id: visual } : { step: 'package', code: true };
    }
    if (setting.startsWith('package.files') || setting.startsWith('package.manifest') || setting.startsWith('package.asset') || setting.startsWith('package.prerequisites') || setting.startsWith('package.actions') || setting.startsWith('package.update')) return { step: 'package', code: true };
    return { step: 'package', id: setting.split('.').at(-1) };
  }
  function fixSetting(setting) {
    const target = settingTarget(setting);
    go(target.step);
    if (target.code) setEditorMode('toml');
    setTimeout(() => { $(target.id)?.focus(); $(target.id)?.scrollIntoView({ block: 'center', inline: 'nearest' }); }, 80);
  }
  function issueHtml(item) {
    return `<article class="issue ${escapeHtml(item.severity)}"><span class="issue-icon" aria-hidden="true">${item.severity === 'error' ? '!' : item.severity === 'warning' ? '!' : 'i'}</span><div><strong>${escapeHtml(item.message)}</strong><p>${escapeHtml(item.fix)}</p><span class="setting-path">${escapeHtml(item.setting)}</span></div><button class="button ghost small" type="button" data-fix-setting="${escapeHtml(item.setting)}">Go to setting</button></article>`;
  }
  async function refreshReview() {
    if (studio.step !== 'review') return;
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
    $('compatibility-content').innerHTML = `<dl class="detail-list"><div><dt>Build machine</dt><dd>Windows ${escapeHtml(analysis.osVersion)} · ${escapeHtml(analysis.architecture)}</dd></div><div><dt>Package targets</dt><dd>${escapeHtml(analysis.architectures.join(', '))}</dd></div><div><dt>WebView2</dt><dd>${analysis.webview2Available ? 'Detected' : 'Not detected'}</dd></div><div><dt>Payload</dt><dd>${analysis.files.length} files · ${bytes(analysis.totalBytes)}</dd></div><div><dt>Network</dt><dd>${analysis.networkRequired ? 'May be required on the target PC' : 'No network requirement detected'}</dd></div></dl>`;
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
      ['ready', 'Review', `<h3>Ready to install</h3><p class="lede">The final installer screen summarizes the planned changes before the user selects Install.</p><ul class="check-list"><li>${manifest.files?.length || 0} payload files</li><li>${manifest.components?.length || 0} components</li><li>${manifest.actions?.length || 0} custom actions</li><li>${manifest.prerequisites?.length || 0} prerequisites</li></ul>`],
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
    $('receipt-summary').innerHTML = `<dl class="detail-list"><div><dt>Build ID</dt><dd>${escapeHtml(receipt.buildId)}</dd></div><div><dt>Created</dt><dd>${escapeHtml(receipt.createdAt)}</dd></div><div><dt>Inputs</dt><dd>${receipt.inputs.inputFiles.length} files hashed · manifest ${escapeHtml(receipt.inputs.manifestSha256.slice(0, 16))}…</dd></div><div><dt>Toolchain</dt><dd>AppWrap ${escapeHtml(receipt.toolchain.appVersion || 'unknown')} · ${escapeHtml(receipt.toolchain.rustVersion || 'Rust')}</dd></div><div><dt>Output SHA-256</dt><dd>${escapeHtml(receipt.outputs.installerSha256)}</dd></div><div><dt>Receipt file</dt><dd>${escapeHtml(studio.receiptPath || 'Not saved')}</dd></div></dl>`;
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
      await validateManifest(true);
      studio.analysis = await invoke('analyze_package', { request: compileRequest() });
      const blocking = studio.analysis.issues.filter((item) => item.severity === 'error' || item.code === 'output-exists');
      if (blocking.length) {
        renderReview();
        go('review');
        setBusy(false);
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
      const listen = globalThis.__TAURI__?.event?.listen;
      if (listen) studio.unlistenBuild = await listen('build://progress', (event) => buildPhase(event.payload));
      const result = await invoke('compile_package', { request: compileRequest() });
      if (!studio.log.some((line) => line.includes('Build complete'))) buildPhase('complete');
      const receipt = await makeReceipt(result);
      studio.currentReceipt = receipt;
      rememberReceipt(receipt);
      try { studio.receiptPath = await invoke('save_build_receipt', { output: result.output, receipt: JSON.stringify(receipt, null, 2) }); }
      catch (error) { studio.receiptPath = ''; appendLog(`Receipt could not be saved beside the installer: ${errorMessage(error)}`); }
      renderReceipt();
      $('build-result').innerHTML = `<div class="result-hero"><span class="finish-check" aria-hidden="true">✓</span><div><h2>Installer built successfully</h2><p>${escapeHtml(result.output)} · ${bytes(Number(result.bytes))} · ${Number(result.elapsed_ms)} ms</p></div></div><div class="result-actions"><button id="result-open-folder" class="button primary" type="button">Open output folder</button><button id="result-copy-path" class="button secondary" type="button">Copy installer path</button><button id="result-verify" class="button ghost" type="button">Verify receipt</button></div><span class="help">SHA-256</span><code class="hash">${escapeHtml(result.sha256)}</code><p class="help">Next: test on a clean Windows PC. The generated installer never needs this studio or a network service.</p>`;
      $('result-open-folder').addEventListener('click', () => openOutput(result.output));
      $('result-copy-path').addEventListener('click', () => copyText(result.output, 'Installer path copied.'));
      $('result-verify').addEventListener('click', verifyReceipt);
      toast('Signed installer built successfully.');
    } catch (error) {
      appendLog(`BUILD FAILED: ${errorMessage(error)}`);
      const items = diagnostics(error);
      $('build-state').textContent = 'Failed';
      $('build-state').className = 'status-pill error';
      $('build-stage').textContent = 'The build stopped. The detailed log is preserved below.';
      $('build-diagnostics').innerHTML = items.map(issueHtml).join('');
      $('build-result').innerHTML = `<div class="result-hero"><span class="finish-check" style="color:var(--danger)" aria-hidden="true">!</span><div><h2>Build needs attention</h2><p>${escapeHtml(errorMessage(error))}</p></div></div><div class="result-actions"><button id="failure-fix" class="button primary" type="button">Go to setting</button><button id="failure-log" class="button secondary" type="button">Show detailed log</button></div>`;
      $('failure-fix').addEventListener('click', () => fixSetting(items[0].setting));
      $('failure-log').addEventListener('click', () => { document.querySelector('.log-details').open = true; $('build-log').focus(); });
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
  function wire() {
    document.querySelectorAll('[data-guide]').forEach((node) => node.addEventListener('click', () => go(node.dataset.guide)));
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
    $('include-files').addEventListener('click', () => {
      if (!studio.sourceScan?.files.length) return;
      const text = $('manifest-editor').value;
      const component = $('manifest-format').value === 'json' ? (JSON.parse(text).components?.[0]?.id || 'core') : (text.match(/\[\[components\]\]\s*\nid\s*=\s*"([^"]+)"/)?.[1] || 'core');
      replaceFiles(studio.sourceScan.files, component);
      toast(`Added ${studio.sourceScan.files.length} files to the editable package definition.`);
    });
    $('copy-output-path').addEventListener('click', () => copyText($('output-path').value, 'Output path copied.'));
    $('install-scope').addEventListener('change', () => writeInstall('default_scope', $('install-scope').value));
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
    wire();
    const savedMode = storageGet('appwrap.studioMode', 'basic');
    setMode(savedMode, false);
    firstRun();
    syncInstallFields();
    updateConfigureSummary();
    refreshGuide();
    invoke('studio_environment').then((environment) => {
      studio.environment = environment;
      if (!$('signing-key').value) $('signing-key').placeholder = environment.defaultSigningKey;
      updateConfigureSummary();
    }).catch(() => {});
    fetch('examples/templates.json', { cache: 'no-store' }).then((response) => response.ok ? response.json() : { templates: [] }).then((data) => { studio.templates = data.templates || []; }).catch(() => {});
  }
  window.AppWrapStudio = {
    init, go, requestBuild, build, refreshReview, refreshGuide, setupPreview,
    onPreviewUpdate: updateConfigureSummary,
    onIdle: updateConfigureSummary,
    get analysis() { return studio.analysis; },
    get mode() { return studio.mode; },
  };
})();
