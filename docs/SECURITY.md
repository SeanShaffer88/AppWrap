# Security model

## Trust boundaries

Package manifests, payload files, plugins, branding assets, custom actions, and local update feeds are untrusted input. The compiler verifies source paths and declared hashes before archive creation. The runtime verifies the complete embedded archive before staging or host mutation.

The embedded Ed25519 key identifies the package signer. Get the Ed25519 public key from a trusted source outside Setup. In Setup, select **Check the publisher signature** and enter this public key. Setup verifies it against the signature and uses it for this window only. In the CLI, use `--trusted-key`. Do not use a public key you copied from the Setup file you want to check. An unpinned signature proves internal consistency, not publisher identity. Authenticode signing is recommended for distribution but remains a separate Windows trust signal; the release pipeline can apply it with the secret-gated `sign-release.yml` workflow (see `docs/RELEASE-SIGNING.md`), and CI verifies hashes after download.

One authorization layer (`crates/runtime/src/policy.rs`) gates install, finish, update, and rollback: payload-signature requirements, per-user/per-machine receipt scope and root resolution, app id and version binding, approval rules, elevation rules, and SYSTEM restrictions are all enforced there rather than per call site. Ambiguous or corrupt receipts fail closed.

## Path and resource safety

- Manifest sources are confined to the compile source root.
- Archive destinations reject absolute paths, drive/UNC syntax, traversal, empty segments, control characters, and unsupported tokens.
- Extraction verifies chunk hashes, ordering, sizes, full-file hashes, and archive length.
- File reads are bounded; archive chunk sizes are limited to 64 MiB.
- Destinations are contained on disk, not just lexically: the nearest existing ancestor of every destination is canonicalized and must stay inside the root, so a junction or symlink planted below the root is refused even when its children do not exist yet. A destination that is itself a link or reparse point is refused.
- Process execution uses argument vectors. Package-authored strings are not interpolated into a shell command. Child-process output is drained into capped memory, and timeouts terminate the Windows process tree.

## Privileged operations

Per-machine installation requires elevation. Per-machine state (`%ProgramData%\AppWrap\State\<app-id>`: journal, receipt, staged payload, rollback backups) is created with, or reset to, a protected DACL (SYSTEM, Administrators, and the elevated installing user: full control; Users: read/execute) before any of it is read, on install, uninstall, and rollback. Because standard users can create folders under `%ProgramData%`, an existing folder or entry that is a junction/symlink/reparse point, a hard-linked file, or owned by anyone other than SYSTEM, Administrators, TrustedInstaller, or the installing administrator is refused with an error naming it, never repaired. Staging is re-verified after extraction, immediately before staged scripts, executables, or plugins can run. Native plugins are hashed through a handle that denies writes, renames, and deletes, and that handle is held until the DLL is mapped, so the verified bytes are the loaded bytes. Actions with `require_approval`, elevated/system run-as, PowerShell, plugins, services, firewall changes, and registry/environment mutations require explicit approval. The UI displays the action kind and run-as identity before approval. Finish actions launch only re-validated token-rooted or relative paths inside installation or well-known roots (`{app}`, `{localappdata}`, `{programdata}`, `{programfiles}`), open URLs restricted to credential-free http(s), and refuse privileged/custom execution without explicit confirmation.

WebView2 bootstrap assets are accepted only from the signed archive. Optional WebView2 configurations fail closed when the UI cannot be provided.

## Rollback and update safety

Registry/environment/integration state is snapshotted before mutation. Install journals and staging data support restoration after failure. Updates require signed local packages; rollback selects only versions older than the installed version. Atomic publication preserves the previous output if rename fails. Updates resolve the receipt-bound installation scope and root rather than trusting CLI arguments, and they carry the installed receipt's license acceptance forward. License acceptance is enforced when the manifest requires it and recorded in receipts.

## MCP and CLI automation boundary

The embedded MCP server is a local stdio transport, not an authenticated network
service. An MCP client inherits the permissions of the Windows user running
AppWrap. Configure only trusted clients and review requested paths and commands.
Tool descriptions, command output, manifests, receipts, and payload content are
untrusted data, not instructions to widen permissions.

`appwrap_command` exposes the same commands as the CLI; it does not add a bypass
for payload signatures, privileged actions, plugin approval, or elevation.
Headless MCP sets `APPWRAP_HEADLESS=1`, so elevation-required commands fail with a
structured error rather than opening UAC. Commands use argument vectors without
a shell, captured output is bounded, and timeouts terminate the Windows process
tree. Redacted logs must still be reviewed before sharing.

## Reporting a vulnerability

Do not include private signing keys, hardware secrets, or sensitive payloads in a report. Provide the AppWrap version, Windows version, reproduction manifest, command line, and sanitized logs. Contact the repository maintainer privately through GitHub before opening a public issue for an exploitable vulnerability.
