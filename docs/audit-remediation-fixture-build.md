# Independent fixture build source audit

Reviewed 2026-11-28 by C2 against frozen packet `%USERPROFILE%/Documents/Codex/2026-11-21/c/work/fixture-build-remediation-source-4`, its four-file manifest, `outputs/remediation/fixture-build-a4-handoff.md`, the source-3 A4 finding, and `docs/audit-remediation-plan.md`. All line references below name files in that frozen packet unless otherwise stated. The manifest was read as scope metadata; its hashes were not independently recomputed in this source-only review.

**Verdict: changes required before the implementation-complete gate.** The complete-input-set and capture design meaningfully improve the source-3 recipe, but the default vendor environment entry point is absent, and inherited vendor overrides can still alter compiler inputs. These are source findings, not observed build results.

## Required findings

### F1 — P2: the default vcvars entry point is absent on the configured installation

`tests/lifecycle-fixture/Build-PreparedNative.ps1:11` defaults to `.../VC/Auxiliary/Build/vcvarsamd64.bat`. A bounded source-file read reported that exact file absent. Static enumeration of that same directory returned `vcvars32.bat`, `vcvars64.bat`, `vcvarsall.bat`, `vcvarsamd64_x86.bat`, and `vcvarsx86_amd64.bat`. Consequently the default declared recipe fails opening the tool at line 106 even after the preceding path operations succeed.

Suggestion: use the actual explicitly inspected x64 entry point, verify its parameter interface from source, and retain that exact identity in evidence. Do not fall back to ambient PATH or silently infer another installation. No vendor batch script was executed to obtain this finding.

### F2 — P2: inherited Visual Studio overrides reintroduce undeclared compiler inputs and environment dumps

`tests/lifecycle-fixture/Build-PreparedNative.ps1:125-130` clears CL/_CL_/LINK/_LINK_/RC/INCLUDE/LIB/LIBPATH but inherits the rest of the parent's environment through Invoke-DevBuild. The installed vendor script `C:/Program Files (x86)/Microsoft Visual Studio/2022/BuildTools/Common7/Tools/vsdevcmd/ext/vcvars.bat` explicitly honors `VC_ExecutablePath_x64_x64` (lines 238-250), `VC_LibraryPath_VC_x64` and desktop variants (lines 338-368), and `VC_VC_IncludePath` (lines 452-453). These values can replace executable/include/library search roots after the current clearing block, without changing the checked VCToolsVersion or WindowsSDKVersion. Thus direct absolute cl/rc paths do not establish that the resulting binary uses only the captured source and trusted configured SDK/MSVC trees; libraries/headers and compiler subprocesses remain affected by outside inputs.

`VSCMD_DEBUG` is also inherited. The installed `Common7/Tools/VsDevCmd.bat:7-17` writes the complete environment to `%temp%/dd_vsdevcmd17_preinit_env.log` and, at higher levels, stdout. This can leak unrelated inherited secrets into logs and create an undeclared host footprint. The fixture recipe does not clear it before calling vcvars.

Suggestion: start the child with a small explicit environment allowlist and trusted system/vendor PATH, explicit owned TEMP/TMP, disabled vendor debugging, and no inherited VC/VSCMD/MSBuild override state. Validate the resulting include/library/bin roots against the configured installed toolchain. If the chosen helper cannot supply an environment map, construct a reviewed clean child invocation or extend its declared interface through its owner. Keep actual helper/tool/response hashes. A negative test for inherited vendor overrides and environment logging belongs in the later execution phase.

## Positive source observations

- Execute plus independently reviewed raw manifest SHA remains mandatory. Without Execute, the recipe returns before loading native helpers or creating captures.
- The gate requires schema 1, exactly 15 known unique allowlisted members, valid SHA strings, and no missing/extra compiler inputs. It hashes and decodes the manifest using the same retained opened stream.
- Opened file/directory checks reject reparse/type/final-path mismatches. The design copies verified members into a new owned capture, retains read-only handles, imposes file/total byte limits, and compiles captured source instead of mutable original paths.
- Reviewed response files must match the exact declared flags/layout, and effective response/command files use CreateNew with retained locks. Direct cl/rc invocations use explicit absolute paths. This closes original RunRoot same-name cl/rc lookup at the direct invocation, subject to F2 for vendor/child search inputs.
- Source/tool/response/command hashes and helper run locations accompany binary receipts. Failure preserves evidence and does not broadly delete files. Compilation is separate from fixture launch; no launch, network, signing, certificate, service, driver or elevation step was added here.

