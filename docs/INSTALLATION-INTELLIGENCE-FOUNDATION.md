# Installation intelligence: foundation and capability audit

Baseline: AppWrap 1.16.0, source `509a66f482bd2530dae9de0218efe4ed4fe7f9e2`. This is a source and shipped-evidence inventory, not certification of everything the manifest can express.

| Area | Existing work to reuse | Gap / next verification |
| --- | --- | --- |
| Inspect | `service/source_scan.rs` and `source_metadata/` already read file inventories, PE metadata and bounded PortableApps data. | Extend evidence and dependency graph rather than launch input binaries. Native malformed-file and I/O bounds remain separate from parser unit tests. |
| Logic and impact | `core/planner.rs` selects components, files, prerequisites and actions for an evaluation context. The v1 Studio/CLI planner is deliberately read-only. `service/lib.rs` has a build-machine forecast. | Separate authored traits from evaluated effects. Unify operations consumed by preview, compiler and runtime before adding new execution. |
| Typed integration | Existing manifest sections and runtime handlers cover prerequisites, registry/environment, associations/shortcuts, services, firewall, and custom actions. | Verify each lifecycle/ownership boundary; presence in the schema is not proof of repair, exact rollback or compatibility. Fonts, scheduled tasks, COM, signed drivers, general ACLs and versioned recipes need distinct gated capability work. |
| Rehearsal/recovery | Runtime simulation, transactional installer, journal, ownership and retained-directory logic already exist. Compiler has separate output publication recovery. | Exercise fault injection and recovery using the same operation identities as planning, not an independent simulator. Match evidence to candidate digest and Windows state. |
| Insight and Diagnose | Receipt diff and verification, structured Studio diagnostics, runtime logs, and CLI/MCP entry points exist. | Compare behavior and policy rather than just artifact metadata; preserve evidence/confidence and do not replay imported diagnostics. |
| Composer | Folder inspection and editable source rules exist. | Add reviewable classification and sensitive-file escalation. Never silently change package contents. |
| Deploy/output | Studio and CLI can plan Setup, PAF, or Both; official PortableApps tools remain isolated. | Validate deployment profiles explicitly, especially incompatible persistent host effects and PAF temporary state restoration. |

## First implementation: declared Setup impact

`appwrap --cli --json project plan example.awproj` includes `setupImpact` on Setup and Both. The same typed declaration summary appears as `declaredSetupImpact` in the existing package analysis result used by Studio and automation. This is additive, with no manifest changes or UI redesign. A PortableApps-only project does not receive Setup effects.

The summary reports declared counts, authored default scope, reasons to review elevation, and whether external effects remain uninspected. Counts include conditional/optional declarations; prerequisite checks and their bundled subset are intentionally distinct. It returns no integration names, arguments, paths, registry data or secrets. It does not inspect the target, check privileges, run scripts, add approvals, guarantee rollback, or replace existing resolved runtime behavior. An empty summary is not proof of portability or an assurance that Windows will not be changed.

## Reference mechanisms

- [NSIS execution and exit handling](https://nsis.sourceforge.io/Reference/ExecWait): keep external process outcomes explicit; AppWrap should carry typed executable and argument fields rather than shell strings.
- [Inno Setup registry entries](https://jrsoftware.org/inno-setup/documentation/topic_registrysection.htm): registry view and uninstall behavior are per-entry choices. Treat ownership and rollback separately.
- [WiX bundle authoring](https://docs.firegiant.com/wix3/bundle/): chain prerequisites in explicit dependency order. Do not treat external packages as atomic AppWrap actions.
- [Advanced Installer prerequisite detection](https://www.advancedinstaller.com/custom-prerequisite-detection-criteria.html): explicit searches and conditions are useful. AppWrap's initial policy is local detection, explicit offline bundles, and post-install verification.

No other install engine is adopted. Each added execution capability needs scoped runtime ownership, effects preview, rollback classification, and Windows qualification before release.

## Verified for this slice

- Windows 11: 137 core, service and CLI library tests passed with a lab-only temporary directory and one test thread. An initial parallel run hit a Windows sharing violation in the existing atomic-output test; it passed in the isolated run. No production locking behavior was changed.
- The Windows CLI executable produced matching text and JSON from a synthetic project, preserved project bytes, did not resolve the referenced paths and wrote no output there.
- Strict library Clippy and formatting passed. No new native installation, signing, or system-mutation behavior was added or qualified.

## Declaration-only prerequisite recipes

The next slice adds [schema-v1 local recipe validation](PREREQUISITE-RECIPES.md) for .NET and WebView2 Evergreen. It does not extend the install engine or grant authority to run an offline bundle.
