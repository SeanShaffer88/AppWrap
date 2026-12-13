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
    dirty: false, draftAt: null, draftId: newDraftId(), saving: false, applying: false,
    editGeneration: 0, documentGeneration: 0,
  };
  let draftTimer = null;
  let pendingSince = 0;
  let draftWrites = Promise.resolve();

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
      studio: { fileEdits: window.AppWrapStudio?.fileEdits || {}, predecessorReceipt: window.AppWrapStudio?.releaseReceipt || null, portable: window.AppWrapStudio?.portableConfiguration || {} },
    };
  }

  async function apply(document) {
    project.documentGeneration += 1;
    project.editGeneration += 1;
    project.applying = true;
    try {
      window.AppWrapStudio?.resetDerivedProjectState?.();
      $('manifest-editor').value = document.manifest?.text || '';
      $('manifest-format').value = document.manifest?.format === 'json' ? 'json' : 'toml';
      for (const [key, id] of Object.entries(BUILD_FIELDS)) {
        const value = document.build?.[key];
        if ($(id)) $(id).value = typeof value === 'string' ? value : '';
      }
      window.AppWrapStudio?.setFileEdits?.(document.studio?.fileEdits || {});
      window.AppWrapStudio?.setReleaseReceipt?.(document.studio?.predecessorReceipt);
      window.AppWrapStudio?.setPortableConfiguration?.(document.studio?.portable || {});
      setEditorMode('toml');
      syncVisualFromEditor();
      updatePreview();
    } finally { project.applying = false; }
    await validateManifest(true).catch(() => {});
  }

  function adopt({ path, kind, fingerprint, savedAt = null }) {
    project.path = path; project.kind = kind; project.fingerprint = fingerprint;
    project.savedAt = savedAt; project.dirty = false; project.draftAt = null;
    clearTimeout(draftTimer);
    renderStatus();
  }

  // -- dirty tracking and drafts -----------------------------------------------

  function markDirty() {
    if (project.applying) return;
    project.editGeneration += 1;
    window.AppWrapStudio?.onDocumentEdited?.();
    project.dirty = true;
    renderStatus();
    clearTimeout(draftTimer);
    pendingSince ||= Date.now();
    if (Date.now() - pendingSince >= DRAFT_MAX_WAIT_MS) { void writeDraft(); return; }
    draftTimer = setTimeout(() => { void writeDraft(); }, DRAFT_DELAY_MS);
  }

  async function writeDraft() {
    pendingSince = 0;
    if (!project.dirty || project.saving) return false;
    const documentGeneration = project.documentGeneration;
    const draft = {
      schema: 1, draftId: project.draftId, projectPath: project.path, kind: project.kind,
      base: project.fingerprint, updatedAtMs: 0, project: JSON.parse(JSON.stringify(collect())),
    };
    const operation = draftWrites.catch(() => {}).then(async () => {
    try {
      if (desktop()) {
        const stored = await invoke('studio_write_draft', { draft });
        if (project.documentGeneration === documentGeneration) {
          project.draftId = stored.draftId;
          project.draftAt = stored.updatedAtMs;
          if (stored.draftId !== draft.draftId) await invoke('studio_discard_draft', { draftId: draft.draftId });
        }
      } else {
        draft.updatedAtMs = Date.now();
        localStorage.setItem(BROWSER_DRAFT_KEY, JSON.stringify(draft));
        if (project.documentGeneration === documentGeneration) project.draftAt = draft.updatedAtMs;
      }
      renderStatus();
      return true;
    } catch (error) {
      // Never interrupt typing for this; the next edit retries.
      console.warn('Recovery copy not written:', errorMessage(error));
      return false;
    }
    });
    draftWrites = operation;
    return operation;
  }

  function clearSavedDraft(draftId) {
    draftWrites = draftWrites.catch(() => {}).then(async () => {
      if (desktop()) await invoke('studio_discard_draft', { draftId });
      else clearBrowserDraft();
    }).catch((error) => { console.warn('Saved recovery copy could not be cleared:', errorMessage(error)); });
  }

  function clearBrowserDraft() { try { localStorage.removeItem(BROWSER_DRAFT_KEY); } catch { /* storage unavailable */ } }

  // -- save ------------------------------------------------------------------------

  function describeFailure(error) {
    const message = errorMessage(error);
    if (error && typeof error === 'object' && 'previousIntact' in error) {
      const intact = error.previousIntact ? ' The previously saved file is unchanged.' : '';
      return `Not saved: ${message}.${intact} Your edits are still open here and kept as a recovery copy.`;
    }
    return `Not saved: ${message}`;
  }

  async function save() {
    if (!desktop()) { downloadCopy(); return false; }
    if (!project.path) return saveAs();
    return writeProject(project.path, project.kind || 'project', project.fingerprint, false);
  }

  async function saveAs() {
    if (!desktop()) { downloadCopy(); return false; }
    const suggested = `${($('package-id')?.value.trim() || 'package').replace(/[^a-z0-9.-]+/gi, '-')}.awproj`;
    const path = await invoke('choose_save_file', { filter: PROJECT_FILTER, defaultName: project.path ? fileName(project.path) : suggested });
    if (!path) return false;
    const extension = path.toLowerCase().split('.').pop();
    let kind = 'project';
    if (extension === 'toml' || extension === 'json') {
      if ($('manifest-format').value !== extension) {
        toast(`Not saved: the package definition is ${$('manifest-format').value.toUpperCase()}, so it cannot be saved as a .${extension} file. Choose .awproj or switch the format first.`, true);
        return false;
      }
      kind = 'manifest';
    }
    // Windows already asked before replacing an existing file.
    return writeProject(path, kind, null, true);
  }

  async function writeProject(path, kind, expected, overwriteChanged) {
    if (project.saving) return false;
    const editGeneration = project.editGeneration;
    const documentGeneration = project.documentGeneration;
    const snapshot = JSON.parse(JSON.stringify(collect()));
    clearTimeout(draftTimer);
    project.saving = true; renderStatus();
    try {
      await draftWrites;
      const savedDraftId = project.draftId;
      const receipt = await invoke('studio_save_project', { path, kind, project: snapshot, expected, overwriteChanged });
      project.saving = false;
      if (project.documentGeneration !== documentGeneration) {
        renderStatus();
        toast(`Saved the earlier snapshot to ${fileName(receipt.path)}; the currently open project was not changed.`);
        return false;
      }
      if (project.editGeneration === editGeneration) {
        adopt({ path: receipt.path, kind: receipt.kind, fingerprint: receipt.fingerprint, savedAt: receipt.savedAtMs });
        clearSavedDraft(savedDraftId);
        project.draftId = newDraftId();
      } else {
        project.path = receipt.path; project.kind = receipt.kind; project.fingerprint = receipt.fingerprint;
        project.savedAt = receipt.savedAtMs; project.dirty = true;
        renderStatus();
        void writeDraft();
      }
      for (const warning of receipt.warnings || []) toast(warning, true);
      if (!receipt.warnings?.length) toast(project.dirty ? `Saved the earlier snapshot. Newer edits are still unsaved.` : `Saved ${fileName(receipt.path)} and checked it on disk.`);
      return !project.dirty;
    } catch (error) {
      project.saving = false; renderStatus();
      if (error?.kind === 'conflict') return resolveConflict(path, kind, error);
      toast(describeFailure(error), true);
      void writeDraft();
      return false;
    }
  }

  function resolveConflict(path, kind, error) {
    return new Promise((resolve) => {
      choose('The file changed on disk', `${fileName(path)} was changed by another program or window after you opened it. Your edits are not saved yet, and the file on disk has not been touched.`, [
        ['cancel', 'Cancel', 'secondary'],
        ['copy', 'Save as a copy…', 'secondary'],
        ['overwrite', 'Overwrite the file', 'primary danger'],
      ], async (choice) => {
        if (choice === 'overwrite') resolve(await writeProject(path, kind, error.current, true));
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
    return new Promise((resolve) => choose('Unsaved changes', 'This project has edits that are not saved to a file. They are kept as a recovery copy, but opening another project replaces them in this window.', [
      ['cancel', 'Cancel', 'secondary'], ['save', 'Save first', 'secondary'], ['continue', 'Continue without saving', 'primary'],
    ], async (choice) => {
      if (choice === 'save') resolve(await save());
      else {
        const generation = project.editGeneration;
        resolve(choice === 'continue' && await writeDraft() && project.editGeneration === generation);
      }
    }));
  }

  async function open() {
    if (!desktop()) { $('manifest-file').click(); return; }
    if (!await confirmDiscardEdits()) return;
    const path = await invoke('choose_file', { filter: OPEN_FILTER });
    if (path) await openPath(path);
  }

  async function openPath(path) {
    try {
      const opened = await invoke('studio_open_project', { path });
      await apply(opened.project);
      project.draftId = newDraftId();
      adopt({ path: opened.path, kind: opened.kind, fingerprint: opened.fingerprint });
      toast(`Opened ${fileName(opened.path)}.`);
      return true;
    } catch (error) { toast(`Could not open ${fileName(path)}: ${errorMessage(error)}`, true); return false; }
  }

  // Called when a manifest is loaded without a known file path (browser
  // preview) or a new definition replaces the editor.
  function startUnnamed() {
    project.documentGeneration += 1;
    project.editGeneration += 1;
    project.draftId = newDraftId();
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
      toast('A recovery copy could not be read and was left in place. You can discard it from the recovery prompt next time.', true);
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
      await apply(draft.project);
      if (choice === 'reopen' && draft.projectPath && candidate.state === 'newer_than_saved') {
        adopt({ path: draft.projectPath, kind: draft.kind || 'project', fingerprint: draft.base });
      } else {
        adopt({ path: null, kind: null, fingerprint: null });
      }
      project.draftId = draft.projectPath ? project.draftId : draft.draftId;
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
      const receipt = await invoke('studio_save_project', { path, kind: 'project', project: JSON.parse(JSON.stringify(draft.project)), expected: null, overwriteChanged: false });
      for (const warning of receipt.warnings || []) toast(warning, true);
      toast(`Saved recovery copy ${fileName(receipt.path)} and checked it on disk. The editor is unchanged; the recovery draft is still kept.`);
      return true;
    } catch (error) {
      toast(`Recovery copy was not saved: ${errorMessage(error)}. Choose a new filename; existing files are not replaced. The editor and draft are unchanged.`, true);
      return false;
    }
  }

  async function discardDraft(draft) {
    await draftWrites;
    if (project.dirty && project.draftId === draft.draftId) { toast('This recovery draft has open edits. Keep it or save those edits first.', true); return false; }
    try {
      if (desktop()) await invoke('studio_discard_draft', { draftId: draft.draftId });
      else localStorage.removeItem(BROWSER_DRAFT_KEY);
      return true;
    } catch (error) { toast(`Recovery copy was kept: ${errorMessage(error)}`, true); return false; }
  }

  function reportInterruptedBuild(build) {
    const output = fileName(build.journal.output);
    const parts = [`A build of ${output} stopped during "${build.journal.phase}" before it finished.`];
    if (build.restoredPreviousOutput) parts.push('The previous installer was put back.');
    else if (build.outputPresent) parts.push('An installer is present at that path, but publication state was not proven; verify its receipt before using it.');
    else parts.push('No installer was published.');
    if (build.removed?.length) parts.push(`${build.removed.length} temporary file${build.removed.length === 1 ? ' was' : 's were'} removed.`);
    for (const note of build.needsAttention || []) parts.push(note);
    parts.push('Nothing was rebuilt automatically; choose Build when ready.');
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
      const details = [['Stopped phase', build.journal.phase], ['Interrupted output', build.journal.output], ['Current project output', currentOutput || 'Not selected'], ['Unresolved recovery items', String((build.needsAttention || []).length)]];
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
    renderStatus();
  }

  window.AppWrapProject = {
    init, save, saveAs, open, openPath, markDirty, startUnnamed, checkRecovery, renderStatus, statusText, confirmDiscardEdits,
    get state() { return { ...project }; },
  };
  init();
})();
