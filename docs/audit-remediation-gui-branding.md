# Independent GUI/branding source review

Reviewed 2026-11-28 against the owned source checkpoint `docs/gui-branding-source-checkpoint-20261128.json`, `docs/ide-design-contract.md` and actual-route verification plan. GUI/branding owned files were inspected with current Core/Build APIs only to establish callers. Those shared integration APIs continue evolving; native variant implementation is expressly outside this checkpoint.

**Verdict: changes required before source sign-off.** Review complete. No WPF, parser, test, build, compiler, installer, fixture, artifact inspection or probe was executed. Only audit documents were edited; no Git mutation occurred. Applied source-only correctness/security review and the frontend-ui-engineering skill's existing-design-system, state and error-handling guidance. Actual layout/accessibility/keyboard/performance/rendering remains unverified.

## G1 — P1: creating a blank template discards an unsaved project

`AppWrap.Gui/MainWindow.Template.cs:135-143` creates a new blank project and replaces projectSession through ApplyLoadedProject without ResolveUnsavedProjectAsync. OpenTemplatePanel also does not ask. A user with dirty canonical documents or preserved invalid drafts can choose New Project From Template, create the blank project, and lose their previous in-memory project without Save/Discard/Cancel. Source-folder/open/reset flows already use the shared unsaved-project resolution.

Resolve the complete existing session before creating/replacing the new project. Cancellation must leave both the old session and disk untouched. Keep the new project creation and session replacement as a coherent operation after that decision.

## G2 — P2: key-only rule edits depend on closing with Done

`MainWindow.PortableProfile.cs:78` updates a rule key only in profileState. It neither stores canonical documents nor marks profileViewDirty. StoreAllProfileDocuments runs from the Done handler at `:84`, but closing that owned dialog with its window X skips it. A valid key-only edit can therefore be absent from Save Project/reopen and canonical build inputs, contradicting Draft Kept and the single-state requirement. Value edits already store immediately.

Commit valid key edits into the same canonical state immediately, or unconditionally reconcile the dialog result on every close path. Preserve invalid drafts and exact selected-row identity during renaming; do not let the X button silently choose different persistence semantics.

## G3 — P2: diagnostic navigation bypasses Standard-mode read-only source views

`MainWindow.Ide.cs:193-198` always supplies writable callbacks when opening an ISS or canonical source document from a diagnostic. Standard mode's normal custom/raw source views are explicitly read-only, but selecting a build-plan diagnostic opens an editable code dialog in that same mode. This is a complexity-mode/UI-safety bypass, not an established compiler policy bypass.

Use the same Standard/Advanced edit permission in every diagnostic/document entry point. Standard should show the exact source/line read-only and offer a deliberate complexity-mode change if editing is needed.

## G4 — P2: runtime audit performs initial heavy work on the UI dispatcher

`MainWindow.Audit.cs:192,197` directly awaits RuntimeAuditor.RunSandboxedAsync/RunAsync. Their synchronous prefixes include static MSI/EXE inspection and, for the host route, registryBefore.Capture before the first awaited process call (`AppWrap.Build/Audit/RuntimeAuditor.cs:72-84`). Large registry/static inputs block the dispatcher, preventing the visible Cancel control and normal window interaction until that prefix returns. TestHarness UI already dispatches the full run through Task.Run.

Move the full runtime observation operation to the owned background execution boundary, retaining the selected request/token and UI-only progress/error rendering. No timing was measured; this follows the inspected synchronous call chain.

## G5 — P2: expected timeout/native failures escape operation cleanup rendering

`MainWindow.Audit.cs:204-206` catches a limited exception list. RuntimeAuditor explicitly throws TimeoutException for an installer deadline (`RuntimeAuditor.cs:85,178`); native Win32 failures can also escape this list. The global DispatcherUnhandledException handler prevents an unreported crash, but its generic message box does not render OperationCleanup exception Data, retained paths or audit operation evidence. A known audit timeout therefore bypasses the structured Details And Recovery path.

Catch expected operational/native/timeout failures at this operation boundary and pass them through the same cleanup-aware renderer. Preserve cancellation separately and retain its original identity. The global handler remains the last-resort net, not the expected audit error flow.

## Branding B1 correction and consumer review

The previous oversized-export finding is addressed at source level: BrandingReceiptEncoding streams UTF-8 serialization through the shared 16 MiB cap, writes an owned pending receipt, refuses before final publication and attaches retained pending paths. Recipe readers enforce the same maximum. Regression source includes an escaped UTF-8 overflow case; it has not run.

PortableBuild now consumes the captured normalized icon family through CopyPortableAssets instead of resizing the captured ICO again. The GUI preview loads the captured appicon_128.png, setup ICO and sidebar BMP. ImageAssets.Load checks the opened stream's byte length before decoding. Capture retains the selected-byte identities and bounded frame/dimension conversion; single/Both/PAF plans use one capture through the shared execution path by source inspection. No PE or rendered-installer proof is inferred.

Recipe consumption still requires the external reviewed receipt SHA and mandatory captured-source validator, compares exact captured package/backend inventories, and modifies only a private clone. The actual CLI validator/caller and backend/source policy are shared core responsibilities receiving separate audit; this GUI review does not certify their final integrated form. The renamed wizard source now carries nested /NOCONFIG routes and separate pending binary provenance; no newly compiled builder was claimed.

