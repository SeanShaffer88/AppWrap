# Changelog

Full notes and checksums for older releases are in [GitHub Releases](https://github.com/SeanShaffer88/AppWrap/releases).

## [Unreleased]

## [1.16.4] - 2026-12-23

### Added
- Allow signed per-user packages to explicitly declare one exact Win32 main-window class for graceful automatic upgrades, including apps hidden in the notification area.

### Changed
- Use a minimal neutral dark generated installer by default. Explicit legacy theme names, light or system mode, and package branding remain supported.
- Batch read-only verification of previous shortcut selections without changing any shortcut mutation, ownership decision, rollback or individual reviewed choice checks.

### Deprecated

### Removed

### Fixed
- Keep Setup hidden until its selected installer view is prepared. Do not flash the Studio authoring interface or begin automatic installation before presenting progress.
- Report startup failure without falling back to the authoring interface.

### Security
- The optional hidden-window close contract requires the verified same signed owned predecessor, exact current-user executable and held process identity, unique unowned top-level window of the declared class, and proof of graceful exit before writes. Refuse ambiguous windows or failure to exit without force termination.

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
