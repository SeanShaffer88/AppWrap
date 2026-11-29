# Remediation lifecycle fixture source contract

Controller approval: source preparation within T11. Implementation must finish and receive independent trust review before T12; execution begins only afterward. Earlier `work/lifecycle-20261121-9f6a82c1` fixture source and identity files are absent. Historical lifecycle evidence does not qualify new artifacts.

## Ownership and identities

Use a new per-run random identifier and new absolute local work directory outside the product checkout. The fixture's compiled allowlist contains exactly that run directory and the exact computed per-user standard install directory; both are reviewed before compilation. Record the app name, generated standard AppId/uninstall key, package AppID, portable destination and exact optional shortcut paths. Require absence or use a new identity; never adopt an existing installation.

Prepare original native Windows fixture source and an explicit build recipe using the already verified MSVC14.44.35207/SDK10.0.26100.0, C++20, /W4 /WX /O2 /MT /GS, ASLR/DEP and the Windows subsystem. No new dependency, network, elevation, service/driver, registry write or shell execution. Build itself is deferred. Source, compile flags, versions and reviewed configuration hashes accompany each v1/v2 binary record.

## Required fixture behavior

- One owned Win32 window/message loop for a hold mode. Bounded lifetime and checked timer creation; callback exceptions must not escape into native dispatch.
- Normal WM_CLOSE/end-session handling produces durable closure-reason evidence, timestamps and exact PID. The user-refusal variant ignores WM_CLOSE and rejects session closure, preserving its own work until its bounded deadline or explicit owned recovery. A natural timeout must be distinguishable from installer-requested closure.
- Record v1/v2 identity, module path, current directory and separately parsed arguments (including spaces/quotes) and a requested bounded exit code. Bound every string and report size; escape JSON correctly.
- Verify selected root/sibling resource files relative to module location. Include one tracked v1-only file to observe actual obsolete-file semantics rather than assume deletion.
- Write only within the compiled canonical local allowlist. Reject links, device/UNC/alternate-stream/escaping paths and changed ancestor identities before writes. Do not follow an arbitrary record path passed in arguments.
- User settings are a marker created only if absent. Record the marker hash before and after upgrade. Portable settings belong to package-root Data; standard user data is explicitly chosen and recorded. Fixture-generated reports must not be confused with files shipped by the installer.
- No process-name termination. Any recovery selects an exact fixture PID, creation identity and image path. An unrelated same-name instance in a different new owned directory tests exclusion from the upgrade guard.

## Preparation deliverables

Reviewable fixture source/configuration, explicit build instructions, unique identity generator and a lifecycle run sequence with exact output paths. Do not execute the compiler, fixture or installer during this phase. A separate independent review approves actual native behavior and bounded local scope, without implying lifecycle success.

## Later observed acceptance

Actual standard fresh install, launch/arguments/resources/shortcuts, running v1-to-v2 upgrade, preserved user marker and exact uninstall registration, uninstall with intentional retained-data evidence. Actual portable fresh install, root launcher forwarding, owned-running upgrade closure before replacement, refusal before mutation, preserved Data, closed-package relocation and package removal (not a fictional portable uninstaller). Test generated standard completion startup/website choices in an interactive separate identity; do not infer their defaults from silent installs. Check custom executable icons and left-pane artwork on actual installer windows/resources. Preserve logs and host baseline/deltas before any manual fixture cleanup.
