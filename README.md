# AppWrap

AppWrap is a native Windows setup creator and PortableApps.com development suite. Standard mode guides package creation; Advanced mode exposes project documents, launcher configuration and reviewed installer code. Both modes use the same project state.

**Beta status (0.4.0-beta.1):** AppWrap can create a package candidate while automatic portability qualification remains incomplete. Review the result's coverage and recovery details, then test the package with your application before relying on it. A created package is not a claim of complete portability.

The current synthetic fixture verified declared portable data, registry restoration and relocation. Qualification still reported shared Windows registry changes involving TIP `AggregateResults` data outside the declared app state. The cause and responsible process are unknown. AppWrap retains the incomplete result and does not ignore these changes or mark the package fully validated. Other programs and unexercised behavior remain unverified.

Authoring and builds use local tools. Optional Sandboxie setup is opt-in; no runtime dependency is downloaded merely to author or build a project. Detailed captures and diagnostic evidence remain private local files.

## Workflows

- Create a standard Windows setup, a PortableApps installer, both from one captured source, or an uncompiled PAF package folder.
- Start from a raw application folder or an existing PAF project. Existing PAF projects retain their canonical `App`, `Data` and `Other` layout.
- Save a complete versioned project, including inactive choices and unfinished document drafts, separately from a read-only input folder. Switching modes changes presentation and preserves edits.
- Configure portable data handling through launcher rules for directories, files, registry, environment and supported application lifecycle behavior. Review effective configuration and limitations before building.
- Author standard setup sections and runtime Pascal, or portable launcher/installer runtime hooks. Exact source reviews apply to specific bytes and purposes. Unsupported compiler-time constructs remain editable and exportable with an explanation; approval cannot waive build boundaries.
- Choose shared artwork or separate application/setup icons and installer left-pane artwork. Converted previews use the build conversion. PAF exports retain artwork and an AppWrap recipe for a private branded backend; the stock PortableApps wizard has different artwork behavior.
- Review one complete build plan before execution. Batch builds, organization policies, optional local scratch storage, progress, cancellation and recovery use the same planning and publication boundaries.
- Explicitly test or audit a package afterward. A host observation is identified as such. A request for Sandboxie isolation must not silently become a host run.
- Audit a portable `.zip` under Sandboxie isolation: its selected app runs in the box and the extracted payload is kept for the next build. A missing Sandboxie install stops the audit; it never falls back to the host.

These are the remediation's delivery requirements. Their implementation and verification status is tracked in the linked checklist, rather than inferred from this overview.

## Offline operation and trust

Setup's optional Sandboxie component is unchecked by default; selecting it downloads the pinned x64 Sandboxie-Plus release, verifies its SHA-256, and installs it (Windows still asks for UAC approval for its kernel driver). AppWrap works without it; sandboxed audits stop when Sandboxie is unavailable.

AppWrap authoring and building require no account, cloud service, certificate or network access. Required compiler/backend files must already be present and match recorded identities. AppWrap has no telemetry. Generated installers may perform explicitly configured runtime downloads or open an optional developer website.

Sandboxie is optional. Its download/driver installation is a separate, unchecked setup choice with an explicit unattended opt-in. Editing, building and requesting a test do not install it automatically. An existing RAM drive may be selected for scratch storage; AppWrap does not install a RAM-disk driver.

A build never runs the packaged application. Source inventories, paths, includes, custom-code reviews and output identities are checked before compilation. Compilers receive captured inputs in private owned workspaces. Overwriting an output requires review of that output's current identity. Interrupted operations retain recovery information; cleanup failures report retained paths.

Packaging does not make an arbitrary program portable or grant redistribution rights. Runtime observation has a declared scope and coverage limits. Missing coverage, uncertain process lifetime or failed required cleanup must remain visible; a successful compile cannot establish clean-machine, upgrade, uninstall or confinement behavior.

## Interface

The native WPF interface uses readable text, dense paged views, keyboard navigation and no AppWrap-owned scrollbars. It opens maximized and supports safe horizontal resizing when restored. Appearance sits beside Cancel/Exit. Palettes include FluentGruv, FluentGruv Light, AppWrap, Catppuccin Mocha, Nord, Gruvbox Light and OLED Black. Windows high-contrast mode uses system colors. The current design contract and mockup describe intended layout; actual WPF verification remains pending for this remediation.

## Command line and modules

`AppWrap.exe` hosts the wizard and CLI; the native `AppWrap.Cli.exe` shim forwards command-line requests. The [CLI reference](docs/CLI.md) documents exact commands, structured output and exit codes. CLI and GUI consume the same project, planner and executor. Local audit output must redact private details and distinguish validation, execution, partial failure and incomplete observation.

Reusable Core, Generators, Imaging and Build modules have small explicit APIs. Importing them starts no monitoring or system changes. Each module includes its consumption and ownership notes. The final qualification includes consumption of actual packed modules in an independent project.

## Documentation

- [Project state and documents](docs/project-model.md)
- [Architecture and module contracts](docs/architecture.md)
- [Portable format and backend compatibility](docs/PAF-COMPLIANCE.md)
- [Portable capability matrix](docs/portable-capability-matrix.md)
- [Branding capture and offline recipe](docs/branding-capture-recipe.md)
- [Runtime testing and evidence limits](docs/TEST-HARNESS.md)
- [Conversion audit](docs/AUDIT.md) and [pipeline](docs/PIPELINE.md)
- [Third-party licenses and source obligations](THIRD-PARTY-NOTICES.md)
- [Current delivery status](docs/ROADMAP.md)

## Building and qualification

Development requires Windows x64, PowerShell 7, the configured .NET 10 SDK and pinned local packaging backends. Native helpers additionally require the documented installed MSVC and Windows SDK versions. No third-party NuGet runtime packages are used. Consult each tool's help and the relevant native README before invoking it.

AppWrap's own self-extracting setup is a separate maintainer packaging target and uses an explicitly selected NSIS 3 compiler. The official pinned PAL backend retains its NSIS 2 compiler for generated portable launchers; the maintainer setup requirement does not replace that engine or add a runtime dependency to AppWrap.

`tools/New-AppWrapSourceArchive.ps1` captures current source and prepared backend sources/notices into a new destination with an exact per-file manifest. Review its ZIP hash before passing it to `tools/Publish-AppWrap.ps1`, which prepares the offline distribution and module packages. The archive records available source; it cannot certify that an upstream binary bundle contains all corresponding source. `tools/Test-PackedModules.ps1` checks a separate packed-module consumer. The test executable and lifecycle qualification cover different evidence boundaries: unit/static checks do not substitute for actual generated-installer installation, upgrade, uninstall, GUI, resource or performance checks.

For the current remediation, **finish all source implementation before running any build, test, probe, GUI or installer**. Do not infer a usable release from an unverified source tree. AppWrap is independent of, and is not endorsed or certified by, PortableApps.com.
