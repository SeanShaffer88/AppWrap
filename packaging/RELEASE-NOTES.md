# AppWrap v1.10.0

Agent-readiness release: AppWrap is now fully usable by a local AI agent.
The embedded MCP server exposes typed tools for every non-GUI capability,
the CLI covers the complete product surface, and the release adds a third
asset — a small, inert sample demonstration installer.

## Included

- `AppWrap-v1.10.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.10.0-x64-Portable.paf.exe` — real PortableApps.com installer with the custom AppWrap left-pane banner; install it and run `AppWrapPortable.exe`.
- `AppWrap-v1.10.0-x64-Sample-Setup.exe` — inert demonstration of the generated installer UI (welcome, MIT license page with required acceptance, optional + required components, install location, progress, finish page with "Open the install folder" and project-link actions). It installs four small text files under `{localappdata}\Programs\AppWrap Sample` and nothing else; uninstall from Settings > Apps or `AppWrap.exe --cli uninstall --app-id appwrap-sample`.

## Added

- **Full MCP tool coverage.** The embedded server (`AppWrap.exe --mcp`) now exposes 32 tools: the original diagnostics plus typed wrappers for `check_environment`, `inspect_installer`, `check_update`, `list_plugins`, `rollback_list`, `recommend_package`, `template_list`, `telemetry_status` (read-only), and `install_app`, `uninstall_app`, `apply_update`, `self_update`, `rollback_to`, `keygen`, `sign_authenticode`, `create_delta`, `apply_delta`, `save_receipt`, `template_export`, `template_import`, `telemetry_set`, `finish_action`. Every wrapper delegates to the same CLI boundary; `appwrap_command` still reaches every public CLI command. GUI-only capabilities (file/folder dialogs, opening Explorer, Studio preferences) remain desktop-only by design.
- **Sample demonstration installer.** Built and Ed25519-signed with the release key by the tag-guarded packaging pipeline (`packaging/sample/`), verified in-pipeline, and published as a release asset. See the README for the verification steps.
- **Agent guide.** `AGENTS.md` documents the MCP entry point, CLI surface, safety contract, and verification commands for local AI agents.
- **CLI reference completeness.** `sandbox` is listed in the CLI help text as the simulated alias of `preview`.

## Changed

- **Release contract is now exactly three assets.** The tag-guarded workflow uploads Setup, Portable PAF, and Sample Setup; `verify-release-assets.ps1`, `verify-release.yml`, the CLI/MCP and packaging test suites, and these notes all assert the three-file set.
- `scripts/test-cli-mcp.ps1` now requires all advertised MCP tools by name and exercises diagnostics and a dry-run install over stdio.

## Engineering safeguards

- All GitHub Actions remain pinned to immutable commit SHAs; the
  tag-guarded release workflow rebuilds all three assets, verifies the Setup
  and Sample overlays and the PAF structure/banner, uploads only the three
  allowed files, and appends SHA-256 hashes to these notes at publish time.
- ZIP extraction remains on `zip` 9.0.5 (deflate only) with
  `enclosed_name()` + `safe_join` and the v1.6.0 caps (4096 entries,
  256 MiB per file, 2 GiB total, 1000:1 ratio).
- v1.3.0 – v1.9.0 release assets are immutable and remain unsigned;
  v1.10.0 is likewise published **without** Authenticode (no certificate is
  available), and the Setup and Sample overlays use Ed25519.
- The packaging script fails the release if the Sample installer fails its
  overlay, runtime-hash, or archive-hash verification.

## Verification

- Linux/Windows Rust suites, CLI/MCP stdio tests (extended tool-name
  assertions, environment/inspect/telemetry probes, dry-run install),
  portable launcher lifecycle, and packaging tests (repointed at
  `release-v1.10.0.yml`) cover the change; a11y/contrast gates unchanged.
- The tag-driven Windows release workflow rebuilds all three assets,
  verifies the Setup and Sample overlays and payloads and the PAF structure
  and compiled custom banner, uploads only the three allowed files, appends
  SHA-256 hashes, and publishes the release.
- Interactive PAF installation/upgrade, WebView2 GUI behavior, services,
  firewall integration, plugins, rollback, updates, and Authenticode still
  require qualification on real Windows 10/11 hosts.
