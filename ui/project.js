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

  // A project can describe the package. Only the current operator can choose
  // which local compilers to execute and supply the hashes that authorize them.
  function portableProjectData(value) {
    const fields = ['outputMode', 'sourceRoot', 'appIcon', 'pngIcons', 'leftPane',
      'installerIcon', 'output', 'launcherIni', 'installerIni'];
    return Object.fromEntries(fields.filter((key) => typeof value?.[key] === 'string')
      .map((key) => [key, value[key]]));
  }

  function captureBuildInputs() {
    const build = {};
    for (const [key, id] of Object.entries(BUILD_FIELDS)) build[key] = $(id)?.value.trim() || '';
    build.detectWizardIcon = $('detected-wizard-icon')?.checked === true;
    return Object.freeze({
      manifest: Object.freeze({
        format: $('manifest-format').value === 'json' ? 'json' : 'toml',
        text: $('manifest-editor').value,
      }),
      build: Object.freeze(build),
    });
  }

  function collect() {
    const metadataOverrides = window.AppWrapUnified?.metadataOverrides?.() || [];
    return {
      appwrapProject: 1,
      ...captureBuildInputs(),
      studio: {
        fileEdits: window.AppWrapStudio?.fileEdits || {},
        predecessorReceipt: window.AppWrapStudio?.releaseReceipt || null,
        portable: portableProjectData(window.AppWrapStudio?.portableConfiguration),
        ...(metadataOverrides.length ? {metadataOverrides} : {}),
      },
    };
  }

  function apply(document) {
    project.applying = true;
    try {
      window.AppWrapStudio?.resetDerivedProjectState?.();
      $('manifest-editor').value = document.manifest?.text || '';
      $('manifest-format').value = document.manifest?.format === 'json' ? 'json' : 'toml';
      for (const [key, id] of Object.entries(BUILD_FIELDS)) {
        const value = document.build?.[key];
        if ($(id)) $(id).value = (typeof value === 'string' && value) ? value : (key === 'keyId' ? 'release' : '');
      }
      const wizardIcon = $('detected-wizard-icon');
      if (wizardIcon) wizardIcon.checked = document.build?.detectWizardIcon === true;
      window.AppWrapStudio?.setFileEdits?.(document.studio?.fileEdits || {});
      window.AppWrapStudio?.setReleaseReceipt?.(document.studio?.predecessorReceipt);
      window.AppWrapStudio?.setPortableConfiguration?.(portableProjectData(document.studio?.portable));
      window.AppWrapUnified?.restoreMetadataOverrides?.(document.studio?.metadataOverrides);
      setEditorMode('visual');
      syncVisualFromEditor();
      updatePreview();
    } finally { project.applying = false; }
    void validateManifest(true).catch(() => {});
  }

  const RECENT_KEY = 'appwrap.recentProjects.v1';
  function recentProjects() {
    try {
      const rows = JSON.parse(localStorage.getItem(RECENT_KEY) || '[]');
      return Array.isArray(rows) ? rows.filter((item) =>
        typeof item === 'string' && item.length <= 1024 && /^([a-z]:[\\/])/i.test(item) && /\.(awproj|toml|json)$/i.test(item)).slice(0, 5) : [];
    } catch { return []; }
  }
  function renderRecent() {
    const target = $('unified-recent');
    if (!target || typeof target.replaceChildren !== 'function') return;
    const rows = recentProjects();
    target.hidden = !rows.length;
    target.replaceChildren();
    if (!rows.length) return;
    const heading = document.createElement('span');
    heading.className = 'recent-label';
    heading.textContent = 'Recent Projects';
    target.append(heading);
    for (const path of rows) {
      const item = document.createElement('button');
      item.type = 'button'; item.className = 'menu-item'; item.setAttribute('role','menuitem');
      item.textContent = fileName(path); item.title = path;
      item.addEventListener('click', () => { if (!state.busy) void openPath(path); });
      target.append(item);
    }
  }
  function rememberRecent(path) {
    if (typeof path !== 'string' || path.length > 1024 || !/^([a-z]:[\\/])/i.test(path) || !/\.(awproj|toml|json)$/i.test(path)) return;
    try {
      const rows = [path, ...recentProjects().filter(p => p.toLowerCase() !== path.toLowerCase())].slice(0, 5);
      localStorage.setItem(RECENT_KEY, JSON.stringify(rows));
    } catch { /* persistence is optional */ }
    renderRecent();
  }

  function adopt({ path, kind, fingerprint, savedAt = null }) {
    project.path = path; project.kind = kind; project.fingerprint = fingerprint;
    project.savedAt = savedAt; project.dirty = false; project.draftAt = null;
    project.revision += 1;
    pendingSince = 0;
    clearTimeout(draftTimer);
    if (path) rememberRecent(path);
    renderStatus();
  }

  // -- dirty tracking and drafts -----------------------------------------------

  function markDirty() {
    if (project.applying) return;
    window.AppWrapStudio?.onDocumentEdited?.();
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
    if (project.saving) { toast('Wait for the current save to finish before replacing this project.'); return false; }
    if (!project.dirty) return true;
    const revision = project.revision;
    return new Promise((resolve) => choose('Unsaved changes', 'Opening another project replaces the edits in this window. Continue without saving keeps a recovery copy first.', [
      ['cancel', 'Cancel', 'secondary'], ['save', 'Save first', 'secondary'], ['continue', 'Continue without saving', 'primary'],
    ], async (choice) => {
      if (project.revision !== revision || project.saving) return resolve(false);
      if (choice === 'save') return resolve(await save());
      if (choice !== 'continue') return resolve(false);
      // A pending write can describe an older edit. Wait for it, then require
      // confirmation of this exact revision before replacing the open document.
      await writingDraft;
      if (project.revision !== revision || project.saving) return resolve(false);
      if (project.draftAt === null) await writeDraft();
      const kept = project.revision === revision && !project.saving && Number.isFinite(project.draftAt);
      if (!kept) toast('Could not keep the latest recovery copy. Save your edits before continuing.', true);
      resolve(kept);
    }));
  }

  async function open() {
    if (!desktop()) { $('manifest-file').click(); return; }
    if (project.saving || !await confirmDiscardEdits()) return;
    const revision = project.revision;
    const path = await invoke('choose_file', { filter: OPEN_FILTER });
    if (path && revision === project.revision) await openPath(path);
  }

  async function openPath(path) {
    if (project.saving) return false;
    try {
      const revision = project.revision;
      const opened = await invoke('studio_open_project', { path });
      if (project.saving || revision !== project.revision) return false;
      apply(opened.project);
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
    const wizardIcon = $('detected-wizard-icon');
    if (wizardIcon) wizardIcon.checked = true;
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
    showRecovery(candidate, status.drafts.length);
  }

  function showRecovery(candidate, draftCount) {
    const draft = candidate.draft;
    const where = draft.projectPath ? fileName(draft.projectPath) : 'an unsaved project';
    const more = draftCount > 1 ? ` ${draftCount - 1} older recovery cop${draftCount === 2 ? 'y is' : 'ies are'} also kept.` : '';
    const options = [['later', 'Not now', 'secondary'], ['review', 'Review changes', 'secondary'], ['discard', 'Discard', 'secondary'], ['copy', 'Save as a copy…', 'secondary']];
    if (candidate.state !== 'saved_changed_since') options.push(['reopen', 'Reopen these edits', 'primary']);
    choose('Recover unsaved work', `AppWrap kept your edits to ${where} from ${new Date(draft.updatedAtMs).toLocaleString()}. ${STATE_TEXT[candidate.state] || ''}${more}`, options, async (choice) => {
      if (choice === 'later') return;
      if (choice === 'review') { await reviewRecovery(candidate, draftCount); return; }
      if (choice === 'discard') {
        choose('Discard recovery draft?', 'Delete only this retained recovery copy? Saved files and the current editor stay unchanged. This cannot be undone.', [
          ['keep', 'Keep draft', 'primary'], ['discard', 'Discard draft', 'secondary danger'],
        ], async (answer) => {
          if (answer !== 'discard') { showRecovery(candidate, draftCount); return; }
          if (await discardDraft(draft)) toast('Recovery copy discarded.');
        });
        return;
      }
      if (choice === 'copy') { await saveRecoveryCopy(draft); return; }
      if (!await confirmDiscardEdits()) { showRecovery(candidate, draftCount); return; }
      apply(draft.project);
      if (choice === 'reopen' && draft.projectPath && candidate.state === 'newer_than_saved') {
        adopt({ path: draft.projectPath, kind: draft.kind || 'project', fingerprint: draft.base });
      } else {
        adopt({ path: null, kind: null, fingerprint: null });
      }
      // Use a new recovery identity, even when reopening another editor's
      // draft. Saving our copy must never delete that original.
      project.draftId = newDraftId();
      project.storedDraftId = null;
      markDirty();
      toast('Recovered edits are open. Save to keep them in the project file.');
    });
  }

  async function reviewRecovery(candidate, draftCount) {
    const draft = candidate.draft;
    const text = typeof draft.project?.manifest?.text === 'string' ? draft.project.manifest.text : '';
    const fields = draft.project?.build || {};
    const details = [
      ['Project', draft.projectPath ? fileName(draft.projectPath) : 'Never saved to a file'],
      ['Recovery copy', new Date(draft.updatedAtMs).toLocaleString()],
      ['Definition', `${String(draft.project?.manifest?.format || 'unknown').toUpperCase()} · ${text.split(/\r?\n/).length} lines · ${text.length} characters`],
      ['Saved file', STATE_TEXT[candidate.state] || 'Relationship unavailable'],
      ['Source folder', fields.sourceRoot || 'Not configured'],
      ['Output', fields.outputPath || 'Not configured'],
      ['File overrides', String(Object.keys(draft.project?.studio?.fileEdits || {}).length)],
    ];
    let saved = null, unavailable = '';
    if (draft.projectPath && desktop()) {
      try {
        const opened = await invoke('studio_open_project', { path: draft.projectPath });
        saved = opened.project;
        details.push(['Saved snapshot SHA-256', opened.fingerprint.sha256]);
      } catch (error) { unavailable = `The saved file could not be read: ${errorMessage(error)}. Its contents are not inferred.`; }
    } else unavailable = draft.projectPath ? 'The browser preview cannot read the saved project. Its contents are not inferred.' : 'This draft was never saved. There is no saved version to compare.';
    await whenModalFree();
    const root = $('modal-root');
    const previous = document.activeElement;
    let summary;
    try { summary = AppWrapRecoveryDiff.summarize(saved, draft.project); }
    catch (error) {
      choose('Recovery Comparison Unavailable', `${errorMessage(error)}. The draft and saved file were left unchanged.`, [['back', 'Back to Recovery', 'primary']], () => showRecovery(candidate, draftCount), details);
      return;
    }
    const fieldText = (value) => {
      if (value === undefined) return '(not set)';
      const text = typeof value === 'string' ? value : JSON.stringify(value);
      return text.length > 1000 ? `${text.slice(0, 1000)}… [display shortened]` : text;
    };
    const settings = summary.fields.map((field) => `<div class="recovery-setting"><strong>${escapeHtml(`${field.section}.${field.key}`)}</strong><div class="recovery-comparison-columns"><pre>${escapeHtml(saved ? fieldText(field.before) : '(Saved snapshot unavailable)')}</pre><pre>${escapeHtml(fieldText(field.after))}</pre></div></div>`).join('');
    root.innerHTML = `<div class="modal-backdrop"><section class="modal recovery-comparison" role="dialog" aria-modal="true" aria-labelledby="recovery-compare-title"><h2 id="recovery-compare-title">Review Recovery Changes</h2><p>Read-only snapshots. Nothing is applied, saved or removed. ${escapeHtml(unavailable)} ${saved ? `${summary.changedLines} definition lines differ by position${summary.formatChanged ? '; definition format also changed' : ''}. Moved lines are not inferred.` : 'Only the retained draft is available.'}</p><div class="panel"><div class="recovery-comparison-columns"><label>Saved File<textarea id="recovery-saved-text" readonly spellcheck="false" aria-label="Saved definition snapshot"></textarea></label><label>Recovery Draft<textarea id="recovery-draft-text" readonly spellcheck="false" aria-label="Retained draft definition snapshot"></textarea></label></div><p id="recovery-page-status" class="help" role="status"></p><details><summary>Changed Build and Studio Settings (${summary.fields.length})</summary><p class="help">Saved values appear first; draft values second. Long values are shortened for display only.</p>${settings || '<p>No setting differences.</p>'}</details><details><summary>Snapshot Details</summary><dl class="info-rows">${details.map(([key, value]) => `<div><dt>${escapeHtml(key)}</dt><dd>${escapeHtml(String(value))}</dd></div>`).join('')}</dl></details></div><div class="modal-actions"><button id="recovery-lines-previous" class="button secondary" type="button">Previous Lines</button><button id="recovery-lines-next" class="button secondary" type="button">Next Lines</button><button id="recovery-first-change" class="button secondary" type="button">First Changed Line</button><button id="recovery-comparison-back" class="button primary" type="button">Back to Recovery</button></div></section></div>`;
    const owned = root.firstElementChild;
    let line = 0, next = 0;
    const history = [];
    function renderPage() {
      const before = AppWrapRecoveryDiff.page(saved, line), after = AppWrapRecoveryDiff.page(draft.project, line);
      $('recovery-saved-text').value = saved ? before.text : '(Saved snapshot unavailable)';
      $('recovery-draft-text').value = after.text;
      next = Math.min(before.count ? before.next : Infinity, after.count ? after.next : Infinity);
      const total = Math.max(before.total, after.total);
      $('recovery-page-status').textContent = `Starting at line ${line + 1}. Saved: ${before.total} lines; draft: ${after.total} lines. Up to 80 lines per view.${before.clippedLine || after.clippedLine ? ' A long line is clipped in this view; original text is unchanged.' : ''}`;
      $('recovery-lines-previous').disabled = !history.length;
      $('recovery-lines-next').disabled = !Number.isFinite(next) || next >= total;
      $('recovery-first-change').disabled = !summary.firstChangedLine;
    }
    const close = () => {
      root.removeEventListener('keydown', onKey);
      if (root.firstElementChild === owned) { root.innerHTML = ''; previous?.focus?.(); showRecovery(candidate, draftCount); }
    };
    const onKey = (event) => { if (event.key === 'Escape') { event.preventDefault(); close(); } else trapFocus(event); };
    root.addEventListener('keydown', onKey);
    $('recovery-comparison-back').onclick = close;
    $('recovery-lines-next').onclick = () => { history.push(line); line = next; renderPage(); };
    $('recovery-lines-previous').onclick = () => { line = history.pop() ?? 0; renderPage(); };
    $('recovery-first-change').onclick = () => { history.push(line); line = Math.max(0, (summary.firstChangedLine || 1) - 1); renderPage(); };
    renderPage(); $('recovery-comparison-back').focus();
  }

  async function saveRecoveryCopy(draft) {
    if (!desktop()) { toast('Use the AppWrap desktop app to save a recovery copy. The editor and draft are unchanged.', true); return false; }
    try {
      const name = draft.projectPath ? fileName(draft.projectPath).replace(/\.[^.]+$/, '') : 'recovered-project';
      const path = await invoke('choose_save_file', { filter: 'AppWrap project (*.awproj)|*.awproj', defaultName: `${name}-recovered.awproj` });
      if (!path) return false;
      const normalized = (value) => String(value || '').replace(/[\\/]+/g, '/').toLowerCase();
      if (!path.toLowerCase().endsWith('.awproj') || (draft.projectPath && normalized(path) === normalized(draft.projectPath))) {
        toast('Choose a new .awproj filename for the recovery copy. The saved project, editor, and draft are unchanged.', true);
        return false;
      }
      const copy = clone(draft.project);
      if (copy.studio?.portable) copy.studio.portable = portableProjectData(copy.studio.portable);
      const receipt = await invoke('studio_save_project', { path, kind: 'project', project: copy, expected: null });
      for (const warning of receipt.warnings || []) toast(warning, true);
      toast(`Saved recovery copy ${fileName(receipt.path)} and checked it on disk. The editor is unchanged; the recovery draft is still kept.`);
      return true;
    } catch (error) {
      toast(`Recovery copy was not saved: ${errorMessage(error)}. Choose a new filename; existing files are not replaced. The editor and draft are unchanged.`, true);
      return false;
    }
  }

  async function discardDraft(draft) {
    await writingDraft;
    if (project.dirty && [project.draftId, project.storedDraftId].includes(draft.draftId)) { toast('This recovery draft has open edits. Keep it or save those edits first.', true); return false; }
    try {
      if (desktop()) await invoke('studio_discard_draft', { draftId: draft.draftId });
      else {
        const current = JSON.parse(localStorage.getItem(BROWSER_DRAFT_KEY) || 'null');
        if (current?.draftId !== draft.draftId || current.updatedAtMs !== draft.updatedAtMs) {
          toast('The recovery copy changed. Review the latest version before discarding.', true);
          return false;
        }
        localStorage.removeItem(BROWSER_DRAFT_KEY);
      }
      return true;
    } catch (error) { toast(`Recovery copy was kept: ${errorMessage(error)}`, true); return false; }
  }

  function reportInterruptedBuild(build) {
    const output = fileName(build.journal.output);
    const parts = [`A build of ${output} last reported "${build.journal.phase}". Its result is unknown.`];
    for (const note of build.needsAttention || []) parts.push(note);
    const log = $('log-output');
    if (log) log.textContent += `[recovery] ${parts.join(' ')}\n`;
    toast(parts.join(' '), true);
    const host = $('interrupted-builds');
    if (!host) return;
    host.hidden = false;
    const item = document.createElement('section');
    item.className = 'panel';
    const heading = document.createElement('h3');
    heading.textContent = `Interrupted Build: ${output}`;
    const message = document.createElement('p');
    message.textContent = parts.join(' ');
    const actions = document.createElement('div'); actions.className = 'field-actions';
    const review = document.createElement('button'); review.type = 'button'; review.className = 'button secondary small'; review.textContent = 'Review Before Rebuilding';
    review.onclick = () => {
      const currentOutput = $('output-path').value.trim();
      const normalize = (value) => String(value || '').replaceAll('\\', '/').toLowerCase();
      const matches = normalize(currentOutput) === normalize(build.journal.output);
      const details = [['Last reported phase', build.journal.phase], ['Interrupted output', build.journal.output], ['Current project output', currentOutput || 'Not selected'], ['Unresolved recovery items', String((build.needsAttention || []).length)]];
      choose('Review Interrupted Build', `${matches ? 'The current output path matches; this does not prove identical inputs.' : 'The current project is not bound to this interrupted build.'} Build journals do not contain complete source, signing or manifest inputs. Open the intended project and review it. Nothing is rebuilt, signed or published by this action.`, [['cancel', 'Keep Current Screen', 'secondary'], ['review', 'Review Current Project', 'primary']], (answer) => {
        if (answer !== 'review') return;
        window.AppWrapStudio?.go?.('review');
        toast('Review the current definition, inputs, signing and output. Build remains a separate explicit action.');
      }, details);
    };
    actions.append(review); item.append(heading, message, actions); host.append(item);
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

  function choose(title, message, options, onChoice, details = []) {
    const root = $('modal-root');
    const previous = document.activeElement;
    const summary = details.length ? `<div class="panel"><dl class="info-rows">${details.map(([label, value]) => `<div><dt>${escapeHtml(label)}</dt><dd>${escapeHtml(String(value))}</dd></div>`).join('')}</dl></div>` : '';
    root.innerHTML = `<div class="modal-backdrop"><section class="modal" role="alertdialog" aria-modal="true" aria-labelledby="choice-title" aria-describedby="choice-description"><h2 id="choice-title">${escapeHtml(title)}</h2><p id="choice-description">${escapeHtml(message)}</p>${summary}<div class="modal-actions">${options.map(([value, label, kind]) => `<button class="button ${escapeHtml(kind)}" type="button" data-choice="${escapeHtml(value)}">${escapeHtml(label)}</button>`).join('')}</div></section></div>`;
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
    renderRecent();
    renderStatus();
  }

  window.AppWrapProject = {
    init, save, saveAs, open, openPath, markDirty, startUnnamed, checkRecovery, renderStatus, statusText, confirmDiscardEdits, captureBuildInputs, captureProject: collect,
    get state() { return { ...project }; },
  };
  init();
})();
