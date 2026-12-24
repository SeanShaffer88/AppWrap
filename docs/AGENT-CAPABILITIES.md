# Agent capability audit

Every registered Studio (Tauri) command, audited against the headless
surface. "MCP (typed)" means a dedicated MCP tool; "MCP (`appwrap_command`)"
means reachable through `appwrap_command` with the named CLI arguments;
"CLI" means `AppWrap.exe --cli <command>`. "—" means intentionally not
exposed; the reason is given.

## Product capabilities — covered

| Studio command | CLI | MCP (typed) | MCP (`appwrap_command`) |
| --- | --- | --- | --- |
| `analyze_package` | `analyze` | `analyze_package` | ✓ |
| `scan_source_folder` | `scan` | `scan_source_folder` | ✓ |
| `discover_source_metadata` | `source-hints` (development builds) | - | Yes |
| `studio_environment` | `environment` | `check_environment` | ✓ |
| `create_signing_key` | `keygen` | `keygen` | ✓ |
| `save_build_receipt` | `receipt save` | `save_receipt` | ✓ |
| `verify_build_receipt` | `receipt verify` | `verify_receipt` | ✓ |
| `validate_manifest` | `validate` | `validate_package` | ✓ |
| `compile_package` | `compile` | `compile_package` | ✓ |
| `preview_install` | `preview` / `sandbox` | `preview_install` | ✓ |
| `start_install` | `install` | `install_app` | ✓ |
| `installer_update` | `check-update` | `check_update` | ✓ |
| `apply_installer_update` | `update` / `self-update` | `apply_update` / `self_update` | ✓ |
| `rollback_versions` | `rollback list` | `rollback_list` | ✓ |
| `rollback_installer` | `rollback to` | `rollback_to` | ✓ |
| `finish_action` | `finish` | `finish_action` | ✓ |
| `recommendations` | `recommend` | `recommend_package` | ✓ |
| `set_telemetry` | `telemetry enable\|disable\|clear\|status` | `telemetry_set` / `telemetry_status` | ✓ |
| `plugin_definitions` | `plugins` | `list_plugins` | ✓ |
| `studio::run_log_path` (path only) | `log path` (path string) | — | ✓ |
| — (log content) | `log tail --lines N` | `read_run_log` | ✓ |

CLI-only extras also reachable via MCP `appwrap_command`: `keygen`, `delta
create|apply`, `sign` (Authenticode via external signtool), `template
list|export|import`, `verify`, `open-output`, `self-update`, and read-only migration `import`.

## Intentionally not exposed — GUI-only

| Studio command | Reason |
| --- | --- |
| `app_mode` | In-memory Studio mode (Basic/Expert) for UI rendering; not a product capability. |
| `system_appearance` | OS dark/light appearance probe used to style the desktop UI; meaningless headlessly. |
| `load_package` | Generated-installer runtime bootstrap: loads this executable's own overlay and branding to render the wizard. Agents use `inspect_installer` / `--cli inspect` instead. |
| `read_asset` | Streams an embedded branding asset to the wizard chrome; internal to installed installers, not a product API. |
| `last_summary` | In-memory record of the previous desktop install run (UI state). Agents receive the full summary in the CLI/`install_app` output. |
| `choose_directory` | Native folder-picker dialog; no headless equivalent. Supply absolute paths instead. |
| `choose_file` | Native file-picker dialog; no headless equivalent. Supply absolute paths instead. |
| `open_output_folder` | Opens Explorer on the host. Reachable via `appwrap_command` (`open-output`) but intentionally not a typed MCP tool; headless clients should prefer paths from tool output. |
| `open_run_log` | Same pattern — opens Explorer. Use `read_run_log` (content) or `log path` (path string) instead. |
| Studio preferences toggles (telemetry consent UI, layout gallery, theme) | Desktop preferences; telemetry itself is scriptable via `telemetry_set`. |

## Rules of thumb for agents

1. `--dry-run`/`simulate` is always available on host-mutating commands
   (MCP: pass `"dry_run": true`).
2. Approval flags (`--accept-license`, `--allow-untrusted`, plugin/action
   approvals) are never auto-added; the agent must pass them explicitly.
3. With `APPWRAP_HEADLESS=1`, elevation-required work fails closed with exit
   code 5 and a structured `elevation_required` error.
4. `appwrap_command` is the escape hatch for allowlisted CLI commands not yet
   wrapped as a typed tool.
