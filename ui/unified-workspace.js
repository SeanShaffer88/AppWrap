'use strict';

// One authoring surface. The original, already-wired controls are moved rather
// than copied, so the manifest, project, and build pipeline remain authoritative.
(() => {
  let mounted = false;
  const groups = [
    ['package', 'Application Metadata and Manifest', 'all'],
    ['files', 'Files, Output, and Signing', 'all'],
    ['options', 'Installation Behavior', 'setup'],
    ['window', 'Appearance and Branding', 'setup'],
    ['welcome', 'Installer Text and License', 'setup'],
    ['shortcuts', 'Shortcuts and File Associations', 'setup'],
    ['uninstaller', 'Uninstaller and Rollback', 'setup'],
    ['portableapps', 'PortableApps Configuration', 'paf'],
    ['build', 'Build Checks, Rehearsal, and Logs', 'all'],
  ];

  let ops;
  let scanning = null;
  let scanSequence = 0;
  let discovered = [];
  let selectedPath = '';
  let suggestions = {};
  let suggestedTargets = null;
  const manualFields = new Set();
  const metadataOrigins = {};
  const fields = {name:'package-name', version:'package-version', publisher:'package-publisher', description:'package-description'};
  const modes = Object.freeze({
    setup: Object.freeze({setup:true,paf:false}),
    paf: Object.freeze({setup:false,paf:true}),
    both: Object.freeze({setup:true,paf:true}),
  });
  const capabilities = mode => modes[mode] || modes.setup;

  function mount(actions) {
    ops = actions;
    if (mounted) return;
    const host = $('unified-workspace');
    if (!host) return;
    mounted = true;
    document.body.dataset.authoring = 'unified';
    const groupRoot = $('unified-advanced-contents');
    for (const [key, name, kind] of groups) {
      const page = $(key + '-step');
      if (!page) continue;
      const group = document.createElement('details');
      group.className = 'unified-group';
      group.id = 'disclosure-' + key;
      group.dataset.outputKind = kind;
      const summary = document.createElement('summary');
      summary.textContent = name;
      group.append(summary, page);
      page.hidden = false;
      page.removeAttribute('role');
      page.removeAttribute('aria-labelledby');
      groupRoot.append(group);
    }
    for (const key of ['package-name', 'package-version']) {
      const node = $(key);
      $('unified-identity').append(node.closest('label'));
    }
    const outputMode = document.querySelector('.output-bar .segmented');
    outputMode.setAttribute('aria-label', 'Package type');
    for (const [key, label] of [['setup', 'Windows Installer (.exe)'], ['paf', 'PortableApps (.paf.exe)'], ['both', 'Both Packages']])
      $('output-mode-' + key).textContent = label;
    $('unified-modes').append(outputMode);
    // Keep advanced setup-only fields reachable but not visible in a PAF-only job.
    $('browse-output').hidden = true; // single shared Choose location action
    $('start-from-folder').hidden = true; // single shared source action
    $('unified-choose-source').addEventListener('click', choose);
    $('target-architecture').addEventListener('change', () => { suggestedTargets = null; });
    for (const [key, id] of Object.entries(fields)) {
      const input = $(id);
      const detail = document.createElement('span');
      detail.id = 'source-origin-' + key;
      detail.className = 'sr-only';
      input.after(detail);
      input.setAttribute('aria-describedby', [input.getAttribute('aria-describedby'),detail.id].filter(Boolean).join(' '));
      input.addEventListener('input', (event) => {
        if (!event.isTrusted) return;
        manualFields.add(key);
        showOrigins();
      });
    }
    $('manifest-editor').addEventListener('input', event => {
      if (!event.isTrusted || !$('visual-panel').hidden) return;
      // An explicit edit in Code view takes precedence over every suggestion.
      for (const key of Object.keys(fields)) manualFields.add(key);
      suggestedTargets = null;
      showOrigins();
    });
    $('unified-choose-output').addEventListener('click', chooseOutput);
    $('unified-executable').addEventListener('change', (event) => selectCandidate(event.currentTarget.value));
    $('unified-preferences').addEventListener('click', () => $('menu-preferences').click());
    $('unified-log').addEventListener('click', () => {
      if (document.querySelector('.log-details')) document.querySelector('.log-details').open = true;
      reveal('build', 'build-log');
    });
    $('unified-retry').addEventListener('click', () => $('output-build-button').click());
    host.addEventListener('input', () => {
      const outcome = $('unified-build-outcome');
      if (outcome.dataset.status === 'input') outcome.hidden = true;
    });
    $('unified-open-output').addEventListener('click', () => {
      const path = $('unified-open-output').dataset.output;
      if (path) void invoke('open_output_folder', { path }).catch((error) => toast(errorMessage(error), true));
    });
    const titleHeader = document.querySelector('.caption-bar');
    titleHeader?.querySelector('.window-controls')?.before($('unified-preferences'));
    const zone = $('unified-drop-zone');
    const setDropActive = active => {
      zone.classList.toggle('drop-active', Boolean(active));
      $('unified-drop-heading').textContent = active ? 'Drop here' : zone.dataset.restingHeading;
    };
    const dragOver = event => {
      event.preventDefault();
      if (!scanning && !state.busy) setDropActive(true);
    };
    zone.addEventListener('dragenter', dragOver);
    zone.addEventListener('dragover', dragOver);
    zone.addEventListener('click', event => {
      if (!zone.classList.contains('awaiting-folder') || event.target.closest('button') ||
          scanning || state.busy || window.getSelection()?.toString()) return;
      void choose();
    });
    zone.addEventListener('dragleave', event => {
      if (!event.relatedTarget || !zone.contains(event.relatedTarget)) setDropActive(false);
    });
    zone.addEventListener('dragend', () => setDropActive(false));
    zone.addEventListener('drop', (event) => {
      event.preventDefault(); setDropActive(false);
      // Browsers intentionally hide native filesystem paths. Use Tauri's
      // window event for the path instead of guessing from a File.name.
      if (!globalThis.__TAURI__?.window) toast('Use Choose folder in the app to select a local folder.', true);
    });
    const nativeWindow = globalThis.__TAURI__?.window?.getCurrentWindow?.();
    if (nativeWindow?.onDragDropEvent) {
      void nativeWindow.onDragDropEvent((event) => {
        const data = event.payload;
        if (!mounted || document.body.dataset.mode !== 'compiler') return;
        const inside = data.position && within(zone.getBoundingClientRect(), data.position, window.devicePixelRatio || 1);
        setDropActive(!state.busy && !scanning && inside && (data.type === 'enter' || data.type === 'over'));
        if (data.type !== 'drop' || !data.paths?.length) return;
        if (data.paths.length !== 1) { toast('Drop one application folder at a time.', true); return; }
        // Tauri positions are physical pixels. Respect the actual drop zone;
        // dropping onto a manifest field should never replace the project.
        if (data.position && !within(zone.getBoundingClientRect(), data.position, window.devicePixelRatio || 1)) return;
        void drop(data.paths[0]);
      }).catch(() => { $('unified-source-status').textContent = 'Drag and drop is unavailable. Choose a folder instead.'; });
    }
    const checks = $('validation-result'), inline = $('unified-inline');
    const versionInput = $('package-version');
    versionInput.setAttribute('aria-describedby', [versionInput.getAttribute('aria-describedby'), inline.id].filter(Boolean).join(' '));
    new MutationObserver(() => {
      const explicitVisibility = checks.dataset.unifiedFeedback;
      const error = checks.classList.contains('error');
      const hasSource = Boolean($('source-root').value.trim() || $('paf-folder').value.trim());
      const visible = explicitVisibility === 'visible' || (!explicitVisibility && error && hasSource);
      inline.hidden = !visible;
      inline.textContent = visible ? checks.textContent : '';
      if (visible && error) inline.dataset.invalid = 'true';
      else delete inline.dataset.invalid;
      if (explicitVisibility === 'visible' && error) versionInput.setAttribute('aria-invalid', 'true');
      else versionInput.removeAttribute('aria-invalid');
    }).observe(checks, { attributes:true, attributeFilter:['class','data-unified-feedback'], childList:true, subtree:true });
    host.hidden = false;
    sync('setup');
  }

  const filename = (path) => String(path).split(/[\\/]/).filter(Boolean).at(-1) || '';
  const isHelper = (path) => /^(?:unins\d*|uninstall(?:er)?|setup|installer|update(?:r)?|crashpad_handler|helper)\.exe$/i.test(filename(path));
  const cleanToken = (text) => text.replace(/[^a-z0-9.-]+/gi, '-').replace(/^[.-]+|[.-]+$/g, '').slice(0, 90);
  // Mirror the Windows manifest's Version::parse. PortableApps checks
  // its own package metadata separately in the portable build path.
  function isVersion(text) {
    if (!text || text.length > 128 || /[^\x00-\x7f]/.test(text)) return false;
    const [withoutBuild] = text.split('+', 1);
    const separator = withoutBuild.indexOf('-');
    const core = separator < 0 ? withoutBuild : withoutBuild.slice(0, separator);
    if (separator >= 0) {
      const prerelease = withoutBuild.slice(separator + 1);
      if (!prerelease || /[^0-9A-Za-z.-]/.test(prerelease)) return false;
    }
    const parts = core.split('.');
    return parts.length <= 4 && parts.every(part =>
      part && !/[^0-9]/.test(part) && BigInt(part) <= 18446744073709551615n);
  }
  // Translate only a known version-validation failure in Visual Setup. Keep
  // the engine's diagnostic in Code view, and never mark invalid data valid.
  function validationFeedback(message, explicit) {
    if (!mounted || $('visual-panel').hidden) return null;
    const version = $('package-version').value.trim();
    if (isVersion(version) ||
        !/version must be non-empty ASCII|version must contain one to four numeric parts|invalid numeric version part|version part is too large|invalid prerelease suffix|version contains more than one build suffix/i.test(message)) return null;
    const meaningful = Boolean($('source-root').value.trim() || $('paf-folder').value.trim() ||
        $('package-name').value.trim() || $('package-publisher').value.trim() || version);
    const incomplete = !version && !explicit;
    return {
      message: !meaningful && incomplete ? 'Choose a folder, then enter the app name and version.' :
        !version ? 'Enter the app version, for example 1.0.0.' :
          'Enter a valid app version, for example 1.0.0 or 1.0.0-beta.1.',
      incomplete,
      showInline: explicit || meaningful,
    };
  }
  const labels = {name: 120, version: 120, publisher: 120, description: 200};
  const originLabels = {
    manual:'Set manually', detected:'Detected from the selected source',
    inferred:'Suggested from the path', missing:'Not detected',
  };
  function rememberOrigins(values, raw) {
    for (const key of Object.keys(fields)) {
      metadataOrigins[key] = !values[key] ? 'missing' :
        typeof raw?.[key] === 'string' && raw[key].trim() ? 'detected' : 'inferred';
    }
    showOrigins();
  }
  function showOrigins() {
    for (const [key, id] of Object.entries(fields)) {
      const field = $(id), target = $('source-origin-' + key);
      const value = originLabels[manualFields.has(key) ? 'manual' : metadataOrigins[key]] || '';
      if (target) target.textContent = value ? value + '.' : '';
      if (value) field.setAttribute('title', value);
      else field.removeAttribute('title');
    }
  }
  function applicationIconHint(candidate) {
    const icon = candidate?.applicationIcon;
    if (!icon || !Number.isInteger(icon.width) || !Number.isInteger(icon.height) ||
        !Number.isInteger(icon.bitDepth) || icon.width < 1 || icon.width > 256 ||
        icon.height < 1 || icon.height > 256 || icon.bitDepth < 1 || icon.bitDepth > 32) return '';
    return 'Embedded application icon: ' + icon.width + ' x ' + icon.height + ', ' + icon.bitDepth + '-bit. Supported images can be used in the Setup wizard.';
  }
  function candidateRuntimeHints(candidate) {
    const evidence = candidate?.runtimeHints;
    if (!evidence) return [];
    const dotNet = evidence.dotNet;
    const hints = [];
    if (dotNet?.kind === 'shared_frameworks' && Array.isArray(dotNet.frameworks)) {
      const allowed = ['Microsoft.NETCore.App', 'Microsoft.WindowsDesktop.App', 'Microsoft.AspNetCore.App'];
      const names = dotNet.frameworks.slice(0, 8)
        .filter(row => allowed.includes(row?.name) && typeof row.version === 'string' &&
          row.version.length <= 64 && /^[0-9]+\.[0-9]+\.[0-9]+(?:-[a-z0-9-]+(?:\.[a-z0-9-]+)*)?(?:\+[a-z0-9-]+(?:\.[a-z0-9-]+)*)?$/i.test(row.version))
        .map(row => row.name + ' ' + row.version);
      const rollForward = ['Disable', 'LatestPatch', 'Minor', 'LatestMinor', 'Major', 'LatestMajor'].includes(dotNet.rollForward) ?
        ' Declared roll-forward: ' + dotNet.rollForward + '.' : '';
      if (names.length) hints.push('Matching .NET configuration declares shared frameworks: ' + names.join(', ') + '.' + rollForward + ' Check the target runtime before packaging.');
    } else if (dotNet?.kind === 'included_frameworks') {
      hints.push('Matching .NET configuration declares included frameworks. Check package contents; do not assume a shared runtime is needed.');
    } else if (dotNet?.kind === 'unclassified') {
      hints.push('Matching .NET configuration could not be classified. Review it before adding a prerequisite.');
    }
    if (evidence.imports?.loadTime?.webview2 === true) {
      hints.push('This executable imports the WebView2 loader. Check its runtime deployment; edition and version were not determined.');
    } else if (evidence.imports?.delayLoad?.webview2 === true) {
      hints.push('This executable may load WebView2 on demand. Check its runtime deployment.');
    } else if (evidence.adjacentWebview2Loader === true) {
      hints.push('A WebView2 loader file is beside this executable. That does not identify an installed or required WebView2 runtime.');
    }
    if (evidence.imports?.loadTime?.visualCpp === true) {
      hints.push('This executable imports Visual C++ runtime libraries. Check whether the matching runtime is bundled or needed on the target.');
    } else if (evidence.imports?.delayLoad?.visualCpp === true) {
      hints.push('This executable may load Visual C++ runtime libraries on demand. Check the features that use them.');
    }
    return hints;
  }
  function runtimeHints(files, label = 'Source folder') {
    const names = (Array.isArray(files) ? files : []).filter(file => typeof file?.source === 'string')
      .map(({source}) => filename(source).toLowerCase());
    const hints = [];
    if (names.some(name => /[.](?:runtimeconfig|deps)[.]json$/.test(name))) {
      hints.push(label + ': .NET metadata is present.');
    } else if (names.some(name => name.endsWith('.exe.config'))) {
      hints.push(label + ': an executable configuration file is present; it may be for .NET Framework.');
    }
    if (names.includes('webview2loader.dll')) hints.push(label + ': a WebView2 loader is included.');
    if (names.some(name => /^(?:vcruntime|msvcp)140[0-9_.]*[.]dll$/.test(name))) {
      hints.push(label + ': Visual C++ runtime files are included.');
    }
    if (hints.length) hints.push('These filenames are clues, not verified prerequisites for the selected executable.');
    return hints;
  }
  function metadataOverrides() {
    return Object.keys(fields).filter(key => manualFields.has(key));
  }
  function restoreMetadataOverrides(values) {
    manualFields.clear();
    if (Array.isArray(values)) {
      for (const key of values.slice(0, 16)) {
        if (Object.hasOwn(fields, key)) manualFields.add(key);
      }
    }
    showOrigins();
  }
  function metadata(candidate, fallback) {
    return Object.fromEntries(Object.entries(labels).map(([key, limit]) => {
      let value = typeof candidate?.[key] === 'string' ? candidate[key].trim() : '';
      if (key === 'name' && !value) value = fallback;
      if (key === 'version' && !isVersion(value)) value = '';
      return [key, value.slice(0, limit)];
    }));
  }

  function finishInspection(operation) {
    if (scanning !== operation) return;
    scanning = null;
    $('unified-choose-source').textContent = 'Choose Folder';
    $('unified-drop-zone').removeAttribute('aria-busy');
  }

  function cancelInspection() {
    const operation = scanning;
    if (!operation) return;
    finishInspection(operation);
    $('unified-source-status').textContent = 'Inspection canceled. The current project is unchanged.';
    void invoke('cancel_studio_source', {scanId:operation.id}).catch(() => {
      // A stale response cannot replace the project, even if the transport closed.
    });
  }

  async function choose() {
    if (scanning) { cancelInspection(); return; }
    if (state.busy) return;
    try { const path = await invoke('choose_directory'); if (path) await drop(path); }
    catch (error) { toast(errorMessage(error), true); }
  }

  async function drop(path) {
    if (state.busy || scanning || $('modal-root').firstElementChild || document.querySelector('.dialog-backdrop:not([hidden])')) return;
    const operation = {
      id: globalThis.crypto?.randomUUID?.() || 'scan-' + Date.now().toString(36) + '-' + (++scanSequence),
      mode: ops.outputMode(),
    };
    scanning = operation;
    $('unified-choose-source').textContent = 'Cancel inspection';
    $('unified-drop-zone').setAttribute('aria-busy', 'true');
    const status = $('unified-source-status');
    const previous = status.textContent;
    const revision = window.AppWrapProject?.state.revision;
    status.textContent = 'Inspecting the folder without running its files…';
    try {
      // The native operation keeps validated source ancestry open across
      // metadata and inventory and can cooperatively stop both reads.
      const inspected = await invoke('inspect_studio_source', {sourceRoot:path, scanId:operation.id});
      if (scanning !== operation) return;
      if (inspected?.status === 'canceled') {
        status.textContent = inspected.reason === 'deadline' ?
          'Inspection timed out. Choose a smaller folder; the project is unchanged.' :
          'Inspection canceled. The current project is unchanged.';
        return;
      }
      if (inspected?.status !== 'complete') throw new Error('AppWrap did not return a completed inspection.');
      const details = inspected.metadata;
      const scan = inspected.inventory;
      if (!Array.isArray(scan.files) || !scan.files.length) throw new Error('The folder contains no package files.');
      if (state.busy || ops.outputMode() !== operation.mode || $('modal-root').firstElementChild ||
          window.AppWrapProject?.state.revision !== revision) {
        throw new Error('The project changed during inspection. Choose the folder again.');
      }
      if (!capabilities(operation.mode).setup) {
        applyPortableFolder(scan.root, details?.portableApps);
        return;
      }
      const pathKey = (value) => value.replace(/\\/g, '/').toLowerCase();
      const byPath = new Map((details?.candidates || []).map((c) => [pathKey(c.relativePath), c]));
      const exes = scan.files.filter((file) => /\.exe$/i.test(file.source));
      const candidates = exes.slice(0, 64).map(({source}) => ({
        ...(byPath.get(pathKey(source)) || { architecture: 'unknown' }), relativePath: source,
      }));
      const candidate = exes.length === 1 && !details?.truncated && byPath.has(pathKey(candidates[0].relativePath)) && !isHelper(candidates[0].relativePath) ? candidates[0] : null;
      if (pathKey($('source-root').value.trim()) === pathKey(ops.displayPath(scan.root))) {
        const note = 'Source inspection refreshed. Saved fields, file rules and output settings were kept.';
        if ($('manifest-format').value !== 'json') {
          status.textContent = note;
          return;
        }
        const current = ops.currentExecutable();
        discovered = candidates;
        selectedPath = current && candidates.some(item => pathKey(item.relativePath) === pathKey(current)) ?
          candidates.find(item => pathKey(item.relativePath) === pathKey(current)).relativePath :
          (current ? '' : '__none__');
        const refreshed = candidates.find(item => item.relativePath === selectedPath);
        showCandidates(candidates, selectedPath, [note, ...candidateRuntimeHints(refreshed), ...runtimeHints(scan.files)].join(' '));
        return;
      }
      const inferred = candidate ? filename(candidate.relativePath).replace(/\.exe$/i, '') : filename(scan.root);
      const portable = details?.portableApps;
      const fromPaf = portable ? {
        name: portable.name, version: portable.displayVersion,
        publisher: portable.publisher, description: portable.description,
      } : null;
      const merged = Object.fromEntries(Object.keys(labels).map((key) => [key, candidate?.[key] || fromPaf?.[key]]));
      const found = metadata(merged, inferred);
      const install = { default_scope: 'per_user', default_dir: '{localappdata}\\Programs\\{app.id}', launch_after_install: false };
      const automaticTargets = detectedTargets(candidate);
      if (automaticTargets.length) install.architectures = automaticTargets;
      const manifest = {
        schema_version: 1,
        package: { id: cleanToken(found.name.toLowerCase()) || 'application', ...found, ...(candidate ? { main_executable: candidate.relativePath } : {}) },
        install,
        components: [{ id: 'core', name: found.name || 'Application', default: true, required: true }],
        files: scan.files.map(({source}) => ({ source, destination: '{app}\\' + source, component: 'core' })),
      };
      const json = JSON.stringify(manifest, null, 2) + '\n';
      if (new TextEncoder().encode(json).length > 4 * 1024 * 1024) throw new Error('This folder would exceed the project size limit.');
      if (window.AppWrapProject && !await window.AppWrapProject.confirmDiscardEdits()) {
        if (scanning === operation) status.textContent = previous;
        return;
      }
      if (scanning !== operation) return;
      if (state.busy || ops.outputMode() !== operation.mode) throw new Error('Build settings changed; choose the folder again.');
      ops.applySource(scan, json);
      suggestedTargets = automaticTargets;
      if (portable?.appId && !portable.appOnlySelection) {
        $('paf-folder').value = ops.displayPath(scan.root);
        const relativeIcon = portable.iconPath;
        if (typeof relativeIcon === 'string' && /^App\/AppInfo\/appicon\.ico$/i.test(relativeIcon)) {
          $('paf-icon').value = ops.displayPath(scan.root) + '\\' + relativeIcon.replace(/\//g, '\\');
        }
        sync(ops.outputMode());
      }
      discovered = candidates;
      selectedPath = candidate?.relativePath || '';
      suggestions = found;
      rememberOrigins(found, merged);
      const message = candidates.length && !candidate ? 'Choose the primary executable or select data files only.' :
        candidate && details ? 'Executable metadata detected. Review it and fill any blanks.' :
        'Folder ready. Fill in metadata that could not be detected.';
      const hints = [];
      const iconHint = applicationIconHint(candidate);
      if (iconHint) hints.push(iconHint);
      if (portable?.appId) hints.push('Found existing PortableApps metadata.');
      hints.push(...candidateRuntimeHints(candidate), ...runtimeHints(scan.files));
      if (exes.length > 64) hints.push('Showing the first 64 executables; use the manifest to choose another.');
      for (const warning of (Array.isArray(details?.warnings) ? details.warnings : []).slice(0,2)) {
        if (typeof warning === 'string' && warning.length <= 240) hints.push(warning);
      }
      showCandidates(candidates, selectedPath, [message, ...hints].join(' '));
    } catch (error) {
      if (scanning === operation) status.textContent = errorMessage(error) + ' The project was not replaced.';
    } finally { finishInspection(operation); }
  }

  function applyPortableFolder(root, portable) {
    if (!portable?.appId || portable.appOnlySelection) {
      throw new Error('Choose the PortableApps package root that contains App/AppInfo/appinfo.ini.');
    }
    const folder = $('paf-folder');
    folder.value = ops.displayPath(root);
    folder.dispatchEvent(new Event('input', {bubbles:true}));
    if (!$('paf-icon').value.trim() && typeof portable.iconPath === 'string' &&
        /^App[/]AppInfo[/]appicon[.]ico$/i.test(portable.iconPath)) {
      const sep = String.fromCharCode(92);
      const icon = $('paf-icon');
      icon.value = folder.value + sep + portable.iconPath.split('/').join(sep);
      icon.dispatchEvent(new Event('input', {bubbles:true}));
    }
    if ($('manifest-format').value === 'json' && !($('visual-panel').hidden)) {
      try {
        const manifest = JSON.parse($('manifest-editor').value);
        const detected = {name:portable.name, version:portable.displayVersion,
          publisher:portable.publisher, description:portable.description};
        const values = metadata(detected, '');
        let changed = false;
        for (const key of Object.keys(fields)) {
          if (!manualFields.has(key) && !manifest.package[key] && values[key]) {
            manifest.package[key] = values[key];
            metadataOrigins[key] = 'detected';
            changed = true;
          }
        }
        if (changed) ops.applyManifest(JSON.stringify(manifest, null, 2) + '\n');
        showOrigins();
      } catch {
        // Choosing the portable root must not rewrite invalid or authored code.
      }
    }
    sync(ops.outputMode());
    $('unified-source-status').textContent = 'PortableApps metadata found. The Windows source folder was not changed.';
  }

  function detectedTargets(candidate) {
    return ['x86', 'x64', 'arm64'].includes(candidate?.architecture) ? [candidate.architecture] : [];
  }

  function selectCandidate(path) {
    let manifest;
    try { manifest = JSON.parse($('manifest-editor').value); }
    catch { toast('Correct the manifest syntax before changing the executable.', true); return; }
    if (!manifest?.package || !manifest.install) return;
    const candidate = discovered.find((item) => item.relativePath === path);
    const found = metadata(candidate, candidate ? filename(path).replace(/\.exe$/i, '') : filename($('source-root').value));
    for (const key of Object.keys(labels)) {
      if (manualFields.has(key)) continue;
      if ((manifest.package[key] ?? '') === (suggestions[key] ?? '')) {
        manifest.package[key] = found[key];
      } else manualFields.add(key);
    }
    if (candidate) manifest.package.main_executable = path;
    else delete manifest.package.main_executable;
    const targets = manifest.install.architectures ?? [];
    // Replace only the last inferred value. An explicit visual or manifest
    // override belongs to the project, not to the executable chooser.
    if (suggestedTargets && Array.isArray(targets) && targets.length === suggestedTargets.length &&
        targets.every((value, i) => value === suggestedTargets[i])) {
      suggestedTargets = detectedTargets(candidate);
      manifest.install.architectures = suggestedTargets;
    } else suggestedTargets = null;
    selectedPath = path;
    suggestions = found;
    rememberOrigins(found, candidate);
    ops.applyManifest(JSON.stringify(manifest, null, 2) + '\n');
    $('unified-source-status').textContent = candidate ?
      [`Selected ${path}. Review metadata before building.`, applicationIconHint(candidate), ...candidateRuntimeHints(candidate), ...(!candidate.runtimeHints ? runtimeHints(manifest.files, 'Package file list') : [])].filter(Boolean).join(' ') :
      path === '__none__' ? 'No executable will launch. The package contains data files only.' : 'Choose an executable, or select data files only.';
  }

  async function chooseOutput() {
    if (state.busy) return;
    try {
      const path = await invoke('choose_directory');
      if (!path) return;
      const dir = ops.displayPath(path).replace(/[\\/]$/, '');
      const name = cleanToken($('package-name').value.trim()) || 'Application';
      const version = cleanToken($('package-version').value.trim());
      const stem = version ? `${name}-${version}` : name;
      const mode = ops.outputMode();
      if (mode !== 'paf') $('output-path').value = dir + '\\' + stem + '-Setup.exe';
      if (mode !== 'setup') $('paf-output').value = dir + '\\' + stem + '.paf.exe';
      updatePreview();
      markUnsaved();
      sync(mode);
    } catch (error) { toast(errorMessage(error), true); }
  }

  function ready({setup, paf}) {
    if (scanning) {
      $('unified-choose-source').focus();
      showOutcome('input', 'Wait for the folder inspection or cancel it before building.');
      return false;
    }
    const missing = [
      [!$(setup ? 'source-root' : 'paf-folder').value.trim(), null, 'unified-choose-source', 'Choose the application folder first.'],
      [!$('package-name').value.trim(), null, 'package-name', 'Enter the application name.'],
      [!isVersion($('package-version').value.trim()), null, 'package-version', 'Enter a version such as 1.0.0.'],
      [!$('package-publisher').value.trim(), 'package', 'package-publisher', 'Enter the publisher in Application Metadata.'],
      [setup && discovered.length && !selectedPath, null, 'unified-executable', 'Choose an executable or select data files only.'],
      [setup && !$('source-root').value.trim(), null, 'unified-choose-source', 'Choose the application folder.'],
      [setup && !$('output-path').value.trim(), null, 'unified-choose-output', 'Choose the Windows installer output location.'],
      [setup && !$('signing-key').value.trim(), 'files', 'signing-key', 'Select or create your local signing key.'],
      [paf && !$('paf-folder').value.trim(), 'portableapps', 'paf-folder', 'Choose an existing PortableApps-format folder.'],
      [paf && !$('paf-output').value.trim(), null, 'unified-choose-output', 'Choose the PortableApps output location.'],
    ].find(([condition]) => condition);
    if (!missing) return true;
    const [,group,id,message] = missing;
    if (group) reveal(group, id); else $(id)?.focus();
    showOutcome('input', message);
    return false;
  }

  function resetSource() {
    if (!mounted) return;
    discovered = [];
    selectedPath = '';
    suggestions = {};
    suggestedTargets = null;
    manualFields.clear();
    for (const key of Object.keys(fields)) delete metadataOrigins[key];
    showOrigins();
    showCandidates([], null, 'AppWrap reads metadata locally without running the app.');
    $('unified-build-outcome').hidden = true;
    $('unified-last-success').hidden = true;
    $('unified-last-success').textContent = '';
    delete $('unified-last-success').dataset.output;
  }

  function within(rect, point, ratio) {
    if (!(ratio > 0) || !Number.isFinite(point.x) || !Number.isFinite(point.y)) return false;
    const x = point.x / ratio, y = point.y / ratio;
    return x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;
  }

  function reveal(key, id, { scroll = true } = {}) {
    const group = $('disclosure-' + key);
    if (!group || group.hidden) return;
    $('unified-advanced').open = true;
    group.open = true;
    const node = id ? $(id) : group.querySelector('summary');
    let ancestor = node?.parentElement;
    while (ancestor && ancestor !== group) { if (ancestor.tagName === 'DETAILS') ancestor.open = true; ancestor = ancestor.parentElement; }
    if (scroll) { node?.scrollIntoView({ block: 'nearest' }); node?.focus({ preventScroll: true }); }
  }

  function sync(mode) {
    if (!mounted) return;
    if (scanning && scanning.mode !== mode) cancelInspection();
    const {setup,paf} = capabilities(mode);
    const zone = $('unified-drop-zone');
    zone.dataset.restingHeading = setup ? 'Drop your application folder here' : 'Drop your PortableApps folder here';
    if (!zone.classList.contains('drop-active')) $('unified-drop-heading').textContent = zone.dataset.restingHeading;
    for (const group of $('unified-advanced-contents').querySelectorAll('[data-output-kind]')) {
      group.hidden = group.dataset.outputKind === 'setup' ? !setup : group.dataset.outputKind === 'paf' ? !paf : false;
    }
    // Format-independent source and descriptor editing are useful for both outputs,
    // but Windows runtime/signing inputs are not relevant to a PAF-only build.
    $('signing-details').hidden = !setup;
    const raw = $('visual-panel').hidden;
    for (const id of ['package-name', 'package-version']) $(id).readOnly = raw;
    $('unified-code-notice').hidden = !raw;
    const source = $(setup ? 'source-root' : 'paf-folder').value.trim();
    zone.classList.toggle('awaiting-folder', !source);
    const build = $('output-build-button');
    build.toggleAttribute('data-needs-folder', !source);
    if (source) build.removeAttribute('title');
    else build.title = 'Select app folder first';
    $('unified-source-path').textContent = source || 'Drop a folder or click Choose Folder';
    $('unified-source-path').title = source;
    const outputs = [];
    if (setup) outputs.push($('output-path').value.trim() || 'Choose the Windows installer destination');
    if (paf) outputs.push($('paf-output').value.trim() || 'Choose the PortableApps destination');
    const list = $('unified-output-paths');
    list.replaceChildren(...outputs.map((item) => {
      const row = document.createElement('li');
      row.textContent = item;
      row.title = item;
      return row;
    }));
  }

  function showCandidates(candidates, chosen, text) {
    const select = $('unified-executable');
    select.replaceChildren();
    if (candidates.length) {
      select.add(new Option('Choose an executable', ''));
      for (const candidate of candidates) {
        const arch = candidate.architecture !== 'unknown' ? ' · ' + candidate.architecture : '';
        select.add(new Option(candidate.relativePath + arch, candidate.relativePath));
      }
      select.add(new Option('No executable (data files only)', '__none__'));
      select.value = chosen || '';
    }
    select.closest('label').hidden = !candidates.length;
    $('unified-source-status').textContent = text;
  }

  function showOutcome(status, message, output = '') {
    const block = $('unified-build-outcome');
    block.hidden = false;
    block.dataset.status = status;
    $('unified-build-message').textContent = message;
    const last = $('unified-last-success');
    if (status === 'success') {
      last.textContent = 'Last successful result: ' + message;
      last.dataset.output = output;
    }
    last.hidden = status === 'success' || !last.textContent;
    $('unified-retry').hidden = status !== 'failed';
    $('unified-log').hidden = status === 'building';
    const open = $('unified-open-output');
    const path = output || (status === 'failed' ? last.dataset.output : '');
    open.textContent = output ? 'Open Output Folder' : 'Open Last Output';
    open.dataset.output = path || '';
    open.hidden = !path;
  }

  window.AppWrapUnified = { mount, reveal, sync, showCandidates, showOutcome, within, ready, resetSource, capabilities, metadataOverrides, restoreMetadataOverrides, validationFeedback, get mounted() { return mounted; } };
})();