## Evidence limits and next gates

Only bounded source/documentation reads, Git status, directory inventory and this report write occurred. No reviewed script, PowerShell parser, Add-Type body, compiler, build helper, test, probe, fixture, GUI or installer was executed. No product/test/tool source was changed. The ordinary read-command exit results were observed; the missing-file read and one unsupported wildcard rg query emitted diagnostics, so neither is presented as a successful helper or toolchain check. The relevant skill rules were read from `%USERPROFILE%/.agents/skills/security-and-hardening/SKILL.md` (map trust boundaries; validate external input; guard destructive paths) and `%USERPROFILE%/.agents/skills/code-review-and-quality/SKILL.md` (check callers/guards before reporting; verify verification evidence). User implementation-before-execution instructions defer their executable verification steps.

After targeted fixes, re-review the frozen delta, then review the eventual actual unique prepared identity, Config.h/RC/RSP files and complete manifest. Only after the controller's implementation-complete gate should positive compilation, malformed/empty/partial/duplicate/extra/stale/linked manifest refusal, original-root tool sentinels, capture mutation refusal, inherited vendor override refusal, output PE/version/import/resource inspection and actual lifecycle behavior run. Fixture build success alone cannot qualify lifecycle behavior, installer safety, offline execution or release readiness.

## Frozen source-5 delta review

Reviewed `%USERPROFILE%/Documents/Codex/2026-11-21/c/work/fixture-build-remediation-source-5` (three-file packet and manifest), its README/handoff and the installed vcvars64/VsDevCmd source. This is again source-only: no script, parser, host wrapper, compiler, helper, test or fixture executed. The packet manifest was read, not independently hash-verified.

F1 is resolved at source: Build-PreparedNative.ps1:11 names the installed vcvars64.bat; the installed batch source explicitly forwards `x64 %*` to adjacent vcvarsall.bat. Lines 145-148 also constrain cl, rc and vcvars to the selected roots.

F2's inherited compiler-input and secret-dump exposure is resolved at source: lines 80-83 create an explicit no-profile child with Environment.Clear before supplying the finite environment map at 152-157. Parent VC/MSBuild/private variables are not copied. TEMP/profile/AppData point into the owned capture. The generated command replaces INCLUDE/LIB/LIBPATH/PATH after vendor initialization with the explicit selected roots at 158-163 and 181-185. Helper, host, wrapper and compiler identities are retained, and child/output completion has a 180-second deadline. Parent environment is not modified by this recipe. Actual environment and process behavior remains unrun.

### F3 — P2: the clean environment still enables a vendor debug dump

`Build-PreparedNative.ps1:156` supplies `VSCMD_DEBUG='0'`. The installed `C:/Program Files (x86)/Microsoft Visual Studio/2022/BuildTools/Common7/Tools/VsDevCmd.bat:7-10` uses `if "%VSCMD_DEBUG%" NEQ ""` to write the complete environment to `%temp%/dd_vsdevcmd17_preinit_env.log`. Any nonempty value, including zero, enters that branch. Thus this recipe still creates a vendor environment dump, contradicting its source-5 README/handoff's explicit negative gate. The clean environment means the original inherited-secret exposure is addressed; this residual concerns unnecessary debug output and a claimed acceptance condition.

Suggestion: omit VSCMD_DEBUG from the clean map or explicitly leave it empty. Keep the no-inheritance boundary and later sentinel/no-dump verification. Until this correction, the two original defects have source-level remedies but source-5's declared no-debug-dump condition is not met.

## Frozen source-6 F3 closure

Read the two-file source-6 packet and manifest at `%USERPROFILE%/Documents/Codex/2026-11-21/c/work/fixture-build-remediation-source-6`. The environment seed no longer contains VSCMD_DEBUG; Environment.Clear, explicit child allowlist, exact vcvars64 path, complete manifest capture and post-vendor fixed search roots remain present. F3 is addressed at source level. This closes F1-F3 for the reviewed fixture recipe source only. The actual prepared identity/configuration review and all executable verification remain pending. No script, parser, compiler, helper, probe, fixture, installer or tests ran during this closure review.
