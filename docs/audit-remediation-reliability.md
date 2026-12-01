# Independent reliability slice source review

Reviewed 2026-11-28 against the frozen packet at `%USERPROFILE%/Documents/Codex/2026-11-21/c/work/reliability-remediation-source-1`, its manifest and handoff, and the approved `docs/audit-remediation-plan.md` R1-R3/R7-R10 contracts. Locators below identify frozen packet files, not concurrently changing integration source.

**Verdict: changes required before source sign-off.** This review is complete; implementation and executable verification are not complete. No builds, tests, probes, GUI, installers, fixtures or product applications were executed. Only this review document was written. No Git mutation was performed.

Applied source-only correctness/security guidance from `%USERPROFILE%/.agents/skills/code-review-and-quality/SKILL.md` (validate findings against callers and guards) and `%USERPROFILE%/.agents/skills/security-and-hardening/SKILL.md` (trust boundaries, input/resource bounds and preservation of destructive-operation ownership). Executable verification instructions remain deferred by the user's implementation-before-tests requirement.

## Required corrections

### Q1 — P1: isolated leak tests can still issue an unsupported Pass

`AppWrap.Build/TestHarness.cs:187-211` adds the limited-filesystem-coverage issue only when `sandbox is null`. The isolated route observes the same three package/profile/temp scratch roots; a write to an unrelated host directory is unobserved. With no registry provider and an exit-zero sandbox result, coverage is empty and the result can remain Pass. A host registry provider does not close the arbitrary-host-files gap. Box membership and six configuration readbacks establish a selected execution mechanism, not a complete host-write observation boundary. `AppWrap.Core/TestHarness/TestReport.cs` still describes this verdict as zero writes escaping the box.

Keep limited observation explicit for this route too, and distinguish successful isolated execution/no observed violations from proved confinement. A Pass must not assert zero escaped writes unless the advertised coverage actually establishes that property. Keep general network isolation separate from `BlockNetworkFiles`.

### Q2 — P2: cleanup failure leaves a successful verdict intact

`AppWrap.Build/TestHarness.cs:218-231` can receive Retained/Unknown from `ReleaseAsync` or owned-tree deletion, attach it to the report, and still return the earlier Pass unchanged. The CLI's existing verdict-based exit mapping would treat that report as successful. This violates the clean/complete-run meaning of Pass and the R8/R9 operation-completeness contract.

When required cleanup or boxed lifetime/configuration release unexpectedly fails or is unknown, downgrade an otherwise Pass verdict to Incomplete and preserve all retained paths/warnings. An explicitly requested supported keep-scratch choice is a successful selected policy, not a cleanup failure. Keep an existing Fail as Fail with its additional cleanup evidence. Later caller integration should map the structured incomplete state consistently.

### Q3 — P2: cancellation identity is lost when process termination fails

`AppWrap.Build/OwnedProcessLifetime.cs:40-47` notices cancellation but calls `TerminateJobObject` before constructing/throwing `OperationCanceledException`. If termination or the following active-process query fails, the primary exception becomes Win32Exception/IOException. The catch at `:55-70` preserves that new error rather than the user's cancellation. This is precisely the cancellation-plus-cleanup-failure case R8 requires preserving separately.

Establish the cancellation as the primary outcome when the cancellation branch is selected, then attempt bounded termination and attach its uncertainty/errors through OperationCleanup. Do not lose the native termination diagnostic. Apply equivalent precedence consistently to cancellation in sandbox control operations.

## Additional bounded-resource concern

`AppWrap.Build/Audit/WindowsRegistrySnapshotProvider.cs:72-87` caps each value at 16 MiB and accepted value count at 500,000 but has no aggregate byte/key/issue budget; formatted binary data also expands to hexadecimal text. Broad HKCU/HKLM Software observation can retain very large before/after snapshots. Add a practical aggregate capture budget and carry budget exhaustion as explicit coverage loss. This is an existing class of resource-bound weakness, rather than a claimed regression introduced by the per-value cap.

