# Portable package planning

`appwrap_compiler::portable::plan_portable(&PortableRequest)` is a read-only,
offline capability boundary. The desktop `portable_readiness` command uses the
same API. It never starts a compiler, installer, launcher or application.

The request binds an application ID/version, existing portable source folder,
`.paf.exe` destination, optional ICO/PNG icons, 328×628 BMP left pane, and literal
Launcher/Installer INI text. Assets are bounded, structurally inspected and hashed.
Paths must be local and must not traverse symbolic links or reparse points.
Mapped network drives are rejected before file probes on Windows.

For prepared folders, Studio exposes read-only source metadata inspection and a
**Validate PortableApps Format** check independent of tool discovery. These
report the source or effective appinfo.ini and validate declared launcher
paths and INI values. The effective metadata is applied only to the private
captured source used by Build. Unknown INI keys are retained. A PAF-only build
can use its own project identity; **Both** requires matching Setup/PAF AppID
and version. The PortableApps installer controls the destination, and its
standard Data folder is not a replacement for a Windows Start menu setting.

Toolchain declarations contain an archive SHA-256, version and file/hash/length
inventory. Missing or mismatched members are explicit diagnostics. A matching
member inventory alone does not establish a complete compiler include/plugin/
configuration closure. Readiness now also rejects unlisted files and missing
members, requires the reviewed Installer 3.9.26 / PAL 2.2.9 archive identities,
and reports `ReadyToBuild` only after these checks. Readiness remains `NotBuilt`.

No automatic downloads or AppWrap-specific launcher fallback exist. Imported
auto-included NSIS hooks remain unauthorized. INI text is retained as data,
with a content hash; parsing it for planning does not establish that PAL has
consumed or implemented its rules.

`portable::build::compile(BuildRequest)` captures source and tool trees, applies
selected artwork/INI configuration, invokes the real official PAL compiler when
configured, and invokes the official Installer. Missing tools fail offline;
nothing is downloaded. Imported automatic compiler hooks are rejected. The stock
PAL enumeration path currently requires ASCII Launcher.ini; non-ASCII rule text
is rejected rather than silently corrupted. INI values containing NSIS compiler
interpolation/control syntax are rejected before tool execution.

An optional Setup input produces Both from the same captured source, with matching
app ID/version. All outputs and receipts are prepared and hashed first. Existing
destinations require exact reviewed path/SHA/length identities; absent destinations
use no-replace publication. A flushed identity-bound publication map precedes
replacement. Handled errors attempt independent restoration; changed/unknown files
and unresolved backups remain with explicit recovery errors. This is not a claim
of power-loss pair atomicity. Compiler processes use a private suspended-start
Windows Job, including descendant lifetime and timeout termination.

Source/tool snapshots, raw logs, request, inventory and publication map are retained
in the returned corresponding-source directory. They must accompany any modified
GPL tools under their applicable license; no source offer is inferred from a URL.
The returned `Built` status alone does not establish installation, persistent
state restoration, relocation, upgrade, artwork fidelity or runtime portability.

## Scoped qualification evidence

On Windows 11 x64, the Rust example built paired offline v1/v2 PAF and per-user
Setup artifacts for the reviewed AWProbe fixture using PAL 2.2.9 and Installer
3.9.26. Both controlled lifecycles passed. The v2 PAF contained byte-identical
generated Launcher.ini, the custom PE icon and configured left-pane BMP.

The PAF GUI upgrade preserved portable file/key counters across runs 1–6 and
restored the preexisting host counter 42. A C: to E: move required path
confirmation. Setup install/update ran through the CLI; receipt-based uninstall
deregistered the installation while preserving modified and unknown files. The
run reported retained rollback backup and uninstaller files; it does not prove
zero leftovers. The final Rust batch passed 128 tests.

This evidence covers that fixture and those tool versions. Native injected
rollback failures were not exercised. It does not establish arbitrary application
portability, machine-wide/elevated installs, power-loss recovery or blanket
compatibility. Sandboxie capture scope and retained evidence are documented in
`docs/SANDBOXIE-CAPABILITY.md`.

This original module follows the repository license. Official PortableApps tools
are separate dependencies with their own licenses and corresponding-source duties.
