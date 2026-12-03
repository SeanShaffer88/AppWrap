# AppWrap delivery status

The current work combines the November 28, 2026 audit remediation with the subsequent autonomous-portabilization integration. The approved [architecture and acceptance plan](audit-remediation-plan.md) remains canonical for R1–R11; [tasks/todo.md](../tasks/todo.md) records its gates. Future tooling below is queued after the current tests and fixes.

## Current evidence

This is an evidence snapshot, not an integrated-delivery sign-off. Intermediate managed builds, regression tests and actual packed-module consumers have passed for their recorded source snapshots. Controlled GUI checks also have scoped evidence. The current isolated conversion matrix is incomplete: an owned Inno run reached execution but did not satisfy the required lifetime check; diagnosis and private outcome reporting are in progress. These results do not qualify arbitrary conversion, the remaining runtime cases, or the current integration as a whole. Earlier reports and release evidence apply only to their named snapshots.

The user requires all known implementation in each affected batch to finish before execution. Independent source review precedes the corresponding builds and batched verification; unchanged passing evidence is reused.

## Required delivery

1. Close every R1–R11 finding in the audit: explicit execution boundaries, owned process lifetime, honest observation coverage, durable partial reports, cleanup and publication recovery, and identical dry-run/build validation.
2. Provide complete schema-4 project/session persistence, canonical document drafts and Standard/Advanced consumers without lost edits or implicit writes into input folders.
3. Use one immutable reviewed plan and captured source/artwork snapshot for every requested output. Support raw applications, existing PAF projects and actual supported portable capability families.
4. Connect reviewed standard and portable runtime code to real compiler consumers through closed compiler-input policies. Preserve unsupported source with actionable export-only explanations.
5. Deliver actual custom application/setup icons and left-pane artwork, exact previews, PAF-retained assets and a consumable reviewed offline branding recipe.
6. Complete batch builds, organization policies, optional local scratch, interruption recovery, CLI parity, redacted records and transparent progress/cancellation results.
7. Complete independent integration review and comprehensive final verification: actual builds, regression tests, packed-module consumption, GUI and resource inspection, offline behavior, fresh install/upgrade/uninstall, data preservation, failure/recovery and measured performance.
8. Reconcile failures, obtain independent final sign-off and publish only verified artifacts/source/notices/manifests. No alpha tags or releases.

## Limits to state accurately

AppWrap cannot guarantee portability for every arbitrary application. Drivers, services, machine-wide requirements and application-specific state need explicit supported handling and runtime evidence. A debugger is outside this remediation. Sandboxie is optional and installation is explicit; missing isolation never authorizes a host fallback. Runtime downloads authored into generated installers are distinct from offline AppWrap builds.

Historical qualification documents remain evidence records, not current completion claims. Current status must be read from the delivery checklist and final verification record when that record exists.

## Future tooling: one pipeline, reusable tools

Queue this work after the current integration tests, fixes and evidence review. Integrate it into the next custom-code phase by extending canonical Core/Build modules and their shared GUI/CLI consumers. Small MSI extractors, EXE-to-PAF utilities and format transformers should be thin tools over the same recognition → inspection/extraction → explicit state mapping → metadata/profile generation → build → validation pipeline. They must not introduce separate conversion engines or bypass execution/recovery boundaries.

The following ten families describe future acceptance targets. Existing source is a starting point, not proof that every listed capability is delivered or runtime-qualified.

