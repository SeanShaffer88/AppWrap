(() => {
  const invoke = globalThis.__TAURI__?.core?.invoke;
  if (!invoke) return;

  const heading = document.getElementById('remove-heading');
  const location = document.getElementById('target-location');
  const status = document.getElementById('remove-status');
  const close = document.getElementById('close-uninstaller');
  const confirm = document.getElementById('confirm-uninstall');
  const error = document.getElementById('remove-error');
  const progressSlot = document.getElementById('removal-progress-slot');

  // When the runtime exposes exact owned-file counts, connect the reversed
  // ribbon here. No timer, estimate, or percentage belongs in this window.
  const setWorking = (working) => { progressSlot.hidden = !working; };
  let phase = 'checking';

  const showError = (message) => {
    error.textContent = typeof message === 'string' ? message : 'Could not complete this action.';
    error.hidden = false;
  };

  close.addEventListener('click', async () => {
    if (phase === 'running') return;
    try { await invoke('close_uninstall_window'); }
    catch (message) { showError(message); }
  });

  confirm.addEventListener('click', async (event) => {
    if (!event.isTrusted || phase !== 'ready') return;
    phase = 'running';
    confirm.disabled = true;
    close.disabled = true;
    status.textContent = 'Removing the application. Do not close this window.';
    setWorking(true);
    try {
      const result = await invoke('confirm_uninstall');
      const count = result.removed_files;
      if (result.is_dry_run || !Number.isSafeInteger(count) || count < 0) {
        throw 'AppWrap could not confirm the removal result. Read the AppWrap log for details.';
      }
      status.textContent = count === 1 ? 'Uninstall complete. Removed 1 file.' : 'Uninstall complete. Removed ' + count + ' files.';
      phase = 'done';
    } catch (message) {
      phase = 'failed';
      status.textContent = 'Removal did not finish.';
      showError(message);
    } finally {
      setWorking(false);
      confirm.hidden = true;
      close.textContent = 'Close';
      close.disabled = false;
      close.focus();
    }
  });

  void invoke('uninstall_window_target').then((target) => {
    heading.textContent = 'Uninstall ' + target.name;
    location.textContent = target.installRoot;
    status.textContent = 'Version ' + target.version + '. Select Uninstall to remove this application.';
    phase = 'ready';
    confirm.disabled = false;
  }).catch((message) => {
    phase = 'failed';
    status.textContent = 'Could not check the installed application.';
    showError(message);
  });
})();
