# Release packaging

The release pipeline deliberately publishes exactly two GitHub assets:

- `AppWrap-v<version>-x64-Setup.exe`
- `AppWrap-v<version>-x64-Portable.zip`

The installer is an AppWrap `AWRAPKG1` overlay around the optimized `appwrap.exe`
runtime. The portable ZIP is a PortableApps.com-format package with this layout:

```text
AppWrapPortable/
  AppWrapPortable.exe
  AppInfo/
    appinfo.ini
    appicon.ico
    Launcher/AppWrapPortable.ini
  App/
    AppWrap.exe
    WebView2Loader.dll
    TrustedReleaseKey.txt
    ...
  Data/
  Other/
    Help/
    Source/AppWrapPortable/
  package-SHA256SUMS.txt
```

`AppWrapPortable.exe` is MIT-licensed AppWrap source, not PortableApps.com
Launcher (PAL) or NSIS. It forwards arguments to `App\AppWrap.exe`, waits for the
application to exit, and redirects AppData, ProgramData, temporary, and WebView2
state below `Data`. AppWrap preferences, recommendation feedback, telemetry, and
CLI logs follow the redirected `LOCALAPPDATA` path.

## Build

Build the Windows x64 application and launcher, then run:

```powershell
cargo build --locked --release -p appwrap -p appwrap-portable-launcher
cargo build --locked -p appwrap-compiler `
  --example build_release_installer --example verify_release_installer
python scripts/package_release.py --version 1.1.0 `
  --runtime target/release/appwrap.exe `
  --launcher target/release/AppWrapPortable.exe `
  --webview2-loader target/release/WebView2Loader.dll `
  --installer-compiler target/debug/examples/build_release_installer.exe `
  --installer-verifier target/debug/examples/verify_release_installer.exe
```

On Windows, omit `--signing-key` to use the default ignored local key path, or
supply a reviewed key path. The script refuses to replace an existing output
directory unless `--overwrite` is passed.

The `Publish v1.1.0 assets` GitHub Actions workflow performs the Windows MSVC
build, stages a signed Microsoft WebView2 loader, runs this packaging script, and
publishes exactly the two release assets. It only runs from the `v1.1.0` tag.

The output directory also contains a combined `AppWrap-v<version>-x64-Release.zip`,
build record, inspection JSON, public key, release notes, and checksum evidence.
Those are local packaging conveniences and must not be uploaded as additional
GitHub release assets.

## Verification performed by the script

- Requested version matches `Cargo.toml` and `tauri.conf.json`.
- Installer overlay signature matches the compiler-produced release public key.
- Runtime hash matches the reviewed `appwrap.exe` and archived application payload.
- Archive hash matches the compiler record.
- Every archive chunk verifies.
- Portable metadata, required layout, start executable, and payload files exist.
- Portable package checksum manifest covers every packaged file except itself.
- Both ZIP archives are written with deterministic timestamps.

The script does not execute Windows binaries or apply Authenticode. Complete the
Windows qualification checklist in `../docs/VERIFICATION.md` before treating the
cross-built artifacts as platform-qualified.
