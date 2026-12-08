# Security model

## Trust boundaries

Package manifests, payload files, plugins, branding assets, custom actions, and local update feeds are untrusted input. The compiler verifies source paths and declared hashes before archive creation. The runtime verifies the complete embedded archive before staging or host mutation.

The embedded Ed25519 key identifies the package signer. Pin the public key with `--trusted-key` or the installer UI trust mechanism. An unpinned signature proves internal consistency, not publisher identity. Authenticode signing is recommended for distribution but remains a separate Windows trust signal.

## Path and resource safety

- Manifest sources are confined to the compile source root.
- Archive destinations reject absolute paths, drive/UNC syntax, traversal, empty segments, control characters, and unsupported tokens.
- Extraction verifies chunk hashes, ordering, sizes, full-file hashes, and archive length.
- File reads are bounded; archive chunk sizes are limited to 64 MiB.
- Destination roots are canonicalized where they exist and checked before extraction.
- Process execution uses argument vectors. Package-authored strings are not interpolated into a shell command.

## Privileged operations

Per-machine installation requires elevation. Actions with `require_approval`, elevated/system run-as, PowerShell, plugins, services, firewall changes, and registry/environment mutations require explicit approval. The UI displays the action kind and run-as identity before approval.

WebView2 bootstrap assets are accepted only from the signed archive. Optional WebView2 configurations fail closed when the UI cannot be provided.

## Rollback and update safety

Registry/environment/integration state is snapshotted before mutation. Install journals and staging data support restoration after failure. Updates require signed local packages; rollback selects only versions older than the installed version. Atomic publication preserves the previous output if rename fails.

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
