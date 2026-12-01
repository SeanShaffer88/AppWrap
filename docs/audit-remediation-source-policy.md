# Independent compiler-source policy review

Reviewed 2026-11-28 against frozen `%USERPROFILE%/Documents/Codex/2026-11-21/c/work/source-policy-remediation-source-1` and its manifest/handoff. Reliability corrections were separately reviewed from `work/reliability-remediation-source-2`. Locators identify packet versions unless a backend source path is explicitly named. Continuing GUI/core integration was not treated as a parked-worker omission.

**Verdict: changes required. P1 compiler-boundary escape remains in the NSIS LogicLib condition validator.** Review complete; product implementation and executable qualification are not complete. No tests, builds, probes, fuzzing, fixture code, GUI, compiler, installer or native helper was executed. This report and the reliability-report addendum are the only edits; no Git mutation was performed. Applied the already activated source-only correctness/security review rules.

## S1 — P1: raw LogicLib operator reaches arbitrary compiler directives

`AppWrap.Build/RuntimeSourcePolicy.cs:96-101` accepts a line beginning with an allowed LogicLib command if subsequent `${...}` tokens are known conditions. It does not parse or allowlist the remaining literal operator/arguments. The following source therefore satisfies that branch after exact root approval, even though the approval is only for runtime source:

```nsh
!macro CustomCodePreInstall
${If} "" Cmd '!appendfile "C:\outside.txt"'
${EndIf}
!macroend
```

This is a static counterexample, not an executed proof. Exact pinned PAL backend `third_party/pal/App/NSIS/Include/LogicLib.nsh:321-332` dispatches its literal `_o` through `!insertmacro _${_o}`. Its `_Cmd` macro at `:280-300` emits `${_b} ${__t}` as source. The literal `Cmd` needs no `${Cmd}` token, so the policy's token filter does not reject it. The emitted line is a compiler `!appendfile` to the host path with a generated label as its contents. This crosses the required boundary even though direct `!appendfile`, File, OutFile and !system lines are otherwise refused. Other caller-supplied compiler instructions must not be considered safe merely because a fixed backend macro emits them.

Replace token-presence checks with a closed condition grammar: parse exact command arity, allowed flag tests/comparison operators and literal operands; refuse raw Cmd and all arbitrary instruction emitters or indirect macro names. Preserve supported reviewed runtime comparisons and captured includes. Add source regression cases for literal operator dispatch and adversarial quoting/operands, then run them and the actual pinned compiler adverse cases only after the implementation gate. Do not attempt to fix this by trusting the root review hash: that grant is explicitly runtime-only.

## S2 — P2: Inno flag refusal uses a different token boundary from accepted source

`AppWrap.Core/BuildPlanning/StandardSetupSourcePolicy.cs:102` splits Flags only on ASCII space. The surrounding lexical policy permits tabs. Thus `Flags: ignoreversion<TAB>external` or `ignoreversion<TAB>issigverify` is not recognized by the explicit refusal: the whole combined text is compared as one token. This invalidates the policy's stated external/signature restriction for whitespace-separated flags. It also risks preserving build-machine scratch paths as runtime external sources after captured-path rewriting.

