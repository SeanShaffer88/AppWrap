# Sandboxie capability inspection

The optional read-only service entry point is
`appwrap_service::sandboxie::probe_sandboxie(&SandboxieProbeRequest)`.
The core request and response types live in
`appwrap_core::portability_analysis`.

An explicit installation directory takes precedence. Without one, the provider
checks only `Sandboxie-Plus` beneath the current process's standard Program Files
environment paths. It does not search PATH, scan home folders, load libraries,
invoke Sandboxie, install drivers, change services, elevate or use the network.
Remote, relative, device and reparse-point installation paths are rejected.

The fixed candidate files are `Start.exe`, `SbieSvc.exe` and `SbieDll.dll`.
Readable regular files with bounded executable headers are hashed using a held
read handle that denies concurrent writes and deletion. The 128 MiB per-file
limit bounds this inspection. Supplied pins require a unique fixed name, exact
length and SHA-256; all three must match before `identityVerified` is reported.
That status describes a binary snapshot, not publisher provenance or permission
to execute. No imported pin establishes trust by itself.

SCM is opened with connect/query-status rights only. The named `SbieSvc` status
is reported separately. Running status does not authenticate its service image,
version, configuration, box isolation or capture compatibility.

Capability probing remains read-only. The separate capture entry point uses
the reviewed historical AppWrap lease/native protocol, not guessed `Start.exe`
creation/deletion switches. It requires the fixed six-file Sandboxie-Plus
1.19.1 / core 5.74.1 cohort, an actual SbieSvc PID/image/creation identity
verified through a held process handle or rechecked OS metadata when access is
denied, and successful running-core `SbieApi_GetVersionEx` evidence for
5.74.1 / ABI `0x57230`. Installed driver file hashes describe installed bytes,
not a measured hash of loaded kernel memory. No certificate API is required.

Each request needs an explicit payload SHA-256 and a new empty local evidence
directory. Caller-supplied box names are refused. The provider issues a random
`AW_` name, proves the section/hive absent, writes `ConfigLevel=10` first with
SbieIni, configures exact private file/key/IPC roots, reloads, and verifies native
roots and effective confinement. Only the reviewed cohort's exact inherited
pipe/IPC/CLSID and Edge preference exceptions are accepted, with corresponding
explicit denies verified in effective policy. Other inherited host-access
exceptions cause refusal; stronger security modes are not disabled.

Only after that lease is established may Start launch the selected payload.
Native membership uses the flat EnumProcessEx PID array and refuses saturation.
Each process must have the issued box/root set, current SID, held PID creation
identity and a creation time after lease issuance. The selected payload must
actually be observed. Wrapper exit alone never establishes payload completion.

Checkpoints require repeated empty membership and rechecked roots/policy.
Files are read only from the verified private box, with no-follow local guards,
file/hash/byte/depth bounds and retained evidence. Registry values are read only
from the owned mounted hive, or a consistent private RegHive copy opened with
RegLoadAppKey. There is no fallback to logical host registry keys. Records retain
raw bytes, value kinds, physical-view labels and observed deletion state.

Declared app-owned directories and HKCU Software keys may produce **proposed**
DirectoriesMove/RegistryKeys mappings and checked portable data copies. Known
folders use PAL tokens rather than the capturing user's absolute path. Rules
are never applied to the current project automatically. Unmapped file changes,
deletions requiring separate semantics, unreadable state, nonzero payload exit,
missed target lifetime or cleanup uncertainty keep the result incomplete.

Cleanup rechecks issued roots and native member identities before stopping any
remaining owned box processes. It removes only the positively owned configuration
using SbieIni and verifies absence after reload. Box storage, journals, raw logs,
registry snapshots and generated state remain deliberately retained for review;
no sandbox delete command or recursive evidence deletion is used. Partial setup
without a proven lease is retained, never inferred to be safe for termination.

## Explicit qualification entry point

The explicit example is `crates/service/examples/sandboxie_capture.rs`.
After independent source review and explicit execution coordination:

```powershell
cargo run --offline -p appwrap-service --example sandboxie_capture -- C:\AppWrapQualification\capture-request.json
```

Example request (replace the hash with the actual reviewed fixture hash; create
a **new empty** evidence directory first):

```json
{
  "installationDirectory": "C:\\Program Files\\Sandboxie-Plus",
  "payload": "C:\\AppWrapQualification\\AWProbe012345abcdef.exe",
  "arguments": [],
  "observationRoot": "C:\\AppWrapQualification\\capture-evidence-001",
  "timeoutSeconds": 30,
  "boxName": null,
  "expectedStartSha256": null,
  "expectedPayloadSha256": "REPLACE_WITH_REVIEWED_FIXTURE_SHA256",
  "fileScopes": ["C:\\Users\\Owner\\AppData\\Roaming\\AWProbe012345abcdef"],
  "registryScopes": ["HKCU\\Software\\AWProbe012345abcdef"]
}
```

Exit 0 requires a complete scoped checkpoint and confirmed owned configuration
removal. Exit 2 means refusal/incomplete; inspect retained evidence before any
explicit retry. A capture checkpoint is **not** qualification of PAL relocation,
settings persistence, preexisting-host restoration, upgrades, interrupted exits,
other applications or whole-host cleanliness. Those require separate fixtures.

Native declarations follow the official versioned
[sbieapi.h](https://github.com/sandboxie-plus/Sandboxie/blob/v1.19.1/Sandboxie/core/dll/sbieapi.h)
and [my_version.h](https://github.com/sandboxie-plus/Sandboxie/blob/v1.19.1/Sandboxie/common/my_version.h).
## Scoped qualification evidence

On Windows 11 x64 with Sandboxie-Plus 1.19.1, the reviewed AWProbe fixture was
captured with its app-owned file and HKCU counter. The successful capture retained
its evidence and generated proposed PAL configuration; its owned Sandboxie
configuration and mounted hive were absent afterward. No links were followed:
the exact owned Classes alias was skipped and its physical sibling inspected.

The resulting paired offline packages used PAL 2.2.9 / Installer 3.9.26 and the
Rust compiler example for v1/v2. The controlled PAF and per-user Setup lifecycles
passed. The PAF GUI upgrade preserved portable file/key counters across runs
1–6 and restored the preexisting host counter 42. Moving from C: to E: required
path confirmation. The v2 PAF contained byte-identical generated Launcher.ini,
a custom PE icon and the configured left-pane BMP.

The final Rust batch passed 128 tests. These results qualify the reviewed fixture
and versions, not arbitrary applications, injected native rollback failures,
elevated or machine-wide installs, or whole-host cleanliness. Setup retention and
uninstall limits are recorded in the compiler's portable-package documentation.