## Positive source findings

- Host launch creates a suspended process, assigns a non-breakaway kill-on-close owned Windows job before resuming, and waits for tracked descendants. No clear native struct-layout mismatch was found by inspection. Windows ABI, nested jobs, access restrictions and termination behavior remain unexecuted qualification gates. Job completion describes job members; service/broker-launched work outside the job still needs an explicit limitation rather than universal lifetime claims.
- Sandboxie uses unique names, checks control exit codes, reads back selected settings, checks strict listpids shape, refuses unavailable tools, and removes only its recorded configuration section. Direct global-INI append and privileged hidden registry-hive loading are absent from this slice. Unsupported hive observation is explicitly incomplete.
- Partial folder ownership is recorded before copying (`FolderArtifactPublisher.cs:56-59`); failure cleanup retains the original exception and attaches retained paths.
- Registry denied/read/enumeration/depth failures become coverage issues. Host harness coverage issues prevent an otherwise clean host run from passing.
- Setup's Sandboxie component is `/o` optional, names download/driver/admin effects, and `/INSTALLSANDBOXIE` is an explicit unattended opt-in. Default-source control flow does not call the bootstrap. This is source evidence, not NSIS compilation or installation proof.

## Public interfaces and pending integration

ObservationBoundary, CoverageIssue, CleanupOutcome, Incomplete, lifetime fields and exception-attached cleanup provide useful handoff contracts. GUI/CLI wiring is explicitly owned by the continuing core/controller work and was not treated as this parked worker's missing implementation. The final integrated review must verify no sandbox-to-host fallback, separate explicit host acknowledgement, coverage/lifetime/cleanup serialization and rendering, nonzero incomplete exit handling, cancellation identity, and removal of unconditional confinement/cleanup wording.

The specification also requires a persisted partial operation report where an owned report path is available. This slice attaches cleanup evidence to exceptions but writes TestReport only after successful observation. Integrating callers must preserve failed/cancelled partial evidence durably, or the worker should add that writer before implementation is declared complete. Invoke the authored ReliabilityRemediationChecks only after the implementation gate; they have not run and do not cover the native/Sandboxie adverse paths by execution.

## Source-reference validation

Read-only inspection of the pinned upstream [SbieIni query implementation](https://github.com/sandboxie-plus/Sandboxie/blob/v1.18.8/Sandboxie/apps/ini/query.c) confirms the section/value query shape; the [Start implementation](https://github.com/sandboxie-plus/Sandboxie/blob/v1.18.8/Sandboxie/apps/start/start.cpp) shows count-plus-PID list output. These source observations support protocol shape only. They do not prove the installed binary, effective policy, or Windows runtime behavior.

Required later qualification remains native suspended launch/job lifetime/cancellation, Sandboxie configuration/reload/query/release failures, registry coverage/resource bounds, partial-copy recovery, setup default/explicit selection, and integrated GUI/CLI reporting. No release/readiness certification is given.

## Source-2 correction review, 2026-11-28

Reviewed the affected delta files in `%USERPROFILE%/Documents/Codex/2026-11-21/c/work/reliability-remediation-source-2` against the source-1 baseline. Q1-Q3 above are addressed at source level: limited filesystem/global-template coverage applies to isolated runs too; ApplyCleanup downgrades unexpectedly incomplete required cleanup while preserving Fail and intentional KeptByRequest; cancellation is established before native cleanup and secondary errors remain attached. The harness now attempts durable incomplete partial reports on failure/cancellation without replacing the primary exception. Aggregate registry bytes/keys/values/issues have conservative budgets with explicit exhaustion coverage.

This closes the three listed source blockers for that delta, not Windows runtime qualification or final GUI/CLI integration. The complete independent reconciliation and remaining compiler-policy findings are in `docs/audit-remediation-source-policy.md`. No executable checks ran.
