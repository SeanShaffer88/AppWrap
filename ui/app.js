'use strict';

const $ = (id) => document.getElementById(id);
const state = {
  mode: 'compiler', package: null, request: null, manifest: null,
  step: 'welcome', busy: false, verbose: false, lastHealth: null,
  currentLanguage: 'en-US', currentTheme: 'classic', translations: {}, studioStep: 'package',
  fileBodies: {}, virtualPreview: null, installStart: 0,
  ribbon: null, ribbonSimulation: false,
};

const clone = (value) => JSON.parse(JSON.stringify(value));
const shortcutChoiceKey = (shortcut) => `${shortcut.location}:${shortcut.name}`;
const escapeHtml = (value) => String(value ?? '').replace(/[&<>"']/g, (character) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[character]));
const bytes = (value = 0) => value >= 1073741824 ? `${(value / 1073741824).toFixed(2)} GiB` : value >= 1048576 ? `${(value / 1048576).toFixed(2)} MiB` : value >= 1024 ? `${(value / 1024).toFixed(1)} KiB` : `${value} B`;
const formatDuration = (seconds) => seconds < 60 ? `${Math.floor(seconds)} s` : `${Math.floor(seconds / 60)} m ${Math.floor(seconds % 60)} s`;
const plural = (count, one, many = `${one}s`) => `${count} ${count === 1 ? one : many}`;

function toast(message, error = false) {
  const node = $('toast');
  node.textContent = message;
  node.classList.toggle('error', error);
  node.hidden = false;
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => { node.hidden = true; }, error ? 9000 : 4500);
}

async function invoke(command, args = {}) {
  if (!globalThis.__TAURI__?.core?.invoke) throw new Error('The desktop runtime is not connected. Launch AppWrap from its Windows executable.');
  return globalThis.__TAURI__.core.invoke(command, args);
}

function t(key, fallback = key) {
  return state.translations[state.currentLanguage]?.[key] || state.translations['en-US']?.[key] || fallback;
}

async function setLanguage(language) {
  state.currentLanguage = language;
  document.documentElement.lang = language;
  try {
    const response = await fetch(`locales/${language}.json`, { cache: 'no-store' });
    state.translations[language] = response.ok ? await response.json() : {};
  } catch { state.translations[language] = {}; }
  document.querySelectorAll('[data-i18n]').forEach((node) => { node.textContent = t(node.dataset.i18n, node.textContent); });
}

const themeTokens = {
  surface: '--surface', surface_raised: '--surface-raised', surface_sunken: '--surface-sunken',
  text: '--text', text_muted: '--text-muted', border: '--border', accent: '--accent',
  accent_text: '--accent-text', success: '--success', warning: '--warning', danger: '--danger',
};

function resetBuiltInAppearance() {
  document.getElementById('custom-theme-style')?.remove();
  state.currentTheme = 'classic';
  const root = document.documentElement;
  root.dataset.theme = 'classic';
  for (const token of Object.values(themeTokens)) root.style.removeProperty(token);
  root.style.removeProperty('--system-accent');
  window.AppWrapTheme?.setMode('system');
}

function setTheme() {
  resetBuiltInAppearance();
  try { localStorage.removeItem('appwrap.theme'); } catch { /* storage is optional */ }
}

function applyCustomTheme(theme) {
  const tokens = theme.tokens || theme;
  for (const key of Object.keys(themeTokens)) {
    const value = tokens[key];
    if (typeof value !== 'string' || !/^(#[0-9a-f]{3,8}|[a-z]{3,30})$/i.test(value)) throw new Error(`Invalid color token: ${key}`);
  }
  resetBuiltInAppearance();
  const root = document.documentElement;
  for (const [key, name] of Object.entries(themeTokens)) root.style.setProperty(name, tokens[key]);
  root.dataset.theme = 'custom-json';
  window.AppWrapTheme?.setMode(theme.mode === 'dark' ? 'dark' : 'light');
  state.currentTheme = theme.name || 'custom';
  try { localStorage.setItem('appwrap.theme', JSON.stringify(theme)); } catch { /* storage is optional */ }
}

function restoreTheme() {
  try {
    const saved = localStorage.getItem('appwrap.theme');
    if (!saved) return setTheme();
    if (saved.startsWith('{')) { applyCustomTheme(JSON.parse(saved)); return; }
    setTheme();
  } catch { setTheme(); }
}

async function applySystemAppearance() {
  try {
    const appearance = await invoke('system_appearance');
    // Never replace a custom JSON accent or use a system color as the
    // foreground, action-button fill, or keyboard-focus indicator.
    if (/^#[0-9a-f]{6}$/i.test(appearance.accent || '')) {
      document.documentElement.style.setProperty('--system-accent', appearance.accent);
    }
  } catch { /* compiler mode tolerates browsers */ }
}

function setBusy(busy, label) {
  state.busy = busy;
  $('output-build-button')?.toggleAttribute('data-building', busy);
  document.querySelectorAll('button, input, select, textarea, .theme-file-button').forEach((node) => { node.disabled = busy; });
  if (busy) { $('compiler-status').textContent = label || 'Working…'; $('compiler-status').classList.remove('good'); }
  else if (state.mode === 'compiler') window.AppWrapProject?.renderStatus();
  if (!busy && state.mode === 'compiler') window.AppWrapStudio?.onIdle?.();
}

function editorManifest() {
  const format = $('manifest-format').value;
  const text = $('manifest-editor').value;
  const result = invoke('validate_manifest', { manifestText: text, format });
  return { format, text, result };
}

function tomlSectionRange(text, section) {
  const lines = text.split(/\r?\n/);
  const start = lines.findIndex((line) => line.trim() === `[${section}]`);
  if (start < 0) return null;
  let end = start + 1;
  while (end < lines.length && !/^\s*\[/.test(lines[end])) end += 1;
  return { lines, start, end };
}

function parseTomlString(raw) {
  const value = raw.trim();
  if (value.startsWith('"') && value.endsWith('"')) {
    try { return JSON.parse(value); } catch { return value.slice(1, -1); }
  }
  if (value.startsWith("'") && value.endsWith("'")) return value.slice(1, -1);
  return value;
}

function readPackageField(text, key) {
  if ($('manifest-format').value === 'json') {
    try { return JSON.parse(text).package?.[key] ?? ''; } catch { return ''; }
  }
  const range = tomlSectionRange(text, 'package');
  if (!range) return '';
  for (let index = range.start + 1; index < range.end; index += 1) {
    const match = range.lines[index].match(new RegExp(`^\\s*${key}\\s*=\\s*(.+?)\\s*$`));
    if (match) return parseTomlString(match[1]);
  }
  return '';
}

function writePackageField(text, key, value) {
  if ($('manifest-format').value === 'json') {
    const document = JSON.parse(text || '{}');
    document.package ||= {};
    document.package[key] = value;
    return `${JSON.stringify(document, null, 2)}\n`;
  }
  const range = tomlSectionRange(text, 'package');
  const line = `${key} = ${JSON.stringify(value)}`;
  if (!range) {
    const separator = text.trim() ? '\n\n' : '';
    return `${text.trimEnd()}${separator}[package]\n${line}\n`;
  }
  const pattern = new RegExp(`^\\s*${key}\\s*=.*$`);
  for (let index = range.start + 1; index < range.end; index += 1) {
    if (pattern.test(range.lines[index])) {
      range.lines[index] = line;
      return range.lines.join('\n');
    }
  }
  range.lines.splice(range.end, 0, line);
  return range.lines.join('\n');
}

function syncVisualFromEditor() {
  const text = $('manifest-editor').value;
  $('package-name').value = readPackageField(text, 'name');
  $('package-version').value = readPackageField(text, 'version');
  $('package-description').value = readPackageField(text, 'description');
  $('package-publisher').value = readPackageField(text, 'publisher');
  $('package-copyright').value = readPackageField(text, 'copyright');
  $('package-homepage').value = readPackageField(text, 'homepage');
  $('package-id').value = readPackageField(text, 'id');
  updatePreview();
}

function syncEditorFromVisual() {
  if ($('visual-panel').hidden) return;
  let text = $('manifest-editor').value;
  for (const [key, id] of [['id', 'package-id'], ['name', 'package-name'], ['version', 'package-version'], ['description', 'package-description'], ['publisher', 'package-publisher'], ['copyright', 'package-copyright'], ['homepage', 'package-homepage']]) {
    text = writePackageField(text, key, $(id).value);
  }
  $('manifest-editor').value = text;
  updatePreview();
}

function setEditorMode(mode) {
  const visual = mode === 'visual';
  $('visual-tab').classList.toggle('active', visual);
  $('toml-tab').classList.toggle('active', !visual);
  $('visual-tab').setAttribute('aria-selected', String(visual));
  $('toml-tab').setAttribute('aria-selected', String(!visual));
  $('visual-panel').hidden = !visual;
  $('toml-panel').hidden = visual;
  $('editor-state').textContent = visual ? 'Visual setup' : 'TOML manifest';
  if (visual) syncVisualFromEditor();
  else window.AppWrapStudio?.onPreviewUpdate?.();
}

function updatePreview() {
  const name = $('package-name').value.trim() || 'MyApp';
  const version = $('package-version').value.trim() || '1.0.0';
  const description = $('package-description').value.trim() || 'A modern desktop application';
  const publisher = $('package-publisher').value.trim() || 'Acme Software';
  const id = $('package-id').value.trim() || name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'myapp';
  const output = $('output-path').value.trim() || `C:\\Dist\\${name}-Setup.exe`;
  const chromeProject = $('chrome-project');
  if (chromeProject) chromeProject.textContent = name;
  const setupName = $('output-setup-name');
  if (setupName) { setupName.textContent = output.split(/[\\/]/).pop() || output; setupName.parentElement.title = output; }
  $('preview-name').textContent = name;
  $('preview-version').textContent = `v${version}`;
  $('preview-description').textContent = description;
  $('preview-publisher').textContent = `by ${publisher}`;
  $('preview-output').textContent = output.split(/[\\/]/).pop() || output;
  $('preview-output').title = output;
  $('preview-location').textContent = `${$('install-as-admin')?.checked ? 'All users' : 'Current user'}/Programs/${id}`;
  $('preview-hardware').textContent = $('hardware-id').value.trim() || 'Not enabled';
  $('preview-signing').textContent = $('signing-key').value.trim() ? 'Local signing key selected' : 'Key required';
  $('description-count').textContent = `${$('package-description').value.length}/200`;
  window.AppWrapStudio?.onPreviewUpdate?.();
}

function markUnsaved() {
  window.AppWrapProject?.markDirty();
  updatePreview();
}

let manifestValidationTimer;
let manifestValidationGeneration = 0;
let pendingManifestValidation = null;
let paintedManifestInput = null;
function invalidateManifestValidation() {
  clearTimeout(manifestValidationTimer);
  ++manifestValidationGeneration;
  pendingManifestValidation = null;
  paintedManifestInput = null;
  // The file-editing controls still use the last parsed manifest as a cache
  // while an edit is debounced. It is not current validation evidence.
  state.virtualPreview = null;
  renderPreview();
  $('recommendations').innerHTML = '<p class="empty-state">Validate the current package definition to review recommendations.</p>';
  if ($('validation-result').dataset) delete $('validation-result').dataset.unifiedFeedback;
  $('validation-result').className = 'validation-result';
  $('validation-result').textContent = 'Validation pending';
  $('preview-validation').className = 'validation-banner dry-run';
  $('preview-validation').textContent = 'Package definition changed. Validate again to review the current files.';
}
function scheduleManifestValidation(delay) {
  invalidateManifestValidation();
  markUnsaved();
  window.AppWrapStudio?.refreshGuide?.();
  manifestValidationTimer = setTimeout(() => validateManifest(true).catch(() => {}), delay);
}
function scheduleVisualValidation() { scheduleManifestValidation(500); }
function wireManifestValidation() {
  const changed = () => {
    scheduleManifestValidation(700);
    syncVisualFromEditor();
  };
  $('manifest-editor').addEventListener('input', changed);
  $('manifest-format').addEventListener('change', changed);
}
function setValidatedManifestPreview(manifest) {
  paintedManifestInput = { text: $('manifest-editor').value, format: $('manifest-format').value };
  state.manifest = manifest;
  state.fileBodies = {};
  state.virtualPreview = buildVirtualPreview(manifest);
  renderPreview();
  if ($('validation-result').dataset) delete $('validation-result').dataset.unifiedFeedback;
  $('validation-result').className = 'validation-result';
  $('validation-result').textContent = `${manifest.package.name} ${manifest.package.version} · ${plural(manifest.files.length, 'file')} · ${plural(manifest.components.length, 'component')} · ${plural(manifest.actions.length, 'action')}`;
  $('preview-validation').className = 'validation-banner';
  $('preview-validation').innerHTML = '<span class="note-check" aria-hidden="true">✓</span><span><strong>Package definition is valid</strong><small>Structure checks passed. Files &amp; signing are verified before building.</small></span>';
}
function manifestValidationCurrent(request) {
  return request.generation === manifestValidationGeneration
    && $('manifest-editor').value === request.text && $('manifest-format').value === request.format;
}
function supersededManifestValidation() {
  return new Error('The package definition changed during validation. Review again.');
}

async function validateManifest(quiet = false, explicit = !quiet) {
  const text = $('manifest-editor').value;
  const format = $('manifest-format').value;
  clearTimeout(manifestValidationTimer);
  // A programmatic document change may not have dispatched an input event.
  if (paintedManifestInput && (paintedManifestInput.text !== text || paintedManifestInput.format !== format)) {
    invalidateManifestValidation();
    window.AppWrapStudio?.refreshGuide?.();
  }
  // The manual Validate/Build path and the debounced editor path can overlap.
  // Share identical in-flight input, otherwise only the newest exact snapshot
  // may update the validated manifest, preview, recommendations or banner.
  let request = pendingManifestValidation;
  if (!request || request.text !== text || request.format !== format || !manifestValidationCurrent(request)) {
    request = { text, format, explicit, generation: ++manifestValidationGeneration };
    pendingManifestValidation = request;
    request.promise = validateManifestSnapshot(request);
  } else if (explicit) { request.explicit = true; }
  try {
    const manifest = await request.promise;
    if (!manifestValidationCurrent(request)) throw supersededManifestValidation();
    if (!quiet) toast('Manifest validated.');
    return manifest;
  } finally {
    if (pendingManifestValidation === request) pendingManifestValidation = null;
  }
}

async function validateManifestSnapshot(request) {
  const current = () => manifestValidationCurrent(request);
  try {
    const manifest = await invoke('validate_manifest', { manifestText: request.text, format: request.format });
    if (!current()) throw supersededManifestValidation();
    setValidatedManifestPreview(manifest);
    await renderRecommendations(request.text, request.format, current);
    if (!current()) throw supersededManifestValidation();
    window.AppWrapStudio?.refreshGuide?.();
    return manifest;
  } catch (error) {
    if (!current()) throw supersededManifestValidation();
    state.manifest = null;
    state.fileBodies = {};
    paintedManifestInput = null;
    state.virtualPreview = null;
    renderPreview();
    $('recommendations').innerHTML = '<p class="empty-state">Validate the package definition to review recommendations.</p>';
    const feedback = window.AppWrapUnified?.validationFeedback?.(errorMessage(error), request.explicit);
    const result = $('validation-result');
    if (result.dataset) {
      if (feedback) result.dataset.unifiedFeedback = feedback.showInline ? 'visible' : 'hidden';
      else delete result.dataset.unifiedFeedback;
    }
    result.className = feedback?.incomplete ? 'validation-result' : 'validation-result error';
    result.textContent = feedback?.message || errorMessage(error);
    $('preview-validation').className = feedback?.incomplete ? 'validation-banner dry-run' : 'validation-banner invalid';
    $('preview-validation').innerHTML = feedback?.incomplete
      ? '<span>Complete the package details to validate the definition.</span>'
      : '<span class="note-check" aria-hidden="true">!</span><span><strong>Configuration needs attention</strong><small>Review the package definition.</small></span>';
    $('compiler-status').textContent = feedback?.incomplete ? 'Complete package details' : 'Changes need review';
    window.AppWrapStudio?.refreshGuide?.();
    throw feedback ? new Error(feedback.message) : error;
  }
}

function componentDependencyClosure(manifest, ids) {
  const byId = new Map((manifest.components || []).map((component) => [component.id, component]));
  const selected = new Set(ids);
  // Set iteration visits newly added dependencies; cycles terminate at an
  // already selected ID. Conditions remain the Rust planner's responsibility.
  for (const id of selected) {
    for (const dependency of byId.get(id)?.depends_on || []) selected.add(dependency);
  }
  return selected;
}
function requiredComponentRoots(manifest) {
  return (manifest.components || []).filter((component) => component.required).map((component) => component.id);
}
function requiredComponentIds(manifest) {
  return componentDependencyClosure(manifest, requiredComponentRoots(manifest));
}
// Setup requests carry the author's selected roots, not their implicit
// dependencies. The Rust planner alone evaluates target conditions before
// expanding those roots. Required dependencies stay locked in the display.
function defaultInstallComponentRoots(manifest) {
  return (manifest.components || []).filter((component) => component.required || component.default).map((component) => component.id);
}
// Studio's declaration preview still projects the whole default closure.
function defaultComponentIds(manifest) {
  return [...componentDependencyClosure(manifest, defaultInstallComponentRoots(manifest))];
}
function selectedComponentIds(manifest = state.manifest, roots = state.request.components) {
  return componentDependencyClosure(manifest, roots);
}
function scopeValue(value) { return value === 'per_machine' ? 'per_machine' : 'per_user'; }
function defaultInstallDirectory(manifest, scope) {
  const fallback = scope === 'per_machine' ? 'C:\\Program Files\\{app.id}' : '{localappdata}\\Programs\\{app.id}';
  // {localappdata}/{programfiles}/{programdata}/{app.id} are expanded by the runtime when the install resolves its paths.
  return (manifest.install?.default_dir || fallback).replaceAll('{app.id}', manifest.package.id);
}
function finishActions() {
  const configured = state.manifest.install.finish || state.manifest.finish || [];
  return configured.map((action, index) => ({ action, index }));
}

// Studio has a validated declaration, not a target-machine evaluation context.
// Preview the declared defaults, without pretending to resolve Windows
// compatibility conditions or actually inspect the destination.
function buildVirtualPreview(manifest) {
  const selected = new Set(defaultComponentIds(manifest));
  const directory = defaultInstallDirectory(manifest, scopeValue(manifest.install?.default_scope))
    .replaceAll('{version}', manifest.package.version).replaceAll('/', '\\');
  const roots = [
    { token: '{app}', label: `Application folder — ${directory}`, path: directory },
    { token: '{localappdata}', label: 'Local application data — {localappdata}', path: '{localappdata}' },
    { token: '{programdata}', label: 'Shared application data — {programdata}', path: '{programdata}' },
  ].map(root => ({ ...root, directories: new Map(), files: [] }));
  const preview = { roots, components: [...selected], unresolved: [] };
  for (const file of manifest.files || []) {
    // PackageFile.component is singular. An absent component is common
    // payload and remains visible even when no optional component is chosen.
    if (file.component != null && !selected.has(file.component)) continue;
    const normalized = file.destination.replaceAll('/', '\\');
    // The compiler's archive path accepts an explicit token followed by a
    // separator, or a bare single leaf. Manifest structure validation alone
    // accepts some other shapes; show those as unresolved instead of
    // manufacturing a path or silently normalizing the author's declaration.
    const explicitRoot = roots.find(root => normalized.startsWith(`${root.token}\\`));
    const relative = explicitRoot ? normalized.slice(explicitRoot.token.length + 1) : normalized;
    if (!relative || (!explicitRoot && (normalized.startsWith('{') || normalized.includes('\\')))) {
      preview.unresolved.push(file.destination);
      continue;
    }
    const root = explicitRoot || roots[0];
    const parts = relative.split('\\');
    let prefix = '';
    for (const name of parts.slice(0, -1)) {
      prefix = prefix ? `${prefix}\\${name}` : name;
      root.directories.set(prefix, { name, relative: prefix, depth: prefix.split('\\').length });
    }
    root.files.push({
      name: parts.at(-1), relative, depth: parts.length,
      component: file.component ?? null, size: file.size ?? null,
    });
  }
  return preview;
}

function renderPreview() {
  const preview = state.virtualPreview;
  if (!preview) { $('preview-tree').innerHTML = '<div class="empty-state">Validate a manifest to preview its virtual filesystem.</div>'; $('preview-summary').textContent = ''; return; }
  const rows = [];
  let fileCount = 0;
  let folderCount = 0;
  for (const root of preview.roots) {
    if (!root.files.length) continue;
    rows.push(`<li role="treeitem" aria-level="1"><div class="tree-row"><span class="tree-icon" aria-hidden="true">▸</span><span class="tree-label" title="${escapeHtml(root.label)}">${escapeHtml(root.label)}</span></div></li>`);
    const items = [
      ...[...root.directories.values()].map(item => ({ ...item, kind: 'directory' })),
      ...root.files.map(item => ({ ...item, kind: 'file' })),
    ].sort((a, b) => a.relative.localeCompare(b.relative));
    for (const item of items) {
      const path = `${root.path}\\${item.relative}`;
      rows.push(`<li role="treeitem" aria-level="${item.depth + 1}"><div class="tree-row" style="--depth:${item.depth}"><span class="tree-icon" aria-hidden="true">${item.kind === 'directory' ? '▸' : '·'}</span><span class="tree-label" title="${escapeHtml(path)}">${escapeHtml(item.name)}</span>${item.size != null ? `<span class="tree-size">${bytes(item.size)}</span>` : ''}</div></li>`);
    }
    fileCount += root.files.length;
    folderCount += root.directories.size;
  }
  for (const destination of preview.unresolved) {
    rows.push(`<li role="treeitem" aria-level="1"><div class="tree-row"><span class="tree-icon" aria-hidden="true">!</span><span class="tree-label" title="${escapeHtml(destination)}">Unresolved compiler destination: ${escapeHtml(destination)}</span></div></li>`);
  }
  $('preview-tree').innerHTML = `<ul role="group">${rows.join('') || '<li class="empty-state">No files in the declared default selection.</li>'}</ul>`;
  $('preview-summary').textContent = `${plural(fileCount, 'file')} · ${plural(folderCount, 'folder')}${preview.unresolved.length ? ` · ${plural(preview.unresolved.length, 'unresolved destination')}` : ''}`;
}

async function renderRecommendations(text, format, current) {
  const node = $('recommendations');
  node.innerHTML = '<p class="muted">Analyzing locally…</p>';
  try {
    const recommendations = await invoke('recommendations', { manifestText: text, format });
    if (!current()) return;
    if (!recommendations.length) { node.innerHTML = '<p class="muted">No optional components are available to recommend.</p>'; return; }
    node.innerHTML = recommendations.map((recommendation) => `<article class="recommendation"><div class="recommendation-heading"><span>${escapeHtml(recommendation.name || recommendation.component_id)}</span><span class="score">${Math.round((recommendation.score || 0) * 100)}%</span></div><p class="help">${escapeHtml(recommendation.summary || recommendation.explanation || '')}</p><ul>${(recommendation.reasons || []).map((reason) => `<li>${escapeHtml(reason)}</li>`).join('')}</ul></article>`).join('');
  } catch (error) { if (current()) node.innerHTML = `<p class="empty-state">${escapeHtml(errorMessage(error))}</p>`; }
}

function errorMessage(error) { return typeof error === 'string' ? error : error?.message || String(error); }

function compileRequest() {
  const {manifest, build} = window.AppWrapProject.captureBuildInputs();
  // Overwrite authorization belongs to this run, not to the saved project.
  return Object.freeze({
    manifestText: manifest.text,
    format: manifest.format,
    sourceRoot: build.sourceRoot,
    output: build.outputPath,
    runtimeTemplate: build.runtimeTemplate,
    signingKey: build.signingKey,
    keyId: build.keyId || 'release',
    hardwareId: build.hardwareId || null,
    detectWizardIcon: build.detectWizardIcon,
    overwrite: $('overwrite-output').checked,
  });
}

async function buildInstaller() {
  if (window.AppWrapStudio?.build) return window.AppWrapStudio.build();
  toast('Open Review to check the package before building.', true);
}

async function loadFile(id) {
  const input = $(id);
  const file = input.files?.[0];
  if (!file) return null;
  if (file.size > 4 * 1024 * 1024) throw new Error('Manifest and theme JSON files must be 4 MiB or smaller.');
  return { name: file.name, text: await file.text() };
}

// Native startup begins hidden. Prepare the correct native bounds, let DOM
// style/layout reflect the selected mode, then reveal once. A hidden WebView
// may throttle animation frames, so use a bounded timer as the alternative.
let startupPresented = false;
async function presentStartup(route) {
  if (!globalThis.__TAURI__?.core?.invoke) { startupPresented = true; return; }
  await invoke('prepare_startup_window', { route });
  await new Promise(resolve => {
    let frame;
    const timer = setTimeout(() => { if (frame != null) cancelAnimationFrame(frame); resolve(); }, 80);
    frame = requestAnimationFrame(() => { clearTimeout(timer); resolve(); });
  });
  void document.body.offsetHeight;
  await invoke('reveal_startup_window', { route });
  startupPresented = true;
}

async function showCompiler() {
  restoreTheme();
  await applySystemAppearance();
  document.body.dataset.mode = 'compiler';
  $('compiler-view').hidden = false;
  $('installer-view').hidden = true;
  /* mode label is part of the status bar caption now */
  state.mode = 'compiler';
  state.manifest = state.manifest || { files: [], components: [], actions: [] };
  if (!$('manifest-editor').value.trim()) {
    $('manifest-format').value = 'json';
    $('manifest-editor').value = JSON.stringify({ schema_version: 1, package: {
      id: '', name: '', version: '', publisher: '', description: ''
    }, install: { default_scope: 'per_user', launch_after_install: false }, files: [], components: [] }, null, 2);
  }
  syncVisualFromEditor();
  window.AppWrapStudio?.init();
  if (!window.AppWrapUnified?.mounted || $('unified-workspace').hidden) throw new Error('Studio workspace did not initialize.');
  await presentStartup('studio');
  void validateManifest(true).catch(() => {});
  void window.AppWrapProject?.checkRecovery();
}

async function showInstaller(pkg) {
  if (!pkg) throw new Error('No AppWrap payload is embedded in this executable.');
  state.package = pkg;
  state.manifest = pkg.manifest;
  state.mode = 'installer';
  document.body.dataset.mode = 'installer';
  $('compiler-view').hidden = true;
  $('installer-view').hidden = false;
  const manifest = pkg.manifest;
  // Local Studio overrides do not travel into a generated package window.
  // Keep legacy theme names and asset settings as metadata.
  resetBuiltInAppearance();
  window.AppWrapTheme?.setMode(manifest.theme?.mode);
  if (manifest.theme?.use_system_accent !== false) await applySystemAppearance();
  $('installer-name').textContent = manifest.package.name;
  $('installer-version').textContent = manifest.package.version;
  $('installer-title').textContent = manifest.package.name;
  const chromeTitle = $('installer-chrome-title');
  if (chromeTitle) chromeTitle.textContent = `${manifest.package.name} Setup`;
  state.publisherKey = null;
  updateInstallerTrustCard();
  for (const step of ['license', 'components', 'path', 'ready', 'progress', 'finish']) {
    $(`step-list`).querySelector(`[data-step="${step}"]`).hidden = step === 'license' ? !manifest.package?.license?.file : false;
  }
  const scope = scopeValue(manifest.install.default_scope);
  const directory = defaultInstallDirectory(manifest, scope);
  const launch = manifest.install.launch_after_install ?? true;
  state.request = {
    installer: '', installRoot: directory, directory,
    scope, components: defaultInstallComponentRoots(manifest),
    shortcuts: Object.fromEntries((manifest.install.shortcuts || []).map((shortcut) => [shortcutChoiceKey(shortcut), shortcut.default_enabled ?? true])),
    explicitShortcutChanges: [],
    createDesktop: true, createStartMenu: true, launchAfterInstall: launch,
    licenseAccepted: false, silent: false, quiet: false, update: false, simulate: false, resume: false, launch, noLaunch: !launch,
    arguments: [], approvedActions: [], approvedPlugins: [], overrideDirectory: false,
  };
  if (pkg.upgradeReview?.status === 'reviewRequired' && pkg.upgradeReview.previous) {
    const previous = pkg.upgradeReview.previous;
    state.request.scope = 'per_user';
    state.request.directory = previous.directory;
    state.request.installRoot = previous.directory;
    state.request.overrideDirectory = true;
    // Keep the actual retained receipt IDs and candidate required roots.
    // A newly declared dependency of a retained optional root is only a
    // projected choice until the Rust planner has admitted that root.
    state.request.components = [...new Set([...previous.components, ...requiredComponentRoots(manifest)])];
    state.request.shortcuts = previous.shortcuts;
  }
  state.step = 'welcome';
  setStep('welcome');
  await loadBranding(pkg.branding);
  if (pkg.upgradeReview?.status === 'ready') await beginProgressUpgrade(pkg.upgradeReview);
  else await presentStartup('welcome');
}

function updateInstallerTrustCard() {
  const pkg = state.package;
  const verified = Boolean(state.publisherKey);
  $('trust-card').className = 'trust-card ' + (verified || pkg.trusted ? 'trusted' : 'untrusted');
  $('trust-card').innerHTML = verified
    ? '<strong>Signature matches your key</strong><br>Setup uses this key for this window only.'
    : pkg.trusted && pkg.trust_source === 'manifest'
      ? '<strong>Self-signed package</strong><br>The package lists its own key. This does not verify who published it.'
      : '<strong>Publisher key not checked</strong><br>Use a key you obtained independently from the publisher.';
}

function renderPublisherKey() {
  return `<details class="publisher-key-check"${state.publisherKey ? ' open' : ''}><summary>Check the publisher signature</summary><p class="help" id="publisher-key-help">Get the 64-character public key from a source you trust outside Setup. Do not use a key copied from this package.</p><label for="installer-publisher-key">Publisher public key</label><input type="text" id="installer-publisher-key" spellcheck="false" autocomplete="off" autocapitalize="off" aria-describedby="publisher-key-help" value="${escapeHtml(state.publisherKey || '')}"><button class="button secondary small" type="button" id="check-publisher-key">Check key</button><p class="help" id="publisher-key-result" role="status">${state.publisherKey ? 'The signature matches the key you supplied.' : ''}</p></details>`;
}

function wirePublisherKey() {
  const input = $('installer-publisher-key');
  const button = $('check-publisher-key');
  const result = $('publisher-key-result');
  if (!input || !button || !result) return;
  let revision = 0;
  input.addEventListener('input', () => {
    revision++;
    state.publisherKey = null;
    updateInstallerTrustCard();
    result.textContent = '';
    button.disabled = false;
  });
  button.addEventListener('click', async () => {
    const key = input.value.trim();
    const check = ++revision;
    state.publisherKey = null;
    updateInstallerTrustCard();
    if (!/^[a-fA-F0-9]{64}$/.test(key)) {
      result.textContent = 'Enter the publisher’s 64-character public key.';
      return;
    }
    button.disabled = true;
    result.textContent = 'Checking the package signature…';
    try {
      await invoke('verify_publisher_key', { publisherKey: key });
      if (check !== revision || $('installer-publisher-key') !== input) return;
      state.publisherKey = key;
      updateInstallerTrustCard();
      result.textContent = 'The signature matches the key you supplied.';
    } catch (error) {
      if (check === revision && $('installer-publisher-key') === input) result.textContent = errorMessage(error);
    } finally {
      if (check === revision && $('installer-publisher-key') === input) button.disabled = false;
    }
  });
}

async function loadBranding(preloaded = {}) {
  for (const [key, id] of [['icon', 'installer-icon'], ['banner', 'installer-banner']]) {
    try {
      const asset = preloaded[key] || await invoke('read_asset', { name: key });
      if (!asset?.dataBase64) continue;
      const source = `data:${asset.mime};base64,${asset.dataBase64}`;
      // Decode optional art before adding it to the startup presentation. If it
      // is invalid, keep the existing built-in icon/banner rather than flash it.
      const image = new Image();
      image.src = source;
      await image.decode();
      if (key === 'icon') $(id).src = source;
      else {
        $(id).style.backgroundImage = `linear-gradient(90deg, rgb(0 0 0 / 35%), transparent), url("${source}")`;
        $(id).classList.add('has-art');
      }
    } catch { /* branding is optional */ }
  }
}

function currentStepIndex() { return [...$('step-list').querySelectorAll('li')].filter((node) => !node.hidden).findIndex((node) => node.dataset.step === state.step); }
function availableSteps() { return [...$('step-list').querySelectorAll('li')].filter((node) => !node.hidden).map((node) => node.dataset.step); }

function setStep(step) {
  const steps = availableSteps();
  const index = steps.indexOf(step);
  if (index < 0) return;
  if (state.step === 'path' && step !== 'path') rememberInstallLocation();
  state.step = step;
  $('step-list').querySelectorAll('li').forEach((node) => {
    const nodeIndex = steps.indexOf(node.dataset.step);
    node.classList.toggle('active', node.dataset.step === step);
    node.classList.toggle('complete', nodeIndex >= 0 && nodeIndex < index);
    if (node.dataset.step === step) node.setAttribute('aria-current', 'step'); else node.removeAttribute('aria-current');
  });
  renderStep();
}

function renderStep({ preserveView = false } = {}) {
  const node = $('installer-step');
  if (!state.manifest) return;
  const oldScroll = preserveView ? node.querySelector('.installer-step-scroll')?.scrollTop || 0 : 0;
  const focusId = preserveView ? document.activeElement?.id : null;
  const diagnostics = [$('health-dashboard'), $('installer-log')].filter(Boolean);
  const renderers = { welcome: renderWelcome, license: renderLicense, components: renderComponents, path: renderPath, ready: renderReady, progress: renderProgress, finish: renderFinish };
  node.innerHTML = renderers[state.step]?.() || '';
  const scroll = node.querySelector('.installer-step-scroll');
  scroll?.append(...diagnostics);
  wireStep();
  const exit = $('installer-exit');
  if (exit) {
    exit.disabled = state.step === 'progress';
    exit.title = exit.disabled ? 'Wait for setup to complete or roll back' : 'Exit Setup';
  }
  const heading = node.querySelector('h1');
  const previous = focusId && $(focusId);
  if (previous && node.contains(previous) && !previous.disabled) previous.focus({ preventScroll: true });
  else heading?.focus({ preventScroll: true });
  if (scroll) scroll.scrollTop = oldScroll;
}

function shell(title, body, actions = '') {
  const back = ['license', 'components', 'path', 'ready'].includes(state.step)
    ? '<button class="button secondary" type="button" data-action="back">Back</button>' : '';
  const cancel = !['progress', 'finish'].includes(state.step)
    ? `<button class="button secondary" type="button" data-action="cancel">${escapeHtml(t('cancel', 'Cancel'))}</button>` : '';
  return `<div class="installer-step-scroll" role="region" aria-labelledby="installer-step-title" tabindex="0"><h1 id="installer-step-title" tabindex="-1">${escapeHtml(title)}</h1>${body}</div><div class="step-actions" aria-label="Setup controls">${cancel}<div class="right">${back}${actions}</div></div>`;
}
function renderWelcome() {
  const manifest = state.manifest;
  const size = (manifest.files || []).reduce((total, file) => total + (file.size || 0), 0);
  return shell(t('welcome', `Install ${manifest.package.name}`), `<p class="lede">${escapeHtml(manifest.package.description || 'This installer will guide you through a local, offline installation.')}</p><div class="summary-grid"><div class="summary-item"><span>Publisher</span><strong>${escapeHtml(manifest.package.publisher || 'Not specified')}</strong></div><div class="summary-item"><span>Version</span><strong>${escapeHtml(manifest.package.version)}</strong></div><div class="summary-item"><span>Payload</span><strong>${bytes(size)}${size ? '' : ' · sizes verified while installing'}</strong></div><div class="summary-item"><span>Target</span><strong>Windows · ${escapeHtml(manifest.install.architectures?.join(', ') || 'x64')}</strong></div></div>${manifest.install.elevation === 'required' ? '<p class="help">Administrator approval will be requested for a per-machine installation.</p>' : ''}${state.package.upgradeReview?.status === 'reviewRequired' ? `<p class="warning" role="status">${escapeHtml(state.package.upgradeReview.reason)}</p>` : ''}${renderPublisherKey()}`, `<button class="button ghost" type="button" data-action="simulate">Simulate</button><button class="button primary" type="button" data-action="next">${escapeHtml(t('next', 'Next'))}</button>`);
}
function renderLicense() {
  const license = state.manifest.package.license;
  const required = license.require_acceptance !== false;
  let body = `<p class="lede">${required ? 'Review the license before continuing.' : 'License terms (acceptance is not required for this package).'}</p><label class="theme-file-button button secondary small" for="license-file">Open license file</label><input id="license-file" class="sr-only" type="file" accept=".txt,.md,.html,.rtf,text/plain,text/markdown,text/html,application/rtf"><div id="license-content" class="license-box" tabindex="0"></div>`;
  const enabled = state.request.licenseAccepted || !required;
  const label = required ? 'Accept &amp; continue' : 'Continue';
  return shell(license.name || 'License agreement', body, `<button class="button primary" type="button" data-action="accept-license" ${enabled ? '' : 'disabled'}>${label}</button>`);
}

function licenseFitsOrScrolled() {
  const content = $('license-content');
  return content.scrollHeight <= content.clientHeight + 8
    || content.scrollTop + content.clientHeight >= content.scrollHeight - 8;
}
function enableLicenseButton() {
  const button = document.querySelector('[data-action="accept-license"]');
  if (button) {
    button.disabled = false;
    button.textContent = state.manifest.package.license.require_acceptance !== false ? 'Accept & continue' : 'Continue';
  }
}
function refreshLicenseGate() {
  const required = state.manifest.package.license.require_acceptance !== false;
  if (!required || state.request.licenseAccepted || licenseFitsOrScrolled()) {
    state.request.licenseAccepted = true;
    enableLicenseButton();
  }
}
function renderComponents() {
  const selected = selectedComponentIds();
  const roots = new Set(state.request.components);
  const required = requiredComponentIds(state.manifest);
  const cards = (state.manifest.components || []).map((component) => {
    const checked = selected.has(component.id);
    const locked = required.has(component.id);
    const disabled = locked || (!checked && !canSelectComponent(component, selected));
    const reasons = disabled && !locked ? dependencyExplanation(component, selected) : component.description || (component.files?.length ? `${component.files.length} files` : '');
    const requiredLabel = component.required ? ' <span class="help">Required</span>' : locked ? ' <span class="help">Required dependency</span>' : checked && !roots.has(component.id) ? ' <span class="help">Included dependency</span>' : '';
    return `<div class="component-card"><input id="component-${escapeHtml(component.id)}" type="checkbox" data-component="${escapeHtml(component.id)}" ${checked ? 'checked' : ''} ${disabled ? 'disabled' : ''}><label for="component-${escapeHtml(component.id)}"><strong>${escapeHtml(component.name || component.id)}</strong>${requiredLabel}<small>${escapeHtml(reasons)}</small></label></div>`;
  }).join('');
  return shell('Choose components', `<p class="lede">Required components and OS/architecture conditions are enforced by the Rust planner.</p><div class="component-list">${cards || '<p class="muted">This package has no optional components.</p>'}</div>`, `<button class="button primary" type="button" data-action="next">${escapeHtml(t('next', 'Next'))}</button>`);
}
function renderPath() {
  const user = state.request.scope === 'per_user';
  return shell('Installation location', `<p class="lede">Choose who should install the application. Paths are validated by the runtime before any changes.</p><div class="scope-options"><label class="scope-card"><input type="radio" name="scope" value="per_user" ${user ? 'checked' : ''}> <span><strong>Current user</strong><span class="help">No administrator privileges required.</span></span></label><label class="scope-card"><input type="radio" name="scope" value="per_machine" ${!user ? 'checked' : ''}> <span><strong>All users</strong><span class="help">Requires administrator approval (UAC).</span></span></label></div><label class="field-label" for="install-directory">Destination folder<input id="install-directory" type="text" value="${escapeHtml(state.request.directory)}" autocomplete="off" spellcheck="false"></label><p class="help">Setup creates the folder if needed. Use a local drive.</p><details class="installer-path-help"><summary>About folder variables</summary><p class="help">Setup expands <code>{localappdata}</code>, <code>{programfiles}</code>, <code>{programdata}</code>, <code>{app.id}</code> and <code>{version}</code> before making changes.</p></details><div class="shortcut-list">${(state.manifest.install.shortcuts || []).map((shortcut, index) => `<div class="shortcut-card"><input id="shortcut-${index}" type="checkbox" data-shortcut="${escapeHtml(shortcutChoiceKey(shortcut))}" ${state.request.shortcuts[shortcutChoiceKey(shortcut)] !== false ? 'checked' : ''}><label for="shortcut-${index}"><strong>${escapeHtml(shortcut.name)}</strong><small>${escapeHtml(({ desktop: 'Desktop', start_menu: 'Start menu', startup: 'Start at login' })[shortcut.location] || shortcut.location || 'Shortcut')}</small></label></div>`).join('')}</div><label class="check-row"><input id="launch-after" type="checkbox" ${state.request.launchAfterInstall ? 'checked' : ''}> Launch ${escapeHtml(state.manifest.package.name)} after installation</label>`, `<button class="button primary" type="button" data-action="next">${escapeHtml(t('next', 'Next'))}</button>`);
}
function renderReady() {
  const manifest = state.manifest;
  const privileged = (manifest.actions || []).filter((action) => action.require_approval || !['invoker', undefined].includes(action.run_as));
  const plugins = manifest.plugins || [];
  return shell('Ready to install', `<p class="lede">Review the planned changes. Actions require your explicit trust; none run until you select Install.</p><div class="summary-grid"><div class="summary-item"><span>Application</span><strong>${escapeHtml(manifest.package.name)} ${escapeHtml(manifest.package.version)}</strong></div><div class="summary-item"><span>Scope</span><strong>${state.request.scope === 'per_machine' ? 'All users (administrator)' : 'Current user'}</strong></div><div class="summary-item"><span>Location</span><strong>${escapeHtml(state.request.directory)}</strong></div><div class="summary-item"><span>Components</span><strong>${selectedComponentIds().size} selected</strong></div></div><h2>Actions requiring trust</h2>${privileged.length ? `<div class="action-list">${privileged.map((action, index) => `<div class="action-card"><input id="action-${index}" type="checkbox" data-approve-action="${escapeHtml(action.id || action.name || String(index))}" ${state.request.approvedActions.includes(action.id || action.name || String(index)) ? 'checked' : ''}><label for="action-${index}"><strong>${escapeHtml(action.name || action.id || action.kind)}</strong><small>${escapeHtml(action.kind?.type || action.kind)} · ${escapeHtml(action.run_as || 'invoker')} · Review the package author and signing identity before approving.</small></label></div>`).join('')}</div>` : '<p class="muted">No privileged actions are configured.</p>'}${plugins.length ? `<h2>Plugins</h2><div class="action-list">${plugins.map((plugin) => `<div class="action-card"><input id="plugin-${escapeHtml(plugin.id)}" type="checkbox" data-approve-plugin="${escapeHtml(plugin.id)}" ${state.request.approvedPlugins.includes(plugin.id) ? 'checked' : ''}><label for="plugin-${escapeHtml(plugin.id)}"><strong>${escapeHtml(plugin.name || plugin.id)}</strong><small>${escapeHtml(plugin.path || '')} · ABI ${escapeHtml(plugin.abi_version || '1')}</small></label></div>`).join('')}</div>` : ''}<label class="check-row"><input id="verbose-install" type="checkbox" ${state.verbose ? 'checked' : ''}> Verbose logging (logs stay local)</label>`, `<button class="button primary" type="button" data-action="install">${escapeHtml(t('install', 'Install'))}</button>`);
}
function renderProgress() {
  const label = state.ribbonSimulation ? 'Simulation progress' : 'Installation progress';
  const ribbon = AppWrapRibbon.markup('install-progress', { label, percent: state.ribbon?.percent ?? 0 });
  return shell(state.ribbonSimulation ? 'Simulating installation' : state.progressUpgrade ? 'Updating application' : 'Installing', `<div class="progress-hero"><div class="progress-label"><span id="progress-stage" role="status">Preparing transaction…</span><strong id="progress-percent" aria-hidden="true">${state.ribbon?.percent ?? 0}%</strong></div>${ribbon}<p id="progress-detail" class="help">This shows completed steps, not time remaining.</p></div><div id="rollback-message" class="validation-result error" hidden></div>`);
}
function stepLabel(step) {
  return ({ verify: 'Verify payload', extract: 'Extract payload', files: 'Install files', integration: 'Windows integrations', actions: 'Custom actions', receipt: 'Receipt & ARP', uninstall: 'Uninstall', rollback: 'Rollback', finish: 'Finish actions' }[step] || step);
}
function groupPlannedActions(actions) {
  const groups = [];
  const byStep = new Map();
  for (const action of actions) {
    const step = action.step || 'plan';
    if (!byStep.has(step)) { byStep.set(step, []); groups.push(step); }
    byStep.get(step).push(action);
  }
  return groups.map((step) => ({ step, actions: byStep.get(step) }));
}
function planClipboardText(actions) {
  const header = 'Simulation Mode — No Host Changes\nPlanned actions: ' + actions.length + '\n';
  return header + actions.map((action) => {
    const bytesText = action.bytes != null ? ` (${action.bytes} B)` : '';
    const detail = action.detail ? ` — ${action.detail}` : '';
    return `[${action.step || 'plan'}] ${action.operation || 'action'} — ${action.target || ''}${bytesText}${detail}`;
  }).join('\n');
}
function renderDryRunPlan(actions) {
  if (!actions || !actions.length) {
    return '<div class="validation-banner dry-run" role="status"><span class="note-check" aria-hidden="true">✓</span><span><strong>Simulation Mode — No Host Changes</strong><small>The run finished without recording any action.</small></span></div>';
  }
  const totalBytes = actions.reduce((sum, action) => sum + (action.bytes || 0), 0);
  const groups = groupPlannedActions(actions);
  return `<div class="validation-banner dry-run" role="status"><span class="note-check" aria-hidden="true">✓</span><span><strong>Simulation Mode — No Host Changes</strong><small>${actions.length} planned action${actions.length === 1 ? '' : 's'} (${bytes(totalBytes)}) were validated and recorded — nothing was applied to this computer.</small></span></div><div class="plan-panel">${groups.map((group) => `<details class="plan-group" open><summary>${escapeHtml(stepLabel(group.step))} <span class="plan-count">${group.actions.length}</span></summary><ul class="plan-list">${group.actions.map((action) => `<li><code>${escapeHtml(action.operation || 'action')}</code><span class="plan-target" title="${escapeHtml(action.target || '')}">${escapeHtml(action.target || '')}</span>${action.bytes != null ? `<span class="plan-bytes">${bytes(action.bytes)}</span>` : '<span></span>'}</li>`).join('')}</ul></details>`).join('')}<div class="plan-actions"><button class="button small secondary" type="button" id="copy-plan">Copy Plan</button><button class="button small secondary" type="button" id="export-plan">Export Plan (.json)</button></div></div>`;
}
function renderFinish() {
  const summary = state.lastSummary;
  const success = summary?.success !== false;
  const dryRun = Boolean(summary?.isDryRun);
  const actions = finishActions();
  const completionRibbon = !dryRun && state.ribbon?.completion
    ? `<div class="ribbon-finish">${AppWrapRibbon.markup('install-progress-result', { percent: 100, complete: true })}</div>`
    : '';
  const heroText = dryRun
    ? `${escapeHtml(state.manifest.package.name)} ${escapeHtml(state.manifest.package.version)} — dry-run finished. Nothing was installed or changed.`
    : success ? `${escapeHtml(state.manifest.package.name)} ${escapeHtml(state.manifest.package.version)} is ready to use.` : summary?.rolledBack === true
      ? 'Setup rolled back the changes. Review the activity log for details.'
      : 'Setup did not complete. Review the error before trying again.';
  const title = dryRun ? 'Simulation complete' : success ? 'Installation complete' : 'Installation failed';
  return shell(title, `<div class="finish-hero"><div class="finish-check" aria-hidden="true">${success ? '✓' : '!'}</div><div><p class="lede">${heroText}</p></div></div>${completionRibbon}${!success && summary?.failureMessage ? `<p class="error" role="alert">${escapeHtml(summary.failureMessage)}</p>` : ''}${summary?.restartWarning ? `<p class="warning" role="alert">${escapeHtml(summary.restartWarning)}</p>` : ''}${dryRun ? renderDryRunPlan(summary?.plannedActions) : ''}${summary && Number.isFinite(summary.installedFiles) ? `<div class="summary-grid"><div class="summary-item"><span>${dryRun ? 'Files that would be installed' : 'Installed files'}</span><strong>${summary.installedFiles}</strong></div><div class="summary-item"><span>${dryRun ? 'Bytes that would be written' : 'Bytes written'}</span><strong>${bytes(summary.installedBytes)}</strong></div><div class="summary-item"><span>Duration</span><strong>${formatDuration(summary.profile?.total_ms ? summary.profile.total_ms / 1000 : 0)}</strong></div><div class="summary-item"><span>Rollback</span><strong>${dryRun ? 'Not needed — nothing was applied' : summary.rolledBack ? 'Completed' : 'Not needed'}</strong></div></div>` : ''}${success && !state.progressUpgrade && actions.length ? `<h2>Finish actions</h2><div class="finish-actions">${actions.map(({ action, index }, actionIndex) => `<div class="action-card"><button class="button secondary small" type="button" data-finish-action="${index}" data-finish-index="${actionIndex}">${escapeHtml(action.description || action.target || action.url || action.path || 'Run action')}</button><div class="help">${escapeHtml(action.type || '')}</div></div>`).join('')}</div>` : ''}${success && !dryRun && !state.progressUpgrade ? '<label class="check-row"><input id="launch-finish" type="checkbox" ' + (state.request.launchAfterInstall ? 'checked' : '') + '> Launch the application now</label>' : ''}`, success ? `<button class="button primary" type="button" data-action="finish">${escapeHtml(t('finish', 'Finish'))}</button>` : `<button class="button secondary" type="button" data-action="finish">Close</button>`);
}

function canSelectComponent(component, selected = selectedComponentIds()) {
  return (component.depends_on || []).every((id) => selected.has(id));
}
function changeComponentSelection(manifest, current, id, checked) {
  const components = manifest.components || [];
  const component = components.find((item) => item.id === id);
  if (!component) return current;
  const required = requiredComponentIds(manifest);
  const roots = new Set([...current, ...requiredComponentRoots(manifest)]);
  if (!required.has(id)) {
    if (checked) {
      // Availability is based on the displayed closure, but only the optional
      // component the user chooses becomes an explicit request root.
      if (canSelectComponent(component, selectedComponentIds(manifest, roots))) roots.add(id);
    } else {
      // Remove the selected roots which need this prerequisite, including
      // transitively. Other explicitly chosen roots remain independent;
      // dependencies with no remaining root disappear from the display.
      const removed = new Set([id]);
      let changed;
      do {
        changed = false;
        for (const item of components) {
          if (!removed.has(item.id) && (item.depends_on || []).some((dependency) => removed.has(dependency))) {
            removed.add(item.id);
            changed = true;
          }
        }
      } while (changed);
      for (const item of removed) roots.delete(item);
    }
  }
  return [...roots];
}
function dependencyExplanation(component, selected = selectedComponentIds()) {
  const missing = (component.depends_on || []).filter((id) => !selected.has(id));
  return missing.length ? `Requires: ${missing.join(', ')}` : 'Not available on this system';
}
function rememberInstallLocation() {
  const path = $('install-directory');
  const launch = $('launch-after');
  if (path) {
    const fallback = defaultInstallDirectory(state.manifest, state.request.scope);
    const directory = path.value.trim() || fallback;
    state.request.directory = directory;
    state.request.installRoot = directory;
    state.request.overrideDirectory = directory !== fallback;
  }
  if (launch) {
    state.request.launchAfterInstall = launch.checked;
    state.request.launch = launch.checked;
    state.request.noLaunch = !launch.checked;
  }
}
function collectReviewChoices() {
  // Welcome and Ready have different controls. Only approvals visible on
  // the current page can be collected; a previous review cannot grant them.
  state.request.approvedActions = [...document.querySelectorAll('[data-approve-action]:checked')].map((node) => node.dataset.approveAction);
  state.request.approvedPlugins = [...document.querySelectorAll('[data-approve-plugin]:checked')].map((node) => node.dataset.approvePlugin);
  const verbose = $('verbose-install');
  if (verbose) state.verbose = verbose.checked;
  state.request.verbose = state.verbose;
}
async function beginProgressUpgrade(review) {
  if (state.busy) return;
  state.progressUpgrade = true;
  state.ribbon = AppWrapRibbon.begin();
  state.ribbonSimulation = false;
  state.installStart = Date.now();
  state.lastHealth = null;
  $('health-dashboard').hidden = true;
  $('installer-log').hidden = true;
  $('log-output').textContent = '';
  document.body.dataset.progressUpgrade = 'true';
  state.request.directory = review.directory;
  state.request.installRoot = review.directory;
  state.request.components = review.components;
  state.request.shortcuts = review.shortcuts;
  state.request.launchAfterInstall = false;
  state.request.launch = false;
  state.request.noLaunch = true;
  setStep('progress');
  setBusy(true, 'Updating.');
  // Present the fully rendered compact progress screen before the transaction.
  // Startup reveal failure goes to the native startup error, never an install.
  await presentStartup('progress');
  let success = false;
  try {
    // No request, trust key, scope or path from the DOM authorizes this action.
    const summary = await invoke('start_progress_upgrade');
    state.lastSummary = summary;
    state.ribbon = AppWrapRibbon.finish(state.ribbon, summary?.success);
    if (summary.restartWarning) {
      document.body.dataset.progressUpgrade = 'false';
      state.lastSummary = { ...summary, success: true, restartWarning: summary.restartWarning };
      setStep('finish');
    } else success = true;
  } catch (error) {
    const failureMessage = errorMessage(error);
    appendLog(failureMessage);
    state.lastSummary = { success: false, failureMessage };
    document.body.dataset.progressUpgrade = 'false';
    setStep('finish'); // Do not turn a refused update into a fresh install.
  } finally { setBusy(false); }
  if (success) await closeInstallerWindow();
}

async function installOrPreview(simulate = false) {
  if (state.busy) return;
  collectReviewChoices();
  state.ribbon = AppWrapRibbon.begin();
  state.ribbonSimulation = simulate;
  if (simulate) {
    state.installStart = Date.now();
    state.lastHealth = null;
    $('health-dashboard').hidden = false;
    $('installer-log').hidden = false;
    $('log-output').textContent = '';
    setStep('progress');
    setBusy(true, 'Simulating…');
    try {
      const summary = await invoke('preview_install', { request: { ...state.request, simulate: true }, publisherKey: state.publisherKey });
      state.lastSummary = summary;
      state.ribbon = AppWrapRibbon.finish(state.ribbon, summary?.success);
      $('health-dashboard').hidden = true;
      setStep('finish');
    } catch (error) {
      appendLog(errorMessage(error));
      toast(errorMessage(error), true);
      setStep('welcome');
    }
    finally { setBusy(false); }
    return;
  }
  state.installStart = Date.now();
  state.lastHealth = null;
  $('health-dashboard').hidden = false;
  $('installer-log').hidden = false;
  $('log-output').textContent = '';
  setStep('progress');
  setBusy(true, 'Installing…');
  try {
    const { installer: _installer, ...request } = state.request;
    const summary = await invoke('start_install', { request: { ...request, installer: '', simulate: false }, publisherKey: state.publisherKey });
    state.lastSummary = summary;
    state.ribbon = AppWrapRibbon.finish(state.ribbon, summary?.success);
    $('health-dashboard').hidden = true;
    setStep('finish');
  } catch (error) {
    const failureMessage = errorMessage(error);
    appendLog(failureMessage);
    // A rejected command is not evidence that a transaction rolled back.
    // End the busy screen and leave the user a way to close Setup.
    state.lastSummary = { success: false, failureMessage };
    $('health-dashboard').hidden = true;
    setStep('finish');
  } finally { setBusy(false); }
}

function wireStep() {
  if (state.step === 'welcome') wirePublisherKey();
  if (state.step === 'finish') {
    $('copy-plan')?.addEventListener('click', async () => {
      try { await navigator.clipboard.writeText(planClipboardText(state.lastSummary?.plannedActions || [])); toast('Plan copied to clipboard.'); }
      catch (error) { toast('Clipboard is unavailable; use Export instead.', true); }
    });
    $('export-plan')?.addEventListener('click', () => {
      const payload = { mode: 'dry-run', banner: 'Simulation Mode — No Host Changes', actions: state.lastSummary?.plannedActions || [] };
      const blob = new Blob([JSON.stringify(payload, null, 2)], { type: 'application/json' });
      const url = URL.createObjectURL(blob);
      const anchor = document.createElement('a');
      anchor.href = url;
      anchor.download = 'appwrap-dry-run-plan.json';
      anchor.click();
      URL.revokeObjectURL(url);
    });
  }
  if (state.step === 'license') {
    const licenseContent = $('license-content');
    licenseContent.textContent = state.fileBodies.license || 'Loading license…';
    invoke('read_asset', { name: 'license' }).then((asset) => {
      const raw = atob(asset.dataBase64);
      const decoded = new TextDecoder().decode(Uint8Array.from(raw, (character) => character.charCodeAt(0)));
      state.fileBodies.license = asset.mime.startsWith('text/html') ? new DOMParser().parseFromString(decoded, 'text/html').body.textContent : decoded;
      if ($('license-content') !== licenseContent) return;
      licenseContent.textContent = state.fileBodies.license;
      refreshLicenseGate();
    }).catch((error) => {
      if ($('license-content') === licenseContent) licenseContent.textContent = `License could not be read: ${errorMessage(error)}. Use "Open license file" to review it manually.`;
    });
    $('license-file').addEventListener('change', async () => {
      try {
        const file = await loadFile('license-file');
        state.fileBodies.license = file.text;
        if ($('license-content') !== licenseContent) return;
        licenseContent.textContent = file.text;
        state.request.licenseAccepted = true;
        document.querySelector('[data-action="accept-license"]').disabled = false;
      } catch (error) { toast(errorMessage(error), true); }
    });
    $('license-content').addEventListener('scroll', () => {
      if (state.request.licenseAccepted) return;
      if (licenseFitsOrScrolled()) {
        state.request.licenseAccepted = true;
        enableLicenseButton();
      }
    });
  }
  if (state.step === 'components') {
    document.querySelectorAll('[data-component]').forEach((node) => node.addEventListener('change', () => {
      state.request.components = changeComponentSelection(state.manifest, state.request.components, node.dataset.component, node.checked);
      renderStep({ preserveView: true });
    }));
  }
  if (state.step === 'path') {
    document.querySelectorAll('input[name="scope"]').forEach((node) => node.addEventListener('change', () => {
      rememberInstallLocation();
      state.request.scope = node.value;
      if (!state.request.overrideDirectory) { state.request.directory = defaultInstallDirectory(state.manifest, state.request.scope); state.request.installRoot = state.request.directory; }
      renderStep({ preserveView: true });
    }));
    document.querySelectorAll('[data-shortcut]').forEach((node) => node.addEventListener('change', () => { const key = node.dataset.shortcut; state.request.shortcuts[key] = node.checked; if (!state.request.explicitShortcutChanges.includes(key)) state.request.explicitShortcutChanges.push(key); }));
  }
  $('installer-step').querySelectorAll('[data-action]').forEach((node) => node.addEventListener('click', async () => {
    const action = node.dataset.action;
    if (action === 'cancel') await cancelInstall();
    if (action === 'next' || action === 'back') setStep(action === 'next' ? availableSteps()[currentStepIndex() + 1] : availableSteps()[currentStepIndex() - 1]);
    if (action === 'accept-license') { state.request.licenseAccepted = true; setStep('components'); }
    if (action === 'simulate') { await installOrPreview(true); }
    if (action === 'install') await installOrPreview(false);
    if (action === 'finish') {
      if ($('launch-finish')?.checked) {
        const actions = finishActions();
        const action = actions.find(({ action: candidate }) => candidate.type === 'run') || actions[0];
        if (action) await invoke('finish_action', { index: action.index, arguments: [], publisherKey: state.publisherKey, dryRun: Boolean(state.lastSummary?.isDryRun) }).catch((error) => toast(errorMessage(error), true));
      }
      await closeInstallerWindow();
    }
  }));
  $('installer-step').querySelectorAll('[data-finish-action]').forEach((node) => node.addEventListener('click', async () => {
    try { await invoke('finish_action', { index: Number(node.dataset.finishAction), arguments: [], publisherKey: state.publisherKey }); toast('Finish action completed.'); }
    catch (error) { toast(errorMessage(error), true); }
  }));
}

async function cancelInstall() {
  if (state.busy || state.step === 'progress') { toast('The current transactional stage cannot be interrupted safely. Wait for completion or rollback.', true); return; }
  await closeInstallerWindow();
}

async function closeInstallerWindow() {
  if (!globalThis.__TAURI__?.core) { window.close(); return; }
  try { await invoke('close_installer_window'); }
  catch (error) { toast(errorMessage(error), true); }
}

function appendLog(line) {
  if (!state.verbose) return;
  const node = $('log-output');
  if (!node) return;
  node.textContent += `${new Date().toISOString()} ${line}\n`;
  node.scrollTop = node.scrollHeight;
}

function updateHealth(event) {
  if (!event) return;
  const type = event.type;
  if (type === 'step_started') appendLog(`step started: ${event.step}`);
  if (type === 'step_completed') appendLog(`step complete: ${event.step}`);
  if (type === 'item_simulated') { appendLog(`[dry-run] ${event.step}: ${event.operation} ${event.target}${event.bytes != null ? ` (${bytes(event.bytes)})` : ''}`); return; }
  if (type === 'log') { appendLog(`${event.level || 'info'} ${event.message || ''}`); return; }
  if (state.step !== 'progress') return;
  if (type === 'step_started' || type === 'step_completed' || type === 'progress') {
    state.ribbon = AppWrapRibbon.advance(state.ribbon || AppWrapRibbon.begin(), event);
    AppWrapRibbon.paint($('install-progress'), state.ribbon.percent);
    $('progress-percent').textContent = `${state.ribbon.percent}%`;
    if (type === 'step_started') $('progress-stage').textContent = event.label || event.step;
    const detail = state.ribbon.detail;
    $('progress-detail').textContent = !detail ? 'This shows completed steps, not time remaining.'
      : detail.kind === 'installed' ? (state.ribbonSimulation ? `${bytes(detail.done)} planned` : `${bytes(detail.done)} written`)
      : state.ribbonSimulation ? `${detail.done} of ${detail.total} entries planned`
      : `${bytes(detail.done)} of ${bytes(detail.total)} extracted`;
    return;
  }
  const health = event.health || event;
  const level = health.level || 'healthy';
  $('health-level').textContent = level === 'healthy' ? 'Healthy' : level === 'warning' ? 'Warning' : 'Action required';
  $('health-level').className = `health-level ${level === 'healthy' ? '' : level}`;
  const progress = health.progress || {};
  const percent = progress.total_bytes ? Math.round(((progress.processed_bytes || 0) / progress.total_bytes) * 100) : Math.round((progress.percent || 0) * 100);
  $('health-progress').value = percent;
  $('health-elapsed').textContent = formatDuration(health.elapsed_seconds || (Date.now() - state.installStart) / 1000);
  $('health-throughput').textContent = `${((health.bytes_per_second || 0) / 1048576).toFixed(1)} MiB/s`;
  $('health-files').textContent = `${progress.files_completed || 0} / ${progress.files_total || 0}`;
  $('health-bytes').textContent = bytes(progress.processed_bytes || 0);
  if (event.message) appendLog(`${event.level || 'info'} ${event.message}`);
  if (health.recent_events?.length) {
    $('health-events').innerHTML = health.recent_events.slice(-8).map((item) => `<li>${escapeHtml(typeof item === 'string' ? item : item.message || '')}</li>`).join('');
  }
}

async function installUpdate() {
  try {
    const result = await invoke('installer_update');
    if (!result?.update_available) { toast('This offline package has no newer signed local update.'); return; }
    showConfirm('Apply local update', `A signed update to version ${result.latest_version} is available from the local package feed. The current version will remain available for rollback.`, async () => {
      try { setBusy(true, 'Updating…'); const summary = await invoke('apply_installer_update'); state.lastSummary = summary; setStep('finish'); }
      catch (error) { toast(errorMessage(error), true); }
      finally { setBusy(false); }
    }, 'Update');
  } catch (error) { toast(errorMessage(error), true); }
}

function showConfirm(title, message, onConfirm, label = 'Continue') {
  const root = $('modal-root');
  root.innerHTML = `<div class="modal-backdrop"><section class="modal" role="alertdialog" aria-modal="true" aria-labelledby="confirm-title" aria-describedby="confirm-description"><h2 id="confirm-title">${escapeHtml(title)}</h2><p id="confirm-description">${escapeHtml(message)}</p><div class="modal-actions"><button class="button secondary" id="confirm-cancel" type="button">Cancel</button><button class="button primary" id="confirm-ok" type="button">${escapeHtml(label)}</button></div></section></div>`;
  const previous = document.activeElement;
  const close = () => { root.innerHTML = ''; root.removeEventListener('keydown', trapFocus); delete root.__closeModal; previous?.focus?.(); };
  root.__closeModal = close;
  $('confirm-cancel').addEventListener('click', close);
  $('confirm-ok').addEventListener('click', async () => { close(); await onConfirm(); });
  $('confirm-cancel').focus();
  root.querySelector('.modal-backdrop').addEventListener('click', (event) => { if (event.target.classList.contains('modal-backdrop')) close(); });
  root.addEventListener('keydown', trapFocus);
}
function trapFocus(event) {
  const root = $('modal-root');
  if (event.key === 'Escape') { root.__closeModal?.(); return; }
  if (event.key !== 'Tab') return;
  const focusable = [...$('modal-root').querySelectorAll('button, [href], input, select, textarea, [tabindex="0"]')].filter((node) => !node.disabled);
  if (!focusable.length) return;
  const first = focusable[0], last = focusable.at(-1);
  if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last.focus(); }
  else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
}

/* ── Overflow menu: click, hover-after-open, and full keyboard support ── */
function initMenuBar() {
  const menus = [...document.querySelectorAll('.menu[data-menu]')];
  if (!menus.length) return;
  let openMenu = null;
  const positionPopup = (menu) => {
    const popup = menu.querySelector('.menu-popup');
    popup.style.left = '0px';
    const bounds = popup.getBoundingClientRect();
    popup.style.left = Math.min(0, Math.max(8 - bounds.left, window.innerWidth - 8 - bounds.right)) + 'px';
    popup.style.maxHeight = Math.max(0, window.innerHeight - bounds.top - 8) + 'px';
  };
  const setOpen = (menu, open) => {
    menu.classList.toggle('open', open);
    menu.querySelector('.menu-button').setAttribute('aria-expanded', String(open));
    menu.querySelector('.menu-popup').hidden = !open;
    if (open) positionPopup(menu);
  };
  window.addEventListener('resize', () => { if (openMenu) positionPopup(openMenu); });
  const closeAll = (refocus = false) => {
    const wasOpen = openMenu;
    for (const menu of menus) setOpen(menu, false);
    openMenu = null;
    if (refocus && wasOpen) wasOpen.querySelector('.menu-button').focus();
  };
  for (const menu of menus) {
    const button = menu.querySelector('.menu-button');
    const popup = menu.querySelector('.menu-popup');
    button.addEventListener('click', () => {
      if (openMenu === menu) { closeAll(true); return; }
      closeAll();
      setOpen(menu, true);
      openMenu = menu;
    });
    button.addEventListener('mouseenter', () => {
      if (openMenu && openMenu !== menu) { closeAll(); setOpen(menu, true); openMenu = menu; }
    });
    button.addEventListener('keydown', (event) => {
      const index = menus.indexOf(menu);
      if (event.key === 'ArrowDown' || event.key === 'Enter' || event.key === ' ') {
        event.preventDefault();
        if (openMenu !== menu) { closeAll(); setOpen(menu, true); openMenu = menu; }
        popup.querySelector('.menu-item')?.focus();
      } else if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
        event.preventDefault();
        const delta = event.key === 'ArrowRight' ? 1 : -1;
        const target = menus[(index + delta + menus.length) % menus.length];
        if (openMenu) { closeAll(); setOpen(target, true); openMenu = target; }
        target.querySelector('.menu-button').focus();
      } else if (event.key === 'Escape') { closeAll(true); }
    });
    popup.addEventListener('keydown', (event) => {
      const items = [...popup.querySelectorAll('.menu-item')];
      const index = items.indexOf(document.activeElement);
      if (event.key === 'ArrowDown') { event.preventDefault(); (items[index + 1] || items[0]).focus(); }
      else if (event.key === 'ArrowUp') { event.preventDefault(); (items[index - 1] || items.at(-1)).focus(); }
      else if (event.key === 'Home') { event.preventDefault(); items[0].focus(); }
      else if (event.key === 'End') { event.preventDefault(); items.at(-1).focus(); }
      else if (event.key === 'Escape') { event.preventDefault(); closeAll(true); }
      else if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
        event.preventDefault();
        const current = menus.indexOf(menu);
        const delta = event.key === 'ArrowRight' ? 1 : -1;
        const target = menus[(current + delta + menus.length) % menus.length];
        closeAll(); setOpen(target, true); openMenu = target;
        target.querySelector('.menu-item')?.focus();
      }
    });
    popup.addEventListener('click', (event) => { if (event.target.closest('.menu-item')) closeAll(true); });
  }
  document.addEventListener('click', (event) => { if (openMenu && !event.target.closest('.menu')) closeAll(); });
  document.addEventListener('keydown', (event) => { if (event.key === 'Escape') closeAll(); });
}

let dialogReturnFocus = null;
function openDialog(id) {
  const backdrop = $(id);
  if (!backdrop) return;
  dialogReturnFocus = document.activeElement;
  backdrop.hidden = false;
  backdrop.querySelector('.dialog-close')?.focus();
}
function closeDialog(backdrop) {
  if (typeof backdrop === 'string') backdrop = $(backdrop);
  if (!backdrop) return;
  backdrop.hidden = true;
  const focusTarget = dialogReturnFocus;
  dialogReturnFocus = null;
  focusTarget?.focus?.();
}
function trapDialogFocus(event, container) {
  if (event.key === 'Escape') { event.preventDefault(); closeDialog(container); return; }
  if (event.key !== 'Tab') return;
  const focusable = [...container.querySelectorAll('button, [href], input, select, textarea, [tabindex="0"]')].filter((node) => !node.disabled);
  if (!focusable.length) return;
  const first = focusable[0];
  const last = focusable.at(-1);
  if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last.focus(); }
  else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
}
function initDialogs() {
  for (const [backdropId, closeIds] of [['preferences-dialog', ['close-preferences', 'close-preferences-ok']], ['about-dialog', ['close-about', 'close-about-ok']]]) {
    const backdrop = $(backdropId);
    if (!backdrop) continue;
    for (const closeId of closeIds) $(closeId).addEventListener('click', () => closeDialog(backdrop));
    backdrop.addEventListener('click', (event) => { if (event.target === backdrop) closeDialog(backdrop); });
    backdrop.addEventListener('keydown', (event) => trapDialogFocus(event, backdrop));
  }
}