Actual artifact checks are wired through AppWrap.Tests `--verify-icons` and `--verify-sidebar`, with bounded PE icon resource parsing and an independently extracted final-installer bitmap comparison. These inspect final artifacts only when explicitly invoked later; their presence and registration are not passing results. The check implementation does not replace actual rendered wizard inspection.

## Positive GUI source evidence and remaining gates

- Project identity, authored documents, images, completion choices and inactive mode variants use ProjectSession/ProjectAuthoring. Document text changes trigger session review revocation through the current Core document callback. Whole-project Open/Save/Save As and ordinary exit/reset/source changes resolve unsaved state. Fix G1/G2 before claiming this contract holds for every entry point.
- Standard/Advanced complexity is separate from artifact targets. Source-layout, application/component launch, scratch/policy and profile routes are explicit. Invalid raw drafts are retained and block relevant preflight. Plan execution rechecks snapshot revision, obtains explicit replacement review and uses the shared BuildService execution plan; compilation labels do not claim runtime qualification.
- Test/audit isolation defaults to Sandboxie, refuses unavailable tools and never falls back to host execution. Host execution requires separate explicit authorization. Report views surface boundary, coverage, lifetime and cleanup; cancellation copy avoids automatic restoration/removal claims. G4/G5 are required to keep those controls/evidence useful during adverse operations.
- Body18/minimum16, semantic theme resources, visible focus, paging/search/line navigation, Appearance beside Exit/Cancel, maximized startup and a horizontal-sizing hook exist in source. Owned scrollbars are disabled. This is not proof that content fits: fixed dialog/grid sizes, short/high-DPI work areas, dropdown reachability and character-based editor pages still require the planned actual WPF checks. Disabling scrollbars alone must never substitute for reachability evidence.
- The activity pipeline bounds its in-memory entries and serializes local log writes away from the dispatcher, without raw source/path text in ordinary persisted entries. Actual startup/memory/idle/performance and closed/cancelled preview cleanup remain unmeasured.

Later acceptance must cover all window close variants, invalid/dormant draft reopen, key-only rule edits, Standard diagnostic navigation, large runtime audit cancellation/timeout cleanup rendering, every output/branding preview/artifact consumer, representative DPI/work areas/themes/keyboard routes and lifecycle/offline/source-closure evidence. No runtime, accessibility, clean-machine or release qualification is given.

## Targeted G1-G5 correction review, 2026-11-28

Reviewed the four frozen GUI partials named by `docs/gui-G1-G5-source-checkpoint-20261128.json` and the correction record. **G1-G5 are addressed at source level.** This supersedes the initial changes-required verdict for those findings only. No parser, test, GUI, build, compiler, probe, fixture or installer was executed; only this addendum was written.

- G1: both template opening and the final scaffold mutation boundary await complete-session Save/Discard/Cancel. The Cancel branch returns before scaffolding. New scaffold/session creation occurs on the background task, and old session replacement follows successful completion rather than preceding it.
- G2: valid key edits update their canonical document immediately and set profileViewDirty without reparsing the mutable rule entry between keystrokes. Closing with X retains those canonical bytes; the Closed handler migrates preserved invalid key/value drafts to the renamed row id. Save/next-render commits the profile view through the existing canonical synchronization. A minor display consideration remains: an X-close does not refresh the underlying row list immediately, so its old label/row id can remain visible until the next render; refresh that view as a polish follow-up and include it in later route checks.
- G3: the shared ShowDocumentDialog now supplies a write callback only in Advanced mode. Standard views, including diagnostic routes, are read-only until an explicit Switch To Advanced And Edit action. Evidence/generated-source callers passing no writer remain read-only in both modes.
- G4: the runtime request, boundary choice and cancellation token are captured before dispatch; provider detection and the complete isolated/host operation, including synchronous prefixes, run inside Task.Run. Worker bodies have no WPF control accesses. Host authorization and outcome rendering remain on the dispatcher, and unavailable isolation still refuses rather than broadens execution.
- G5: static/runtime audit boundaries distinguish cancellation and retain all other original operational exceptions without wrapping. Their cleanup Data reaches ShowError after controls restore, including timeout/native errors that previously escaped into the generic global handler.

Actual dirty-project Cancel, key-only/invalid-key X-close reopen, Standard-to-Advanced diagnostic editing, responsive initial capture/cancellation, timeout/native cleanup rendering and DPI/layout/keyboard/branding/lifecycle behavior remain unrun acceptance cases. These source corrections do not certify final integrated Core/CLI/native or Windows runtime behavior. The prior B1/source-consumer findings and their evidence limits are unchanged.

## G2 display polish source review, 2026-11-28

The additional Render() at MainWindow.PortableProfile.cs:90 in the six-file batch checkpoint follows renamed-row draft-ID migration on dialog close. The existing Render/CommitProfileViews path exports the mutable profile without reparsing or clearing preserved RawFields. It therefore addresses the prior stale row label/button consideration at source level while preserving the canonical valid key and migrated invalid drafts. All affected X-close/reopen/save/mode routes remain unrun GUI acceptance cases; see audit-remediation-batch.md for this checkpoint's separate batch finding.
