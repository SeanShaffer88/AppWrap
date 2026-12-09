# Dry-run architecture

`ExecutionMode::{Live, DryRun}` selects the side-effect backend for a run.
The wizard and UI are **unaware of the mode** — they read only read-only
metadata (`isDryRun` on `InstallSummary` and the `Simulation Mode — No Host
Changes` banner string) to draw a banner. Every host-touching operation the
installer pipeline can perform flows through one boundary:

```
                         wizard / UI (no mode branches)
                                     │
                          InstallRequest.simulate
                                     │
                       ExecutionMode::for_request()
                                     │
                         from_mode() ── Box<dyn InstallerExecutor>
                          ┌──────────┴──────────┐
                   SystemExecutor        DryRunExecutor
                (real fs/registry/      (zero host writes;
                 processes)              records PlannedAction)
```

Module map: `crates/runtime/src/sink.rs` defines `ExecutionMode`,
`PlannedAction`, the `InstallerExecutor` trait, both backends, and the path
guard (`plan_path`). `SystemExecutor` is a thin delegation to the existing
`platform` helpers (and `transaction::{copy_file, copy_tree, write_bytes_atomic}`).
`DryRunExecutor` contains no code path that opens files outside its own
empty, self-removing temp scratch directory, validates every target
lexically, and rejects any path that traverses outside its root (`..`).

## What the pipeline routes through the executor

Journal/receipt writes (atomic byte path), payload extraction, staging and
root directory creation/removal, file copies and tree backups, shortcut
backup/restore, registry reads/writes/deletes (snapshot + integration),
environment variables, file associations, services, firewall rules, ARP
registration, shortcuts, process creation (PowerShell, executables, plugins),
application launch, `OpenUrl`/`OpenFolder`, process stop (update/uninstall),
rollback and cleanup in `rollback_after_failure` / `rollback_to`, uninstall,
and finish actions. Read-only environment probes (elevation, hardware id,
webview2 availability, architecture) remain direct by design — they mutate
nothing and the pipeline needs them for validation decisions.

## Progress and events

Both backends drive `Progress` events from the same extraction callback, so
the progress UI animates identically. In dry-run mode the pipeline also emits
`step_started` / `step_completed` and, from step handlers that loop, `item_simulated`
(see the `InstallEvent` enum in `crates/runtime/src/model.rs`). The desktop
app renders these in the same log/progress panes as live runs; the finish
screen renders the recorded `plannedActions` grouped by step, with
**Copy Plan** and **Export Plan (.json)** actions.

## Entry points

1. **Standard builds — `--dry-run` CLI flag (testers).** Walks the whole
   pipeline against the normal installer with the dry-run executor:
   `AppWrap.exe install AppWrap-Package.exe --dry-run`, and likewise for
   `uninstall --dry-run`, `rollback to <exe> <version> --dry-run`,
   `update|self-update --dry-run`, and `finish <exe> <index> --dry-run`.
   `--simulate` remains as an alias. Output is annotated with `[dry-run]`.
2. **Sample builds — `demo-dry-run` cargo feature (safe demo).**
   `cargo build --release --features appwrap-runtime/demo-dry-run -p appwrap`
   (or `cargo tauri build -- --features appwrap-runtime/demo-dry-run`)
   produces an installer binary whose default `ExecutionMode` is dry-run and
   which **cannot** be talked back into live mode — no flag, env var, or
   request field re-enables writes. This is the binary that is safe to hand
   to anyone for evaluation.

## Guardrails

- **Single gateway rule.** Step handlers (`install_files`, `extract_payload`,
  `apply_integrations`, `run_actions`, `execute_action`, `execute_rollback`,
  `rollback_after_failure`, `uninstall`, `rollback_to`, `run_finish_action`,
  `IntegrationSnapshot::{capture, save, restore}`) call only
  `&dyn InstallerExecutor` for every mutation. The lint to enforce this
  socially: new host-touching calls are reviewer-visible in `platform/` or
  `sink.rs`, nowhere else.
- **Zero host changes.** Dry-run performs no filesystem writes, no registry
  writes, spawns no processes. Its one filesystem touch is creating and
  removing its own empty scratch dir (`$TMP/appwrap-dryrun-*`). Journal and
  receipt persistence flow through `write_bytes_atomic` on the executor, so a
  dry-run records intent instead of persisting state.
- **Cancellation safety.** Aborting mid-wizard runs the same executor-routed
  rollback path with a `DryRunExecutor`, so even an abort half-way through the
  wizard is completely side-effect-free.
- **Determinism.** Dry-run never reads the real registry/services/firewall
  to build its snapshot; probes return safe defaults ("missing").
- **Trace.** `PlannedAction { step, operation, target, detail?, bytes? }`
  entries accumulate for the session and are returned on `InstallSummary` as
  `plannedActions` (and on `UninstallSummary`), printed with `[dry-run]`
  prefixes by the CLI, and rendered by the desktop finish screen.

## Out of scope (and why)

The PortableApps.com package layout (`AppInfo/appinfo.ini`, NSIS wrapper) is
produced at **packaging time** by the release toolchain
(`scripts/prepare_paf_installer.ps1`), not by the wizard pipeline, and there
is no Rust `generate_portable_ini` step to route yet. If a portable-layout or
Sandboxie/profiling hook ever moves into this runtime, it lands behind
`InstallerExecutor` like every other mutation — the trait is the only legal
place for it. The same applies to future sandbox hooks: a dry-run for them
means "check availability/config read-only and log \"[DRY-RUN] Would run
<hook>\"", never spawning a mutating command.

## Sample payload

No external downloads needed. `ui/examples/minimal.toml` is a complete
synthetic manifest (12-byte `App.exe`, 10-byte `extras.txt`) — the same one
the CI smoke test compiles:

```powershell
mkdir demo-src
Set-Content -NoNewline (Join-Path demo-src 'App.exe') 'hello world!'
Set-Content -NoNewline (Join-Path demo-src 'extras.txt') '1234567890'
cargo run --release -p appwrap-cli --features appwrap-runtime/demo-dry-run -- keygen demo.key
cargo run --release -p appwrap-cli --features appwrap-runtime/demo-dry-run -- compile ui/examples/minimal.toml --root demo-src --output AppWrap-Sample.exe --signing-key demo.key --key-id demo
.\AppWrap-Sample.exe   # full simulated flow: extract, files, integrations — zero host changes
```

The emitted sample installer defaults to dry-run; there is no flag that
flips it back to live. The finish screen lists exactly what would have
happened; `Export Plan (.json)` saves it for inspection.
