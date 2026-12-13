# Release packaging

The v1.13.0 release pipeline publishes exactly three GitHub assets:

- `AppWrap-v<version>-x64-Setup.exe`
- `AppWrap-v<version>-x64-Portable.paf.exe`
- `AppWrap-v<version>-x64-Sample-Setup.exe`

The Sample installer is an inert demonstration of the generated installer UI
(welcome, MIT license with required acceptance, required core and optional
extras components, install-location, progress, and finish pages). It installs
four small text files under `{localappdata}\Programs\AppWrap Sample` and
nothing else. Its manifest and payload live in `packaging/sample/`; the packaging
script builds, signs, and verifies it exactly like the Setup.

The installer is an AppWrap `AWRAPKG1` overlay around the optimized `appwrap.exe`
runtime. The portable deliverable is a **real PortableApps.com installer** built
with the official PortableApps.com Installer **3.9.26**, not a renamed ZIP.

## Review an existing PortableApps folder

In a development build, open the **PortableApps** step and choose an unpacked
folder. Choose an earlier folder if you want to compare declared app IDs and
versions. Select **Review folders**. AppWrap reports file presence only. It
does not run or install either package, read user data, or create a portable
installer. The same review is available [from the command line](../docs/CLI.md#review-a-portableapps-folder).

## Portable package

The installer contains this PortableApps.com-format layout:

```text
AppWrapPortable/
  AppWrapPortable.exe
  help.html
  AppInfo/
    appinfo.ini
    installer.ini
    appicon.ico
    appicon_16.png
    appicon_32.png
    appicon_75.png
    appicon_128.png
    appicon_256.png
    Launcher/AppWrapPortable.ini
  App/
    AppWrap.exe
    WebView2Loader.dll
    TrustedReleaseKey.txt
    ...
  Data/
  Other/
    Help/
    Source/
      AppWrapPortable/
      AppWrap-Portable-Banner.bmp
      PortableApps.comInstaller.nsi
      PortableApps.comInstaller-LICENSE.txt
      README.txt
```

`AppInfo/installer.ini` preserves `Data` during upgrades while replacing `App`
and `Other`. The custom 328×628 left-pane welcome/finish banner uses the new
AppWrap icon and is embedded in the NSIS installer. Packaging verifies the
embedded `$PLUGINSDIR/modern-wizard.bmp` byte-for-byte against the reviewed BMP.

`AppWrapPortable.exe` is MIT-licensed AppWrap source, not PortableApps.com
Launcher (PAL). It forwards arguments to `App\\AppWrap.exe`, redirects AppData,
ProgramData, temporary, profile, and WebView2 paths below `Data`, and does not
change host registry values. A Windows kill-on-close job owns the application and
its descendants. Session markers and a named mutex coordinate concurrent launches;
when the last session exits, the launcher terminates remaining child processes and
removes temporary/WebView2 state while preserving settings and logs. Interrupted
sessions are recovered on the next launch.

The official PortableApps.com Installer code is unmodified. Only its left-pane
bitmap is replaced in an isolated tool copy. The installer portions are
GPL-2.0-or-later; the official installer Corresponding Source, license, custom
artwork, and launcher source are included in `Other/Source`. AppWrap itself
remains MIT-licensed.

## Build

Build the Windows x64 application and launcher, prepare the verified official
PortableApps.com Installer, then run the packaging script:

```powershell
cargo build --locked --release -p appwrap -p appwrap-portable-launcher
cargo build --locked -p appwrap-compiler `
  --example build_release_installer --example verify_release_installer
./scripts/prepare_paf_installer.ps1 -Destination "$env:RUNNER_TEMP/paf-tool"
python scripts/package_release.py --version 1.12.0 `
  --runtime target/release/appwrap.exe `
  --launcher target/release/AppWrapPortable.exe `
  --webview2-loader target/release/WebView2Loader.dll `
  --installer-compiler target/debug/examples/build_release_installer.exe `
  --installer-verifier target/debug/examples/verify_release_installer.exe `
  --paf-tool "$env:RUNNER_TEMP/paf-tool"
```

`prepare_paf_installer.ps1` downloads the current official installer, verifies
SHA-256 `819cf1edd6203255804125849ef2444e431624c42d9d44daff2cb135ba3f26aa`,
and extracts it inertly with 7-Zip. It does not execute the installer bootstrap.
The receipt in the tool directory binds the version, package hash, extraction
method, and tool hashes.

On Windows, omit `--signing-key` to use the default ignored local key path, or
supply a reviewed key path. Pass `--seven-zip` if 7-Zip is not on `PATH`. The
script refuses to replace an existing output directory unless `--overwrite` is
passed.

The `Publish v1.13.0 assets` GitHub Actions workflow performs the Windows MSVC
build, runs CLI/MCP and portable-launcher lifecycle tests, prepares the official
installer, runs this packaging script, and publishes exactly the three release
assets. It only runs from the `v1.13.0` tag.

## Local evidence

The output directory also contains:

- `AppWrap-v<version>-x64-Portable.zip`, a deterministic local inspection copy;
- `AppWrap-v<version>-x64-Release.zip`, a combined local convenience archive;
- setup build record, inspection JSON, public key, release notes, and checksums;
- `sample-installer-inspection.json` and the sample build record
  (`*-Sample-Setup.build.json`);
- `portable-inspection.json`, `portable-paf-build.log`, and
  `portable-paf-compiler.log`.

These files must not be uploaded as additional GitHub release assets.

## Verification performed by the script

- Requested version matches `Cargo.toml` and `tauri.conf.json`.
- Setup overlay signature matches the compiler-produced release public key.
- Sample installer overlay signature, runtime hash, and archive hash match the
  compiler record (the packaging script aborts the release otherwise).
- Runtime hash matches the reviewed `appwrap.exe` and archived application payload.
- Archive hash matches the compiler record and every archive chunk verifies.
- Official PortableApps.com Installer receipt matches version 3.9.26 and its
  publisher SHA-256.
- Generated portable deliverable is a Windows GUI PE with the AppWrap Portable
  product identity and expected version.
- Inert 7-Zip inspection confirms the launcher, runtime, loader, metadata, icons,
  help, source, license, and custom banner are present with reviewed hashes.
- The embedded NSIS left-pane bitmap exactly matches the custom 328×628 BMP.
- Portable metadata declares Format 3.9, the unique AppID
  `AppWrapPortable`, and the expected package version.
- Required 16/32/75/128/256 PNG icon dimensions are present.
- The local ZIP is written with deterministic timestamps and a package checksum
  manifest.

`scripts/test-portable-launcher.ps1` separately executes the launcher on Windows
and checks argument forwarding, package-local log paths, stale-session recovery,
ephemeral cleanup, descendant termination after the parent exits, and MCP stdio.

The packaging script does **not** execute the generated PAF wizard or apply
Authenticode. Complete the Windows qualification checklist in
`../docs/VERIFICATION.md` before treating the release as platform-qualified.
