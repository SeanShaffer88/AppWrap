# AppWrap portable launcher

`AppWrapPortable.exe` is the root launcher for AppWrap's PortableApps.com-format
package. It launches `App\AppWrap.exe`, forwards arguments, and redirects mutable
AppData, ProgramData, temporary, profile, and WebView2 state below the package's
`Data` directory.

The launcher creates the application suspended, assigns it to a Windows
kill-on-close job, and then resumes it. The job therefore owns WebView2 and other
descendants as well as the main process. Named session markers plus a `Local\`
mutex coordinate concurrent launches without polling. When the last session exits,
the launcher terminates remaining job members and removes `Temp`, `WebView2`, and
nested temporary directories while preserving settings and logs. PID creation-time
checks recover markers left by an interrupted launcher without deleting another
live session.

No host registry values are changed, so there is no registry snapshot to restore.
The child receives package-local environment paths instead of the host paths.

The launcher is MIT-licensed AppWrap source. It does not use the PortableApps.com
Launcher (PAL) and does not require NSIS at runtime. The release packager uses the
official PortableApps.com Installer to create the distributable `.paf.exe`.

## Windows checks

From the repository root:

```powershell
cargo test --locked -p appwrap-portable-launcher
./scripts/test-portable-launcher.ps1 `
  -Launcher target/release/AppWrapPortable.exe `
  -Application target/release/appwrap.exe
```

The lifecycle test covers the embedded icon/version resource, CLI argument
forwarding, package-local logging, stale recovery, temporary cleanup, descendant
termination, and MCP stdio through the launcher.
