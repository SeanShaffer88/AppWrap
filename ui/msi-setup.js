'use strict';

(() => {
  const { invoke, Channel } = globalThis.__TAURI__?.core || {};
  const get = (id) => document.getElementById(id);
  const heading = get('setup-heading');
  const status = get('setup-status');
  const note = get('setup-note');
  const install = get('setup-install');
  const cancel = get('setup-cancel');
  const progress = get('setup-progress');
  const native = get('setup-native');
  const mount = get('setup-ribbon');
  const reducedMotion = globalThis.matchMedia?.('(prefers-reduced-motion: reduce)');
  const forcedColors = globalThis.matchMedia?.('(forced-colors: active)');
  let phase = 'checking';
  let last = 0;
  let displayed = 0;
  let animation = null;
  let remove = false;

  function paint(value) {
    displayed = value;
    native.value = value;
    let meter = native;
    try {
      if (!mount.firstElementChild) mount.innerHTML = AppWrapRibbon.markup('setup-meter', {
        percent: value, direction: remove ? 'unwrap' : 'wrap',
        label: remove ? 'Removal progress' : 'Installation progress',
      });
      AppWrapRibbon.paint(mount.firstElementChild, value);
      meter = mount.firstElementChild.querySelector('progress');
      mount.hidden = false;
      native.hidden = true;
    } catch {
      mount.hidden = true;
      native.hidden = false;
    }
    // Only the decorative ribbon unwinds. Native progress always advances.
    const caption = !remove ? value + '% complete'
      : mount.hidden || forcedColors?.matches ? value + '% removed' : (100 - value) + '% remaining';
    get('setup-percent').textContent = caption;
    meter.setAttribute('aria-valuetext', caption);
  }

  function stopAnimation() {
    if (animation) globalThis.cancelAnimationFrame?.(animation.frame);
    animation = null;
  }

  function showProgress() {
    if (reducedMotion?.matches || typeof globalThis.requestAnimationFrame !== 'function') {
      stopAnimation();
      paint(last);
      return;
    }
    // New reports retarget this one short animation without extending its deadline.
    if (animation || displayed === last) return;
    const tween = { from: displayed, start: performance.now() };
    animation = tween;
    function tick(now) {
      if (animation !== tween || phase !== 'running') return;
      const fraction = Math.min(1, Math.max(0, now - tween.start) / 160);
      const next = tween.from + Math.floor((last - tween.from) * fraction);
      if (next !== displayed) paint(next);
      if (displayed === last) animation = null;
      else tween.frame = requestAnimationFrame(tick);
    }
    tween.frame = requestAnimationFrame(tick);
  }

  reducedMotion?.addEventListener('change', () => {
    if (phase === 'running') showProgress();
  });
  forcedColors?.addEventListener('change', () => {
    if (!progress.hidden) paint(displayed);
  });

  function setNote(text) {
    note.textContent = text || '';
    note.hidden = !text;
  }

  function finish(code, detail) {
    stopAnimation();
    phase = 'finished';
    const success = [0, 3010, 1641].includes(code);
    install.hidden = true;
    cancel.textContent = 'Close';
    cancel.disabled = false;
    get('setup-choices').hidden = true;
    progress.hidden = !success;
    if (success) {
      heading.textContent = remove ? 'AppWrap Studio removed' : 'AppWrap Studio installed';
      status.textContent = remove ? 'Your projects and preferences were kept.' : 'Open AppWrap Studio from the Start menu.';
      if (code === 3010) status.textContent = 'Restart Windows to finish.';
      if (code === 1641) status.textContent = 'Windows Installer started a restart.';
      paint(100);
    } else if (code === 1602) {
      heading.textContent = remove ? 'Removal cancelled' : 'Setup cancelled';
      status.textContent = 'Windows Installer did not complete the requested change.';
    } else {
      heading.textContent = remove ? 'Removal failed' : 'Setup failed';
      const reason = {
        1603: 'Close AppWrap and check for a previous EXE installation.',
        1618: 'Another installation is running. Wait for it to finish.',
        1638: 'Check Installed apps for a different version.',
      }[code] || 'Use the verified AppWrap MSI for diagnostics.';
      status.textContent = Number.isSafeInteger(code) ? 'Windows Installer ' + code + '. ' + reason : reason;
    }
    setNote(detail);
    cancel.focus();
  }

  install.addEventListener('click', async (event) => {
    if (!event.isTrusted || phase !== 'ready') return;
    phase = 'running';
    install.disabled = true;
    get('setup-choices').hidden = true;
    heading.textContent = remove ? 'Removing AppWrap Studio' : 'Installing AppWrap Studio';
    status.textContent = 'Verifying the package and starting Windows Installer…';
    progress.hidden = false;
    paint(0);
    try {
      const onProgress = new Channel();
      onProgress.onmessage = (value) => {
        if (phase !== 'running' || !Number.isSafeInteger(value) || value < last || value > 99) return;
        last = value;
        status.textContent = 'Windows Installer is applying changes.';
        showProgress();
      };
      const result = await invoke('confirm_setup', { desktop: !remove && get('setup-desktop').checked, remove, onProgress });
      finish(result?.code, result?.cleanupWarning);
    } catch (error) {
      finish(null, String(error));
    }
  });

  cancel.addEventListener('click', async (event) => {
    if (!event.isTrusted || phase === 'cancelling') return;
    if (phase !== 'running') {
      try { await invoke('close_setup'); } catch (error) { setNote(String(error)); }
      return;
    }
    phase = 'cancelling';
    stopAnimation();
    cancel.disabled = true;
    status.textContent = 'Cancellation requested. Waiting for Windows Installer…';
    try { await invoke('cancel_setup'); }
    catch (error) {
      if (phase !== 'cancelling') return;
      phase = 'running';
      showProgress();
      cancel.disabled = false;
      status.textContent = 'Waiting for Windows Installer…';
      setNote(String(error));
    }
  });

  if (typeof invoke !== 'function' || typeof Channel !== 'function') {
    finish(null, 'Open the original AppWrap Studio Setup executable.');
    cancel.disabled = true;
    return;
  }
  invoke('setup_identity').then(([version, installed]) => {
    if (typeof installed !== 'boolean') throw new Error('Could not determine current installation status.');
    remove = installed;
    get('setup-version').textContent = version + ' · Windows 11 x64 · Current user';
    status.textContent = 'Save your work and close AppWrap before you install. Setup installs Studio for this Windows account only.';
    if (remove) {
      heading.textContent = 'Uninstall AppWrap Studio?';
      status.textContent = 'Remove this version and its shortcuts for your account? Your projects, preferences and recovery data will stay on this PC.';
      get('setup-choices').hidden = true;
      install.textContent = 'Uninstall';
      native.setAttribute('aria-label', 'Removal progress');
    }
    phase = 'ready';
    install.disabled = false;
  }).catch((error) => finish(null, String(error)));
})();
