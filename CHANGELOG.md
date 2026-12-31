# Changelog

Full notes and checksums for older releases are in [GitHub Releases](https://github.com/SeanShaffer88/AppWrap/releases).

## [Unreleased]

## [1.17.4] - 2026-12-30

### Added
- Compare the declared Windows installer and PortableApps project settings from Advanced Options without changing the package type or building anything. The report shows common and separate review requirements, written path relationships and declared installer entries. Changed project settings clear the report. Actual files, installation, upgrades and retained data still need separate checks.

- Add signed same-folder shortcut rename declarations and report them separately in package type comparison. Setup preserves recorded shortcut choices and refuses ambiguous or foreign links. The narrowly scoped TrayPad legacy-history compatibility path remains subject to exact signed predecessor and recovery checks.

### Changed

### Deprecated

### Removed

### Fixed
- Reject selected-file totals that exceed the supported size instead of overflowing in install plans.

### Security
- Restrict declared source and artwork review to ordinary files held inside the selected source folder. Refuse linked or substituted paths rather than reading outside the selected source.

## [1.17.3] - 2026-12-29

### Added

### Changed
- Let the Studio workspace grow on larger windows, with the build controls aligned to the content. Keep narrow windows and high display scaling usable.

### Deprecated

### Removed

### Fixed
- Separate File menu commands and keyboard shortcuts into left and right columns, keep shortcut text legible on focus, and constrain menus to the window.
- Treat a new, incomplete app version as guidance instead of a raw JSON error. When a version needs correction or the user requests validation, explain what to enter; keep invalid definitions blocked and retain exact diagnostics in Code view.

### Security

## [1.17.2] - 2026-12-29

### Added

### Changed

### Deprecated

### Removed

### Fixed

### Security
- Update the locked curve25519-dalek dependency from 4.1.3 to 4.1.4 to include the fix for [RUSTSEC-2026-0620](https://rustsec.org/advisories/RUSTSEC-2026-0620.html). This maintenance update does not establish that a previous AppWrap binary used the affected backend.

## [1.17.1] - 2026-12-26

### Added

### Changed

### Deprecated

### Removed

### Fixed
- Keep Setup choices separate from their displayed dependency closure so incompatible optional defaults or retained optional roots cannot install otherwise unselected compatible dependencies. Explicit choices, shared dependencies and genuinely retained receipt IDs remain intentional; newly projected upgrade dependencies stay implicit until their root is admitted.
- Correct the Studio default-choice file preview so unselected optional components, application-root paths, external folder declarations and declared sizes are represented accurately. Label the view as a declaration preview, not target-machine condition or installation verification; show compiler-unsupported destination shapes as unresolved, and prevent older asynchronous validation responses from replacing a newer preview.
- Filter incompatible optional install choices before expanding their dependencies, preventing files, actions, or prerequisites from being planned solely for a discarded choice. Independently selected compatible dependencies and historical receipt reconstruction are unchanged.
- Keep generated Setup optional component choices explicit: selecting a prerequisite no longer selects every available optional component, removing a prerequisite removes its selected dependents, and required dependencies stay selected. Manual upgrade review shows the retained dependency closure without enabling new unrelated defaults.
- Reject an explicit installation selection with an incompatible required component or a missing compatible dependency before changing installer state, with a diagnostic identifying the affected component. Preserve standalone incompatible optional filtering and historical uninstall inventory behavior.

### Security

## [1.17.0] - 2026-12-24

### Added
- Review read-only runtime evidence for the selected executable, including declared .NET shared or included frameworks and recognized load-time or delay-load PE import clues. The report does not install prerequisites or establish target runtime readiness.
- Inspect the same bounded evidence using `appwrap.exe --cli source-hints "C:\Builds\Example" --json` or the allowlisted MCP command.

### Changed
- Distinguish selected-executable evidence from generic source-folder and file-list clues; keep the project manifest and existing build settings unchanged by inspection.
- Add deterministic synthetic Unicode wizard regressions at simulated 125%, 150%, and 200% browser scaling, including keyboard selection, location-qualified shortcut choices and Back/Next state preservation.

### Deprecated

### Removed

### Fixed

### Security
- Keep candidate-local source reads bounded and guarded against links, aliases and offline entries; reject extra MCP source-hints arguments before child-process dispatch. No scanned executable is run.

## [1.16.4] - 2026-12-23

### Added
- Allow signed per-user packages to declare one exact Win32 main-window class for automatic upgrades of applications that save and exit, or veto closure, even when hidden in the notification area.

### Changed

### Deprecated

### Removed

### Fixed
- A compatible, explicitly opted-in hidden main window can now receive a graceful close request instead of timing out solely because the window is not visible. Existing visible-window policy is unchanged for packages without the declaration.
- Keep the native window hidden until the selected Studio, Setup welcome or compact upgrade-progress view is prepared. Start an automatic installation only after progress is presented; do not show the Studio authoring workspace while loading a generated installer.

### Security
- Require the verified signed predecessor, exact main executable and current user/session, held process identity, unique unowned root window of the exact declared class, and observed exit before payload changes. Refuse uncertain or vetoed closure; never force termination.
- Fail closed on malformed executable layout, unexplained appended data or an identifiable damaged embedded package. Native startup failures report an error instead of switching to Studio. Structural PE/certificate checks do not authenticate a signer; embedded package signature and trust checks remain independent. A completely removed overlay that leaves the identical standalone runtime cannot be distinguished from Studio.

## [1.16.3] - 2026-12-23

### Added

### Changed

### Deprecated

### Removed

### Fixed
- Accept ordinary Windows forward/backslash separator variations in the verified default current-user installation path, including older manifests with mixed separators and final component capitalization. Retain the recorded installation path and require the same held directory identity. Uninstall and compatible update continue to reject alias, linked, distinct, or unsafe roots without making changes.

### Security

## [1.16.2] - 2026-12-22

### Added
- Preserve the prior per-application shortcut selections in completed installation receipts, including separate Desktop and Start at login choices. Recover older choices by inspecting the existing links when their ownership is verifiable.
- Show a progress-only ordinary Setup for strictly newer, compatible signed packages matching a verified owned current-user installation. Keep the normal wizard for first installs and cases requiring review.

### Changed
- Close only the matching current-user app gracefully before admitted automatic upgrades and reopen its verified new entry point only if it was running. Applications remain responsible for their own saved state; window/tray state and unsaved memory are not restored by Setup.
- Hide captured command and PowerShell helper consoles while retaining output, errors and timeout handling, including the pre-UI silent WebView2 bootstrapper launch.

### Deprecated

### Removed

### Fixed
- Remove a previously selected shortcut explicitly unchecked during a reviewed current-user upgrade only when the previous signed definition and exact link object still match. Keep foreign and customized same-name shortcuts intact.
- Ignore already terminated Windows process objects while checking whether the app restarted during an upgrade.
- Keep the compact progress-only status and progress indicator visible when the normal Setup sidebar is hidden.

### Security
- Re-prove the exact incoming package and previous owned installation before automatic updates. Unsafe signer, scope, version, inventory or integration changes require review; decline downgrade in favor of explicit rollback.
## [1.16.1] - 2026-12-22

### Added

### Changed

### Deprecated

### Removed

### Fixed
- Uninstall a default current-user folder with different capitalization only when Windows confirms both names refer to the same ordinary directory. Custom folders and ambiguous paths still require separate verification.

### Security

## [1.16.0] - 2026-12-21

### Changed
- Replace the separate authoring modes with one workspace for Windows Setup, PortableApps, and Both.
- Suggest application and PortableApps metadata from a selected folder without launching its executables.
- Show output paths, build results, and advanced controls in the same workspace.

## [1.15.3] - 2026-12-18

### Added
- Preview the selected installer page directly from Studio.
- Insert path variables from the installation folder editor.

### Changed
- Use the versioned changelog to prepare release notes.

### Deprecated

### Removed

### Fixed
- Migrate verified CrimsonInstall packages with the same ID without reusing their Windows registration.
- Keep Studio recovery copies in save order.

### Security
- Refuse verified migration if its separate Windows registration is occupied.

## [1.15.2] - 2026-12-17

### Added
- Warn that a CrimsonInstall sign-in entry can remain after uninstall.

### Changed
- Show the sign-in warning separately from technical uninstall details.

### Deprecated
-

### Removed
-

### Fixed
-

### Security
-


## [1.15.1] - 2026-12-18

### Added
- Add explicit recovery for a signed, single-file reinstall into a retained folder.

### Changed
- Check the expanded installation folder before adopting a verified CrimsonInstall installation.

### Deprecated
-

### Removed
-

### Fixed
- Restore the previous registration and files when a migration fails.
- Retry temporary Windows file locks when Portable Studio closes.

### Security
- Refuse unknown recovery states and do not replace files during retained-folder recovery.

## [1.15.0] - 2026-12-15

### Added
- Add a guided Basic mode and a full Expert mode for installer and PortableApps configuration.

### Changed
- Publish the per-user x64 MSI alongside the PortableApps installer and signed, inert Sample Setup.
- Keep project edits when switching between Basic and Expert modes.

### Deprecated
-

### Removed
-

### Fixed
-

### Security
-
