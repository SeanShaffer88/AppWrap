'use strict';

// The Expert canvas is a projection of the shared editors and build events.
// It never invokes a native command, reads payloads, or starts a timer.
function createExpertWorkspace({ studio, phaseOrder, phaseLabels, activate, check, selectFile, closeOverlays }) {
  const icons = {
    project: 'M3 7l9-5 9 5v10l-9 5-9-5zM3 7l9 5 9-5M12 12v10M8 5l9 5',
    manifest: 'M5 2h10l5 5v15H5zM14 2v6h6M8 12h7M8 16h5',
    check: 'M3 5l9-3 9 3v7c0 5-5 8-9 10-4-2-9-5-9-10zM8 12l3 3 5-6',
    assets: 'M2 19V5h7l3 3h9v4M2 19h17l3-8H5z',
    pipeline: 'M3 3h6v6H3zM15 3h6v6h-6zM15 15h6v6h-6zM9 6h6M6 9v9h9',
    rehearsal: 'M3 4h18v14H3zM8 21h8M12 18v3M10 8l5 3-5 3z',
    portable: 'M7 8h10v14H7zM9 8V2h6v6M10 17h4',
    build: 'M3 6h8m5 0h5M3 17h4m5 0h9M11 3h5v6h-5zM7 14h5v6H7z',
    receipt: 'M5 22V2h14v20l-4-3-3 3-3-3zM8 7h8m-8 5h5',
    prev: 'M15 5l-7 7 7 7', next: 'M9 5l7 7-7 7',
    left: 'M2 4h20v16H2zM9 4v16', right: 'M2 4h20v16H2zM15 4v16', bottom: 'M2 4h20v16H2zM2 14h20',
  };
  function addIcon(button) {
    const icon = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    icon.setAttribute('class', 'ide-icon');
    icon.setAttribute('viewBox', '0 0 24 24');
    icon.setAttribute('aria-hidden', 'true');
    icon.setAttribute('fill', 'none');
    icon.setAttribute('stroke', 'currentColor');
    icon.setAttribute('stroke-width', '1.8');
    icon.setAttribute('stroke-linejoin', 'round');
    icon.setAttribute('stroke-linecap', 'round');
    const path = document.createElementNS(icon.namespaceURI, 'path');
    path.setAttribute('d', icons[button.dataset.icon]);
    icon.append(path);
    button.prepend(icon);
  }
  const view = $('ide-view');
  view.querySelectorAll('[data-icon]').forEach(addIcon);
  view.addEventListener('click', (event) => {
    const button = event.target.closest('[data-ide-open], [data-focus], [data-ide-action]');
    if (!button) return;
    if (button.dataset.ideAction === 'check') { check(); return; }
    closeOverlays();
    if (button.dataset.ideOpen) activate(button.dataset.ideOpen, true);
    if (button.dataset.source) selectFile(button.dataset.source);
    const id = button.dataset.focus;
    if (!id) return;
    if (id === 'manifest-editor') setEditorMode('toml');
    const field = $(id);
    const details = field?.closest('details');
    if (details) details.open = true;
    field?.focus();
  });
  function label(id, text) {
    const node = $(id);
    if (node.textContent !== text) node.textContent = text;
    node.title = text;
  }
  let treeKey;
  function renderTree(files, scanned) {
    const paths = files.slice(0, 3).map((file) => file.source || file.destination).filter(Boolean);
    const key = JSON.stringify([paths, scanned, files.length]);
    if (treeKey === key) return;
    treeKey = key;
    const rows = paths.map((path) => {
      const button = document.createElement('button');
      button.type = 'button';
      button.dataset.icon = 'manifest';
      button.dataset.ideOpen = scanned ? 'assets' : 'manifest';
      if (scanned) button.dataset.source = path;
      else button.dataset.focus = 'manifest-editor';
      button.title = (scanned ? 'Scanned: ' : 'Declared: ') + path;
      const text = document.createElement('span');
      text.textContent = path.split(/[\\/]/).at(-1);
      button.append(text);
      addIcon(button);
      return button;
    });
    $('ide-tree-files').replaceChildren(...rows);
  }

  let screen = 0;
  function renderSample() {
    const manifest = state.manifest;
    const portable = studio.portableMode === 'paf';
    const name = $('package-name').value.trim() || manifest?.package?.name || 'Your app';
    const publisher = $('package-publisher').value.trim() || 'Publisher not set';
    const steps = portable ? [
      ['Welcome', name + ' Portable'],
      ['Choose a folder', 'Select a portable destination.'],
      ['Installing', 'Copying the portable files…'],
      ['Finish', 'Portable installation complete.'],
    ] : [
      ['Install ' + name, publisher],
      ['Choose components', manifest?.components ? plural(manifest.components.length, 'declared component') : 'Based on the package definition'],
      ['Installation location', manifest?.install?.default_scope === 'per_machine' ? 'All users' : 'Current user'],
      ['Ready to install', manifest?.files ? plural(manifest.files.length, 'declared file') : 'Review the package first.'],
      ['Installing ' + name, 'Verifying the archive…'],
      ['Finish', name + ' installation complete.'],
    ];
    screen = Math.min(screen, steps.length - 1);
    label('ide-preview-name', name + (portable ? ' Portable' : ' Setup'));
    label('ide-preview-heading', steps[screen][0]);
    label('ide-preview-detail', steps[screen][1]);
    label('ide-preview-step', 'Step ' + (screen + 1) + ' of ' + steps.length);
    $('ide-preview-progress').hidden = screen !== steps.length - 2;
    $('ide-prev').disabled = state.busy || screen === 0;
    $('ide-next').disabled = state.busy || screen === steps.length - 1;
  }
  $('ide-prev').addEventListener('click', () => { screen--; renderSample(); });
  $('ide-next').addEventListener('click', () => { screen++; renderSample(); });

  // Equal slots show order, never elapsed time. Only actual stage events mark a lane.
  const setupLabels = {
    validating: 'Validate', 'reading-inputs': 'Read inputs', 'compressing-archive': 'Compress',
    signing: 'Sign', 'verifying-output': 'Verify output', 'writing-receipt': 'Publish',
  };
  const portableLabels = { validating: 'Validate', review: 'Review outputs', compile: 'Build package', results: 'Check results' };
  const formats = { setup: 'Setup', paf: 'PAF', both: 'Setup + PAF' };
  let timelineMode;
  let current;
  function resetTimeline(mode = studio.portableMode || 'setup') {
    timelineMode = mode;
    current = null;
    const steps = mode === 'setup' ? phaseOrder : Object.keys(portableLabels);
    const labels = mode === 'setup' ? setupLabels : portableLabels;
    const lanes = $('ide-lanes');
    lanes.style.setProperty('--count', String(steps.length));
    lanes.replaceChildren(...steps.map((id, index) => {
      const lane = document.createElement('div');
      lane.className = 'ide-lane';
      lane.dataset.stage = id;
      lane.style.setProperty('--index', String(index));
      const name = document.createElement('span');
      name.textContent = labels[id];
      const track = document.createElement('div');
      track.className = 'ide-track';
      track.append(document.createElement('i'));
      lane.append(name, track);
      lane.title = mode === 'setup' ? phaseLabels[id] : labels[id];
      return lane;
    }));
    label('ide-stage', formats[mode] + ' · Planned sequence');
  }
  function stage(id, message) {
    if (current) {
      current.classList.remove('current');
      current.removeAttribute('aria-current');
      current.classList.add('observed');
    }
    current = [...$('ide-lanes').children].find((lane) => lane.dataset.stage === id);
    if (current) {
      current.classList.add('current');
      current.setAttribute('aria-current', 'step');
    }
    if (message) label('ide-stage', message);
  }
  function refresh() {
    if (studio.mode !== 'expert') return;
    const manifest = state.manifest;
    const mode = studio.portableMode || 'setup';
    const paf = mode === 'paf';
    const format = $('manifest-format').value.toUpperCase();
    const scanned = Boolean(studio.sourceScan?.files);
    const files = studio.sourceScan?.files || manifest?.files || [];
    const signing = $('signing-key').value.trim() ? 'Key selected' : 'Not set';
    label('ide-project-name', $('package-name').value.trim() || 'Untitled package');
    label('ide-manifest-file', 'Manifest · ' + format);
    label('ide-node-format', format);
    label('ide-node-output', formats[mode]);
    label('ide-node-source', paf ? 'PAF folder' : 'Source');
    label('ide-node-files', paf ? ($('paf-folder').value.trim() ? 'Selected' : 'Choose') : files.length ? plural(files.length, 'file') : 'Payload');
    label('ide-node-test', paf ? 'Sandboxie' : 'Rehearse');
    label('ide-node-dry', paf ? 'Optional' : 'Dry run');
    $('ide-node-files').closest('button').dataset.ideOpen = paf ? 'portable' : 'assets';
    $('ide-node-output').closest('button').dataset.ideOpen = paf ? 'portable' : 'build';
    label('ide-target', paf ? 'PAF folder' : manifest?.install ? manifest.install.architectures?.join(', ') || 'Any CPU' : 'Unchecked');
    label('ide-format', formats[mode]);
    label('ide-compression', paf ? 'PAF tools' : manifest?.compression?.algorithm || (manifest?.package ? 'Default' : 'Unchecked'));
    label('ide-signing', paf ? 'Not used' : signing);
    label('ide-build', mode === 'setup' ? 'Build installer' : paf ? 'Build PAF' : 'Build both');
    label('header-build-label', $('ide-build').textContent);
    renderTree(files, scanned);
    renderSample();
    if (timelineMode !== mode) resetTimeline(mode);
  }
  return { refresh, stage, resetTimeline };
}
