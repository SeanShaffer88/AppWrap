# The four-stage conversion pipeline

AppWrap converts installers and archives into PortableApps format through
a four-stage pipeline with an explicitly optional isolation dependency. The
audit (`docs/AUDIT.md`) is the pipeline's evidence model; this document
describes the machinery around it: what is pinned, what runs where, and
what happens when a piece is missing.

| Stage | What happens | Where it is described |
| --- | --- | --- |
| 0 | Optional, unchecked Sandboxie-Plus setup component | This document |
| 1 | Ingestion: extraction engines unpack the source | This document + `docs/AUDIT.md` |
| 2 | Autonomous sandboxed profiling in Sandboxie-Plus | This document + `docs/AUDIT.md` |
| 3 | Configuration & asset synthesis (draft profile, splash) | `docs/AUDIT.md` + this document |
| 4 | Compilation (PAL / PAF) + Sandboxie leak verification | `docs/TEST-HARNESS.md` + this document |

## Runtime dependency bundle

The release payload is self-contained for Windows 11 x64. It includes the
.NET and Windows Desktop runtimes and their notices, and AppWrap's required
runtime packaging engines (Inno Setup, PortableApps Packaging Builder, and
the PAL/NSIS compiler backends). The optional extraction engines in Stage 1
are not required to create packages; when present, they are also copied into
the payload.

Windows system APIs and Windows PowerShell are supplied by the supported
operating system, not AppWrap. Sandboxie's kernel driver requires the
Windows UAC prompt; an installer cannot bundle or suppress that OS consent.

## Offline and isolation boundary

AppWrap authoring/building and default AppWrap installation remain offline and require no signing certificate. Generated installers may perform only their explicitly configured runtime downloads. Developer preparation of pinned backends is a separate operation; distribution assembly reads prepared local inputs and never downloads missing dependencies.

## Stage 0 — explicit optional dependency setup

Sandboxie-Plus is optional. Default AppWrap Setup does not download or install it. The unchecked component label explains that selecting it downloads an installer and installs a driver with administrator approval. Unattended administrators may explicitly select `/INSTALLSANDBOXIE`; unattended default installation leaves it unselected. Existing installations are detected before any download. Exact supported-version detection leaves them unchanged and is not runtime readiness proof. Unsupported, newer, unreadable or partial existing installations are retained with manual compatible-setup guidance; the bootstrap never upgrades, downgrades or repairs them automatically.

- **Detection** uses the official installer's own facts: the Inno Setup
  uninstall key `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Sandboxie-Plus_is1`
  (its AppId is "Sandboxie-Plus"), the `SbieSvc` service key under
  `HKLM\SYSTEM\CurrentControlSet\Services`, and `Start.exe` in the
  install folder (default `C:\Program Files\Sandboxie-Plus`).

A selected bootstrap uses the pinned architecture-specific official release URL and verifies the recorded SHA-256. The x64 installer hash matches the official release asset; hashes identify bytes and do not prove runtime readiness. No ARM64 hash is pinned, so that bootstrap remains refused. Failure leaves AppWrap installed, records the dependency failure locally, and makes requested isolated execution unavailable. There is no implicit host fallback or hidden elevation inside authoring/building.

### The Sandboxie lock

One lock, in code: `SandboxieLock.Pinned`
(`AppWrap.Core/Pipeline/PipelineLocks.cs`). The NSIS defines at the top
of `tools/AppWrap-Setup.nsi` mirror it for compile time; update all
three places (lock, script, this table) together.

