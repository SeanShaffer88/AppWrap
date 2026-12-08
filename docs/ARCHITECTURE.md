# Architecture

## Compilation pipeline

`appwrap-compiler::compile_text` parses and validates a manifest, resolves every source below an explicit source root, checks declared sizes and SHA-256 hashes, and writes compressed chunks to a temporary payload stream. `appwrap-core::archive::ArchiveWriter` creates the deterministic `AWRAPKG1` archive and removes its payload scratch file after publication.

The output installer is a copy of the supplied Windows runtime template followed by the archive and a fixed-size overlay trailer. The Ed25519 signature covers:

```text
"AWRAPKG1 overlay signature v1" || runtime_template_sha256
    || archive_sha256 || manifest_sha256
```

`append_overlay` copies the runtime first and the archive second. The payload scratch path and final archive path must be distinct; the compiler now enforces this by construction.

The final `.exe` and `.build.json` record are published only after archive creation, overlay signing, and whole-output hashing succeed. Publication uses a same-directory temporary file and a backup/restore sequence.

## Runtime transaction

1. Resolve scope and installation root from the request, manifest, and default paths.
2. Verify the complete embedded archive and payload signature before changing the host.
3. Plan components, conditions, features, shortcuts, actions, and finish actions.
4. Snapshot registry/environment/integration state and start an install journal.
5. Verify and extract authenticated chunks to staging, then move files into place.
6. Run approved custom actions and apply shortcuts/services/firewall/environment changes.
7. Write the receipt, emit health/summary events, and finalize the journal.

A failure restores the prior installation from the journal and retained staging data. The current implementation is intentionally conservative: an in-progress transactional stage cannot be interrupted safely through the UI.

## Format boundaries

- `AWRAPKG1`: archive header, manifest, chunk descriptors, compressed/encrypted payload.
- `AWDELTA1`: deterministic 4 KiB block-copy delta with source/target hashes and tamper detection.
- Overlay trailer: archive offset/length, runtime/archive/manifest hashes, signature, public key, and key id.
- Receipt: installed version, scope, root, component set, integrity metadata, and journal information.

The archive reader bounds file reads, validates descriptor sizes and chunk ordering, rejects path traversal, and verifies full-file hashes after extraction.

## UI boundary

The front end is framework-free JavaScript. It never receives filesystem credentials or executes package-authored commands. Tauri commands validate manifests, return bounded branding/license assets, emit install events, and bind every install request to `std::env::current_exe()`. Finish-action roots are resolved from the install receipt, with an explicit non-empty caller root as fallback and the manifest default as final fallback.

## Automation and diagnostics boundary

`appwrap-service` contains the headless Studio operations: manifest analysis,
source scanning, environment reporting, signing-key creation, template handling,
and receipt save/verify. `src-tauri/src/studio.rs` is only the command/native
dialog adapter over those services.

`appwrap-cli` owns the manual command parser and the embedded MCP stdio server.
The MCP adapter implements newline-delimited JSON-RPC directly to avoid an SDK
or network dependency. Focused tools map to CLI invocations, while
`appwrap_command` preserves access to the full public command surface. Each
invocation runs in an isolated child of the same executable with `--cli`,
`--json`, and `APPWRAP_HEADLESS=1`; no shell is involved and stdout remains
protocol-only in the parent.

`appwrap-core::logging` provides timestamped redacted JSONL and bounded tail
reads. All writers use the same local app-data path, which the portable launcher
redirects below `Data`. Logging is best-effort. Native desktop detection and
path opening stay in the Windows platform adapter; MCP never invokes them.

## Platform boundary

Core, compiler, delta, cryptography, and manifest tests run on Linux. Windows integration is isolated under `crates/runtime/src/platform/windows.rs`; non-Windows builds use a stub that returns explicit unsupported errors. Windows behavior must still be exercised on real Windows hosts.
