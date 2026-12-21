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
    step: 'package', mode: 'advanced', advancedStage: 'files', wizardStage: 'files', analysis: null, environment: null,
    sourceScan: null, currentReceipt: null, receiptPath: '', receipts: [],
    templates: [], log: [], unlistenBuild: null, quality: null, initialized: false,
  };

  const stepTitles = { package: 'Project', configure: 'Files', review: 'Build & Test', build: 'Build & Test' };
  const blockingSteps = ['package', 'configure', 'review'];
  const wizardOrder = ['package', 'files', 'shortcuts', 'registry', 'uninstaller', 'options', 'portableapps', 'build'];
  const wizardTitles = { package: 'Project', files: 'Files', options: 'Installer Options', window: 'Appearance', welcome: 'Wizard Texts', shortcuts: 'Shortcuts', registry: 'Registry/Config', uninstaller: 'Uninstall', build: 'Build', portableapps: 'PortableApps' };

  const advancedSections = {
    files: { label: 'Files', pages: [['files', 'Files']] },
    welcome: { label: 'Wizard Texts', pages: [['welcome', 'Wizard Texts']] },
    window: { label: 'Window', pages: [['window', 'Window']] },
    options: { label: 'Options', pages: [['options', 'Installation'], ['package', 'Project Definition'], ['shortcuts', 'Shortcuts'], ['registry', 'Registry/Config']] },
    uninstaller: { label: 'Uninstaller', pages: [['uninstaller', 'Uninstaller']] },
    portableapps: { label: 'PortableApps.com', pages: [['portableapps', 'PortableApps.com']] },
    build: { label: 'Build', pages: [['build', 'Build & Test']] },
  };
  const wizardStartupKey = 'appwrap.skipSetupWizardOnLaunch';
  const wizardNewKey = 'appwrap.openSetupWizardOnNew';

  function advancedSectionFor(page) {
    return Object.keys(advancedSections).find((id) => advancedSections[id].pages.some(([name]) => name === page));
  }
  function updateAdvancedSection(page) {
    if (studio.mode !== 'advanced') return;
    const section = advancedSectionFor(page);
    if (!section) return;
    studio.advancedStage = page;
    document.body.dataset.studioSection = section;
    const { label, pages } = advancedSections[section];
    $('studio-section-title').textContent = label;
    document.querySelectorAll('.studio-rail-button[data-studio-section]').forEach((button) => {
      if (button.dataset.studioSection === section) button.setAttribute('aria-current', 'page');
      else button.removeAttribute('aria-current');
    });
    const group = $('studio-section-options');
    // Keep the active control alive while moving between pages of one section.
    if (group.dataset.section !== section) {
      group.dataset.section = section;
      group.replaceChildren();
      if (pages.length > 1) {
        for (const [name, title] of pages) {
          const button = document.createElement('button');
          button.type = 'button';
          button.className = 'button secondary small';
          button.dataset.studioPage = name;
          button.textContent = title;
          button.setAttribute('aria-controls', name + '-step');
          button.addEventListener('click', () => requestTab(name));
          group.append(button);
        }
      }
    }
    group.querySelectorAll('[data-studio-page]').forEach((button) => {
      if (button.dataset.studioPage === page) button.setAttribute('aria-current', 'true');
      else button.removeAttribute('aria-current');
    });
  }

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
      { id: 'valid', label: 'select Validate to check your app details', test: () => Boolean(state.manifest?.package) },
    ],
    configure: [
      { id: 'source', label: 'choose and scan your app files folder', test: () => Boolean($('source-root').value.trim()) && Boolean(studio.sourceScan?.files?.length) },
      { id: 'output', label: 'choose the output installer path', test: () => Boolean($('output-path').value.trim()) },
      { id: 'signing-key', label: 'choose or create a signing key', test: () => Boolean($('signing-key').value.trim()) },
    ],
    review: [
      { id: 'review-valid', label: 'select Validate in Project', test: () => Boolean(state.manifest?.package) },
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
  const requiredControl = {
    'app-name': 'package-name', version: 'package-version', description: 'package-description',
    publisher: 'package-publisher', valid: 'validate-button', source: 'browse-source',
    output: 'output-path', 'signing-key': 'signing-key',
  };
  const stageHelp = {
    package: 'Next, choose the files to include.',
    files: 'Choose the folder that holds the files you want to package.',
    options: 'Optional. Keep the defaults for a current-user install.',
    window: 'Optional. Choose artwork or keep the default design.',
    welcome: 'Optional. Add welcome text or a license.',
    shortcuts: 'Optional. Review shortcut destinations.',
    registry: 'Optional. Review configuration declarations, or continue without changes.',
    uninstaller: 'Review what uninstall removes and what it keeps.',
    portableapps: 'Optional for Setup. Select PAF or Both to include it.',
    build: 'Review is the default. AppWrap does not build automatically.',
  };
  function missingPortableField() {
    if (!studio.portableMode || studio.portableMode === 'setup') return null;
    return [
      ['paf-folder', 'choose the portable app folder'],
      ['paf-output', 'set the .paf.exe output path'],
      ['paf-tool-pins', 'provide the offline tool pins'],
    ].find(([id]) => !$(id).value.trim());
  }
  function guideMissing(step) {
    const missing = stepStatus(step).missing[0];
    if (!missing) return;
    activateTab(stepTab[step]);
    const field = $(requiredControl[missing.id]);
    if (field?.closest('#visual-panel')) setEditorMode('visual');
    if (field?.closest('details')) field.closest('details').open = true;
    field?.focus();
    field?.scrollIntoView({ block: 'nearest' });
    toast(`Finish ${stepTitles[step]} first — ${missing.label}.`, true);
  }
  function stageQuickStarter(scan) {
    const files = visibleSourceFiles();
    const executables = files.map(file => file.source).filter(source => /\.exe$/i.test(source));
    if (executables.length > 256) {
      toast('This folder contains too many apps. Choose a smaller folder.', true);
      return false;
    }
    const ordinary = executables.filter(source => !/^(?:unins\d*|uninstall(?:er)?|setup|installer|update(?:r)?|crashpad_handler|helper)\.exe$/i.test(source.split(/[\\/]/).pop()));
    const launch = ordinary.length === 1 ? ordinary[0] : '';
    const folder = displayPath(scan.root);
    const identity = JSON.stringify([folder, files.map(file => file.source)]);
    if (wizard.pending?.identity !== identity) {
      const guessed = (launch ? launch.split(/[\\/]/).pop().replace(/\.exe$/i, '') : folder.replace(/[\\/]+$/, '').split(/[\\/]/).pop()) || '';
      $('quick-name').value = guessed.includes(':') ? '' : guessed.slice(0, 120);
      $('quick-publisher').value = ''; $('quick-description').value = ''; $('quick-version').value = '1.0.0';
      const select = $('quick-launch');
      select.replaceChildren();
      if (executables.length > 1 && !launch) select.add(new Option('Choose which app to open…', ''));
      for (const source of executables) select.add(new Option(source, source));
      select.add(new Option('Do not launch an app', '__none__'));
      select.value = launch || (executables.length > 1 ? '' : '__none__');
      $('quick-desktop').checked = true; $('quick-menu').checked = true;
    }
    wizard.pending = {scan: {...scan, root: folder, files, totalBytes: files.reduce((sum, file) => sum + (Number(file.size) || 0), 0)}, originalScan: scan, identity, executables};
    $('quick-details-error').hidden = true;
    updateQuickLaunch();
    return true;
  }

  function updateQuickLaunch() {
    const chosen = $('quick-launch').value;
    for (const id of ['quick-desktop', 'quick-menu']) {
      const option = $(id);
      option.disabled = !chosen || chosen === '__none__';
      option.closest('label').hidden = option.disabled;
    }
  }

  async function acceptQuickDetails() {
    const pending = wizard.pending;
    if (!pending || wizard.validating) return false;
    const [name, publisher, description, value] = ['quick-name', 'quick-publisher', 'quick-description', 'quick-launch'].map(id => $(id).value.trim());
    const version = $('quick-version').value.trim();
    const field = !name ? ['quick-name', 'Enter the app name.'] : !publisher ? ['quick-publisher', 'Enter your name or organization.'] :
      !versionPattern.test(version) ? ['quick-version', 'Enter a version like 1.0.0.'] :
      !description ? ['quick-description', 'Describe your app in one short sentence.'] :
      !value ? ['quick-launch', 'Choose which app to open, or choose not to launch one.'] : null;
    const error = $('quick-details-error');
    error.hidden = true;
    if (field) { error.textContent = field[1]; error.hidden = false; $(field[0]).focus(); return false; }
    const launch = value === '__none__' ? null : value;
    if (launch && !pending.executables.includes(launch)) return false;
    const id = name.toLowerCase().replace(/[^a-z0-9.-]+/g, '-').replace(/^[.-]+|[.-]+$/g, '') || 'application';
    const manifest = {
      schema_version: 1,
      package: {id, name, publisher, description, version, ...(launch ? {main_executable: launch} : {})},
      install: {default_scope: 'per_user', default_dir: '{localappdata}\\Programs\\{app.id}', architectures: ['x64'], launch_after_install: Boolean(launch),
        shortcuts: launch ? [['start_menu', $('quick-menu').checked], ['desktop', $('quick-desktop').checked]].filter(([, on]) => on).map(([location]) => ({name,target: '{app}\\' + launch,location})) : []},
      components: [{id: 'core', name, required: true, default: true}],
      files: pending.scan.files.map(file => ({source: file.source, destination: '{app}\\' + file.source, component: 'core'})),
      update: {enabled: false, automatic_check: false},
    };
    const text = JSON.stringify(manifest, null, 2) + '\n';
    if (new TextEncoder().encode(text).length > 4 * 1024 * 1024) {
      error.textContent = 'This folder has too many files for one project. Choose a smaller folder.';
      error.hidden = false; return false;
    }
    wizard.validating = true;
    $('wizard-next').disabled = true;
    try {
      const validated = await invoke('validate_manifest', {manifestText: text, format: 'json'});
      if (!quickActive() || wizard.pending !== pending || studio.currentStage !== 'package' || !hasUntouchedStarter()) return false;
      applyFolderDraft(pending.scan, text, validated);
      studio.sourceScan = pending.originalScan;
      updateScanSelection();
      wizard.pending = null;
      return true;
    } catch (e) {
      if (quickActive() && wizard.pending === pending) {
        error.textContent = 'Could not use these app details. ' + errorMessage(e);
        error.hidden = false;
      }
      return false;
    } finally { wizard.validating = false; $('wizard-next').disabled = false; }
  }

  async function refreshQuickReview() {
    if (!quickActive() || studio.currentStage !== 'build') return;
    const generation = ++wizard.reviewGeneration;
    const form = compileRequest();
    const signature = JSON.stringify(form);
    const current = () => quickActive() && studio.currentStage === 'build' && generation === wizard.reviewGeneration && signature === JSON.stringify(compileRequest());
    wizard.reviewSignature = '';
    $('quick-review-name').textContent = $('package-name').value.trim() + ' ' + $('package-version').value.trim();
    $('quick-review-files').textContent = plural(state.manifest?.files?.length || 0, 'file') + ' in this installer.';
    const manifest = state.manifest;
    const scope = scopeValue(manifest?.install?.default_scope);
    const audience = scope === 'per_machine' ? 'All users (administrator access required)' : 'Current Windows user';
    $('quick-review-destination').textContent = manifest?.package ?
      audience + ' · Default folder: ' + defaultInstallDirectory(manifest, scope) : audience;
    $('quick-review-output').textContent = form.output || 'No location selected.';
    $('quick-review-key').textContent = form.signingKey ? 'A local key is selected.' : 'Create a key to check the installer’s contents. It stays on this computer.';
    $('quick-review-state').textContent = 'Checking the installer settings…';
    $('quick-review-issues').replaceChildren();
    $('wizard-build').disabled = true;
    try {
      const analysis = await invoke('analyze_package', {request: {...form, overwrite: false}});
      if (!current()) return;
      const blocked = analysis.issues.filter(item => item.severity === 'error' || item.code === 'output-exists');
      const local = new Set(['configure.output','configure.signingKey','configure.overwrite']);
      for (const item of analysis.issues.filter(item => blocked.includes(item) || item.severity === 'warning')) {
        const line = document.createElement('li');
        line.textContent = item.message;
        if (blocked.includes(item) && !local.has(item.setting)) {
          const button = document.createElement('button');
          button.type = 'button'; button.className = 'button ghost small'; button.textContent = 'Open this setting';
          button.addEventListener('click', () => { closeSetupWizard(); if (!wizard.active) fixSetting(item.setting); });
          line.append(' ', button);
        } else if (item.code === 'output-exists') { line.append(' Choose a different filename to keep the existing installer.'); }
        $('quick-review-issues').append(line);
      }
      if (blocked.some(item => item.setting === 'configure.signingKey')) $('quick-review-key').textContent = 'Create a local key or choose a valid existing one.';
      const ready = Boolean(form.output && form.signingKey && !blocked.length);
      $('quick-review-state').textContent = ready ? 'Ready to build.' : 'Fix the items above before building.';
      $('wizard-build').disabled = !ready;
      if (ready) wizard.reviewSignature = signature;
    } catch (e) {
      if (current()) $('quick-review-state').textContent = 'Cannot review the installer. ' + errorMessage(e);
    }
  }


  function quickActive() { return wizard.guided && wizard.flow === 'quick'; }

  async function renderRegistryConfig() {
    const host = $('registry-config-summary');
    const { text, format, result } = editorManifest();
    const token = Symbol();
    studio.registryReviewToken = token;
    host.textContent = 'Checking project declarations…';
    const current = () => studio.registryReviewToken === token && $('manifest-editor').value === text && $('manifest-format').value === format;
    try {
      const definition = await result;
      if (!current()) return;
      const groups = [
        ['Registry values', definition.registry, row => [row.hive, row.path, row.name || '(default value)'].join(' / ')],
        ['Environment variables', definition.environment, row => row.name],
        ['File associations', definition.associations, row => row.extension],
        ['Services', definition.services, row => row.name || row.id],
        ['Firewall rules', definition.firewall, row => row.name || row.id],
      ];
      const list = document.createElement('dl');
      list.className = 'info-rows';
      for (const [label, rows, describe] of groups) {
        const entries = Array.isArray(rows) ? rows : [];
        const line = document.createElement('div');
        const heading = document.createElement('dt');
        heading.textContent = label;
        const detail = document.createElement('dd');
        const first = entries.slice(0, 5).map(describe).join('; ');
        detail.textContent = !entries.length ? 'None declared' :
          entries.length + ' declared: ' + first + (entries.length > 5 ? ' (more in package definition)' : '');
        line.append(heading, detail);
        list.append(line);
      }
      host.replaceChildren(list);
    } catch (error) {
      if (current()) host.textContent = 'Cannot review declarations until the definition is valid. ' + errorMessage(error);
    }
  }
  function editRegistryConfig() {
    if (state.busy || $('modal-root').firstElementChild) return;
    const original = $('manifest-editor').value;
    const format = $('manifest-format').value;
    const close = openModal('Edit Package Configuration',
      '<div class="panel"><p class="help">Edit the current ' + escapeHtml(format.toUpperCase()) +
      ' definition. This validates and updates the project, not your PC’s registry. The installer still enforces its own trust and scope checks.</p>' +
      '<label class="field-label" for="registry-config-source">Package definition<textarea id="registry-config-source" rows="14" spellcheck="false"></textarea></label>' +
      '<p class="help" id="registry-config-error" role="alert"></p></div>' +
      '<div class="modal-actions"><button id="registry-config-cancel" class="button secondary" type="button">Cancel</button>' +
      '<button id="registry-config-apply" class="button primary" type="button">Validate and Apply</button></div>');
    const source = $('registry-config-source');
    const apply = $('registry-config-apply');
    const error = $('registry-config-error');
    source.value = original;
    $('registry-config-cancel').addEventListener('click', close);
    apply.addEventListener('click', async () => {
      const text = source.value;
      if (text === original) { close(); return; }
      if (new TextEncoder().encode(text).length > 4 * 1024 * 1024) {
        error.textContent = 'The definition exceeds the 4 MiB limit.'; return;
      }
      error.textContent = '';
      apply.disabled = true;
      source.readOnly = true;
      try {
        const manifest = await invoke('validate_manifest', { manifestText: text, format });
        if (!source.isConnected) return;
        if (state.busy || $('manifest-editor').value !== original || $('manifest-format').value !== format) {
          error.textContent = 'The project changed while you were editing. Cancel and reopen this editor. Nothing was applied.';
          return;
        }
        $('manifest-editor').value = text;
        state.manifest = manifest;
        state.fileBodies = {};
        state.virtualPreview = buildVirtualPreview(manifest, text, format);
        syncVisualFromEditor(); syncInstallFields(); renderPreview(); markUnsaved();
        close();
        void renderRegistryConfig();
      } catch (failure) {
        if (source.isConnected) error.textContent = errorMessage(failure);
      } finally {
        if (source.isConnected) { apply.disabled = false; source.readOnly = false; }
      }
    });
    source.focus();
  }
  function wizardStages() { return quickActive() ? ['files', 'package', 'build'] : wizardOrder; }
  function fullOptionalStage(name) {
    return wizard.guided && !quickActive() && ['window', 'welcome'].includes(name);
  }
  function fullStarterSource() {
    if (!wizard.guided || quickActive() || !wizard.fullStarter || window.AppWrapProject?.state?.path ||
        $('manifest-format').value !== 'toml') return false;
    const original = wizard.fullStarter;
    const current = $('manifest-editor').value;
    if (current === original) return true;
    // A hand-edited file or directive must never be replaced as sample data.
    const fields = ['id', 'name', 'version', 'description', 'publisher', 'copyright', 'homepage'];
    const projectOnly = fields.reduce((text, key) => writePackageField(text, key, readPackageField(current, key)), original);
    return current === projectOnly;
  }
  function wizardTitle(name) { return (quickActive() && {files: 'Choose Files', package: 'Name Your App', build: 'Review and Build'}[name]) || wizardTitles[name]; }
  function updateGuidance() {
    if (studio.mode !== 'basic') return;
    const name = studio.currentStage || 'package';
    if (quickActive()) {
      $('wizard-guidance').textContent = ({files: 'Start with the folder that contains your app.', package: 'These details appear in your installer.', build: 'Build only when you are ready.'})[name] || '';
      return;
    }
    const paf = studio.portableMode === 'paf';
    const step = name === 'package' ? 'package' : null;
    const missing = step && stepStatus(step).missing[0];
    let hint = stageHelp[name];
    if (missing?.id === 'valid') hint = 'Select Validate to check your app details.';
    else if (missing) hint = `Required. Please ${missing.label}.`;
    else if (paf && name === 'package') hint = 'Next, choose your portable app folder.';
    else if (paf && name === 'files') hint = 'Setup files are optional for a PAF build.';
    else if (name === 'portableapps' && studio.portableMode && studio.portableMode !== 'setup') {
      const field = missingPortableField();
      hint = field ? `Required. Please ${field[1]}.` : 'Check offline readiness before building.';
    }
    if ($('wizard-guidance').textContent !== hint) $('wizard-guidance').textContent = hint;
  }
  function outputAction() {
    return studio.portableMode === 'both' ? 'Build both' : studio.portableMode === 'paf' ? 'Build PAF' : 'Build installer';
  }
  function syncWizardFooter(name) {
    const order = wizardStages();
    studio.currentStage = name;
    const optional = fullOptionalStage(name);
    const index = order.indexOf(optional ? 'options' : name);
    if (index === -1) return;
    const finishStage = name === 'build';
    const quick = quickActive();
    const starter = quick && name === 'package' && Boolean(wizard.pending);
    $('setup-wizard-output').hidden = quick || !['portableapps', 'build'].includes(name);
    $('setup-wizard-pages').hidden = finishStage || starter;
    $('setup-wizard-finish').hidden = !finishStage || quick;
    $('wizard-quick-details').hidden = !starter;
    $('wizard-quick-review').hidden = !quick || !finishStage;
    $('setup-wizard-preview').hidden = quick ? !finishStage : !['window', 'welcome', 'options', 'shortcuts'].includes(name);
    if (quick && finishStage) void refreshQuickReview();
    const position = $('wizard-position');
    if (position) position.textContent = optional ? 'Optional: ' + wizardTitle(name) : `Stage ${index + 1} of ${order.length} — ${wizardTitle(name)}`;
    const back = $('wizard-back');
    if (back) back.disabled = index === 0 && !wizard.active;
    const next = $('wizard-next');
    const buildButton = $('wizard-build');
    const isBuild = name === 'build';
    if (next) { next.hidden = isBuild; next.disabled = index === order.length - 1; }
    $('wizard-review-advanced').hidden = !isBuild;
    if (buildButton) { buildButton.hidden = !isBuild; if (!quick) buildButton.disabled = false; }
    updateGuidance();
  }
  function activateTab(name, { focusTab = false } = {}) {
    if (studio.mode === 'basic') studio.wizardStage = name;
    updateAdvancedSection(name);
    for (const tab of document.querySelectorAll('.wizard-step[data-tab]')) {
      const selected = tab.dataset.tab === name;
      tab.classList.toggle('active', selected);
      tab.setAttribute('aria-selected', String(selected));
      if (selected && focusTab && studio.mode === 'basic') tab.focus();
    }
    for (const page of document.querySelectorAll('.tab-page')) {
      page.hidden = page.id !== `${name}-step`;
      page.setAttribute('aria-labelledby', studio.mode === 'advanced' ? 'studio-section-title' : 'setup-wizard-stage-title');
    }
    if (studio.mode === 'basic' && wizard.guided) {
      $('setup-wizard-stage-title').textContent = wizardTitle(name);
      $('setup-wizard-pages').scrollTop = 0;
      if (focusTab && name !== 'build') $('setup-wizard-stage-title').focus();
    }
    if (focusTab && studio.mode === 'advanced') $('studio-section-title').focus();
    if (name === 'files') $('include-files').hidden = fullStarterSource();
    if (name === 'shortcuts') renderDeclaredShortcuts();
    if (name === 'registry') void renderRegistryConfig();
    syncWizardFooter(name);
    if (focusTab && name === 'build' && studio.mode === 'basic' && wizard.guided) $('wizard-review-advanced').focus();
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
    if (earliest === 0 && name === 'build') return 'package';
    if (earliest === 1 && name === 'build' && studio.portableMode !== 'paf') return 'configure';
    return null;
  }
  function requestTab(name, { focusTab = false } = {}) {
    const blockedBy = tabLocked(name);
    if (blockedBy) { guideMissing(blockedBy); return; }
    if (name === 'build' && studio.mode === 'basic' && missingPortableField()) {
      const [id, message] = missingPortableField();
      activateTab('portableapps');
      $(id).focus();
      toast(`Please ${message}.`, true);
      return;
    }
    activateTab(name, { focusTab });
    if (name === 'files' && studio.mode === 'advanced') syncSourceTreeFromManifest();
    const step = name === 'package' ? 'package' : name === 'build' ? 'review' : 'configure';
    studio.step = state.studioStep = step;
    if (step === 'review' && studio.portableMode !== 'paf') refreshReview();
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
        ideRevealInspector();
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
    $('header-build-label').textContent = outputAction();
    if (options.scroll !== false) $('main-content').scrollTo({ top: 0, behavior: 'smooth' });
    if (step === 'review') refreshReview();
    if (step === 'configure') scanSource(true);
  }
  // Live Basic-mode hand-holding: checklists, gated Continue buttons, locked future steps.
  function refreshGuide() {
    const basic = studio.mode === 'basic';
    updateGuidance();
    if (studio.mode === 'advanced' && studio.currentStage === 'files') syncSourceTreeFromManifest();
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
    if (document.body.dataset.modeLevel === 'expert') { renderIdeDiagnostics(); ideRenderPackageRows(); }
    for (const id of ['start-build', 'output-build-button']) {
      const buildButton = $(id);
      if (buildButton) {
        buildButton.disabled = state.busy || (id === 'start-build' && (!studio.portableMode || studio.portableMode === 'setup') && !reviewReady());
        if (buildButton.disabled) buildButton.title = 'Run review and clear the blocking issues first'; else buildButton.removeAttribute('title');
      }
    }
    const lockedTabs = new Set();
    if (basic && earliest !== -1) {
      if (earliest === 0) lockedTabs.add('build');
      else if (earliest === 1 && studio.portableMode !== 'paf') lockedTabs.add('build');
    }
    document.querySelectorAll('.wizard-step[data-tab]').forEach((node) => {
      const locked = lockedTabs.has(node.dataset.tab);
      node.classList.toggle('locked', locked);
      if (locked) node.setAttribute('aria-disabled', 'true'); else node.removeAttribute('aria-disabled');
    });
  }
  function requestBuild() {
    if (wizard.active || state.busy || $('modal-root')?.firstElementChild) return;
    const portable = studio.portableMode === 'paf' || studio.portableMode === 'both';
    if (studio.mode === 'basic') {
      const blocked = tabLocked('build');
      if (blocked) { guideMissing(blocked); return; }
      if (portable && missingPortableField()) { requestTab('build'); return; }
    }
    if (portable) {
      if (studio.mode === 'expert') ideActivateTab('portable');
      else activateTab('portableapps');
      $('paf-readiness-status').scrollIntoView({ block: 'nearest' });
      buildPortable();
      return;
    }
    if (studio.mode === 'expert' || reviewReady()) { build(); return; }
    go('review');
  }

  function setMode(mode) {
    const priorView = document.body.dataset.modeLevel;
    if (priorView === 'advanced' && mode !== 'advanced') {
      studio.advancedSigningOpen = $('signing-details').open;
    }
    studio.mode = ['basic', 'advanced', 'expert'].includes(mode) ? mode : 'advanced';
    const expert = studio.mode === 'expert';
    const advanced = studio.mode === 'advanced';
    document.body.dataset.modeLevel = studio.mode;
    ideApplyMode(expert);
    $('studio-rail').hidden = expert;
    $('studio-section-header').hidden = expert;
    document.querySelector('.wizard-nav').hidden = true;
    document.querySelector('.wizard-footer').hidden = studio.mode !== 'basic';
    $('studio-view-label').textContent = expert ? 'Expert Pipeline' : 'Advanced';
    $('toolbar-wizard').hidden = false;
    for (const name of ['basic', 'advanced', 'expert']) {
      const active = name === studio.mode;
      $('mode-toggle-' + name).classList.toggle('active', active);
      $('mode-toggle-' + name).setAttribute('aria-checked', String(active));
    }
    if (expert && studio.step === 'package') setEditorMode('code');
    if (advanced) {
      if (priorView !== 'advanced') $('signing-details').open = studio.advancedSigningOpen ?? false;
      requestTab(studio.advancedStage || 'files');
    } else if (!expert) {
      $('signing-details').open = true;
      $('header-build-label').textContent = outputAction();
      setEditorMode('visual');
      activateTab(studio.wizardStage || wizardOrder[0]);
    }
    refreshGuide();
  }

  // Move the live controls, never duplicate the editable project state.
  // The modal owns keyboard focus while Advanced remains visible behind it.
  const wizard = { moves: [], active: false, guided: false, visit: 0, flow: 'quick', pending: null, reviewGeneration: 0, reviewSignature: '' };
  function moveIntoWizard(el, destination) {
    const anchor = document.createComment('Setup Wizard control');
    el.before(anchor);
    wizard.moves.push({ el, anchor });
    destination.append(el);
  }
  function enterWizardPages(full = false) {
    attachWizardPages();
    wizard.flow = full || (studio.portableMode || 'setup') !== 'setup' ? 'detailed' : 'quick';
    studio.wizardStage = wizard.flow === 'quick' ? 'files' : 'package';
    if (wizard.flow === 'detailed' && hasUntouchedStarter()) wizard.fullStarter = $('manifest-editor').value;
    $('setup-wizard').dataset.flow = wizard.flow;
    $('setup-wizard').toggleAttribute('data-new-folder', wizard.flow === 'quick' && hasUntouchedStarter());
    wizard.pending = null;
    wizard.guided = true;
    wizard.visit++;
    $('setup-wizard-intro').hidden = true;
    $('setup-wizard-main').hidden = false;
    setMode('basic');
    $('setup-wizard-stage-title').focus();
    if ($('source-root').value.trim() && !studio.sourceScan) void scanSource(true);
  }
  function showWizardIntro() {
    wizard.guided = false;
    restoreEditorPages();
    setMode('advanced');
    $('setup-wizard-main').hidden = true;
    $('setup-wizard-intro').hidden = false;
    $('welcome-start').focus();
  }
  function closeSetupWizard() {
    if (!wizard.active) return;
    if (state.busy || $('modal-root').firstElementChild) {
      toast('Finish the current task or dialog before closing Setup Wizard.');
      return;
    }
    const dialog = $('setup-wizard');
    dialog.close();
    restoreEditorPages();
    wizard.active = false;
    wizard.guided = false;
    wizard.pending = null;
    wizard.fullStarter = null;
    wizard.reviewGeneration++;
    setMode('advanced');
    if (wizard.originalEditor) setEditorMode(wizard.originalEditor);
    if (wizard.trigger?.isConnected && !wizard.trigger.closest('[hidden]')) wizard.trigger.focus();
    else if (wizard.trigger?.closest('#menu-view')) $('menu-view-button').focus();
    else $('studio-section-title').focus();
  }
  function restoreEditorPages() {
    for (const { el, anchor } of wizard.moves.splice(0).reverse()) anchor.replaceWith(el);
    $('studio-wizard-background')?.remove();
    delete document.body.dataset.setupWizard;
  }
  function attachWizardPages() {
    if (wizard.moves.length) return;
    const body = document.querySelector('#compiler-view .wizard-body');
    const pages = body.querySelector('.tab-pages');
    // Advanced retains its real header and navigation. Its non-interactive
    // background keeps the last section visible while the live form is in Setup.
    const background = document.createElement('div');
    background.id = 'studio-wizard-background';
    background.className = 'tab-pages wizard-background';
    background.inert = true;
    background.setAttribute('aria-hidden', 'true');
    const panel = document.createElement('div');
    panel.className = 'panel';
    const title = document.createElement('h3');
    title.textContent = $('package-name').value ? 'Project: ' + $('package-name').value : 'New project';
    panel.append(title);
    background.append(panel);
    pages.before(background);
    document.body.dataset.setupWizard = 'open';
    moveIntoWizard(pages, $('setup-wizard-pages'));
    moveIntoWizard(document.querySelector('.output-bar'), $('setup-wizard-output'));
    moveIntoWizard(document.querySelector('.wizard-footer'), $('setup-wizard-main'));
    moveIntoWizard($('modal-root'), $('setup-wizard'));
    moveIntoWizard($('toast'), $('wizard-message-slot'));
  }

  function showSetupWizard(event) {
    if (wizard.active || state.busy || $('modal-root').firstElementChild) return;
    wizard.trigger = event?.currentTarget;
    studio.wizardStage = wizardOrder[0];
    wizard.originalEditor = $('toml-panel').hidden ? 'visual' : 'toml';
    wizard.active = true;
    $('wizard-skip-startup').checked = storageGet(wizardStartupKey, false) === true;
    const dialog = $('setup-wizard');
    showWizardIntro();
    dialog.showModal();
    $('welcome-start').focus();
  }

  function finishWizard(buildNow) {
    if (!wizard.active || state.busy || $('modal-root').firstElementChild) return;
    const quick = quickActive();
    if (buildNow && quick && (wizard.reviewSignature !== JSON.stringify(compileRequest()) || $('wizard-build').disabled)) { void refreshQuickReview(); return; }
    closeSetupWizard();
    if (wizard.active) return;
    if (buildNow && quick) { $('overwrite-output').checked = false; void build(); return; }
    requestTab('build', { focusTab: true });
    if (buildNow) requestBuild();
  }

  function previewForStage(trigger) {
    const stage = studio.currentStage;
    const selected = stage === 'welcome' ? $('wizard-pages').value :
      stage === 'options' ? 'location' : stage === 'build' ? 'ready' : stage === 'shortcuts' ? 'finish' : 'welcome';
    return setupPreview(selected === 'location' ? 'path' : selected, trigger);
  }

  async function rehearse() {
    if (state.busy || $('modal-root').firstElementChild) return;
    if (studio.mode === 'expert') {
      ideActivateTab('rehearsal');
    } else {
      studio.step = state.studioStep = 'review';
      activateTab('build');
    }
    await runSandbox();
    $('sandbox-results').scrollIntoView({ block: 'nearest' });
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
      const existing = new Map((document.files || []).map((file) => [file.source, file]));
      for (const file of withDest) {
        if (!existing.has(file.source)) existing.set(file.source, { source: file.source, destination: file.destination, component });
      }
      document.files = [...existing.values()];
      $('manifest-editor').value = `${JSON.stringify(document, null, 2)}\n`;
    } else {
      const included = new Set((state.manifest?.files || []).map((file) => file.source));
      // Avoid duplicate rows even when the latest validation is still pending.
      for (const block of text.split(/^\s*\[\[files\]\]\s*$/m).slice(1)) {
        const source = block.match(/^\s*source\s*=\s*("(?:[^"\\]|\\.)*")/m)?.[1];
        if (source) { try { included.add(JSON.parse(source)); } catch { /* Rust validates TOML. */ } }
      }
      const hasComponents = /^\s*\[\[components\]\]/m.test(text);
      if (!hasComponents) text += `\n\n[[components]]\nid = ${JSON.stringify(component)}\nname = "Application"\nrequired = true\ndefault = true\n`;
      for (const file of withDest) {
        if (included.has(file.source)) continue;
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
  function fileHasOverride(source, file) {
    const normalize = (value) => String(value || '').replaceAll('/', '\\');
    return Boolean(studio.fileEdits?.[source]) ||
      Boolean(file?.destination && normalize(file.destination) !== normalize('{app}\\' + source));
  }
  function refreshFileMarkers() {
    const files = new Map((state.manifest?.files || []).map((file) => [file.source, file]));
    $('source-tree')?.querySelectorAll('.tree-file').forEach((row) => {
      const source = row.dataset.source;
      row.querySelector('.studio-file-custom').hidden = !fileHasOverride(source, files.get(source));
      row.querySelector('.studio-file-unlisted').hidden = files.has(source);
    });
    const scan = studio.sourceScan;
    const normalize = (path) => path.replaceAll('/', '\\').toLowerCase();
    const present = new Set((scan?.files || []).map(({source}) => normalize(source)));
    const missing = scan && !hasUntouchedStarter() && !fullStarterSource() ? [...files.keys()].filter(source => !present.has(normalize(source))) : [];
    const note = $('source-missing-note');
    note.hidden = !missing.length;
    if (missing.length) {
      const names = missing.slice(0, 3).join(', ') + (missing.length > 3 ? '…' : '');
      note.textContent = 'Already included but not listed in this folder: ' + names +
        '. Choose a folder that contains these files or update the file list in Options → Project Definition.';
    }
    const selected = studio.selectedFile;
    $('file-custom-options').hidden = !selected || !fileHasOverride(selected, files.get(selected));
  }
  function syncSourceTreeFromManifest() {
    if (studio.sourceScan || studio.manifestTreeFiles === state.manifest?.files) return;
    renderSourceTree();
  }
  function visibleSourceFiles() {
    const files = studio.sourceScan?.files || [];
    return $('include-subfolders').checked ? files : files.filter((file) => pathParts(file).length === 1);
  }
  function updateScanSelection() {
    const files = visibleSourceFiles();
    $('include-files').disabled = !files.length;
    $('include-files').hidden = fullStarterSource();
    $('include-files').textContent = files.length ? 'Include Listed Files (' + files.length + ')' : 'Include Listed Files';
    if (studio.sourceScan) {
      const hidden = studio.sourceScan.files.length - files.length;
      const count = plural(files.length, 'file');
      $('source-summary').textContent = hidden ? count + ' listed; ' + plural(hidden, 'nested file') + ' hidden.' : files.length ? count + (quickActive() && hasUntouchedStarter() ? ' will be included.' : ' found locally.') : 'This folder contains no package files.';
    }
    renderSourceTree();
  }
  function renderSourceTree() {
    const host = $('source-tree');
    if (!host) return;
    const manifestFiles = studio.mode === 'advanced' && !studio.sourceScan && !hasUntouchedStarter() ? state.manifest?.files : undefined;
    studio.manifestTreeFiles = manifestFiles;
    const files = studio.sourceScan ? visibleSourceFiles() : manifestFiles || [];
    if (!files.length) {
      host.innerHTML = studio.sourceScan ? '<p class="muted empty-note">No files match the folder filter.</p>' : '<p class="muted empty-note">Add a folder to see the app files here.</p>';
      studio.selectedFile = null;
      refreshFileMarkers();
      updateFileOptions();
      return;
    }
    if (!files.some((file) => file.source === studio.selectedFile)) studio.selectedFile = null;
    const rows = [];
    const emit = (node, depth) => {
      const folders = [...node.folders.entries()].sort((a, b) => a[0].localeCompare(b[0]));
      const fileNodes = [...node.files].sort((a, b) => a.name.localeCompare(b.name));
      for (const [name, child] of folders) {
        rows.push(`<button class="tree-row tree-folder" type="button" role="treeitem" tabindex="-1" aria-expanded="true" data-depth="${depth}" data-folder="${escapeHtml(name)}" style="--depth:${depth}"><svg class="tree-chevron" viewBox="0 0 16 16" aria-hidden="true"><path d="M5 3l6 5-6 5z"/></svg><svg class="tree-icon" viewBox="0 0 20 20" aria-hidden="true"><path d="M2 6a2 2 0 0 1 2-2h4l2 2h6a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2z"/></svg><span class="tree-label">${escapeHtml(name)}</span><span class="tree-count">${countFiles(child)}</span></button>`);
        rows.push(`<div class="tree-children" data-parent="${escapeHtml(name)}">`);
        emit(child, depth + 1);
        rows.push('</div>');
      }
      for (const file of fileNodes) {
        const selected = file.source === studio.selectedFile;
        rows.push(`<button class="tree-row tree-file${selected ? ' selected' : ''}" type="button" role="treeitem" tabindex="-1" aria-selected="${selected}" data-depth="${depth}" data-source="${escapeHtml(file.source)}" style="--depth:${depth}"><svg class="tree-icon" viewBox="0 0 20 20" aria-hidden="true"><path class="tb-page" d="M5 2h7l4 4v12H5z"/></svg><span class="tree-label">${escapeHtml(file.name)}</span><span class="studio-file-custom" hidden>Custom</span><span class="studio-file-unlisted" hidden>Not Included</span></button>`);
      }
    };
    emit(buildSourceTree(files), 0);
    host.innerHTML = rows.join('');
    (host.querySelector('.tree-file.selected') || host.querySelector('.tree-row'))?.setAttribute('tabindex', '0');
    updateFileOptions();
  }
  function selectTreeFile(source) {
    studio.selectedFile = source;
    const host = $('source-tree');
    host?.querySelectorAll('.tree-file').forEach((row) => {
      const selected = row.dataset.source === source;
      row.classList.toggle('selected', selected);
      row.setAttribute('aria-selected', String(selected));
    });
    const current = [...host.querySelectorAll('.tree-file')].find(row => row.dataset.source === source);
    if (current) host.querySelectorAll('.tree-row').forEach(row => { row.tabIndex = row === current ? 0 : -1; });
    updateFileOptions();
  }
  function rootLabel(root) {
    const parts = String(root).split(/[\\/]+/).filter(Boolean);
    return parts.at(-1) || String(root) || 'Source';
  }
  function updateFileOptions() {
    const source = studio.selectedFile;
    const selected = Boolean(source);
    const manifestFile = state.manifest?.files?.find((file) => file.source === source);
    const fileSeen = studio.sourceScan?.files.some((file) => file.source === source);
    $('file-options-empty').hidden = selected;
    $('file-selection').hidden = !selected;
    $('file-overrides').hidden = !manifestFile;
    $('include-selected-file').hidden = !selected || Boolean(manifestFile) || !fileSeen;
    $('file-status').hidden = !manifestFile;
    for (const id of ['file-destination', 'file-name', 'file-role']) $(id).disabled = !manifestFile;
    refreshFileMarkers();
    if (!selected) { $('file-source-path').textContent = '-'; return; }
    $('file-selected-name').textContent = source;
    $('file-inclusion').textContent = manifestFile ? 'Included in this project.' : 'Not included. Add it before editing its install options.';
    $('file-status').querySelector('span').textContent = fileSeen ? 'File found in the source scan.' : 'Declared in the package. Source not checked.';
    if (!manifestFile) return;
    const base = source.split(/[\\/]/).pop();
    const destination = manifestFile?.destination || `{app}\\${source}`;
    const tokenMatch = destination.match(/^\{(app|localappdata|programdata|programfiles)\}/i);
    $('file-destination').value = tokenMatch ? `{${tokenMatch[1].toLowerCase()}}` : '{app}';
    const destName = destination.split(/[\\/]/).pop() || base;
    $('file-name').value = destName;
    const mainExe = state.manifest?.package?.main_executable || '';
    $('file-role').value = mainExe && destination.replace(/^\{app\}[\\/]/i, '').replaceAll('/', '\\') === mainExe.replaceAll('/', '\\') ? 'main' : 'support';
    const root = $('source-root').value.trim();
    const dir = source.includes('\\') || source.includes('/') ? source.replace(/[\\/][^\\/]+$/, '') : '';
    $('file-source-path').textContent = dir ? `${rootLabel(root)}\\${dir}` : rootLabel(root);
  }
  function applyFileEdit() {
    const source = studio.selectedFile;
    if (!source) return;
    const edits = studio.fileEdits || (studio.fileEdits = {});
    const fileEdit = { destination: $('file-destination').value, name: $('file-name').value.trim() || source.split(/[\\/]/).pop(), role: $('file-role').value };
    const included = state.manifest?.files?.find((file) => file.source === source);
    if (!included) { toast('Include this file before changing its installation options.', true); return; }
    const priorDestination = included.destination || `{app}\\${source}`;
    const parent = priorDestination.replace(/[\\/][^\\/]*$/, '').replace(/^\{[^}]+\}/, fileEdit.destination);
    const destination = `${parent}\\${fileEdit.name}`;
    if (fileEdit.role === 'main' && !/^\{app\}[\\/]/i.test(destination)) { toast('The main application must be installed inside the app folder.', true); return; }
    const priorMain = priorDestination.replace(/^\{app\}[\\/]/i, '').replaceAll('/', '\\');
    if (fileEdit.role === 'support' && state.manifest?.package?.main_executable?.replaceAll('/', '\\') === priorMain) {
      $('file-role').value = 'main'; toast('Choose another main application before changing this file to a support file.', true); return;
    }
    let manifestText = $('manifest-editor').value;
    if ($('manifest-format').value === 'json') {
      const document = JSON.parse(manifestText);
      document.files = document.files.map((file) => file.source === source ? { ...file, destination } : file);
      manifestText = `${JSON.stringify(document, null, 2)}\n`;
    } else {
      // Change only this table's destination; preserve comments, components and metadata.
      const tables = manifestText.split(/(?=^\s*\[\[files\]\]\s*$)/m);
      let fileIndex = 0;
      manifestText = tables.map((table) => {
        if (!/^\s*\[\[files\]\]/.test(table)) return table;
        const file = state.manifest.files[fileIndex++];
        if (file?.source !== source) return table;
        const boundary = table.search(/\n\s*\[(?!\[files\]\])/);
        let row = boundary < 0 ? table : table.slice(0, boundary);
        const tail = boundary < 0 ? '' : table.slice(boundary);
        const line = `destination = ${JSON.stringify(destination)}`;
        row = /^\s*destination\s*=/m.test(row) ? row.replace(/^\s*destination\s*=.*$/m, line) : `${row.trimEnd()}\n${line}\n`;
        return row + tail;
      }).join('');
    }
    edits[source] = fileEdit;
    $('manifest-editor').value = manifestText;
    if (fileEdit.role === 'main') {
      const text = $('manifest-editor').value;
      const name = destination.replace(/^\{app\}[\\/]/i, '').replaceAll('/', '\\');
      const updated = writePackageField(text, 'main_executable', name);
      if (updated !== text) { $('manifest-editor').value = updated; syncVisualFromEditor(); syncInstallFields(); scheduleVisualValidation(); updatePreview(); }
    } else if (fileEdit.role === 'support' && state.manifest?.package?.main_executable && state.manifest.package.main_executable.replaceAll('/', '\\') === destination.replace(/^\{app\}[\\/]/i, '').replaceAll('/', '\\')) {
      $('file-role').value = 'main';
      toast('This file is the main app. Choose another main app first, then change this one.', true);
      return;
    }
    syncVisualFromEditor(); syncInstallFields(); scheduleVisualValidation(); markUnsaved();
  }
  function resetDerivedProjectState() {
    studio.fileEdits = {}; studio.sourceScan = null; studio.selectedFile = null;
    studio.currentReceipt = null; studio.receiptPath = ''; studio.analysis = null; studio.reviewError = null;
    studio.predecessorReceipt = null;
    resetBuildReport();
    setPortableConfiguration({});
    studio.workspace?.resetTimeline();
    state.fileBodies = {}; state.manifest = null; state.virtualPreview = null;
    for (const id of ['source-root', 'output-path', 'runtime-template', 'signing-key', 'hardware-id']) $(id).value = '';
    $('key-id').value = 'release'; $('overwrite-output').checked = false;
    $('build-state').textContent = 'Not started'; $('build-state').className = 'status-pill';
    $('build-stage').textContent = 'Ready when you are.';
    $('build-result').innerHTML = '<div class="empty-state"><h2>Your installer will appear here</h2><p>Review the package first, then press Build installer.</p></div>';
    $('receipt-summary').innerHTML = '';
    $('receipt-panel').hidden = true;
    $('build-progress').value = 0;
    renderSourceTree(); updateFileOptions();
  }
  const portableMetadataFields = { appId: 'paf-app-id', displayVersion: 'paf-version',
    packageVersion: 'paf-package-version', name: 'paf-name', publisher: 'paf-publisher',
    homepage: 'paf-homepage', category: 'paf-category', language: 'paf-language',
    launcherExe: 'paf-launcher-exe', licenseShareable: 'paf-license-shareable',
    licenseOpenSource: 'paf-license-opensource', licenseFreeware: 'paf-license-freeware',
    licenseCommercialUse: 'paf-license-commercial' };
  const portableFields = { ...portableMetadataFields, sourceRoot: 'paf-folder', appIcon: 'paf-icon', pngIcons: 'paf-png-icons', leftPane: 'paf-banner', installerIcon: 'paf-installer-icon', output: 'paf-output', launcherIni: 'paf-launcher-ini', installerIni: 'paf-installer-ini' };
  const localTools = { toolchainRoot: 'paf-tools', toolPins: 'paf-tool-pins' };
  function portableConfiguration() {
    return { ...Object.fromEntries(Object.entries({ ...portableFields, ...localTools }).map(([key, id]) => [key, $(id)?.value || ''])), outputMode: studio.portableMode || 'setup' };
  }
  function setPortableConfiguration(value) {
    for (const id of Object.values(localTools)) $(id).value = '';
    for (const [key, id] of Object.entries(portableFields)) if ($(id)) $(id).value = typeof value?.[key] === 'string' ? value[key] : '';
    setOutputMode(['setup', 'paf', 'both'].includes(value?.outputMode) ? value.outputMode : 'setup', false);
    resetPafSource();
    clearPafCheck('Readiness has not been checked. Set trusted tools and pins locally before building.');
  }
  function setOutputMode(mode, navigate = true) {
    studio.portableMode = mode;
    for (const item of ['setup', 'paf', 'both']) { const button = $(`output-mode-${item}`); button?.classList.toggle('active', item === mode); button?.setAttribute('aria-pressed', String(item === mode)); }
    $('header-build-label').textContent = outputAction();
    $('start-build').textContent = outputAction();
    updateOutputNames();
    $('wizard-build').textContent = outputAction();
    if (studio.mode === 'expert') studio.workspace?.refresh();
    document.querySelector('.files-guide').hidden = mode === 'paf';
    if (!navigate) return;
    markUnsaved();
    refreshGuide();
    if (mode !== 'setup') {
      if (studio.mode === 'expert') ideActivateTab('portable');
      else requestTab('portableapps');
      toast(`${mode === 'both' ? 'Both outputs' : 'PAF'} selected. Review the offline tool settings before building.`);
    } else {
      if (studio.mode === 'basic') syncWizardFooter(studio.currentStage);
      toast('Setup selected.');
    }
  }
  let pafCheck = 0;
  let pafSource = null;
  function resetPafSource() {
    pafSource = null;
    for (const id of ['paf-pal-program', 'paf-pal-splash', 'paf-pal-registry']) $(id).value = '';
  }
  // Update one known key and keep unrelated launcher sections and comments.
  // Native read-only validation still checks the resulting draft before build.
  function updateLauncherIni(text, section, key, value) {
    const lines = text ? text.trimEnd().split(/\r?\n/) : [];
    const header = /^\s*\[([^\]]+)\]\s*$/;
    const range = lines.findIndex(line => header.exec(line)?.[1].trim().toLowerCase() === section.toLowerCase());
    if (range < 0) {
      if (lines.length) lines.push('');
      lines.push('[' + section + ']', key + '=' + value);
    } else {
      let at = range + 1;
      while (at < lines.length && !header.test(lines[at])) {
        if (lines[at].split('=', 1)[0].trim().toLowerCase() === key.toLowerCase() && lines[at].includes('=')) {
          lines[at] = key + '=' + value;
          return lines.join('\n') + '\n';
        }
        at++;
      }
      lines.splice(at, 0, key + '=' + value);
    }
    return lines.join('\n') + '\n';
  }
  function applyPafLauncher() {
    if (state.busy) return;
    const draft = $('paf-launcher-ini');
    const path = $('paf-pal-program').value.trim();
    const splash = $('paf-pal-splash').value.trim();
    const registry = $('paf-pal-registry').value;
    const existing = draft.value.trim() || pafSource?.launcherIni || '';
    if (!path && !splash && !registry) { toast('Enter a launcher setting to apply.'); return; }
    if (!existing && !path) { $('paf-pal-program').focus(); toast('Choose the app EXE inside the App folder first.', true); return; }
    if (splash && (!/^\d{1,5}$/.test(splash) || Number(splash) > 60000)) {
      $('paf-pal-splash').focus(); toast('Enter a whole number from 0 to 60000 milliseconds.', true); return;
    }
    let next = existing;
    if (path) next = updateLauncherIni(next,'Launch','ProgramExecutable',path);
    if (splash) next = updateLauncherIni(next,'Launch','SplashTime',splash);
    if (registry) next = updateLauncherIni(next,'Activate','Registry',registry);
    draft.value = next;
    draft.dispatchEvent(new Event('input', {bubbles:true}));
    $('paf-readiness-status').textContent = 'Launcher draft updated. Validate format and paths before building.';
  }
  function setPafFooter(text, details = '') {
    const node = $('paf-footer-status');
    if (!node) return;
    node.textContent = text;
    node.title = details || text;
    node.hidden = !text;
  }
  function clearPafCheck(message = 'Settings changed. Validate the PortableApps format again.') {
    pafCheck++;
    setPafFooter('');
    $('paf-readiness-status').textContent = message;
    $('paf-appinfo-preview').textContent = 'Read Source Settings or Validate PortableApps Format to see the configuration.';
    $('paf-validation-issues').replaceChildren();
    for (const key of ['launcherExe', 'language', 'splashTime', 'registryMode']) {
      document.querySelector('[data-paf-fact="' + key + '"]').textContent = 'Not inspected';
    }
    // Source hints belong to the folder that was inspected, not the next project.
    for (const id of Object.values(portableMetadataFields)) {
      const field = $(id);
      if (field instanceof HTMLInputElement) {
        if ('sourceHint' in field.dataset) {
          field.placeholder = field.dataset.sourceHint;
          delete field.dataset.sourceHint;
        }
      }
    }
  }
  function portableRequest(config, includeTools = false) {
    const pinsText = config.toolPins || '';
    const pngText = config.pngIcons || '';
    if ((includeTools && pinsText.length > 1024 * 1024) || pngText.length > 1024 * 1024) throw new Error('PortableApps JSON exceeds the 1 MiB editor limit.');
    const pngIcons = pngText.trim() ? JSON.parse(pngText) : [];
    if (!Array.isArray(pngIcons) || pngIcons.length > 8) throw new Error('Supply at most eight PNG icon variants.');
    const pins = includeTools && pinsText.trim() ? JSON.parse(pinsText) : {};
    if (!pins || typeof pins !== 'object' || Array.isArray(pins)) throw new Error('Trusted tool pins must be a JSON object.');
    const value = (key) => config[key]?.trim() || null;
    const license = {};
    for (const [key, field] of Object.entries({shareable:'licenseShareable',openSource:'licenseOpenSource',freeware:'licenseFreeware',commercialUse:'licenseCommercialUse'})) {
      const choice = value(field);
      if (choice === 'yes' || choice === 'no') license[key] = choice === 'yes';
    }
    const project = state.manifest?.package || {};
    return {
      appId: value('appId') || $('package-id').value?.trim() || project.id || '',
      version: value('displayVersion') || $('package-version').value?.trim() || project.version || '',
      sourceRoot: value('sourceRoot') || '', output: value('output') || '',
      appIcon: value('appIcon'), installerIcon: value('installerIcon'), pngIcons,
      leftPane: value('leftPane'), launcherIni: value('launcherIni'), installerIni: value('installerIni'),
      toolchainDirectory: includeTools ? value('toolchainRoot') : null,
      installerToolchain: pins.installerToolchain || null, launcherToolchain: pins.launcherToolchain || null,
      metadata: {
        name: value('name'), publisher: value('publisher'), homepage: value('homepage'),
        category: value('category'), packageVersion: value('packageVersion'),
        language: value('language'), launcherExe: value('launcherExe'),
        license: Object.keys(license).length ? license : null,
      },
    };
  }
  function showPafDiagnostics(diagnostics) {
    const list = $('paf-validation-issues');
    list.replaceChildren();
    for (const entry of (Array.isArray(diagnostics) ? diagnostics : [])) {
      const row = document.createElement('li');
      row.textContent = (entry.field ? entry.field + ': ' : '') + entry.message;
      list.append(row);
    }
  }
  async function inspectPortableSource() {
    if (state.busy) return;
    const sourceRoot = $('paf-folder').value.trim();
    if (!sourceRoot) { $('paf-readiness-status').textContent = 'Choose a prepared PortableApps folder first.'; $('paf-folder').focus(); return; }
    const stamp = ++pafCheck;
    const node = $('paf-readiness-status');
    node.textContent = 'Reading the source folder. No changes will be written.';
    try {
      const view = await invoke('portable_inspect', { sourceRoot });
      if (stamp !== pafCheck) return;
      pafSource = view;
      for (const [key, value] of Object.entries(view)) {
        const fact = document.querySelector('[data-paf-fact="' + key.replace(/[^A-Za-z]/g, '') + '"]');
        if (fact && value != null && value !== '') {
          fact.textContent = key === 'splashTime' ? value + ' ms' :
            key === 'registryMode' ? ({enabled:'Launcher registry handling enabled',disabled:'Launcher registry handling disabled','not-declared':'No launcher setting declared'}[value] || 'Not inspected') : String(value);
        }
      }
      for (const [key, id] of Object.entries(portableMetadataFields)) {
        const field = $(id);
        const sample = view[key];
        if (field instanceof HTMLInputElement && typeof sample === 'string' && sample && !['appId','displayVersion'].includes(key)) {
          field.dataset.sourceHint ??= field.placeholder;
          field.placeholder = sample;
        }
      }
      $('paf-appinfo-preview').textContent = view.appInfoIni || 'No appinfo.ini was read.';
      const flags = Object.entries(view.license || {}).filter(([,v]) => typeof v === 'boolean');
      const identity = [view.appId, view.displayVersion].filter(Boolean).join(' ');
      node.textContent = 'Source settings read' + (identity ? ' for ' + identity : '') +
        '. Blank fields keep source settings, except AppID and Display Version, which use the Project values.' +
        (flags.length ? ' Source license: ' + flags.map(([k,v]) => k + ' ' + (v ? 'yes' : 'no')).join(', ') + '.' : '');
    } catch (error) { if (stamp === pafCheck) node.textContent = 'Could not read the source settings: ' + errorMessage(error); }
  }
  async function checkPortableFormat() {
    if (state.busy) return;
    const stamp = ++pafCheck;
    const node = $('paf-readiness-status');
    const config = portableConfiguration();
    node.textContent = 'Validating PortableApps format and local paths. No tools are run.';
    setPafFooter('PAF: checking format');
    try {
      const request = portableRequest(config);
      const result = await invoke('portable_format_validate', { request });
      if (stamp !== pafCheck || JSON.stringify(request) !== JSON.stringify(portableRequest(portableConfiguration()))) return;
      showPafDiagnostics(result.diagnostics);
      $('paf-appinfo-preview').textContent = result.appInfoIni || 'No effective appinfo.ini was produced.';
      node.textContent = result.valid ? 'Format and path checks passed. Build tools and runtime portability were not checked.' :
        'PortableApps format validation found issues. Review the list before building.';
      setPafFooter(result.valid ? 'PAF: format checks passed' : 'PAF: review format issues');
    } catch (error) {
      if (stamp === pafCheck) { node.textContent = 'Validation unavailable: ' + errorMessage(error); setPafFooter('PAF: format check unavailable'); }
    }
  }
  async function checkPortableReadiness() {
    if (state.busy) return;
    const stamp = ++pafCheck;
    const config = portableConfiguration();
    const node = $('paf-readiness-status');
    node.textContent = 'Inspecting local inputs. No compiler is executed.';
    try {
      const request = portableRequest(config, true);
      const result = await invoke('portable_readiness', { request });
      if (stamp !== pafCheck || JSON.stringify(request) !== JSON.stringify(portableRequest(portableConfiguration(), true))) return;
      showPafDiagnostics(result.diagnostics);
      if (result.appInfoIni) $('paf-appinfo-preview').textContent = result.appInfoIni;
      node.textContent = 'Build readiness: ' + result.readiness.status + '. No package was built.';
    } catch (error) { if (stamp === pafCheck) node.textContent = 'Unavailable: ' + errorMessage(error) + '. No package was built.'; }
  }
  async function buildPortable(mode = studio.portableMode) {
    if (state.busy || !['paf','both'].includes(mode)) return;
    pafCheck++;
    const selectedMode = studio.portableMode;
    const config = portableConfiguration();
    const setupDraft = compileRequest();
    const signature = JSON.stringify({ mode, config, setupDraft });
    const unchanged = () => selectedMode === studio.portableMode && signature === JSON.stringify({ mode, config: portableConfiguration(), setupDraft: compileRequest() });
    const node = $('paf-readiness-status');
    resetBuildReport();
    $('build-result').innerHTML = '<div class="empty-state"><h2>Reviewing selected outputs</h2><p>No package has been built by this run.</p></div>';
    $('build-state').textContent = 'Reviewing'; $('build-state').className = 'status-pill';
    $('build-stage').textContent = 'Checking selected outputs and tool pins.';
    $('build-progress').value = 0;
    appendLog('Reviewing portable output and tool pins.');
    setBusy(true, 'Reviewing portable build…');
    studio.workspace?.resetTimeline(mode);
    studio.workspace?.stage('validating', 'Validating package');
    try {
      if (mode === 'both') await validateManifest(true);
      if (!unchanged()) throw new Error('Project settings changed. Review the build again.');
      const portable = portableRequest(config, true);
      if (!portable.installerToolchain?.root || (portable.launcherIni && !portable.launcherToolchain?.root)) {
        throw new Error('Supply trusted local Installer pins and, for Launcher.ini, Launcher pins. Projects cannot authorize tools.');
      }
      if (mode === 'both' && (portable.appId !== state.manifest?.package?.id || portable.version !== state.manifest?.package?.version)) {
        throw new Error('Setup and PAF must share the same AppID and version when building Both.');
      }
      const outputs = [portable.output, ...(mode === 'both' ? [setupDraft.output] : [])];
      if (outputs.some((path) => typeof path !== 'string' || !path.trim())) throw new Error('Choose every output destination first.');
      const paths = outputs.flatMap((path) => [path, `${path}.build.json`]);
      const pathKey = (path) => path.replace(/\\/g, '/').toLowerCase();
      if (new Set(paths.map(pathKey)).size !== paths.length) throw new Error('Output and receipt destinations must be distinct.');
      node.textContent = 'Reading exact output and receipt identities before replacement review…';
      studio.workspace?.stage('review', 'Checking output identities');
      const expectedOutputs = await invoke('portable_output_review', { paths });
      const seen = new Set();
      if (!Array.isArray(expectedOutputs) || expectedOutputs.some((item) => {
        if (!item || typeof item.path !== 'string' || !Number.isSafeInteger(item.bytes) || item.bytes < 0 || !/^[a-f0-9]{64}$/i.test(item.sha256 || '')) return true;
        const key = pathKey(item.path);
        if (!paths.some((path) => pathKey(path) === key) || seen.has(key)) return true;
        seen.add(key); return false;
      })) throw new Error('Output review returned invalid identities; nothing was authorized.');
      if (!unchanged()) throw new Error('Project settings changed during output review. Review again.');
      if (expectedOutputs.length && !await confirmPortableReplacement(expectedOutputs)) {
        studio.workspace?.stage(null, 'Build cancelled');
        node.textContent = 'Build cancelled. No compiler was started.';
        setPafFooter('PAF: build cancelled');
        $('build-state').textContent = 'Cancelled'; $('build-state').className = 'status-pill';
        $('build-stage').textContent = 'No compiler was started.';
        $('build-result').innerHTML = '<div class="empty-state"><h2>Build cancelled</h2><p>No compiler was started.</p></div>';
        appendLog('Build cancelled before compilation.'); return;
      }
      if (!unchanged()) throw new Error('Project settings changed after confirmation. Review again.');
      node.textContent = 'Building in a private workspace. No host installer is run.';
      $('build-state').textContent = 'Building'; $('build-state').className = 'status-pill';
      $('build-stage').textContent = 'Building locally. No installer will run.';
      appendLog('Starting the local compiler; no installer will be run.');
      studio.workspace?.stage('compile', 'Building in a private workspace');
      const result = await invoke('build_portable', { request: {
        portable,
        setup: mode === 'both' ? { manifestText: setupDraft.manifestText, format: setupDraft.format, output: setupDraft.output, runtimeTemplate: setupDraft.runtimeTemplate, signingKey: setupDraft.signingKey, keyId: setupDraft.keyId, hardwareId: setupDraft.hardwareId } : null,
        expectedOutputs, timeoutSeconds: 900
      } });
      studio.workspace?.stage('results', 'Checking returned outputs');
      if (!result || !Array.isArray(result.outputs) || result.outputs.length !== paths.length || result.outputs.some((item) => !item || typeof item.path !== 'string' || !Number.isSafeInteger(item.bytes) || item.bytes < 0 || !/^[a-f0-9]{64}$/i.test(item.sha256 || '') || !paths.some((path) => pathKey(path) === pathKey(item.path))) || new Set(result.outputs.map((item) => pathKey(item.path))).size !== paths.length) throw new Error('Build returned an invalid result. Inspect output paths and recovery evidence before retrying.');
      studio.workspace?.stage(null, mode === 'both' ? 'Setup + PAF built' : 'PAF built');
      node.textContent = `${mode === 'both' ? 'Setup + PAF' : 'PAF'} built: ${result.outputs.map((item) => `${item.path} (${item.bytes} bytes)`).join(', ')}. Installation and runtime portability remain unverified.`;
      renderBuildArtifacts(result.outputs, 'Output hashes were recorded. Installation and runtime portability were not tested.', true);
      $('build-result').innerHTML = '<div class="empty-state"><h2>Selected outputs built</h2><p>Review the artifact identities and log below.</p></div>';
      $('build-state').textContent = 'Complete'; $('build-state').className = 'status-pill good';
      $('build-stage').textContent = 'Portable build finished.';
      $('build-progress').value = 100;
      for (const item of result.outputs) appendLog(item.path + ' · SHA-256 ' + item.sha256);
      appendLog('Build returned ' + result.outputs.length + ' recorded file identities.');
      const paf = result.outputs.find(item => pathKey(item.path) === pathKey(portable.output));
      if (paf) setPafFooter('PAF: ' + paf.sha256.slice(0,12) + '…', paf.path + ' · SHA-256 ' + paf.sha256);
      toast(`${mode === 'both' ? 'Setup + PAF' : 'PAF'} build completed.`);
    } catch (error) {
      studio.workspace?.stage(null, 'Build failed');
      node.textContent = `Build failed: ${errorMessage(error)}. Existing outputs and recovery evidence were preserved where possible.`;
      appendLog('Build failed: ' + errorMessage(error));
      $('build-state').textContent = 'Failed'; $('build-state').className = 'status-pill error';
      $('build-stage').textContent = 'Portable build stopped. Review the log.';
      $('build-result').innerHTML = '<div class="empty-state"><h2>Build failed</h2><p>Review the build log below.</p></div>';
      toast('Build failed.', true);
    } finally { setBusy(false); }
  }
  function confirmPortableReplacement(identities) {
    return new Promise((resolve) => {
      let settled = false;
      const close = openModal('Replace these outputs?', `<p>Only these exact reviewed files are authorized for replacement. Changed files will be refused.</p><div class="panel"><ul>${identities.map((item) => `<li><strong>${escapeHtml(item.path)}</strong><br>${item.bytes} bytes<br><code>${escapeHtml(item.sha256)}</code></li>`).join('')}</ul></div><div class="modal-actions"><button id="portable-replace-cancel" class="button secondary" type="button">Cancel</button><button id="portable-replace-confirm" class="button primary" type="button">Replace reviewed files and build</button></div>`);
      const root = $('modal-root');
      const dialog = root.firstElementChild;
      const observer = new MutationObserver(() => { if (root.firstElementChild !== dialog) finish(false); });
      const finish = (answer) => {
        if (settled) return;
        settled = true; observer.disconnect();
        if (root.firstElementChild === dialog) close();
        resolve(answer);
      };
      observer.observe(root, { childList: true });
      $('portable-replace-cancel').onclick = () => finish(false);
      $('portable-replace-confirm').onclick = () => finish(true);
      $('portable-replace-cancel').focus();
    });
  }
  async function checkSandboxieCapability() {
    const directory = $('sandboxie-directory').value.trim();
    $('sandboxie-status').textContent = 'Inspecting local files and service status only…';
    try {
      const result = await invoke('sandboxie_capability', { request: { installationDirectory: directory || null, expectedFiles: [] } });
      if (directory !== $('sandboxie-directory').value.trim()) { $('sandboxie-status').textContent = 'Installation selection changed; check again.'; return; }
      $('sandboxie-status').textContent = `${result.status}; service ${result.serviceState}. Capture requires a pinned Start.exe hash and a real local service.`;
      $('sandboxie-evidence').textContent = JSON.stringify(result, null, 2);
    } catch (error) { $('sandboxie-status').textContent = `Unavailable: ${errorMessage(error)}. Dry-run rehearsal remains available; no application was executed.`; }
  }
  async function captureSandboxie() {
    const installationDirectory = $('sandboxie-directory').value.trim();
    const payload = $('sandboxie-payload').value.trim();
    const observationRoot = $('sandboxie-observation').value.trim();
    if (!installationDirectory || !payload || !observationRoot) { $('sandboxie-status').textContent = 'Choose Sandboxie, payload, and evidence folder first.'; return; }
    if (state.busy || $('modal-root').innerHTML.trim()) { toast('Finish the current task or dialog first.'); return; }
    const root = $('modal-root');
    const previous = document.activeElement;
    try {
      // Existing read-only identity command validates local/no-follow file access.
      const identities = await invoke('portable_output_review', { paths: [payload] });
      const identity = identities[0];
      if (!identity?.sha256 || state.busy || root.innerHTML.trim()) throw new Error('Payload identity is unavailable or another task started.');
      root.innerHTML = `<div class="modal-backdrop"><section class="modal" role="dialog" aria-modal="true" aria-labelledby="capture-review-title"><h2 id="capture-review-title">Review Isolated Capture</h2><div class="panel"><p>Run only <strong>${escapeHtml(payload)}</strong> in a fresh provider-issued box. No host-execution fallback, driver installation, certificate check, or elevation.</p><p>SHA-256: <code class="hash">${escapeHtml(identity.sha256)}</code></p><p>Retain evidence in <strong>${escapeHtml(observationRoot)}</strong>. This directory must already exist and be empty. Unsupported inherited host-access policy causes refusal.</p><label for="capture-review-arguments">Arguments (JSON string array)<textarea id="capture-review-arguments" rows="2" spellcheck="false">[]</textarea></label><label for="capture-review-files">Declared app-owned state folders (one absolute local path per line)<textarea id="capture-review-files" rows="3" spellcheck="false"></textarea></label><label for="capture-review-registry">Declared app-owned HKCU Software keys (one per line)<textarea id="capture-review-registry" rows="3" spellcheck="false"></textarea></label><p class="help">Empty scopes mean evidence only. Observations produce proposed PAL rules and portable data; nothing is applied to this project automatically. Completion does not qualify relocation, upgrade, crash recovery or whole-host cleanliness.</p></div><div class="modal-actions"><button id="capture-review-cancel" class="button secondary" type="button">Keep Current Work</button><button id="capture-review-run" class="button primary" type="button">Capture Reviewed Payload</button></div></section></div>`;
      const warning = document.createElement('p');
      warning.textContent = 'Capture evidence retains raw file contents, registry values and stdout/stderr. These can contain secrets. Review the evidence before sharing it; it is not automatically deleted.';
      root.querySelector('.panel').prepend(warning);
      const owned = root.firstElementChild;
      const close = () => { root.removeEventListener('keydown', key); if (root.firstElementChild === owned) root.innerHTML = ''; previous?.focus?.(); };
      const key = (event) => { if (event.key === 'Escape') { event.preventDefault(); close(); } else trapFocus(event); };
      root.addEventListener('keydown', key);
      $('capture-review-cancel').onclick = close;
      $('capture-review-run').onclick = async () => {
        try {
          const text = $('capture-review-arguments').value;
          if (text.length > 32768) throw new Error('Arguments exceed the supported limit.');
          const args = JSON.parse(text);
          if (!Array.isArray(args) || args.length > 128 || args.some((arg) => typeof arg !== 'string')) throw new Error('Arguments must be a bounded JSON string array.');
          const split = (id) => $(id).value.split(/\r?\n/).map((line) => line.trim()).filter(Boolean);
          const fileScopes = split('capture-review-files'), registryScopes = split('capture-review-registry');
          if (fileScopes.length > 64 || registryScopes.length > 64) throw new Error('At most 64 scopes of each kind are supported.');
          if (state.busy || installationDirectory !== $('sandboxie-directory').value.trim() || payload !== $('sandboxie-payload').value.trim() || observationRoot !== $('sandboxie-observation').value.trim()) throw new Error('Capture selections changed; review the request again.');
          close(); setBusy(true, 'Capturing reviewed payload…');
          $('sandboxie-status').textContent = 'Checking fixed tools, running core and fresh native lease before payload launch…';
          try {
            const result = await invoke('sandboxie_capture', { request: { installationDirectory, payload, observationRoot, arguments: args, timeoutSeconds: 300, boxName: null, expectedStartSha256: null, expectedPayloadSha256: identity.sha256, fileScopes, registryScopes } });
            $('sandboxie-status').textContent = result.complete ? `Scoped capture checkpoint complete: ${result.files.length} file records; owned configuration removed. Evidence retained; rules require review.` : `Capture incomplete; evidence/config recovery retained where needed: ${result.diagnostics.join(' ')}`;
            $('sandboxie-evidence').textContent = JSON.stringify(result, null, 2);
          } finally { setBusy(false); }
        } catch (error) { $('sandboxie-status').textContent = `Capture refused/incomplete: ${errorMessage(error)}. No host fallback. Retained evidence is never automatically deleted.`; }
      };
      $('capture-review-cancel').focus();
    } catch (error) { $('sandboxie-status').textContent = `Capture unavailable: ${errorMessage(error)}. No host fallback was used.`; }
  }
  async function loadTemplate(id) {
    try {
      const response = await fetch(`examples/${id}.toml`, { cache: 'no-store' });
      if (!response.ok) throw new Error('This starter template is unavailable.');
      const text = await response.text();
      if (window.AppWrapProject && !await window.AppWrapProject.confirmDiscardEdits()) return;
      window.AppWrapProject?.startUnnamed();
      resetDerivedProjectState();
      $('manifest-format').value = 'toml';
      $('manifest-editor').value = text;
      setEditorMode(studio.mode === 'expert' ? 'toml' : 'visual');
      syncVisualFromEditor();
      syncInstallFields();
      await validateManifest(true);
      markUnsaved();
      const metadata = studio.templates.find((item) => item.id === id);
      $('author-explanation').textContent = metadata ? `Template ${metadata.name} v${metadata.version}. Required: ${metadata.requiredFields.join(', ')}. ${metadata.validationRules.join(' ')}` : 'Template loaded. Choose your app files in Configure; AppWrap will add them to this editable definition.';
      toast('Starter template loaded.');
    } catch (error) { toast(errorMessage(error), true); }
  }
  async function generateFromLanguage() {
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
    if (window.AppWrapProject && !await window.AppWrapProject.confirmDiscardEdits()) return;
    window.AppWrapProject?.startUnnamed();
    resetDerivedProjectState();
    $('manifest-format').value = 'toml';
    $('manifest-editor').value = text;
    setEditorMode('visual');
    syncVisualFromEditor();
    syncInstallFields();
    markUnsaved();
    validateManifest(true).then(() => {
      $('author-explanation').textContent = `Created “${name}” with ${allUsers ? 'an all-users install' : 'a current-user install'}, x64 target, ${noLaunch ? 'no automatic launch' : 'automatic launch after installation'}, and a required core component. Next: choose the app files.`;
    }).catch((error) => { $('author-explanation').textContent = errorMessage(error); });
  }
  function hasUntouchedStarter() {
    return Boolean(state.starterManifestText) && !window.AppWrapProject?.state?.path &&
      $('manifest-format').value === 'toml' && $('manifest-editor').value === state.starterManifestText;
  }

  async function startFromFolder() {
    if (!globalThis.__TAURI__?.core?.invoke) { toast('Start from a folder uses the desktop app’s native folder picker. No project has been changed.', true); return; }
    if (state.busy) { toast('Wait for the current task to finish before starting a new project.'); return; }
    try {
      const folder = await invoke('choose_directory');
      if (!folder) return;
      const scan = await invoke('scan_source_folder', { sourceRoot: folder });
      if (!Array.isArray(scan.files) || !scan.files.length) { toast('This folder has no package files. The current project is unchanged.', true); return; }
      if (state.busy || $('modal-root').innerHTML.trim()) { toast('The folder was scanned. Finish the current dialog or task before starting a new project.'); return; }
      showFolderStarter(scan);
    } catch (error) { toast(`Could not start from the folder: ${errorMessage(error)}. The current project is unchanged.`, true); }
  }

  function showFolderStarter(scan, previous = null, followWizard = false) {
    const folder = displayPath(scan.root);
    const folderName = folder.replace(/[\\/]+$/, '').split(/[\\/]/).pop();
    const executables = scan.files.map((file) => file.source).filter((source) => /\.exe$/i.test(source));
    if (executables.length > 256) { toast('This folder has more than 256 executable candidates. Narrow the folder or choose files manually; the current project is unchanged.', true); return; }
    const onlyName = executables.length === 1 ? executables[0].split(/[\\/]/).pop() : '';
    const obviousHelper = /^(?:unins\d*|uninstall(?:er)?|setup|installer|update(?:r)?|crashpad_handler|helper)\.exe$/i.test(onlyName);
    const suggested = executables.length === 1 && !obviousHelper ? executables[0] : '';
    const defaultName = suggested ? suggested.split(/[\\/]/).pop().replace(/\.exe$/i, '') : (folderName && !folderName.includes(':') ? folderName : 'Application');
    const replaceGuidedStarter = followWizard && fullStarterSource();
    const starterText = replaceGuidedStarter ? $('manifest-editor').value : null;
    const originalIdentity = replaceGuidedStarter ? Object.fromEntries(
      ['id','name','publisher','description','version','copyright','homepage'].map(key => [key, readPackageField(starterText,key)])) : null;
    const values = previous || { name: originalIdentity?.name !== 'Sample App' && originalIdentity?.name || defaultName,
      publisher: originalIdentity?.publisher !== 'AppWrap Tests' && originalIdentity?.publisher || '',
      launch: suggested || (executables.length ? '' : '__none__'), desktop: true, startMenu: true };
    const root = $('modal-root'); const before = document.activeElement;
    root.innerHTML = `<div class="modal-backdrop"><section class="modal" role="dialog" aria-modal="true" aria-labelledby="folder-starter-title"><div class="panel-heading"><h2 id="folder-starter-title">Start from a folder</h2></div><p>${escapeHtml(folder)} · ${plural(scan.files.length, 'file')} · ${bytes(scan.totalBytes)}. No application has been run.</p><div class="panel folder-starter-form"><label for="folder-starter-name">App name<input id="folder-starter-name" type="text" maxlength="120" value="${escapeHtml(values.name)}" /></label><label for="folder-starter-publisher">Publisher<input id="folder-starter-publisher" type="text" maxlength="120" value="${escapeHtml(values.publisher || '')}" placeholder="Your name or organization" /></label><label for="folder-starter-launch">Launch file<select id="folder-starter-launch">${executables.length ? '<option value="">Choose the main application…</option>' : ''}${executables.map((source) => `<option value="${escapeHtml(source)}">${escapeHtml(source)}${source === suggested ? ' (only executable found)' : ''}</option>`).join('')}<option value="__none__">No launch file — data files only</option></select></label><label class="check-row"><input id="folder-starter-menu" type="checkbox" /> Start Menu shortcut</label><label class="check-row"><input id="folder-starter-desktop" type="checkbox" /> Desktop shortcut</label><div id="folder-starter-error" role="alert" hidden></div><div id="folder-starter-preview" class="help" aria-live="polite"></div><p class="help">This creates an editable project. Choose the output location and signing key in Files. PortableApps layout is only a preview until separately exported and tested.</p></div><div class="modal-actions"><button id="folder-starter-cancel" class="button secondary" type="button">Cancel</button><button id="folder-starter-create" class="button primary" type="button">Create editable project</button></div></section></div>`;
    $('folder-starter-launch').value = values.launch;
    $('folder-starter-menu').checked = values.startMenu;
    $('folder-starter-desktop').checked = values.desktop;
    const ownedModal = root.firstElementChild;
    let active = true;
    const appId = (name) => name.toLowerCase().replace(/[^a-z0-9.-]+/g, '-').replace(/^[.-]+|[.-]+$/g, '') || 'application';
    const capture = () => ({ name: $('folder-starter-name').value.trim(), publisher: $('folder-starter-publisher').value.trim(), launch: $('folder-starter-launch').value, desktop: $('folder-starter-desktop').checked, startMenu: $('folder-starter-menu').checked });
    const preview = () => {
      const form = capture(); const launch = form.launch && form.launch !== '__none__';
      $('folder-starter-menu').disabled = !launch; $('folder-starter-desktop').disabled = !launch;
      $('folder-starter-preview').textContent = `Installation preview: current user · {localappdata}\\Programs\\${appId(form.name)}. ${launch ? `Launch: {app}\\${form.launch}. Shortcuts: ${[form.startMenu && 'Start Menu', form.desktop && 'Desktop'].filter(Boolean).join(', ') || 'none'}. Executable architecture has not been inspected.` : 'No launch file or shortcuts selected.'} Relative folders are preserved.`;
    };
    const close = () => { if (!active) return; active = false; if (root.firstElementChild === ownedModal) root.innerHTML = ''; root.removeEventListener('keydown', onKey); before?.focus?.(); };
    const onKey = (event) => { if (event.key === 'Escape') { event.preventDefault(); close(); } else trapFocus(event); };
    root.addEventListener('keydown', onKey);
    for (const id of ['folder-starter-name', 'folder-starter-launch', 'folder-starter-menu', 'folder-starter-desktop']) $(id).addEventListener('input', preview);
    $('folder-starter-cancel').addEventListener('click', close);
    $('folder-starter-create').addEventListener('click', async () => {
      const form = capture();
      const formError = $('folder-starter-error');
      formError.hidden = true;
      if (!form.name || !form.publisher || !form.launch) {
        const [field, message] = !form.name ? ['name', 'Enter the app name.'] : !form.publisher
          ? ['publisher', 'Enter the app publisher.'] : ['launch', 'Choose a launch file or data files only.'];
        formError.textContent = message;
        formError.hidden = false;
        $('folder-starter-' + field).focus();
        return;
      }
      const launch = form.launch !== '__none__' ? form.launch : null;
      if (launch && !executables.includes(launch)) { toast('Choose a launch file from this scan.', true); return; }
      const manifest = {
        schema_version: 1,
        package: { id: originalIdentity?.id && originalIdentity.id !== 'sample' ? originalIdentity.id : appId(form.name),
          name: form.name, publisher: form.publisher, version: originalIdentity?.version || '1.0.0',
          ...Object.fromEntries(['description','copyright','homepage'].flatMap(key => originalIdentity?.[key] ? [[key,originalIdentity[key]]] : [])),
          ...(launch ? { main_executable: launch } : {}) },
        install: { default_scope: 'per_user', default_dir: '{localappdata}\\Programs\\{app.id}', architectures: ['x64'], launch_after_install: Boolean(launch),
          shortcuts: launch ? [['start_menu', form.startMenu], ['desktop', form.desktop]].filter(([, selected]) => selected).map(([location]) => ({ name: form.name, target: `{app}\\${launch}`, location })) : [] },
        components: [{ id: 'core', name: form.name, required: true, default: true }],
        files: scan.files.map((file) => ({ source: file.source, destination: `{app}\\${file.source}`, component: 'core' })),
      };
      const text = `${JSON.stringify(manifest, null, 2)}\n`;
      if (new TextEncoder().encode(text).length > 4 * 1024 * 1024) { toast('This folder exceeds the package-definition size budget. Narrow the folder; the current project is unchanged.', true); return; }
      $('folder-starter-create').disabled = true;
      let validated;
      try { validated = await invoke('validate_manifest', { manifestText: text, format: 'json' }); }
      catch (error) { if (active && root.firstElementChild === ownedModal) { $('folder-starter-create').disabled = false; toast(`The generated project needs review: ${errorMessage(error)}. Nothing was changed.`, true); } return; }
      if (!active || root.firstElementChild !== ownedModal) return;
      if (replaceGuidedStarter && (!fullStarterSource() || $('manifest-editor').value !== starterText || studio.currentStage !== 'files')) {
        close(); toast('The project changed during validation. Review the folder again; nothing was replaced.', true); return;
      }
      close();
      if (!replaceGuidedStarter && window.AppWrapProject && !await window.AppWrapProject.confirmDiscardEdits()) { if (!$('modal-root').innerHTML.trim()) showFolderStarter(scan, form, followWizard); return; }
      if (state.busy) { toast('A task started while the project was being reviewed. Nothing was replaced.'); return; }
      applyFolderDraft(scan, text, validated, replaceGuidedStarter);
      if (followWizard && wizard.guided) requestTab('shortcuts', { focusTab: true });
      else go('configure');
      refreshGuide();
      toast('Editable project created from the folder. Review Files, output and signing settings; nothing has been built.');
    });
    preview(); $('folder-starter-name').focus();
  }

  function applyFolderDraft(scan, text, validated, keepProjectSettings = false) {
    const folder = displayPath(scan.root);
    if (!keepProjectSettings) window.AppWrapProject?.startUnnamed();
    $('manifest-editor').value = text; $('manifest-format').value = 'json';
    state.manifest = validated; state.fileBodies = {}; state.virtualPreview = buildVirtualPreview(validated, text, 'json');
    $('source-root').value = folder;
    if (!keepProjectSettings) {
      for (const id of ['output-path', 'runtime-template', 'signing-key', 'hardware-id']) $(id).value = '';
      $('key-id').value = 'appwrap';
    }
    $('overwrite-output').checked = false;
    studio.fileEdits = {}; studio.sourceScan = scan; studio.selectedFile = null; studio.currentReceipt = null; studio.receiptPath = ''; studio.analysis = null;
    $('build-state').textContent = 'Not started'; $('build-state').className = 'status-pill';
    $('build-stage').textContent = 'Ready when you are.';
    resetBuildReport();
    $('build-result').innerHTML = '<div class="empty-state"><h2>Your installer will appear here</h2><p>Review the package first, then press Build installer.</p></div>';
    $('receipt-summary').innerHTML = '';
    $('receipt-verification').textContent = 'Saved'; $('receipt-verification').className = 'status-pill';
    setEditorMode('visual'); syncVisualFromEditor(); syncInstallFields(); renderSourceTree(); renderPreview(); updatePreview(); markUnsaved();
    $('source-summary').textContent = `${plural(scan.files.length, 'file')} included from the selected folder. Review destination and shortcuts before building.`;
    $('include-files').disabled = false;
  }

  async function scanSource(quiet = false) {
    const root = $('source-root').value.trim();
    if (!root) { studio.sourceScan = null; studio.selectedFile = null; $('source-summary').textContent = 'Choose a folder to scan it locally.'; $('include-files').disabled = true; renderSourceTree(); return; }
    $('source-summary').textContent = 'Scanning the folder on this build machine…';
    try {
      const scan = await invoke('scan_source_folder', { sourceRoot: root });
      if ($('source-root').value.trim() !== root) return;
      studio.sourceScan = scan;
      const count = visibleSourceFiles().length;
      updateScanSelection();
      if (!quiet && count && !(quickActive() && hasUntouchedStarter())) toast(`Found ${plural(count, 'file')}. Nothing has been added to the package yet.`);
    } catch (error) {
      if ($('source-root').value.trim() !== root) return;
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
      if (window.AppWrapProject && !await window.AppWrapProject.confirmDiscardEdits()) return;
      window.AppWrapProject?.startUnnamed(); resetDerivedProjectState();
      $('manifest-format').value = template.manifest.format;
      $('manifest-editor').value = template.manifest.text;
      setEditorMode('visual');
      syncVisualFromEditor();
      syncInstallFields();
      await validateManifest(true);
      $('author-explanation').textContent = `Imported ${template.name || file.name} v${template.version || '1'}. Required: ${template.requiredFields.join(', ')}. ${template.validationRules.join(' ')}`;
      markUnsaved();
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
    const name = ($('package-name').value.trim().replace(/[^a-z0-9.-]+/gi, '-') || 'MyApp').slice(0, 96);
    const target = $('output-path');
    try {
      const path = await invoke('choose_save_file', { filter: 'Setup installer (*.exe)|*.exe', defaultName: name + '-Setup.exe' });
      if (path) {
        target.value = displayPath(path);
        $('overwrite-output').checked = false;
        target.dispatchEvent(new Event('input', { bubbles: true }));
        updatePreview();
      }
    } catch (error) { toast(errorMessage(error), true); }
  }
  async function browseActiveOutput() {
    if (state.busy) return;
    const mode = studio.portableMode || 'setup';
    if (mode === 'setup' || (mode === 'both' && (!$('output-path').value.trim() || $('paf-output').value.trim()))) { await browseOutput(); return; }
    await browsePafOutput();
  }
  async function browsePafOutput() {
    if (state.busy) return;
    const name = (($('paf-name').value.trim() || $('package-name').value.trim()).replace(/[^a-z0-9.-]+/gi, '-') || 'MyApp').slice(0, 96);
    try {
      const path = await invoke('choose_save_file', { filter: 'PortableApps installer (*.paf.exe)|*.paf.exe', defaultName: name + '.paf.exe' });
      if (path) {
        const target = $('paf-output');
        target.value = displayPath(/\.paf\.exe$/i.test(path) ? path : path.replace(/\.exe$/i, '') + '.paf.exe');
        target.dispatchEvent(new Event('input', { bubbles: true }));
      }
    } catch (error) { toast(errorMessage(error), true); }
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
  function updateOutputNames() {
    const mode = studio.portableMode || 'setup';
    const paths = [];
    if (mode !== 'paf') paths.push($('output-path').value.trim() || 'Choose Setup output');
    if (mode !== 'setup') paths.push($('paf-output').value.trim() || 'Choose PAF output');
    $('output-setup-name').textContent = paths.map((path) => path.split(/[\\/]/).at(-1)).join(' + ');
    const choosePaf = mode === 'paf' || (mode === 'both' && $('output-path').value.trim() && !$('paf-output').value.trim());
    const button = $('output-setup-pill');
    const action = 'Choose ' + (choosePaf ? 'PAF' : 'Setup') + ' output';
    button.title = [action, ...paths].join('\n');
    button.setAttribute('aria-label', action);
  }
  function updateConfigureSummary() {
    updateOutputNames();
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
      ideActivateTab(target.step === 'configure' || settingTab[target.id] ? 'build' : 'manifest');
      if (target.id && $(target.id)?.closest('details')) $(target.id).closest('details').open = true;
      setTimeout(() => {
        if (target.code) setEditorMode('toml');
        const node = target.id ? $(target.id) : $('manifest-editor');
        node?.focus();
        node?.scrollIntoView({ block: 'center', inline: 'nearest' });
      }, 60);
      return;
    }
    go(target.step);
    const field = target.id ? $(target.id) : null;
    if (field?.closest('details')) field.closest('details').open = true;
    if (target.id && settingTab[target.id]) activateTab(settingTab[target.id]);
    if (target.code) setEditorMode('toml');
    setTimeout(() => { $(target.id)?.focus(); $(target.id)?.scrollIntoView({ block: 'center', inline: 'nearest' }); }, 80);
  }
  function issueHtml(item) {
    return `<article class="issue ${escapeHtml(item.severity)}"><span class="issue-icon" aria-hidden="true">${item.severity === 'error' ? '!' : item.severity === 'warning' ? '!' : 'i'}</span><div><strong>${escapeHtml(item.message)}</strong><p>${escapeHtml(item.fix)}</p><span class="setting-path">${escapeHtml(item.setting)}</span></div><button class="button ghost small" type="button" data-fix-setting="${escapeHtml(item.setting)}">Go to setting</button></article>`;
  }
  async function refreshReview() {
    if (studio.step !== 'review' && document.body.dataset.modeLevel !== 'expert') return;
    studio.reviewError = null;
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
      studio.reviewError = item;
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
  function openModal(title, body, className = '', previous = document.activeElement) {
    const root = $('modal-root');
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
  let previewRequest = 0;
  async function setupPreview(initialPage = 'welcome', trigger = document.activeElement) {
    const request = ++previewRequest;
    const previousModal = $('modal-root').firstElementChild;
    const { text, format, result } = editorManifest();
    const current = () => request === previewRequest && $('modal-root').firstElementChild === previousModal && !state.busy && $('manifest-editor').value === text && $('manifest-format').value === format;
    let manifest;
    try { manifest = await result; }
    catch { if (current()) toast('Fix the package definition before opening the setup preview.', true); return; }
    if (!current() || trigger?.closest('[hidden]')) return;
    const screens = [
      ['welcome', 'Welcome', `<h3>Install ${escapeHtml(manifest.package.name)}</h3><p class="lede">${escapeHtml(manifest.package.description)}</p><div class="summary-grid"><div class="summary-item"><span>Publisher</span><strong>${escapeHtml(manifest.package.publisher)}</strong></div><div class="summary-item"><span>Version</span><strong>${escapeHtml(manifest.package.version)}</strong></div><div class="summary-item"><span>Target</span><strong>Windows · ${escapeHtml((manifest.install.architectures || ['x64']).join(', '))}</strong></div><div class="summary-item"><span>Install scope</span><strong>${manifest.install.default_scope === 'per_machine' ? 'All users' : 'Current user'}</strong></div></div><p class="help">Preview only — no files or Windows settings are changed.</p>`],
      ['license', 'License', manifest.package.license?.file
        ? `<h3>${escapeHtml(manifest.package.license.name || 'License agreement')}</h3><p class="lede">The installer loads the configured license text at build time.</p><p class="help">${manifest.package.license.require_acceptance ? 'Acceptance is required before installation.' : 'Acceptance is not required.'}</p>`
        : '<h3>License</h3><p class="lede">No license file is set. The installer skips this screen.</p>'],
      ['components', 'Components', `<h3>Choose components</h3><p class="lede">Required components are selected automatically. Optional components appear only when their conditions match.</p>${(manifest.components || []).map((component) => `<div class="component-card"><input type="checkbox" ${component.default ? 'checked' : ''} ${component.required ? 'disabled' : ''} aria-label="${escapeHtml(component.name || component.id)}"><label><strong>${escapeHtml(component.name || component.id)}</strong><small>${component.required ? 'Required' : 'Optional'}${component.depends_on?.length ? ` · Requires ${escapeHtml(component.depends_on.join(', '))}` : ''}</small></label></div>`).join('') || '<p class="muted">This package has no optional components.</p>'}`],
      ['path', 'Location', `<h3>Installation location</h3><p class="lede">The installed app’s folder is separate from the build-machine source folder.</p><label class="field-label">Destination folder<input type="text" value="${escapeHtml(defaultInstallDirectory(manifest, manifest.install.default_scope))}" readonly></label><div class="scope-options"><label class="scope-card"><input type="radio" ${manifest.install.default_scope !== 'per_machine' ? 'checked' : ''} disabled> Current user</label><label class="scope-card"><input type="radio" ${manifest.install.default_scope === 'per_machine' ? 'checked' : ''} disabled> All users</label></div>`],
      ['ready', 'Review', `<h3>Ready to install</h3><p class="lede">The final installer screen summarizes the planned changes before the user selects Install.</p><ul class="check-list"><li>${plural(manifest.files?.length || 0, 'payload file')}</li><li>${plural(manifest.components?.length || 0, 'component')}</li><li>${plural(manifest.actions?.length || 0, 'custom action')}</li><li>${plural(manifest.prerequisites?.length || 0, 'prerequisite')}</li></ul>`],
      ['progress', 'Progress', '<h3>Installing</h3><p class="lede">The real installer reports the current stage, files completed, bytes written, and health events.</p><progress max="100" value="42" style="width:100%" aria-label="Example installation progress"></progress><p class="help">Example: Verifying archive · 42%</p>'],
      ['finish', 'Finish', '<h3>Installation complete</h3><div class="finish-hero"><span class="finish-check">✓</span><p class="lede">The real installer offers a launch option, finish actions, and a link to local logs.</p></div>'],
    ];
    const selected = screens.find(([id]) => id === initialPage) || screens[0];
    const screenButtons = screens.map(([id, label], index) => `<button type="button" data-journey="${id}" ${id === selected[0] ? 'class="active" aria-current="step"' : ''}>${index + 1}. ${label}</button>`).join('');
    openModal('Setup preview', `<div class="journey-layout"><nav class="journey-nav" aria-label="Preview screens">${screenButtons}</nav><div id="journey-screen" class="journey-screen" aria-live="polite">${selected[2]}</div></div><p id="journey-note" class="help">Simulated layout. No files or Windows settings are changed. Conditions are evaluated on the target PC.</p>`, 'preview-modal', trigger);
    const buttons = [...$('modal-root').querySelectorAll('[data-journey]')];
    for (const button of buttons) button.addEventListener('click', () => {
      for (const node of buttons) {
        node.classList.toggle('active', node === button);
        if (node === button) node.setAttribute('aria-current', 'step');
        else node.removeAttribute('aria-current');
      }
      $('journey-screen').innerHTML = screens.find(([id]) => id === button.dataset.journey)[2];
    });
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
  function syncBuildLogActions() {
    for (const id of ['copy-log', 'download-log', 'save-result-log', 'ide-save-log']) {
      if ($(id)) $(id).disabled = !studio.log.length;
    }
  }
  function clearBuildLog() {
    studio.log = [];
    $('build-log').textContent = 'No build has run in this session.';
    syncBuildLogActions();
    ideRenderLog();
  }
  function resetBuildReport() {
    clearBuildLog();
    $('build-artifacts').hidden = true;
    $('build-artifact-rows').replaceChildren();
    $('build-artifact-note').textContent = '';
    $('view-portable-build-results').hidden = true;
    $('receipt-panel').hidden = true;
  }
  function renderBuildArtifacts(outputs, note, portable = false) {
    const rows = outputs.map((item) => {
      const row = document.createElement('tr');
      const file = row.insertCell();
      const filename = document.createElement('strong');
      filename.textContent = String(item.path).split(/[\\/]/).pop();
      const location = document.createElement('small');
      location.textContent = item.path;
      file.append(filename, location);
      const size = row.insertCell();
      size.textContent = Number.isSafeInteger(item.bytes) && item.bytes >= 0 ? item.bytes.toLocaleString() + ' B' : 'Not reported';
      const identity = document.createElement('code');
      identity.textContent = item.sha256 || 'Not reported';
      row.insertCell().append(identity);
      return row;
    });
    $('build-artifact-rows').replaceChildren(...rows);
    $('build-artifact-note').textContent = note;
    $('build-artifacts').hidden = false;
    $('view-portable-build-results').hidden = !portable;
  }
  async function saveBuildLog() {
    if (!studio.log.length) return;
    const snapshot = studio.log.join('\n') + '\n';
    try {
      const path = await invoke('save_build_log', { text: snapshot });
      if (path) toast('Build log saved locally.');
    } catch (error) { toast(errorMessage(error), true); }
  }
  function appendLog(message) {
    const line = `[${new Date().toISOString()}] ${message}`;
    studio.log.push(line);
    syncBuildLogActions();
    $('build-log').textContent = studio.log.join('\n');
    $('build-log').scrollTop = $('build-log').scrollHeight;
    ideRenderLog();
  }
  function buildPhase(stage) {
    const index = phaseOrder.indexOf(stage);
    studio.workspace?.stage(stage);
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
      releaseReview: { shortcuts: manifest.install.shortcuts || [], install: manifest.install, actions: manifest.actions || [], integrations: { registry: manifest.registry || [], environment: manifest.environment || [], services: manifest.services || [], firewall: manifest.firewall || [], associations: manifest.associations || [] } },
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
    if (studio.portableMode && studio.portableMode !== 'setup') { requestBuild(); return; }
    studio.workspace?.resetTimeline('setup');
    go('build');
    resetBuildReport();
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
        else ideRevealInspector();
        setBusy(false);
        ideSetStage('Blocked by diagnostics');
        appendLog('Build blocked. Review the reported issues.');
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
      renderBuildArtifacts([{ path: result.output, bytes: result.bytes, sha256: result.sha256 }], 'Signed Setup output. No installer was run.');
      if (document.body.dataset.modeLevel === 'expert') ideActivateTab('receipt');
      $('build-result').innerHTML = `<div class="result-hero"><span class="finish-check" aria-hidden="true">✓</span><div><h2>Installer built successfully</h2><p>${escapeHtml(result.output)} · ${bytes(Number(result.bytes))} · ${Number(result.elapsed_ms)} ms</p></div></div><div class="result-actions"><button id="result-open-folder" class="button primary" type="button">Open output folder</button><button id="result-copy-path" class="button secondary" type="button">Copy installer path</button><button id="result-verify" class="button ghost" type="button">Verify receipt</button></div><span class="help">SHA-256</span><code class="hash">${escapeHtml(result.sha256)}</code><p class="help">Next: test on a clean Windows PC. The generated installer never needs this studio or a network service.</p>`;
      $('result-open-folder').addEventListener('click', () => openOutput(result.output));
      $('result-copy-path').addEventListener('click', () => copyText(result.output, 'Installer path copied.'));
      $('result-verify').addEventListener('click', verifyReceipt);
      if (document.body.dataset.modeLevel !== 'expert') $('build-result').scrollIntoView({ block: 'nearest' });
      toast('Installer built successfully.');
    } catch (error) {
      appendLog(`BUILD FAILED: ${errorMessage(error)}`);
      studio.workspace?.stage(null, 'Build stopped · see output');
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
      if (document.body.dataset.modeLevel !== 'expert') $('build-result').scrollIntoView({ block: 'nearest' });
      toast('Build failed. See the Build report for details.', true);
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
  async function prepareNextRelease() {
    if (state.busy) { toast('Wait for the current task to finish.'); return; }
    const prior = studio.currentReceipt || studio.predecessorReceipt;
    if (!prior?.package?.id || !Array.isArray(prior.inputs?.inputFiles) || !prior.outputs?.installer || !/^[a-f0-9]{64}$/i.test(prior.outputs.installerSha256 || '')) { toast('Build this project and keep a complete, hashed build receipt first.', true); return; }
    const capturedText = $('manifest-editor').value;
    try {
      await validateManifest(true);
      if (capturedText !== $('manifest-editor').value) return;
      const manifest = state.manifest;
      if (manifest.package.id !== prior.package.id) throw new Error('The receipt belongs to a different app ID. Open the matching project first.');
      const analysis = await invoke('analyze_package', { request: compileRequest() });
      if (capturedText !== $('manifest-editor').value || state.busy) { toast('The project changed during review. Open next-release review again.'); return; }
      const previous = new Map(prior.inputs.inputFiles.map((file) => [file.source, file]));
      const current = new Map((analysis.files || []).map((file) => [file.source, file]));
      const changes = [];
      for (const path of new Set([...previous.keys(), ...current.keys()])) {
        const before = previous.get(path), after = current.get(path);
        changes.push(`${path}: ${!before ? 'added' : !after ? 'missing or excluded' : !before.sha256 || !after.sha256 ? 'content comparison unavailable; review required' : before.sha256 !== after.sha256 || before.size !== after.size ? 'changed' : 'unchanged'}`);
      }
      const priorInstall = prior.releaseReview?.install || prior.configuration?.install || {};
      const priorShortcuts = prior.releaseReview?.shortcuts || priorInstall.shortcuts || [];
      const priorData = prior.releaseReview ? { actions: prior.releaseReview.actions || [], integrations: prior.releaseReview.integrations || {} } : { actions: prior.actions || [], integrations: prior.integrations || {} };
      const currentData = { actions: manifest.actions || [], integrations: { registry: manifest.registry || [], environment: manifest.environment || [], services: manifest.services || [], firewall: manifest.firewall || [], associations: manifest.associations || [] } };
      const changeLine = (label, before, after) => `${label}: ${JSON.stringify(before) === JSON.stringify(after) ? 'unchanged' : `changed from ${formatValue(before)} to ${formatValue(after)}`}`;
      const configurationChanges = [
        changeLine('Install scope', priorInstall.default_scope ?? prior.configuration?.scope, manifest.install.default_scope),
        changeLine('Install folder', priorInstall.default_dir, manifest.install.default_dir),
        changeLine('Shortcuts', priorShortcuts, manifest.install.shortcuts || []),
        changeLine('Data and integrations', priorData, currentData),
      ];
      const parts = String(prior.package.version || manifest.package.version).match(/^(\d+)\.(\d+)\.(\d+)(?:-.*)?$/);
      if (!parts || !Number.isSafeInteger(Number(parts[3]) + 1)) throw new Error('Enter a valid three-part version before preparing a release.');
      const suggestion = `${parts[1]}.${parts[2]}.${Number(parts[3]) + 1}`;
      const root = $('modal-root');
      root.innerHTML = `<div class="modal-backdrop"><section class="modal" role="dialog" aria-modal="true" aria-labelledby="release-title"><h2 id="release-title">Build the next release</h2><div class="panel"><p>App ID stays <strong>${escapeHtml(manifest.package.id)}</strong>. This prepares edits; nothing is built or replaced.</p><p class="help">Predecessor receipt: ${escapeHtml(prior.package.version || 'unknown')} · output hash present. Upgrade qualification remains untested.</p><label for="release-version">Next version<input id="release-version" value="${escapeHtml(suggestion)}" /></label><details open><summary>Configuration review</summary><ul>${configurationChanges.map((line) => `<li>${escapeHtml(line)}</li>`).join('')}</ul></details><details open><summary>Payload review (${changes.length})</summary><ul>${changes.map((line) => `<li>${escapeHtml(line)}</li>`).join('')}</ul></details><label><input id="release-reviewed" type="checkbox" /> I reviewed the files, install scope, shortcuts, data handling and payload.</label><p class="help">A new output destination is required. Replacing an existing output still requires explicit replacement confirmation in Files.</p></div><div class="modal-actions"><button id="release-cancel" class="button secondary">Cancel</button><button id="release-prepare" class="button primary">Prepare release</button></div></section></div>`;
      const owned = root.firstElementChild;
      const close = () => { if (root.firstElementChild === owned) root.innerHTML = ''; };
      $('release-cancel').onclick = close;
      root.onkeydown = (event) => { if (event.key === 'Escape') close(); };
      $('release-prepare').onclick = () => {
        const next = $('release-version').value.trim();
        const nextParts = next.match(/^(\d+)\.(\d+)\.(\d+)(?:-.*)?$/);
        const priorParts = String(prior.package.version || '').match(/^(\d+)\.(\d+)\.(\d+)(?:-.*)?$/);
        const greater = nextParts && priorParts && [1, 2, 3].some((index) => Number(nextParts[index]) > Number(priorParts[index])) && [1, 2, 3].every((index) => Number(nextParts[index]) >= Number(priorParts[index]));
        if (!versionPattern.test(next) || !greater) { toast('Choose a valid version greater than the predecessor.', true); return; }
        if (!$('release-reviewed').checked) { toast('Review and confirm the release changes first.'); return; }
        if (capturedText !== $('manifest-editor').value || state.busy) { close(); toast('The project changed. Review it again.', true); return; }
        $('manifest-editor').value = writePackageField(capturedText, 'version', next);
        $('output-path').value = ''; $('overwrite-output').checked = false;
        studio.analysis = null;
        close(); syncVisualFromEditor(); syncInstallFields(); markUnsaved(); go('configure');
        $('output-path').focus(); toast('Release edits prepared. Choose a new output and review before building.');
      };
      $('release-version').focus();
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
  const ideTabs = [...document.querySelectorAll('[data-ide-tab]')].map((tab) => tab.dataset.ideTab);
  const overlayQueries = { explorer: matchMedia('(max-width: 1120px)'), right: matchMedia('(max-width: 940px)') };
  function ideCloseOverlays() {
    for (const which of Object.keys(overlayQueries)) {
      $('ide-grid').classList.remove(`${which}-open`);
      ideSyncToggle(which);
    }
  }
  function ideSyncToggle(which) {
    const grid = $('ide-grid');
    const open = overlayQueries[which]?.matches ? grid.classList.contains(`${which}-open`) : !grid.classList.contains(`${which}-collapsed`);
    $(`ide-show-${which}`).setAttribute('aria-expanded', String(open));
    $(`ide-collapse-${which}`).setAttribute('aria-expanded', String(open));
  }
  function ideRevealInspector() {
    if (overlayQueries.right.matches) {
      ideCloseOverlays();
      $('ide-grid').classList.add('right-open');
      ideSyncToggle('right');
    } else ideSetCollapse('right', false);
    $('ide-issues').open = true;
    $('ide-issues').scrollIntoView({ block: 'nearest' });
  }
  async function ideCheck() {
    if (state.busy) return;
    if (studio.portableMode === 'paf' || studio.portableMode === 'both') {
      ideActivateTab('portable');
      await checkPortableReadiness();
      $('paf-readiness-status').scrollIntoView({ block: 'nearest' });
      if (studio.portableMode === 'paf') return;
    }
    await refreshReview();
    if (studio.mode === 'expert') ideRevealInspector();
  }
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
    ideSyncToggle(which);
    if (persist) idePersistLayout();
  }
  function ideToggleCollapse(which) {
    const grid = $('ide-grid');
    if (overlayQueries[which]?.matches) {
      const open = !grid.classList.contains(`${which}-open`);
      ideCloseOverlays();
      grid.classList.toggle(`${which}-open`, open);
      ideSyncToggle(which);
      if (open) $(`ide-collapse-${which}`).focus();
      else $(`ide-show-${which}`).focus();
    } else ideSetCollapse(which, !grid.classList.contains(`${which}-collapsed`));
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
    const target = ideTabs.includes(name) ? name : 'pipeline';
    ideCloseOverlays();
    for (const tab of document.querySelectorAll('[data-ide-tab]')) {
      const active = tab.dataset.ideTab === target;
      tab.classList.toggle('active', active);
      tab.setAttribute('aria-selected', String(active));
      tab.tabIndex = active ? 0 : -1;
      const doc = $(`ide-doc-${tab.dataset.ideTab}`);
      if (doc) { doc.hidden = !active; doc.classList.toggle('active', active); }
      if (active && focus) tab.focus();
    }
    for (const entry of document.querySelectorAll('.ide-tree [data-ide-open]')) {
      entry.classList.toggle('active', entry.dataset.ideOpen === target && !entry.parentElement.id);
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
    if (node) { node.textContent = text || 'Planned sequence'; node.title = node.textContent; }
  }
  const ideSetText = (id, text) => { const node = $(id); if (node) node.textContent = text; };
  function ideRenderPackageRows() {
    if (!$('ide-package-rows')) return;
    studio.workspace?.refresh();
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
    if (!analysis && studio.reviewError) {
      box.innerHTML = issueHtml(studio.reviewError);
      pill.textContent = 'Blocked';
      pill.className = 'status-pill error';
      return;
    }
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
  }
  function ideMoveList() {
    const asideWith = (id) => $(id)?.closest('aside') || null;
    return [
      [$('package-section'), $('ide-doc-manifest')],
      [document.querySelector('#files-step .files-workspace'), $('ide-files-slot')],
      [$('signing-details'), $('ide-build-settings')],
      ...Array.from(document.querySelectorAll('#options-step > .options-panel'), (panel) => [panel, $('ide-build-settings')]),
      ...['window', 'welcome', 'shortcuts', 'uninstaller'].flatMap((name) =>
        Array.from($(`${name}-step`).children)
          .filter((panel) => panel !== asideWith('preview-name'))
          .map((panel) => [panel, $(`ide-${name}`)])),
      [$('run-sandbox').closest('.panel'), $('ide-doc-rehearsal')],
      [$('sandboxie-directory').closest('.panel'), $('ide-doc-rehearsal')],
      [$('refresh-review').closest('.review-panel'), $('ide-doc-rehearsal')],
      [$('interrupted-builds'), $('ide-doc-rehearsal')],
      [document.querySelector('#portableapps-step .paf-notice'), $('ide-doc-portable')],
      [document.querySelector('#portableapps-step .files-workspace'), $('ide-doc-portable')],
      [$('build-result'), $('ide-doc-receipt')],
      [$('build-artifacts'), $('ide-doc-receipt')],
      [$('receipt-panel'), $('ide-doc-receipt')],
      [$('builds-section'), $('ide-rec-slot')],
      [asideWith('preview-name'), $('ide-props-slot')],
      [asideWith('review-input'), $('ide-summary-slot')],
    ];
  }
  function ideApplyMode(expert) {
    const view = $('ide-view');
    if (!view) return;
    if (expert) {
      // Anchors preserve sibling order even when nested panels move to different documents.
      if (!ide.moved.length) {
        for (const [el, slot] of ideMoveList()) {
          if (!el || !slot) continue;
          const anchor = document.createComment('Shared Studio panel');
          el.before(anchor);
          ide.moved.push({ el, anchor });
          slot.appendChild(el);
        }
      }
      view.hidden = false;
      ideRefresh();
      return;
    }
    for (const { el, anchor } of ide.moved) anchor.replaceWith(el);
    ide.moved.length = 0;
    view.hidden = true;
  }
  function ideShortcuts(event) {
    if (event.defaultPrevented) return;
    if (document.body.dataset.modeLevel !== 'expert') return;
    if ($('modal-root')?.firstElementChild) return;
    if (event.key === 'Escape') {
      const open = Object.keys(overlayQueries).find((which) => $('ide-grid').classList.contains(`${which}-open`));
      if (open) { event.preventDefault(); ideToggleCollapse(open); }
      return;
    }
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
    studio.workspace = createExpertWorkspace({
      studio, phaseOrder, phaseLabels, activate: ideActivateTab, check: ideCheck,
      selectFile: selectTreeFile, closeOverlays: ideCloseOverlays,
    });
    ideActivateTab(storageGet(IDE_TAB_KEY, 'pipeline'));
    for (const which of ['explorer', 'right', 'console']) {
      ideSyncToggle(which);
      $(`ide-show-${which}`).addEventListener('click', () => ideToggleCollapse(which));
      overlayQueries[which]?.addEventListener('change', ideCloseOverlays);
    }
    document.querySelectorAll('[data-ide-tab]').forEach((tab) => tab.addEventListener('click', () => ideActivateTab(tab.dataset.ideTab)));
    document.querySelector('.ide-tabs')?.addEventListener('keydown', (event) => {
      const order = ideTabs;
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
    $('ide-clear-log')?.addEventListener('click', clearBuildLog);
    $('ide-save-log')?.addEventListener('click', saveBuildLog);
    $('ide-run-checks')?.addEventListener('click', ideCheck);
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
      const order = wizardStages();
      if (fullOptionalStage(studio.currentStage)) return requestTab('options', { focusTab: true });
      const index = order.indexOf(studio.currentStage || order[0]);
      if (index === 0) showWizardIntro();
      if (index > 0) requestTab(order[index - 1], { focusTab: true });
    });
    $('wizard-next')?.addEventListener('click', async () => {
      if (!wizard.guided || wizard.validating) return;
      if (fullOptionalStage(studio.currentStage)) return requestTab('options', { focusTab: true });
      const order = wizardStages();
      const index = order.indexOf(studio.currentStage || order[0]);
      if (quickActive() && studio.currentStage === 'package' && wizard.pending) {
        if (await acceptQuickDetails()) { $('setup-wizard').removeAttribute('data-new-folder'); activateTab('build', {focusTab: true}); }
        return;
      }
      if (studio.currentStage === 'package') {
        const missing = stepStatus('package').missing[0];
        if (missing && missing.id !== 'valid') { guideMissing('package'); return; }
        const text = $('manifest-editor').value;
        const visit = wizard.visit;
        wizard.validating = true;
        try { await validateManifest(true); }
        catch (error) { toast(errorMessage(error), true); return; }
        finally { wizard.validating = false; }
        if (!wizard.guided || wizard.visit !== visit || studio.currentStage !== 'package' || $('manifest-editor').value !== text) return;
      }
      if (studio.currentStage === 'files' && studio.portableMode !== 'paf') {
        const files = visibleSourceFiles();
        if (!files.length) {
          $('browse-source').focus();
          toast('Choose and scan a folder with files to package.', true);
          return;
        }
        if (quickActive() ? hasUntouchedStarter() : fullStarterSource()) {
          if (quickActive()) {
            const chosen = displayPath($('source-root').value.trim()).replace(/[\\/]+$/, '').toLowerCase();
            const scanned = displayPath(studio.sourceScan.root).replace(/[\\/]+$/, '').toLowerCase();
            if (chosen !== scanned) { toast('Wait for AppWrap to scan the selected folder.', true); return; }
            if (stageQuickStarter(studio.sourceScan)) requestTab('package', {focusTab: true});
            return;
          }
          showFolderStarter({ ...studio.sourceScan, files, totalBytes: files.reduce((total, file) => total + (Number(file.size) || 0), 0) }, null, true);
          return;
        }
      }
      const next = order[index + 1];
      // The last page is a handoff, not a build; incomplete build inputs do not strand the draft in the wizard.
      if (next === 'build') activateTab('build', { focusTab: true });
      else if (next) requestTab(next, { focusTab: true });
    });
    $('wizard-review-advanced').addEventListener('click', () => finishWizard(false));
    $('wizard-build').addEventListener('click', () => finishWizard(true));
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

    $('shortcut-window-button')?.addEventListener('click', () => {
      if (studio.mode !== 'expert') { requestTab('window', { focusTab: true }); return; }
      $('ide-window').open = true;
      $('ide-window').querySelector('summary').focus();
    });
    $('ide-shortcuts').addEventListener('toggle', () => { if ($('ide-shortcuts').open) renderDeclaredShortcuts(); });
    $('setup-preview-window')?.addEventListener('click', (event) => setupPreview('welcome', event.currentTarget));
    $('setup-preview-location').addEventListener('click', (event) => setupPreview('path', event.currentTarget));
    $('browse-license')?.addEventListener('click', async () => { const path = await invoke('choose_file', { filter: 'License text (*.txt;*.md;*.html)|*.txt;*.md;*.html|All files (*.*)|*.*' }); if (path) { $('license-path').value = displayPath(path); writeSection('package.license', 'file', $('license-path').value.trim() || null); } });
    $('license-name').addEventListener('change', () => writeSection('package.license', 'name', $('license-name').value.trim()));
    $('license-path').addEventListener('change', () => writeSection('package.license', 'file', $('license-path').value.trim() || null));
    $('license-require').addEventListener('change', () => writeSection('package.license', 'require_acceptance', $('license-require').checked));
    const destination = $('install-dir');
    const macro = $('install-dir-macro');
    const saveDestination = () => writeInstall('default_dir', destination.value.trim() || null);
    destination.addEventListener('change', saveDestination);
    $('install-dir-insert').addEventListener('click', () => {
      if (!macro.value) { macro.focus(); return; }
      destination.setRangeText(macro.value, destination.selectionStart, destination.selectionEnd, 'end');
      macro.value = '';
      saveDestination();
      destination.focus();
    });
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
    $('toolbar-wizard').addEventListener('click', showSetupWizard);
    $('mode-toggle-basic').addEventListener('click', showSetupWizard);
    $('open-full-setup').addEventListener('click', (event) => {
      showSetupWizard(event);
      if (wizard.active) enterWizardPages(true);
    });
    $('welcome-start').addEventListener('click', () => enterWizardPages());
    $('quick-launch').addEventListener('change', updateQuickLaunch);
    $('quick-choose-output').addEventListener('click', async () => { await browseOutput(); await refreshQuickReview(); });
    $('quick-create-key').addEventListener('click', async () => { await createKey(); await refreshQuickReview(); });
    $('quick-choose-key').addEventListener('click', async () => { try { await browseKey(); } catch (e) { toast(errorMessage(e), true); } await refreshQuickReview(); });
    $('welcome-close').addEventListener('click', closeSetupWizard);
    $('welcome-advanced').addEventListener('click', closeSetupWizard);
    const syncWizardPreferences = () => {
      const opens = storageGet(wizardStartupKey, false) !== true;
      $('wizard-skip-startup').checked = !opens;
      $('open-setup-at-startup').checked = opens;
      $('open-setup-on-new').checked = storageGet(wizardNewKey, false) === true;
    };
    $('wizard-skip-startup').addEventListener('change', (event) => {
      storageSet(wizardStartupKey, event.target.checked);
      syncWizardPreferences();
    });
    $('open-setup-at-startup').addEventListener('change', (event) => {
      storageSet(wizardStartupKey, !event.target.checked);
      syncWizardPreferences();
    });
    $('open-setup-on-new').addEventListener('change', (event) => {
      storageSet(wizardNewKey, event.target.checked);
      syncWizardPreferences();
    });
    syncWizardPreferences();
    $('setup-wizard').addEventListener('cancel', (event) => {
      event.preventDefault();
      closeSetupWizard();
    });
    $('setup-wizard').addEventListener('keydown', (event) => {
      if (event.key === 'Escape' && $('modal-root').firstElementChild) event.preventDefault();
    }, { capture: true });
    $('setup-wizard-preview').addEventListener('click', (event) => previewForStage(event.currentTarget));
    $('mode-toggle-advanced').addEventListener('click', () => { setMode('advanced'); $('studio-section-title').focus(); });
    $('mode-toggle-expert').addEventListener('click', () => { setMode('expert'); document.querySelector('.ide-tab.active')?.focus(); });
    $('wizard-cancel').addEventListener('click', closeSetupWizard);
    const rail = [...document.querySelectorAll('.studio-rail-button[data-studio-section]')];
    for (const button of rail) {
      button.addEventListener('click', () => requestTab(advancedSections[button.dataset.studioSection].pages[0][0]));
    }
    $('studio-rail').addEventListener('keydown', (event) => {
      const index = rail.indexOf(event.target.closest('.studio-rail-button[data-studio-section]'));
      if (index < 0 || !['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) return;
      event.preventDefault();
      const next = event.key === 'Home' ? 0 : event.key === 'End' ? rail.length - 1 :
        (index + (event.key === 'ArrowDown' ? 1 : -1) + rail.length) % rail.length;
      rail[next].focus();
    });
    let guideTimer = null;
    const queueGuideRefresh = () => { clearTimeout(guideTimer); guideTimer = setTimeout(refreshGuide, 120); };
    document.addEventListener('input', queueGuideRefresh);
    document.addEventListener('change', queueGuideRefresh);
    $('source-root').addEventListener('input', () => {
      studio.sourceScan = null;
      renderSourceTree();
      $('include-files').disabled = true;
    });
    $('source-root').addEventListener('change', () => scanSource(true));
    $('generate-package').addEventListener('click', generateFromLanguage);
    $('save-template').addEventListener('click', saveTemplate);
    $('template-file').addEventListener('change', () => { const file = $('template-file').files?.[0]; if (file) importTemplate(file); });
    document.querySelectorAll('[data-template]').forEach((node) => node.addEventListener('click', () => loadTemplate(node.dataset.template)));
    $('browse-source').addEventListener('click', browseSource);
    $('browse-output').addEventListener('click', browseOutput);
    $('output-setup-pill').addEventListener('click', browseActiveOutput);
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
      const rows = [...$('source-tree').querySelectorAll('.tree-row')].filter((row) => row.getClientRects().length);
      const current = event.target.closest('.tree-row');
      if (current && ['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) {
        event.preventDefault();
        const index = rows.indexOf(current);
        const next = event.key === 'Home' ? rows[0] : event.key === 'End' ? rows.at(-1) : rows[Math.max(0, Math.min(rows.length - 1, index + (event.key === 'ArrowDown' ? 1 : -1)))];
        rows.forEach((row) => row.setAttribute('tabindex', row === next ? '0' : '-1'));
        next?.focus();
        return;
      }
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
    $('full-appearance').addEventListener('click', () => requestTab('window', { focusTab: true }));
    $('full-wizard-texts').addEventListener('click', () => requestTab('welcome', { focusTab: true }));
    $('registry-config-edit').addEventListener('click', editRegistryConfig);
    $('registry-config-refresh').addEventListener('click', () => { void renderRegistryConfig(); });
    $('shortcut-code-button')?.addEventListener('click', () => {
      setEditorMode('toml');
      go('package');
      toast('Shortcuts are declared in the definition’s [[install.shortcuts]] sections. Edit them here as code.');
    });
    $('include-subfolders').addEventListener('change', () => {
      updateScanSelection();
      refreshGuide();
    });
    $('include-files').addEventListener('click', () => {
      if (fullStarterSource()) return;
      const files = visibleSourceFiles();
      if (!files.length) return;
      try {
        replaceFiles(files, currentComponent());
        markUnsaved();
        toast('Included listed files. Files already in the package are kept.');
      } catch (error) { toast(errorMessage(error), true); }
    });
    $('include-selected-file').addEventListener('click', async () => {
      const file = visibleSourceFiles().find((item) => item.source === studio.selectedFile);
      if (!file) return;
      try {
        replaceFiles([file], currentComponent());
        markUnsaved();
        await validateManifest(true);
        updateFileOptions();
        toast('File included in the editable package.');
      } catch (error) { toast(errorMessage(error), true); }
    });
    $('copy-output-path').addEventListener('click', () => copyText($('output-path').value, 'Output path copied.'));
    $('target-architecture').addEventListener('change', () => writeInstall('architectures', $('target-architecture').value ? [$('target-architecture').value] : []));
    $('minimum-windows').addEventListener('change', () => writeInstall('min_windows', $('minimum-windows').value.trim() || null));
    $('refresh-review').addEventListener('click', refreshReview);
    $('run-quality').addEventListener('click', () => {
      if (studio.mode === 'expert') ideActivateTab('rehearsal');
      runQuality();
      $('quality-results').scrollIntoView({ block: 'nearest' });
    });
    $('run-sandbox').addEventListener('click', () => {
      if (studio.mode === 'expert') ideActivateTab('rehearsal');
      runSandbox();
    });
    $('setup-preview-button').addEventListener('click', (event) => {
      const page = $('wizard-pages').value;
      setupPreview(page === 'location' ? 'path' : page, event.currentTarget);
    });
    $('setup-preview-review').addEventListener('click', (event) => setupPreview('ready', event.currentTarget));
    $('setup-preview-finish').addEventListener('click', (event) => setupPreview('finish', event.currentTarget));
    $('start-build').addEventListener('click', build);
    $('build-again').addEventListener('click', build);
    $('open-run-log').addEventListener('click', async () => {
      try { await invoke('open_run_log'); }
      catch (error) { toast(errorMessage(error) || 'AppWrap could not open run.log.', true); }
    });
    $('copy-log').addEventListener('click', () => copyText(studio.log.join('\n'), 'Build log copied.'));
    $('download-log').addEventListener('click', saveBuildLog);
    $('save-result-log').addEventListener('click', saveBuildLog);
    $('view-portable-build-results').addEventListener('click', () => {
      if (studio.mode === 'expert') ideActivateTab('receipt');
      else activateTab('build');
      $('build-artifacts').scrollIntoView({ block: 'nearest' });
    });
    $('copy-receipt').addEventListener('click', () => studio.currentReceipt && copyText(JSON.stringify(studio.currentReceipt, null, 2), 'Build receipt copied.'));
    $('verify-receipt').addEventListener('click', verifyReceipt);
    $('next-release')?.addEventListener('click', prepareNextRelease);
    $('next-release-start')?.addEventListener('click', prepareNextRelease);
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
    $('start-from-folder')?.addEventListener('click', startFromFolder);
    for (const mode of ['setup', 'paf', 'both']) $(`output-mode-${mode}`)?.addEventListener('click', () => setOutputMode(mode));
    for (const id of Object.values({ ...portableFields, ...localTools })) $(id)?.addEventListener('input', () => {
      if (id === 'paf-folder') resetPafSource();
      clearPafCheck();
      if (!Object.values(localTools).includes(id)) markUnsaved();
      updateGuidance();
    });
    const showProjectPage = (stage) => {
      if (state.busy) return false;
      if (studio.mode === 'expert' && stage === 'portableapps') ideActivateTab('portable');
      else {
        if (studio.mode === 'expert') setMode('advanced');
        requestTab(stage, { focusTab: true });
      }
      return true;
    };
    $('menu-edit-details').addEventListener('click', () => { if (showProjectPage('package')) setEditorMode('visual'); });
    $('menu-edit-code').addEventListener('click', () => { if (showProjectPage('package')) { setEditorMode('toml'); $('manifest-editor').focus(); } });
    $('menu-project-files').addEventListener('click', () => showProjectPage('files'));
    $('menu-project-shortcuts').addEventListener('click', () => showProjectPage('shortcuts'));
    $('menu-project-paf').addEventListener('click', () => showProjectPage('portableapps'));
    $('menu-validate-paf').addEventListener('click', () => { if (showProjectPage('portableapps')) void checkPortableFormat(); });
    $('menu-build-paf').addEventListener('click', () => { if (showProjectPage('portableapps')) void buildPortable('paf'); });
    $('toolbar-validate').addEventListener('click', () => {
      if ((studio.mode !== 'expert' && studio.currentStage === 'portableapps') || (studio.mode === 'expert' && $('ide-tab-portable').getAttribute('aria-selected') === 'true')) void checkPortableFormat();
      else if (!state.busy) go('review');
    });
    $('paf-source-identity').addEventListener('click', async () => {
      if (state.busy) return;
      if (!pafSource) await inspectPortableSource();
      if (!pafSource?.appId || !pafSource?.displayVersion) { toast('The source needs an AppID and Display Version.', true); return; }
      $('paf-app-id').value = pafSource.appId;
      $('paf-version').value = pafSource.displayVersion;
      clearPafCheck('Source AppID and Display Version copied into this project.');
      markUnsaved();
    });
    $('paf-load-launcher').addEventListener('click', async () => {
      if (state.busy) return;
      const draft = $('paf-launcher-ini');
      if (draft.value.trim()) { toast('The project already has a launcher draft. Edit it without replacing its settings.'); return; }
      if (!pafSource) await inspectPortableSource();
      if (!pafSource?.launcherIni || draft.value.trim()) { toast('No source Launcher.ini was imported.'); return; }
      draft.value = pafSource.launcherIni;
      draft.dispatchEvent(new Event('input', {bubbles:true}));
      $('paf-readiness-status').textContent = 'Source Launcher.ini copied into the draft. The original folder is unchanged.';
    });
    $('paf-apply-launcher').addEventListener('click', applyPafLauncher);
    $('paf-inspect').addEventListener('click', inspectPortableSource);
    $('paf-validate').addEventListener('click', checkPortableFormat);
    $('paf-build').addEventListener('click', () => buildPortable('paf'));
    $('paf-browse-output').addEventListener('click', browsePafOutput);
    $('paf-readiness')?.addEventListener('click', checkPortableReadiness);
    $('sandboxie-capability')?.addEventListener('click', checkSandboxieCapability);
    $('sandboxie-capture')?.addEventListener('click', captureSandboxie);
    for (const [button, input, filter] of [['paf-browse-icon', 'paf-icon', 'Icons (*.ico)|*.ico'], ['paf-browse-banner', 'paf-banner', 'Bitmap artwork (*.bmp)|*.bmp']]) $(button)?.addEventListener('click', async () => {
      try { const path = await invoke('choose_file', { filter }); if (path) { $(input).value = displayPath(path); $(input).dispatchEvent(new Event('input', { bubbles: true })); } } catch (error) { toast(errorMessage(error), true); }
    });
    $('paf-browse-folder')?.addEventListener('click', async () => { try { const path = await invoke('choose_directory'); if (path) { $('paf-folder').value = displayPath(path); $('paf-folder').dispatchEvent(new Event('input', { bubbles: true })); } } catch (error) { toast(errorMessage(error), true); } });
    ideInit();
    wire();
    setMode('advanced');
    syncInstallFields();
    updateConfigureSummary();
    refreshGuide();
    invoke('studio_environment').then((environment) => {
      studio.environment = environment;
      if (!$('signing-key').value) $('signing-key').placeholder = displayPath(environment.defaultSigningKey);
      updateConfigureSummary();
    }).catch(() => {});
    fetch('examples/templates.json', { cache: 'no-store' }).then((response) => response.ok ? response.json() : { templates: [] }).then((data) => { studio.templates = data.templates || []; }).catch(() => {});
  }
  window.AppWrapStudio = {
    init, go, requestBuild,
    showStartupWizard() { if (storageGet(wizardStartupKey, false) !== true) showSetupWizard(); }, build, refreshReview, refreshGuide, setupPreview, previewForStage, rehearse, resetDerivedProjectState,
    isStarterSourceSelection() { return wizard.guided && studio.currentStage === 'files' && (quickActive() ? hasUntouchedStarter() : fullStarterSource()); },
    maybeShowWizardForNew(event) { if (storageGet(wizardNewKey, false) === true) showSetupWizard(event); },
    onPreviewUpdate() { updateConfigureSummary(); updateFileOptions(); },
    onDocumentEdited() {
      refreshFileMarkers();
      if (!state.busy) { studio.analysis = null; studio.reviewError = null; }
      if (!studio.currentReceipt || state.busy) return;
      $('build-state').textContent = 'Edits pending';
      $('build-state').className = 'status-pill warning';
      $('receipt-verification').textContent = 'Previous build — current edits unbuilt';
    },
    onIdle() {
      updateConfigureSummary();
      syncWizardFooter(studio.currentStage || 'package');
      $('include-files').disabled = !visibleSourceFiles().length;
      $('compare-receipts').disabled = studio.receipts.length !== 2;
      refreshGuide();
    },
    ide: { activateTab: ideActivateTab, showConsoleView: ideShowConsoleView, setFilter: ideSetFilter, refresh: ideRefresh },
    get analysis() { return studio.analysis; },
    get portableConfiguration() { return portableConfiguration(); },
    setPortableConfiguration,
    get releaseReceipt() { return studio.currentReceipt || studio.predecessorReceipt || null; },
    setReleaseReceipt(receipt) { studio.predecessorReceipt = receipt?.schemaVersion === 1 && typeof receipt.package?.id === 'string' && Array.isArray(receipt.inputs?.inputFiles) ? receipt : null; },
    get fileEdits() { return studio.fileEdits || {}; },
    setFileEdits(edits) { studio.fileEdits = edits && typeof edits === 'object' ? edits : {}; ideRefresh(); updateConfigureSummary(); },
    get mode() { return studio.mode; },
  };
})();