| Tool family | Existing source-backed starting point | Future gap and acceptance limit |
|---|---|---|
| PortableApps compatibility/API wrapper | Core project/layout/profile models, `PafValidator`, Build compiler adapters | Expose a versioned **local** adapter for documented files and pinned tools, with compatibility diagnostics and independent packed-module consumers. Do not assume an undocumented remote PortableApps API. |
| Installer converter and small extractors | Core `StaticAuditor`, MSI table models; Build `WindowsMsiReader` and portabilization coordinator; CLI `audit` and conversion entry point | Recognize supported MSI/EXE containers, extract files/resources/metadata with provenance, and distinguish static observations from isolated registry/filesystem evidence. Add small MSI-dependency and EXE-to-PAF front ends to this pipeline. A `.bin` extension is opaque vendor data until its actual format is recognized; generic header/footer stripping is insufficient. |
| Format transformer | Core schema-4 projects, profiles and `PafLayout`; Build standard/portable output paths | Transform a canonical project into supported outputs with an explicit loss/capability report. PAF layout and `.paf.exe` remain the PortableApps target. ZIP may be a generic archive export; APPX is a separate Windows format, not a PAF installer, and no certificate-dependent APPX workflow is committed. Renaming an EXE is not conversion. |
| Dependency resolver, report and integration | Static audit/PE/MSI observations, pipeline locks and build planning | Produce an evidence-linked graph separating bundled libraries, runtime prerequisites, optional components and unresolved dependencies. Resolve from approved local caches/imports; report architecture/version conflicts and require supported integration rather than inferring arbitrary dependencies from appinfo fields. |
| Metadata generator | Build `PortabilizationMetadata`, project scaffolding and INI models | Generate proposed names, versions, icons and supported configuration fields from traceable inputs; expose uncertainty and permit review. Accept only validated, compiler-safe values and preserve unsupported/unknown source fields. |
| Installer builder | `PortableBuild`, standard installer options and shared CLI `build`/`recipe build` | Extend supported installer options through the canonical planner and pinned offline compilers. Verify install/upgrade/removal, data retention and recoverable publication for each supported family; build success alone is insufficient. |
| Version updater | Project version fields, metadata and reproducible build records | Compare versions from local cached/imported artifacts, notify about differences and preview a transactional project update. Preserve application data and rollback/recovery records. No implicit AppWrap web checks or unattended replacement of installed dependencies. |
| Launcher builder | Portable profile planner/validator, runtime recipes and PAL compilation | Add reusable configuration and preview tools for supported executable launchers, arguments, settings and state restoration. Validate real relocation/exit/failure behavior. A BAT entry is not a drop-in executable for the stock PAL launch contract. |
| Dependency installer creator | Standard installer configuration and explicit runtime prerequisite handling | Author reviewed optional prerequisite steps with missing/unsupported/unknown states, architecture checks and preservation of existing installations. Build offline; any generated-installer runtime download must be explicitly configured, pinned and disclosed. No implicit host installation during authoring. |
| AppInfo editor | Canonical document drafts, `IniDocument`, profile workspace and `project`/`profile` validation | Provide a focused editor sharing the existing project state, format-version validation and unknown-field round trip. Keep `appinfo.ini`, optional `installer.ini` and launcher INI responsibilities distinct; editing metadata does not establish portability. |

Converting a setup file or portable zip into a *proper* portable starts with the two-pass audit in `docs/AUDIT.md`: a read-only static pass (zip extraction and inventory, MSI tables through the `IMsiReader` seam, installer-family identification) and an explicit runtime pass — a host route for setup files, and a Sandboxie route for setup files or a selected zip executable. Missing Sandboxie or a failed registry capture stops the sandbox route instead of falling back to the host. Findings synthesize a **draft portable profile**, validated by the ordinary validator/planner and opened in the profile workspace for review; imports never grant trust, and the draft builds only after the user saves it. **Configuration validated** (classification, parsing, snapshot diffing, synthesis, fake-sandbox zip launch, registry-capture failure, CLI surface); the real msi.dll reader, registry provider, silent installs and all Windows runtime behavior **Unverified**.

### Format and offline contract

Use the [current PortableApps.com Format specification](https://portableapps.com/development/portableapps.com_format) as the versioned authority; the [directory layout reference](https://portableapps.com/manuals/PortableApps.comLauncher/ref/paf/layout.html) describes `App`, `Data` and `Other`. Configuration includes `App/AppInfo/appinfo.ini`, optional `App/AppInfo/installer.ini`, and launcher configuration under `App/AppInfo/Launcher`. The [AppInfo reference](https://portableapps.com/manuals/PortableApps.comLauncher/ref/paf/appinfo.html) and [installer reference](https://portableapps.com/manuals/PortableApps.comLauncher/ref/paf/installer.html) define their separate fields; compatibility with an older manual must not be presented as support for every newer format feature. Distributable PortableApps installers use `.paf.exe`.

AppWrap authoring, planning and building remain fully offline and require no certificate. Dependency/version operations use local cached or explicitly imported artifacts, offline comparison and local notifications. They must not silently make web requests. Explicitly configured runtime downloads by a generated installer remain a separate permitted capability. Reuse existing dependency/source/license records; preserve unknowns, user data and recovery evidence.

### Phasing and proof

1. Finish the current runtime, recovery and delivery gates before starting this queue.
2. Specify the shared local contracts and compatibility matrix; add recognition, dependency reports, metadata/AppInfo editing and narrow reusable inspection tools first.
3. Extend launcher/installer/transformer and dependency-installer consumers through the same reviewed plan; add local version-update workflows without a second state model.
4. Batch verification after implementation: static fixtures and real packed-module consumption, then affected GUI/CLI and explicitly owned runtime cases. Report unsupported formats, unresolved dependencies and incomplete portability honestly; never promise arbitrary applications will become portable.
