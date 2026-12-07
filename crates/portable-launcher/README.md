# AppWrap portable launcher

`AppWrapPortable.exe` is the root launcher for AppWrap's PortableApps.com-format
package. It launches `App\AppWrap.exe`, forwards arguments, and redirects mutable
AppData, ProgramData, temporary, and WebView2 state below the package's `Data`
directory.

The launcher is MIT-licensed AppWrap source. It does not use the PortableApps.com
Launcher (PAL) and does not require NSIS.
