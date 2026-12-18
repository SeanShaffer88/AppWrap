(() => {
  const { invoke, Channel } = globalThis.__TAURI__?.core || {};
  if (!invoke) return;

  const heading = document.getElementById('remove-heading');
  const location = document.getElementById('target-location');
  const status = document.getElementById('remove-status');
  const close = document.getElementById('close-uninstaller');
  const confirm = document.getElementById('confirm-uninstall');
  const error = document.getElementById('remove-error');
  const note = document.getElementById('remove-note');
  const progressSlot = document.getElementById('removal-progress-slot');
  const native = document.getElementById('removal-progress');
  const mount = document.getElementById('removal-ribbon-mount');
  const ribbon = globalThis.AppWrapRibbon;

  let phase = 'checking';
  let lastFiles = null;
  let finalizing = false;

  function showProgress(percent, description) {
    progressSlot.hidden = false;
    if (percent !== null && ribbon) {
      try {
        if (mount.hidden) {
          mount.innerHTML = ribbon.markup('removal-ribbon', {
            direction: 'unwrap', percent, label: 'Removal progress',
          });
        }
        const element = document.getElementById('removal-ribbon');
        ribbon.paint(element, percent);
        element.querySelector('progress').setAttribute('aria-valuetext', description);
        mount.hidden = false;
        native.hidden = true;
        return;
      } catch {
        // A missing renderer must not obscure the native removal result.
      }
    }
    mount.hidden = true;
    native.hidden = false;
    native.setAttribute('aria-valuetext', description);
    if (percent === null) native.removeAttribute('value');
    else native.value = percent;
  }

  function observeProgress(event) {
    if (phase !== 'running' || finalizing || !event) return;
    const { type, removed, total } = event;
    if (type !== 'files' && type !== 'finalizing') return;
    if (!Number.isSafeInteger(removed) || !Number.isSafeInteger(total) || removed < 0 || total < removed) return;
    if (lastFiles && (total !== lastFiles.total || removed < lastFiles.removed)) return;
    if (lastFiles && type === 'files' && removed === lastFiles.removed) return;
    lastFiles = { removed, total };
    finalizing = type === 'finalizing';
    const count = 'Removed ' + removed + ' of ' + total + ' files.';
    status.textContent = finalizing ? count + ' Finishing removal.' : count;
    // The file count controls this part of the ribbon. Keep the end open
    // until the removal result also confirms the final steps succeeded.
    const percent = total === 0 ? 0 : Math.min(98, Math.floor((100 * removed) / total));
    showProgress(percent, status.textContent);
  }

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
    status.textContent = 'Preparing removal. Do not close this window.';
    showProgress(null, status.textContent);
    try {
      if (typeof Channel !== 'function') {
        throw 'The uninstall window is not available. Remove the application from Windows Settings.';
      }
      const onProgress = new Channel();
      onProgress.onmessage = observeProgress;
      const result = await invoke('confirm_uninstall', { onProgress });
      const count = result?.removed_files;
      if (result?.is_dry_run !== false || !Number.isSafeInteger(count) || count < 0) {
        throw 'AppWrap could not confirm the removal result. Read the AppWrap log for details.';
      }
      status.textContent = count === 1 ? 'Uninstall complete. Removed 1 file.' : 'Uninstall complete. Removed ' + count + ' files.';
      phase = 'done';
      showProgress(100, status.textContent);
      const warnings = Array.isArray(result.cleanup_warnings)
        ? result.cleanup_warnings.filter((value) => typeof value === 'string' && value.trim())
        : [];
      if (warnings.length) {
        note.hidden = false;
        note.textContent = warnings.join('\n');
      }
    } catch (message) {
      phase = 'failed';
      progressSlot.hidden = true;
      status.textContent = 'Removal did not finish.';
      showError(message);
    } finally {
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
