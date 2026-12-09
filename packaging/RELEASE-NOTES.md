# AppWrap v1.11.0

Migration-readiness release: AppWrap gains a read-only importer that converts
real-world Inno Setup projects into AppWrap manifests, the CrimsonInstall →
AppWrap adoption path is hardened for installs that already shipped to users,
and the release workflow now enforces the development notes before it may
publish.

## Included

- `AppWrap-v1.11.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.11.0-x64-Portable.paf.exe` — real PortableApps.com installer with the custom AppWrap left-pane banner; install it and run `AppWrapPortable.exe`.
- `AppWrap-v1.11.0-x64-Sample-Setup.exe` — inert demonstration of the generated installer UI (welcome, MIT license page with required acceptance, optional + required components, install location, progress, finish page with "Open the install folder" and project-link actions). It installs four small text files under `{localappdata}\Programs\AppWrap Sample` and nothing else; uninstall from Settings > Apps or `AppWrap.exe --cli uninstall --app-id appwrap-sample`.

## Added

- **Migration Assistant: read-only Inno Setup import.** `appwrap import <project.iss> [--from inno] [--root <folder>] [--output <manifest.toml>] [--report <report.json>] [--json]` converts identity, destination, file, shortcut, component and task settings from an existing Inno Setup project into an editable, validated AppWrap manifest. Nothing in the project is executed: Pascal, plug-ins, custom commands and preprocessors never run; only static, quoted `#include`s under caller-supplied roots are followed, and literal `#define`s are substituted textually. The report shows what converted, what changed meaning, and what needs manual work (with source locations), and yields exactly three outcomes — `READY FOR A WINDOWS TEST` (exit 0), `MANUAL WORK REQUIRED` (exit 6), or `BLOCKED` (exit 7). Unsupported behavior that affects install, upgrade or uninstall blocks the pass; it is never silently dropped. Three findings were wired into that guarantee this cycle: converter findings were previously computed but never surfaced in the report (now they are), Inno full-line comments were misparsed (a `;` in a parameter list is always a separator, never a comment), and `\`-continued physical lines now join before parsing. Fixtures are real, licensed Inno projects (vendor fixtures retained in the repo with license attribution).
  - **Status: automation-verified only.** The import pipeline is covered by CI (Linux + Windows), not yet qualified against a live end-to-end conversion → build → install on a disposable Windows 10/11 machine. Unsupported `.iss` constructs block rather than pass silently by design.
  - NSIS (`.nsi`) is not yet implemented; InstallForge has no documented mapping yet. Studio GUI for the importer ships after review of the CLI report.
- **CrimsonInstall → AppWrap adoption hardening.** Installs whose CrimsonInstall predecessor already shipped to users can now be adopted in place: install-time process closing is path-exact (a running copy is closed only when its image path matches the installed copy exactly), and failure to stop or recover is explicit — recovery keeps the backup and reports "Recovery required" instead of claiming a rollback. Adoption verifies identity, scope, install path and ownership before changing anything, carries shortcuts and the Installed Apps entry forward without duplicates, and never bypasses the missing-receipt check for unknown folders.
- **Inno importer diagnostics promoted into the report.** What previously looked like a clean pass can no longer hide converter-side problems (unknown `[Setup]` keys, unsupported registry hives, `[Run]` entries, icon targets, file destinations). The `unsupported_fields_are_never_silently_dropped` integration test now guards this on both platforms.

## Changed

- **Development notes are enforced by the release workflow.** The tag-guarded release workflow fails before packaging unless `docs/DEVELOPMENT-NOTES.md` exists and mentions the release version ("no notes, no publish"), and after publishing it appends a dated release record (run URL, tag, commit, the three asset SHA-256 digests) to the same file and pushes to `main`, falling back to a `release-notes/vX.Y.Z` PR if the push is rejected.
- **CI diagnostics are actually debuggable.** Failure steps in `rust-checks.yml` now strip ANSI escapes and dump their cleaned output tails as `::error::` annotations (the windows block regex and the Linux `-eo pipefail` pipeline previously swallowed the real error text — the Linux job in particular exited 101 without printing anything actionable). `CARGO_TERM_COLOR=never` is set for both test steps.
- **Importer correctness.** Inno brace escapes (`{{`/`}}`) are honored; finish actions emit under `install.finish`; shortcut argument strings are re-quoted for the Win32 command line; a misspelled `[Setup]` arm (`ArchitecturesInstallIn64BitMode`) that falsely reported every real project's architecture key as unknown is fixed; on Windows, verbatim-prefix (`\\?\C:\…`) canonical paths no longer make every payload source look like it escapes the project root.

## Engineering safeguards

- All GitHub Actions remain pinned to immutable commit SHAs; the
  tag-guarded release workflow rebuilds all three assets, verifies the Setup
  and Sample overlays and the PAF structure/banner, uploads only the three
  allowed files, and appends SHA-256 hashes to these notes at publish time.
- ZIP extraction remains on `zip` 9.0.5 (deflate only) with
  `enclosed_name()` + `safe_join` and the v1.6.0 caps (4096 entries,
  256 MiB per file, 2 GiB total, 1000:1 ratio).
- v1.3.0 – v1.10.0 release assets are immutable and remain unsigned;
  v1.11.0 is likewise published **without** Authenticode (no certificate is
  available), and the Setup and Sample overlays use Ed25519.
- The packaging script fails the release if the Sample installer fails its
  overlay, runtime-hash, or archive-hash verification.

## Verification

- Linux/Windows Rust suites (fmt, clippy, workspace tests, MSVC release
  build, CLI/MCP stdio, portable-launcher lifecycle) are green; the
  importer's eight integration tests pass on both platforms, including the
  licensed Inno fixtures. Packaging tests now target `release-v1.11.0.yml`.
- The tag-driven Windows release workflow rebuilds all three assets,
  verifies the Setup and Sample overlays and payloads and the PAF structure
  and compiled custom banner, uploads only the three allowed files, appends
  SHA-256 hashes, and publishes the release.
- **Honest limit:** interactive installer UI on WebView2, lifecycle on clean
  Windows 10/11 hosts, elevation, services/firewall, rollback/update flows in
  the field, PAF upgrade behavior, and Authenticode remain unqualified beyond
  CI. Treat this release as automation-verified only; see
  `docs/VERIFICATION.md`.