| Fact | Value |
| --- | --- |
| Pinned release | Sandboxie-Plus **1.19.1** (Classic core 5.74.1), exact supported x64 adapter |
| Release page | https://github.com/sandboxie-plus/Sandboxie/releases/tag/v1.19.1 |
| x64 asset | `Sandboxie-Plus-x64-v1.19.1.exe` |
| ARM64 asset | `Sandboxie-Plus-ARM64-v1.19.1.exe` (name per the official installer script's OutputBaseFilename pattern) |
| x64 SHA-256 | `443B528766F4E6448632FD94AFA7DF5D9E1C52E13940DB79139D4070DA3AA384` — matched to the official v1.19.1 x64 Plus release asset; the optional bootstrap refuses a mismatch. This does not qualify installed file signatures, services, policy or runtime behavior. |
| ARM64 SHA-256 | Not pinned (bootstrap refuses automatic install on ARM64) |
| Silent form | Inno Setup: `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-` |
| Source and license | Separate GPL-3.0 vendor dependency. This AppWrap release does not embed its installer or source archive. The explicit optional setup component downloads the pinned official installer; that vendor distribution supplies its license and source information. |

## Stage 1 — ingestion engines

Three extraction engines are pinned as **optional backends**, prepared
the same way as the PortableApps backend: a maintainer runs
`tools/Prepare-EngineBackend.ps1`, which downloads each official
archive (or takes local copies), verifies what can be verified, extracts
it *statically* (archives are never executed), and lays the result out
under `third_party/engines/{7zip,innoextract,lessmsi}` with a
`provenance.json` per engine. The lock is `ExtractionEngineLock`
(same file as the Sandboxie lock).

| Engine | Pin | Archive | Hash status |
| --- | --- | --- | --- |
| 7-Zip (Extra, standalone console) | 26.06 (2026-11-06) | `7z2606-extra.7z` from the ip7z/7zip GitHub release | No SHA-256 published on a citable source — Unverified; the prepare script records the observed SHA-256 in provenance |
| innoextract | 1.9 (2020-08-09) | `innoextract-1.9-windows.zip` from constexpr.org/innoextract | Official **MD5** `72d0d0dd874b6236eaa44411f4470ee1` published by the project and **verified** by the prepare script; no SHA-256 published — Unverified |
| lessMSI | 2.12.9 (2026-04-02) | `lessmsi-v2.12.9.zip` from activescott/lessmsi releases | No SHA-256 published on a citable source — Unverified; observed hash recorded in provenance |

Wiring (`EnginePlanner` + `StaticAuditor.AuditExeWithEnginesAsync` /
`AuditMsiWithEnginesAsync`, behind the `IExtractionRunner` seam):

- **NSIS** payloads and MSI wrappers → 7-Zip extraction.
- **Inno Setup** → innoextract (7-Zip cannot unpack Inno; innoextract
  1.9 covers Inno Setup up to 6.1.x — newer Inno formats degrade).
- **MSI** → the existing table inventory, complemented by a lessMSI
  payload extraction whose files go through the same classification.
- Extracted payloads flow through the existing folder inventory and
  finding classification unchanged.
- A missing engine, or an engine that cannot open the source, degrades
  to the pre-engine behavior — family identification plus an explicit
  static-audit-limited finding. Never an error, never a guess.

CLI: `audit <source> --engines`. The wizard separately offers isolated execution
or explicitly acknowledged host observation; unavailable isolation is refused.
Engine selection remains a distinct static-pass choice.

## Stage 2 — explicitly isolated profiling

The isolated runtime route requires installed Sandboxie-Plus and its supported SbieIni tool. It uses a unique owned `AW_<GUID>` box with a scratch file root. Every configuration set, Start reload and selected-setting readback is bounded/checked before launch. A failed readback stops execution. Direct global-INI append is not a fallback.

Installer and optional app execution use the same owned box. Strict `Start /box:<name> /listpids` count/PID parsing waits for all boxed members under the run deadline; timeout/cancellation terminates only that owned box. Configuration release removes only the recorded owned section, reloads and confirms absence. Unknown release/lifetime status retains scratch paths and diagnostics rather than claiming cleanup.

Harvested files map to host/PAL locations for draft synthesis. Offline boxed-registry decoding is currently unsupported and becomes an explicit hard coverage-limitation finding; no hidden privileged hive load occurs. Selected box settings/membership do not prove all effective global-template behavior or every host write. BlockNetworkFiles is not general network isolation.

An unavailable explicitly requested isolated route is refused. Direct host runtime observation requires its separate explicit acknowledged choice and retains the limits in [AUDIT.md](AUDIT.md).

For `.zip`, the safe extractor unpacks to the requested payload folder; the user selects an executable, which runs once in the box with the payload folder as its working directory. The extracted payload is kept for the next build step.

## Stage 3 — synthesis extensions

The draft-profile synthesizer (`docs/AUDIT.md`) gained the pipeline's
cleanup and repair rules:

- **Leftover vendor directories** → `[DirectoriesCleanupIfEmpty]`:
  the vendor parent of a redirected AppData folder (redirecting
  `%APPDATA%\Vendor\App` leaves the empty `%APPDATA%\Vendor` shell),
  and ProgramData vendor folders — ProgramData cannot be redirected by
  a per-user portable, so those are cleanup-only, with a note saying
  exactly that.
- **Dynamic path replacement**: a hardcoded absolute path found in a
  payload config file becomes a `[FileWrite]` Replace rule when the
  path tokenizes to a PAL form — at launch PAL rewrites the literal
  machine path in that file to the portable equivalent. Paths that do
  not tokenize stay unmapped, with the finding visible.
- **Branding splash**: when a package supplies no sidebar image, the
  compiled-portable flow composites the standard PortableApps branding
  splash from the wrapped app's icon and name (`SplashSpec`:
  164×314 24-bit BMP, `PortableApps.comInstaller.bmp`, the slot a
  supplied sidebar image otherwise fills), via
  `ImageAssets.WriteSplash`. A supplied sidebar image always wins.

## Stage 4 — compilation and explicit package observation

Compilation is an offline operation over captured validated source/assets and pinned local backends. It never launches a packaged app. Source/runtime approvals cannot authorize compiler-time process execution, external host file reads or network access.

Package observation is a separate action through TestHarness. Both host and isolated modes observe only documented scratch file roots and optional selected registry roots; a clean limited observation is Incomplete, not proof of zero escaped writes. Reports distinguish boundary/backend, coverage loss, tracked lifetime, detected violations, required cleanup status and retained recovery paths. Direct host launches use suspended owned job assignment before resume; isolated runs query boxed process membership separately. Failure/cancellation keeps its primary identity and attempts a durable partial harness report at the selected path. See [TEST-HARNESS.md](TEST-HARNESS.md).

## Evidence level

**Configuration validated** on a non-Windows host (`PipelineChecks`):
the locks' shape, engine planning, engine-backed audit through a fake
runner, path mapping, box config generation and updates, zip runtime flow
through a fake sandbox, registry failure reporting, harvest classification,
the synthesis extensions, the splash spec, and the harness's Sandboxie
verdict through a fake sandbox.

The November28 remediation and targeted fixes have source-review evidence. Earlier fixture checks concern their original snapshots. No updated product build, test, probe, GUI, installer or lifecycle execution has occurred during this implementation phase. Native job ABI/lifetime, actual Sandboxie commands/readback/release, source-policy adverse compiler cases, package installer lifecycle/branding, resource/performance measurements and integrated GUI/CLI behavior remain pending the comprehensive final verification gate. Source inspection does not establish Windows or clean-machine readiness.

**Unverified** (Windows-only runtime): driving SbieIni/Start.exe, the real
engine processes, the imaging layer's splash rasterization, and all
end-to-end behavior on a Windows machine.
