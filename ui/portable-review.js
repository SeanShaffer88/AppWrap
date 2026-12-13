'use strict';

(() => {
  const get = (id) => document.getElementById(id);
  if (!get('paf-review')) return;
  let busy = false;
  const chosen = get('paf-folder');
  const earlier = get('paf-previous');
  const status = get('paf-status');
  const results = get('paf-results');
  const choose = get('paf-choose');
  const choosePrevious = get('paf-choose-previous');
  const review = get('paf-review');
  const clearPrevious = get('paf-clear-previous');

  const label = {
    present: 'Present (not opened)',
    missing: 'Not found',
    not_checked: 'Not checked',
    not_declared: 'Not declared',
    unreadable: 'Cannot read the entry',
    linked_path: 'Link skipped',
    unexpected_entry_type: 'Unexpected file or folder type',
    unsupported_declaration: 'Launcher command needs a manual review',
    invalid_project_folder: 'Select an unpacked folder on this computer.',
    missing_appinfo: 'AppInfo is missing. Choose the folder above App.',
    linked_appinfo_path: 'AppWrap skipped linked AppInfo files and folders.',
    unreadable_appinfo: 'AppWrap cannot read AppInfo.',
    appinfo_too_large: 'AppInfo is larger than 128 KiB.',
    unsupported_appinfo_encoding: 'Review a copy of AppInfo saved as UTF-8.',
    invalid_appinfo_line: 'AppInfo contains an invalid line.',
    invalid_appinfo_value: 'AppInfo contains an invalid or very long field.',
    duplicate_appinfo_field: 'AppInfo declares the same field more than once.',
    unknown_format: 'AppInfo does not declare PortableApps.com Format.',
    invalid_or_missing_app_id: 'Check the app ID in AppInfo.',
    missing_name: 'Add an app name in AppInfo.',
    invalid_or_missing_package_version: 'Use four numbers for the package version.',
    additional_launchers_not_reviewed: 'Review the additional launchers separately.',
    launcher_not_confirmed: 'Check the launcher named in AppInfo.',
    app_icon_not_confirmed: 'Check for appicon.ico in App/AppInfo.',
    newer_version: 'Same app ID. The selected folder declares a newer version.',
    same_version: 'Same app ID and package version.',
    older_version: 'Same app ID. The selected folder declares an older version.',
    different_app_ids: 'The app IDs differ. An installer may create a separate copy.',
    app_id_case_changed: 'The app ID uses different uppercase or lowercase letters. Check it before an upgrade.',
    identity_unconfirmed: 'AppWrap could not confirm both app IDs.',
    version_unconfirmed: 'AppWrap could not confirm both package versions.',
  };
  const text = (value, fallback = 'Not confirmed') => typeof value === 'string' && value ? value : fallback;
  const describe = (value) => typeof value === 'string' && Object.hasOwn(label, value) ? label[value] : 'Needs review';

  function updateButtons() {
    choose.disabled = busy;
    choosePrevious.disabled = busy;
    review.disabled = busy || !chosen.value;
    clearPrevious.disabled = busy || !earlier.value;
  }

  function clearResults(message) {
    results.hidden = true;
    get('paf-current-report').replaceChildren();
    get('paf-previous-report').replaceChildren();
    status.textContent = message;
  }

  async function call(command, args) {
    const backend = globalThis.__TAURI__?.core;
    if (!backend) throw new Error('The Windows app is not connected.');
    return backend.invoke(command, args);
  }

  async function browse(field) {
    if (busy) return;
    busy = true;
    updateButtons();
    try {
      const selected = await call('choose_portable_review_directory', {});
      if (!selected) return;
      field.value = selected;
      clearResults('Select Review folders to check the new selection.');
    } catch {
      clearResults('AppWrap could not open the folder picker. Try again.');
    } finally {
      busy = false;
      updateButtons();
    }
  }

  function draw(target, folder) {
    target.replaceChildren();
    const rows = [
      ['App name', text(folder.name)],
      ['App ID', text(folder.app_id)],
      ['Package version', text(folder.package_version)],
      ['Launcher', folder.declared_start ? text(folder.declared_start) + ' · ' + describe(folder.launcher) : describe(folder.launcher)],
      ['App icon file', describe(folder.app_icon)],
      ['Help', describe(folder.help)],
      ['Installer settings', describe(folder.installer_settings)],
      ['Launcher settings', describe(folder.launcher_settings)],
    ];
    if (Array.isArray(folder.findings)) {
      for (const finding of folder.findings) rows.push(['Check', describe(finding)]);
    }
    for (const [name, value] of rows) {
      const row = document.createElement('div');
      const term = document.createElement('dt');
      const definition = document.createElement('dd');
      term.textContent = name;
      definition.textContent = value;
      row.append(term, definition);
      target.append(row);
    }
  }

  async function run() {
    if (busy || !chosen.value) return;
    busy = true;
    updateButtons();
    clearResults('Reviewing the selected folders…');
    try {
      const result = await call('studio_review_portable_folders', { current: chosen.value, previous: earlier.value || null });
      if (result?.schema_version !== 1 || !result.current) throw new Error('No review');
      draw(get('paf-current-report'), result.current);
      get('paf-previous-panel').hidden = !result.previous;
      if (result.previous) draw(get('paf-previous-report'), result.previous);
      results.hidden = false;
      const checks = (result.current.findings?.length || 0) + (result.previous?.findings?.length || 0);
      status.textContent = result.comparison ? describe(result.comparison) + (checks ? ' See the checks below.' : '')
        : checks ? 'Review complete. See the checks below.' : 'Review complete. Nothing was changed.';
    } catch {
      clearResults('AppWrap could not complete the review. Check the folder and try again.');
    } finally {
      busy = false;
      updateButtons();
    }
  }

  choose.addEventListener('click', () => browse(chosen));
  choosePrevious.addEventListener('click', () => browse(earlier));
  clearPrevious.addEventListener('click', () => {
    if (busy) return;
    earlier.value = '';
    clearResults(chosen.value ? 'Review the selected folder without a comparison.' : 'Choose a portable folder to start.');
    updateButtons();
  });
  review.addEventListener('click', run);
  updateButtons();
})();
