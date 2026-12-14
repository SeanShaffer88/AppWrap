'use strict';

// Studio project saving and work recovery.
//
// Save writes only when the author asks (Save, Save As, Ctrl+S) and never
// starts a build. The status line says "Saved at …" only after the desktop
// runtime confirms the bytes were written and read back. Between saves the
// latest edits are kept as a recovery draft, apart from the saved project,
// so a crash or power loss costs at most a moment of typing.
(() => {
  const DRAFT_DELAY_MS = 1500;
  // Checkpoint during long, uninterrupted edits that keep resetting the pause.
  const DRAFT_MAX_WAIT_MS = 30000;
  const BROWSER_DRAFT_KEY = 'appwrap.recoveryDraft';
  const PROJECT_FILTER = 'AppWrap project (*.awproj)|*.awproj|TOML package definition (*.toml)|*.toml|JSON package definition (*.json)|*.json';
  const OPEN_FILTER = 'AppWrap projects and package definitions (*.awproj;*.toml;*.json)|*.awproj;*.toml;*.json|All files (*.*)|*.*';
  const BUILD_FIELDS = { sourceRoot: 'source-root', outputPath: 'output-path', runtimeTemplate: 'runtime-template', signingKey: 'signing-key', keyId: 'key-id', hardwareId: 'hardware-id' };

  const project = {
    path: null, kind: null, fingerprint: null, savedAt: null,
    dirty: false, draftAt: null, draftId: newDraftId(), storedDraftId: null,
    revision: 0, saving: false, applying: false,
  };
  let draftTimer = null;
  let pendingSince = 0;
  let writingDraft = null;
  let draftQueued = false;

  const desktop = () => Boolean(globalThis.__TAURI__?.core?.invoke);
  const timeOf = (ms) => new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  const fileName = (path) => String(path || '').split(/[\\/]/).pop();

  function newDraftId() {
    const random = globalThis.crypto?.getRandomValues ? [...crypto.getRandomValues(new Uint8Array(6))].map((byte) => byte.toString(16).padStart(2, '0')).join('') : Math.random().toString(16).slice(2, 14);
    return `untitled-${random}`;
  }

  function statusText() {
    if (project.saving) return 'Saving…';
    if (project.dirty) return project.draftAt ? `Unsaved changes · recovery copy kept at ${timeOf(project.draftAt)}` : 'Unsaved changes';
    if (project.savedAt) return `Saved at ${timeOf(project.savedAt)}`;
    return project.path ? 'No changes since opening' : 'Not saved yet';
  }

  function renderStatus() {
    const node = $('compiler-status');
    if (!node || state.busy) return;
    node.textContent = statusText();
    node.classList.toggle('good', !project.dirty && Boolean(project.savedAt || project.path));
    const title = project.path ? `${fileName(project.path)}${project.dirty ? ' •' : ''}` : (project.dirty ? 'Untitled •' : 'Untitled');
    node.title = project.path || 'This project has not been saved to a file yet.';
    document.title = `${title} — AppWrap`;
  }

  // -- project <-> editor ------------------------------------------------------

  function collect() {
    const build = {};
    for (const [key, id] of Object.entries(BUILD_FIELDS)) build[key] = $(id)?.value.trim() || '';
    return {
      appwrapProject: 1,
      manifest: { format: $('manifest-format').value === 'json' ? 'json' : 'toml', text: $('manifest-editor').value },
      build,
      studio: { fileEdits: window.AppWrapStudio?.fileEdits || {} },
    };
  }

  async function apply(document) {
    project.applying = true;
    try {
      $('manifest-editor').value = document.manifest?.text || '';
      $('manifest-format').value = document.manifest?.format === 'json' ? 'json' : 'toml';
      for (const [key, id] of Object.entries(BUILD_FIELDS)) {
        const value = document.build?.[key];
        if ($(id)) $(id).value = (typeof value === 'string' && value) ? value : (key === 'keyId' ? 'release' : '');
      }
      window.AppWrapStudio?.setFileEdits?.(document.studio?.fileEdits || {});
      setEditorMode('toml');
      syncVisualFromEditor();
      updatePreview();
    } finally { project.applying = false; }
    await validateManifest(true).catch(() => {});
  }

  function adopt({ path, kind, fingerprint, savedAt = null }) {
    project.path = path; project.kind = kind; project.fingerprint = fingerprint;
    project.savedAt = savedAt; project.dirty = false; project.draftAt = null;
    project.revision += 1;
    pendingSince = 0;
    clearTimeout(draftTimer);
    renderStatus();
  }

  // -- dirty tracking and drafts -----------------------------------------------

  function markDirty() {
    if (project.applying) return;
    project.dirty = true;
    project.revision += 1;
    project.draftAt = null;
    renderStatus();
    clearTimeout(draftTimer);
    pendingSince ||= Date.now();
    if (Date.now() - pendingSince >= DRAFT_MAX_WAIT_MS) { void writeDraft(); return; }
    draftTimer = setTimeout(() => { void writeDraft(); }, DRAFT_DELAY_MS);
  }

  function writeDraft() {
    if (!project.dirty || project.saving) return;
    if (writingDraft) { draftQueued = true; return writingDraft; }
    clearTimeout(draftTimer);
    pendingSince = 0;
    const revision = project.revision;
    const draft = {
      schema: 1, draftId: project.draftId, projectPath: project.path, kind: project.kind,
      base: project.fingerprint, updatedAtMs: 0, project: clone(collect()),
    };
    const persist = async () => {
      try {
        let stored = draft;
        if (desktop()) stored = await invoke('studio_write_draft', { draft });
        else {
          draft.updatedAtMs = Date.now();
          localStorage.setItem(BROWSER_DRAFT_KEY, JSON.stringify(draft));
        }
        if (project.draftId === draft.draftId) {
          project.storedDraftId = stored.draftId;
          if (project.revision === revision) project.draftAt = stored.updatedAtMs;
        }
      } catch (error) {
        // Never interrupt typing for this; the next edit retries.
        console.warn('Recovery copy not written:', errorMessage(error));
      }
      renderStatus();
    };
    writingDraft = persist().finally(() => {
      writingDraft = null;
      if (draftQueued) { draftQueued = false; void writeDraft(); }
    });
    return writingDraft;
  }

  function clearBrowserDraft() { try { localStorage.removeItem(BROWSER_DRAFT_KEY); } catch { /* storage unavailable */ } }

  // -- save ------------------------------------------------------------------------

  function describeFailure(error) {
    const message = errorMessage(error);
    if (error && typeof error === 'object' && 'previousIntact' in error) {
      const intact = error.previousIntact ? ' The previously saved file is unchanged.' : '';
      return `Not saved: ${message}.${intact} Your edits are still open here.`;
    }
    return `Not saved: ${message}`;
  }

  async function save() {
    if (!desktop()) { downloadCopy(); return false; }
    if (!project.path) return saveAs();
    return writeProject(project.path, project.kind || 'project', project.fingerprint);
  }

  async function saveAs() {
    if (!desktop()) { downloadCopy(); return false; }
    const suggested = `${($('package-id')?.value.trim() || 'package').replace(/[^a-z0-9.-]+/gi, '-')}.awproj`;
    const draftId = project.draftId;
    const path = await invoke('choose_save_file', { filter: PROJECT_FILTER, defaultName: project.path ? fileName(project.path) : suggested });
    if (!path || project.draftId !== draftId) return false;
    const extension = path.toLowerCase().split('.').pop();
    let kind = 'project';
    if (extension === 'toml' || extension === 'json') {
      if ($('manifest-format').value !== extension) {
        toast(`Not saved: the package definition is ${$('manifest-format').value.toUpperCase()}, so it cannot be saved as a .${extension} file. Choose .awproj or switch the format first.`, true);
        return false;
      }
      kind = 'manifest';
    }
    // Selecting a path grants no overwrite permission.
    return writeProject(path, kind, null);
  }

  async function writeProject(path, kind, expected) {
    if (project.saving) return false;
    clearTimeout(draftTimer);
    const snapshot = clone(collect());
    const revision = project.revision;
    const draftId = project.draftId;
    project.saving = true; renderStatus();
    try {
      // A late autosave from before Save cannot recreate a stale draft.
      await writingDraft;
      const receipt = await invoke('studio_save_project', { path, kind, project: snapshot, expected });
      if (project.draftId !== draftId) return false;
      if (project.storedDraftId) {
        await invoke('studio_discard_draft', { draftId: project.storedDraftId }).catch(() => {});
      }
      if (project.draftId !== draftId) return false;
      const changedDuringSave = project.revision !== revision;
      adopt({ path: receipt.path, kind: receipt.kind, fingerprint: receipt.fingerprint, savedAt: receipt.savedAtMs });
      project.draftId = newDraftId();
      project.storedDraftId = null;
      project.dirty = changedDuringSave;
      for (const warning of receipt.warnings || []) toast(warning, true);
      if (!receipt.warnings?.length) {
        toast(changedDuringSave ? 'Earlier edits saved. New changes are not saved yet.' : `Saved ${fileName(receipt.path)} and checked it on disk.`);
      }
      return !changedDuringSave;
    } catch (error) {
      if (project.draftId !== draftId) return false;
      if (error?.kind === 'conflict') return resolveConflict(path, kind, error);
      if (error?.kind === 'publication_conflict') return resolvePublicationConflict(error, draftId);
      toast(describeFailure(error), true);
      return false;
    } finally {
      project.saving = false;
      renderStatus();
      if (project.dirty) void writeDraft();
    }
  }

  function resolvePublicationConflict(error, draftId) {
    return new Promise((resolve) => {
      choose('Check the project file', `${errorMessage(error)}. Your edits are still open. Compare the files before you save to the same path again.`, [
        ['cancel', 'Keep editing', 'secondary'],
        ['copy', 'Save as a copy', 'primary'],
      ], async (choice) => {
        if (project.draftId !== draftId) { resolve(false); return; }
        if (choice === 'copy') resolve(await saveAs());
        else { void writeDraft(); resolve(false); }
      });
    });
  }

  function resolveConflict(path, kind, error) {
    const draftId = project.draftId;
    return new Promise((resolve) => {
      choose('The project file changed', `${fileName(path)} changed, appeared, or moved before Save completed. Your edits are still open, and the file on disk has not been touched.`, [
        ['cancel', 'Cancel', 'secondary'],
        ['copy', 'Save as a copy…', 'secondary'],
        ['overwrite', error.current ? 'Overwrite the file' : 'Save to the old path', 'primary danger'],
      ], async (choice) => {
        if (project.draftId !== draftId) { resolve(false); return; }
        if (choice === 'overwrite') resolve(await writeProject(path, kind, error.current));
        else if (choice === 'copy') resolve(await saveAs());
        else { void writeDraft(); resolve(false); }
      });
    });
  }

  function downloadCopy() {
    const format = $('manifest-format').value === 'json' ? 'json' : 'toml';
    const base = ($('package-id')?.value.trim().replace(/[^a-z0-9.-]+/gi, '-') || 'package');
    const blob = new Blob([$('manifest-editor').value], { type: format === 'json' ? 'application/json' : 'text/plain;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url; anchor.download = `${base}.${format}`; anchor.click();
    URL.revokeObjectURL(url);
    toast('Downloaded a copy. The browser preview cannot confirm where it was saved; use the AppWrap desktop app to save a project.');
  }

  // -- open ------------------------------------------------------------------------

  async function confirmDiscardEdits() {
    if (!project.dirty) return true;
    return new Promise((resolve) => choose('Unsaved changes', 'This project has edits that are not saved to a file. They are kept as a recovery copy, but opening another project replaces them in this window.', [
      ['cancel', 'Cancel', 'secondary'], ['save', 'Save first', 'secondary'], ['continue', 'Continue without saving', 'primary'],
    ], async (choice) => {
      if (choice === 'save') resolve(await save());
      else resolve(choice === 'continue');
    }));
  }

  async function open() {
    if (!desktop()) { $('manifest-file').click(); return; }
    if (project.saving || !await confirmDiscardEdits()) return;
    const path = await invoke('choose_file', { filter: OPEN_FILTER });
    if (path) await openPath(path);
  }

  async function openPath(path) {
    if (project.saving) return false;
    try {
      const opened = await invoke('studio_open_project', { path });
      await apply(opened.project);
      project.draftId = newDraftId();
      project.storedDraftId = null;
      adopt({ path: opened.path, kind: opened.kind, fingerprint: opened.fingerprint });
      toast(`Opened ${fileName(opened.path)}.`);
      return true;
    } catch (error) { toast(`Could not open ${fileName(path)}: ${errorMessage(error)}`, true); return false; }
  }

  // Called when a manifest is loaded without a known file path (browser
  // preview) or a new definition replaces the editor.
  function startUnnamed() {
    project.draftId = newDraftId();
    project.storedDraftId = null;
    adopt({ path: null, kind: null, fingerprint: null });
  }

  // -- launch recovery ---------------------------------------------------------

  async function recoveryStatus() {
    if (desktop()) return invoke('studio_recovery_status');
    try {
      const draft = JSON.parse(localStorage.getItem(BROWSER_DRAFT_KEY) || 'null');
      return { drafts: draft ? [{ draft, state: 'unnamed', saved: null }] : [], unreadableDrafts: [], interruptedBuilds: [] };
    } catch { return { drafts: [], unreadableDrafts: [], interruptedBuilds: [] }; }
  }

  const STATE_TEXT = {
    unnamed: 'Never saved to a file.',
    newer_than_saved: 'Newer than the saved file.',
    saved_changed_since: 'The saved file was changed after these edits began. Reopening the draft will not overwrite it; save it as a copy or compare first.',
    saved_missing: 'The saved file is missing or its drive is disconnected.',
  };

  async function checkRecovery() {
    let status;
    try { status = await recoveryStatus(); } catch (error) { console.warn('Recovery check failed:', errorMessage(error)); return; }
    for (const build of status.interruptedBuilds || []) reportInterruptedBuild(build);
    for (const id of status.unreadableDrafts || []) {
      toast('AppWrap could not read a recovery copy. It did not remove the copy.', true);
      void id;
    }
    const candidate = status.drafts?.[0];
    if (!candidate) return;
    await whenModalFree();
    const draft = candidate.draft;
    const where = draft.projectPath ? fileName(draft.projectPath) : 'an unsaved project';
    const more = status.drafts.length > 1 ? ` ${status.drafts.length - 1} older recovery cop${status.drafts.length === 2 ? 'y is' : 'ies are'} also kept.` : '';
    const options = [['later', 'Not now', 'secondary'], ['discard', 'Discard', 'secondary'], ['copy', 'Save as a copy…', 'secondary']];
    if (candidate.state !== 'saved_changed_since') options.push(['reopen', 'Reopen these edits', 'primary']);
    choose('Recover unsaved work', `AppWrap kept your edits to ${where} from ${new Date(draft.updatedAtMs).toLocaleString()}. ${STATE_TEXT[candidate.state] || ''}${more}`, options, async (choice) => {
      if (choice === 'later') return;
      if (choice === 'discard') { await discardDraft(draft); toast('Recovery copy discarded.'); return; }
      await apply(draft.project);
      if (choice === 'reopen' && draft.projectPath && candidate.state === 'newer_than_saved') {
        adopt({ path: draft.projectPath, kind: draft.kind || 'project', fingerprint: draft.base });
      } else {
        adopt({ path: null, kind: null, fingerprint: null });
      }
      // Use a new recovery identity, even when reopening another editor's
      // draft. Keep that original until we finish saving our new copy.
      project.draftId = newDraftId();
      project.storedDraftId = null;
      markDirty();
      if (choice === 'copy') { await saveAs(); }
      else toast('Recovered edits are open. Save to keep them in the project file.');
    });
  }

  async function discardDraft(draft) {
    if (desktop()) await invoke('studio_discard_draft', { draftId: draft.draftId }).catch((error) => toast(errorMessage(error), true));
    else clearBrowserDraft();
  }

  function reportInterruptedBuild(build) {
    const output = fileName(build.journal.output);
    const parts = [`A build of ${output} last reported "${build.journal.phase}". Its result is unknown.`];
    for (const note of build.needsAttention || []) parts.push(note);
    const log = $('log-output');
    if (log) log.textContent += `[recovery] ${parts.join(' ')}\n`;
    toast(parts.join(' '), true);
  }

  function whenModalFree() {
    const root = $('modal-root');
    if (!root || !root.innerHTML.trim()) return Promise.resolve();
    return new Promise((resolve) => {
      const observer = new MutationObserver(() => { if (!root.innerHTML.trim()) { observer.disconnect(); resolve(); } });
      observer.observe(root, { childList: true });
    });
  }

  // -- small accessible choice dialog -------------------------------------

  function choose(title, message, options, onChoice) {
    const root = $('modal-root');
    const previous = document.activeElement;
    root.innerHTML = `<div class="modal-backdrop"><section class="modal" role="alertdialog" aria-modal="true" aria-labelledby="choice-title" aria-describedby="choice-description"><h2 id="choice-title">${escapeHtml(title)}</h2><p id="choice-description">${escapeHtml(message)}</p><div class="modal-actions">${options.map(([value, label, kind]) => `<button class="button ${escapeHtml(kind)}" type="button" data-choice="${escapeHtml(value)}">${escapeHtml(label)}</button>`).join('')}</div></section></div>`;
    let settled = false;
    const finish = (value) => {
      if (settled) return;
      settled = true;
      root.innerHTML = ''; root.removeEventListener('keydown', onKey);
      previous?.focus?.();
      void onChoice(value);
    };
    const onKey = (event) => {
      if (event.key === 'Escape') { event.preventDefault(); finish(options[0][0]); return; }
      trapFocus(event);
    };
    root.querySelectorAll('[data-choice]').forEach((button) => button.addEventListener('click', () => finish(button.dataset.choice)));
    root.addEventListener('keydown', onKey);
    root.querySelector('[data-choice]')?.focus();
  }

  // -- wiring ------------------------------------------------------------------

  function init() {
    $('toolbar-save')?.addEventListener('click', () => { void save(); });
    $('menu-file-save')?.addEventListener('click', () => { void save(); });
    $('menu-file-save-as')?.addEventListener('click', () => { void saveAs(); });
    $('toolbar-open')?.addEventListener('click', () => { void open(); });
    // Capture phase so Save works inside every editor and field, and so no
    // editor-level shortcut can turn Ctrl+S into a build.
    document.addEventListener('keydown', (event) => {
      if (!(event.ctrlKey || event.metaKey) || event.altKey || event.key.toLowerCase() !== 's') return;
      event.preventDefault();
      event.stopPropagation();
      if (state.busy) { toast('Wait for the current task to finish, then save.'); return; }
      void (event.shiftKey ? saveAs() : save());
    }, true);
    window.addEventListener('beforeunload', (event) => {
      if (!project.dirty) return;
      void writeDraft();
      event.preventDefault();
      event.returnValue = '';
    });
    renderStatus();
  }

  window.AppWrapProject = {
    init, save, saveAs, open, openPath, markDirty, startUnnamed, checkRecovery, renderStatus, statusText,
    get state() { return { ...project }; },
  };
  init();
})();