Tokenize supported flag syntax consistently using space/tab boundaries, and validate the exact fields/flags the selected compiler consumes. Author tab/mixed-whitespace regression cases for external, signing and signature verification. The later compiler checks must establish behavior against the exact installed Inno pin; no compiler behavior was simulated here. The upstream [compiler source](https://github.com/jrsoftware/issrc/blob/main/Projects/Src/Compiler.SetupCompiler.pas) separately handles external/signature/signing file options; this review does not substitute an upstream-main build for the project's pinned compiler.

## Positive source evidence

- Root runtime source approval binds exact UTF-8 text, canonical consumer path, purpose and RuntimeSource scope. Include-only grants do not replace root approval. Standard setup review covers raw ISS, runtime Pascal and sorted structured Setup/section inputs; changes invalidate its hash.
- CapturedSourceClosure resolves literal relative project documents only, independently checks exact include hashes/purpose/scope, detects cycles, and bounds depth, document occurrences, indexed documents and cumulative input bytes. Absolute/network/dynamic/escaping paths and ambiguous trailing-dot/space names are refused. Effective text is expanded before validation; consumers must compile Resolve/ComposeSections output rather than original includes.
- Authored compiler File/Icon/LicenseData/OutFile directives and preprocessing outside supported runtime hooks are rejected by the NSIS policy. Fixed LogicLib import is omitted in favor of the pinned backend's existing import. This is useful only after S1 closes its indirect emitter path.
- Standard policy refuses ISPP/inline expansions and Pascal compiler directives, restricts compiler-read source/assets to captured relative paths, rejects unknown compiler/signing hooks, overrides owned publication/identity fields, and reserves AWBase names. Structured/text conflicts block rather than silently discard edits.
- Standard resolver retains generated runtime handlers under reserved names with official event attributes and appends reviewed authored Pascal. Generic Pascal syntax and actual event behavior remain compiler/runtime qualification; a source allowlist does not prove compilation.

## Integration gates and evidence limits

1. Every NSIS consumer must use resolved source and `/NOCONFIG` with pinned captured compiler/include/plugin trees. Ambient nsisconf configuration is outside this source grammar. Core caller integration owns these executable arguments.
2. Apply include/root policy to every discovered existing canonical consumer before compilation; do not copy raw Custom.nsh from a captured PAF project into a compiler path without that check. Empty/comment-only documents may remain friction-free, but effective expanded nonempty source needs its own intended root review.
3. Standard planner must enumerate and validate CompilerInputs (including globs/assets/language files) against captured bounded source. Missing files must fail; never fall back to original/ambient paths or weaken review. Resolver's output/source/identity overrides must survive the final Inno call.
4. Continue transitive source provenance and generated-file/line diagnostics. The normalizations/rewrite paths were inspected statically; final regressions must cover CR/LF, BOM, non-ASCII whitespace, comments, quoting, continuation, cycles/depth/byte limits, stale hashes, unknown operators and preprocessor entry points.
5. No end-to-end compiler isolation or universal portability claim follows from these checks. Imported runtime source may intentionally perform reviewed runtime actions, including downloads; AppWrap authoring/build-time execution must remain offline and closed.

## Reliability source-2 reconciliation

The affected eight-file delta packet was read with the original reviewed reliability slice as baseline. Q1 now adds explicit scratch-only/global-template coverage loss for both host and isolated runs, so a clean limited observation is Incomplete rather than unsupported confinement Pass. TestReport comments match that limit. Q2's ApplyCleanup downgrades unexpected failed/unknown required cleanup, preserves Fail and allows KeptByRequest as an intentional selected policy. Q3 checks cancellation before native observation/cleanup and CancellationPrimary preserves secondary native errors as inner/cleanup evidence; Sandboxie uses the same precedence in its exception path. These three prior source findings are addressed in the inspected delta.

A cancelled/failed TestHarness operation now attempts a durable Incomplete report at its selected report path; persistence failure is attached without replacing the primary exception. Registry capture now has conservative 32 MiB retained-byte accounting, key/value/issue limits and explicit exhaustion coverage. Native job behavior, actual Sandboxie commands/readback/lifetime, cleanup failures, partial persistence and bounded-memory behavior remain unexecuted gates. RuntimeAuditor was not present in the source-2 delta; its unchanged source-1 review and pending caller integration still apply. No runtime sign-off is given.

## Targeted source-2 policy correction review, 2026-11-28

Reviewed the three manifest-listed frozen files and delta in `%USERPROFILE%/Documents/Codex/2026-11-21/c/work/source-policy-remediation-source-2`. **S1 and S2 are addressed at source level; no further finding in this targeted delta.** This supersedes the initial changes-required verdict for those two findings only. Shared caller integration and all executable qualification remain open.

LogicLib conditions now have fixed command arity and an explicit comparison-operator list, or exact supported unary/FileExists forms. Literal Cmd/private emitters and IfThen no longer pass. Operand validation rejects compiler expansion, dollar/environment escapes other than ordinary runtime variables, directive characters, quotes/backticks, and controls. The original raw-Cmd counterexample, indirect-token/private-emitter variants and wrapper-escape variants cannot reach the permitted condition branch. Ordinary `$0 == "safe literal"`, supported signed/unsigned comparisons, `${Errors}` and literal FileExists operands still map to the pinned backend runtime comparison/flag macros by source inspection. Compiler acceptance and actual macro execution have not been tested.

Inno flag denial now tokenizes both space and tab, matching the supported separators in this boundary; mixed spacing cannot join external/sign/signonce/signcheck/issigverify into a single unchecked token. Regression source includes the reported counterexamples and one supported comparison. It was read only, not invoked. The prior reviewed include closure, exact approval semantics and standard resolver were not changed by this delta and retain their earlier source-review findings/limits. `/NOCONFIG`, real source consumers, pinned compiler/backend capture and final GUI/CLI reporting still require integrated review.

No tests, probes, fuzzing, builds, compiler or runtime actions ran during this correction review. Only this report addendum was written.