async function initWindowChrome() {
  const api = window.__TAURI__?.window?.getCurrentWindow?.();
  const wire = (id, action) => $(id)?.addEventListener('click', async () => {
    try { await action?.(); } catch { /* browser/dev preview: no window manager */ }
  });
  wire('chrome-minimize', () => api?.minimize());
  wire('chrome-maximize', () => api?.toggleMaximize());
  wire('chrome-close', () => api?.close());
  wire('installer-exit', cancelInstall);
}

async function boot() {
  initMenuBar();
  initDialogs();
  $('language').value = state.currentLanguage;

  $('theme-json').addEventListener('change', async () => {
    try { const file = await loadFile('theme-json'); const theme = JSON.parse(file.text); applyCustomTheme(theme); toast(`Applied ${theme.name || file.name}.`); }
    catch (error) { toast(errorMessage(error), true); }
  });
  $('theme-css').addEventListener('change', async () => {
    try {
      const file = await loadFile('theme-css');
      document.getElementById('custom-theme-style')?.remove();
      const style = document.createElement('style'); style.id = 'custom-theme-style'; style.textContent = file.text; document.head.append(style);
      state.currentTheme = 'custom'; toast(`Applied ${file.name}.`);
    } catch (error) { toast(errorMessage(error), true); }
  });
  $('language').addEventListener('change', () => setLanguage($('language').value).catch((error) => toast(errorMessage(error), true)));
  $('visual-tab').addEventListener('click', () => setEditorMode('visual'));
  $('toml-tab').addEventListener('click', () => setEditorMode('toml'));
  for (const id of ['package-id', 'package-name', 'package-version', 'package-description', 'package-publisher', 'package-copyright', 'package-homepage', 'source-root', 'output-path', 'runtime-template', 'signing-key', 'key-id', 'hardware-id']) {
    $(id).addEventListener('input', () => { if ($('visual-panel').hidden) { updatePreview(); markUnsaved(); return; } syncEditorFromVisual(); scheduleVisualValidation(); });
  }
  $('detected-wizard-icon')?.addEventListener('change', markUnsaved);
  $('output-build-button').addEventListener('click', () => window.AppWrapStudio?.requestBuild ? window.AppWrapStudio.requestBuild() : buildInstaller());
  $('toolbar-preview').addEventListener('click', () => window.AppWrapStudio?.setupPreview?.('welcome', $('toolbar-preview')));
  $('toolbar-test').addEventListener('click', () => $('run-sandbox').click());
  $('toolbar-build').addEventListener('click', () => window.AppWrapStudio?.requestBuild?.());
  $('toolbar-help').addEventListener('click', () => $('menu-about').click());
  $('menu-file-new').addEventListener('click', () => $('new-manifest').click());
  $('menu-file-open').addEventListener('click', () => $('toolbar-open').click());
  $('wizard-cancel')?.addEventListener('click', () => $('menu-exit').click());
  $('menu-exit').addEventListener('click', () => { window.close(); toast('If the window stays open, close it from the title bar.'); });
  document.addEventListener('keydown', (event) => {
    if (event.defaultPrevented) return;
    const target = event.target;
    const editable = target instanceof window.Element && Boolean(target.closest('input, textarea, select, [contenteditable="true"]'));
    const mod = event.ctrlKey || event.metaKey;
    if (mod && !event.shiftKey && !event.altKey && !editable) {
      const key = event.key.toLowerCase();
      if (key === 'n') { event.preventDefault(); $('new-manifest').click(); }
      else if (key === 'o') { event.preventDefault(); $('toolbar-open').click(); }
      return;
    }
    if (event.key === 'F7') { event.preventDefault(); window.AppWrapStudio?.requestBuild?.(); }
  });
  $('menu-review').addEventListener('click', () => window.AppWrapStudio?.go('review'));
  $('menu-sandbox').addEventListener('click', () => $('run-sandbox').click());
  $('menu-quality').addEventListener('click', () => $('run-quality').click());
  $('menu-preferences').addEventListener('click', () => openDialog('preferences-dialog'));
  $('menu-about').addEventListener('click', () => openDialog('about-dialog'));
  $('copy-output-button').addEventListener('click', async () => {
    const output = $('output-path').value.trim() || `C:\\Dist\\${$('package-name').value.trim() || 'MyApp'}-Setup.exe`;
    try { await navigator.clipboard.writeText(output); toast('Output path copied.'); }
    catch { toast('Could not copy the output path.', true); }
  });
  $('manifest-file').addEventListener('change', async () => {
    try {
      const file = await loadFile('manifest-file');
      if (window.AppWrapProject && !await window.AppWrapProject.confirmDiscardEdits()) return;
      window.AppWrapProject?.startUnnamed();
      window.AppWrapStudio?.resetDerivedProjectState?.();
      $('manifest-editor').value = file.text;
      $('manifest-format').value = file.name.toLowerCase().endsWith('.json') ? 'json' : 'toml';
      setEditorMode('toml');
      syncVisualFromEditor();
      await validateManifest(true); markUnsaved(); toast(`Loaded ${file.name}. Use Save As to keep changes in a project file.`);
    } catch (error) { toast(errorMessage(error), true); }
  });
  $('new-manifest').addEventListener('click', async () => {
    try { const response = await fetch('examples/minimal.toml', { cache: 'no-store' }); if (!response.ok) throw new Error('Example is unavailable.'); const text = await response.text(); if (window.AppWrapProject && !await window.AppWrapProject.confirmDiscardEdits()) return; window.AppWrapProject?.startUnnamed(); window.AppWrapStudio?.resetDerivedProjectState?.(); $('manifest-editor').value = text; $('manifest-format').value = 'toml'; setEditorMode('visual'); await validateManifest(true); markUnsaved(); toast('Example manifest loaded.'); }
    catch (error) { toast(errorMessage(error), true); }
  });
  $('manifest-editor').addEventListener('keydown', (event) => {
    if (event.key === 'Tab') { event.preventDefault(); const editor = event.currentTarget; editor.setRangeText('  ', editor.selectionStart, editor.selectionEnd, 'end'); editor.dispatchEvent(new Event('input', { bubbles: true })); }
  });
  wireManifestValidation();
  $('validate-button').addEventListener('click', () => validateManifest().catch((error) => toast(errorMessage(error), true)));
  $('preview-button').addEventListener('click', async () => {
    try { await validateManifest(true, true); toast('Virtual preview updated. It does not write to the destination.'); }
    catch (error) { toast(errorMessage(error), true); }
  });
  $('verbose-log').addEventListener('change', () => { state.verbose = $('verbose-log').checked; if (state.verbose && !$('log-output').textContent) $('log-output').textContent = 'Verbose logging enabled.\n'; });
  const listen = globalThis.__TAURI__?.event?.listen;
  if (listen) await listen('install://event', (event) => updateHealth(event.payload));
  // A browser-only development preview has no native executable to classify.
  if (!globalThis.__TAURI__?.core?.invoke) { await showCompiler(); return; }
  const mode = await invoke('app_mode');
  if (mode === 'installer') await showInstaller(await invoke('load_package'));
  else if (mode === 'compiler') await showCompiler();
  else throw new Error('Unknown AppWrap executable mode.');
}

initWindowChrome();
boot().catch(async (error) => {
  console.error(error);
  if (startupPresented) { toast(errorMessage(error), true); return; }
  // Classifying/loading a package is not permission to show Studio. A failed
  // startup stays hidden and the native error closes it without any writes.
  document.body.dataset.mode = 'boot';
  if (globalThis.__TAURI__?.core?.invoke) {
    try { await invoke('startup_failed', { reason: errorMessage(error) }); }
    catch (failure) { console.error(failure); } // Native watchdog is the fallback.
  } else {
    toast(errorMessage(error), true);
  }
});
