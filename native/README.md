# Native components

## AppWrap.Cli.exe — dual-mode CLI shim

`AppWrapCliShim.c` is the source of the shipped `AppWrap.Cli.exe`. Since
v0.2.3 the wizard and the CLI are one self-contained executable
(`AppWrap.exe`, with the CLI hosted in-process as a library); the shim
exists so scripts keep a console-subsystem entry point named
`AppWrap.Cli.exe`. It locates `AppWrap.exe` in its own directory, starts it
with the `--cli` marker prepended to the caller's arguments (forwarded
verbatim, preserving quoting), inherits the console, waits, and exits with
the child's exit code. When `AppWrap.exe` is missing or cannot be started
it exits 4 with an explanatory message. It keeps no state and writes no
files.

Build routes (both produce a dependency-free x64 console executable —
imports limited to system DLLs). Both compile `AppWrapCliShim.rc`, which
embeds the application icon (`AppWrap.Gui/Assets/AppWrap.ico`, referenced
by relative path — the .ico is the single source of truth):

- **MSVC (Windows):** `BuildCliShim.cmd` — static CRT (`/MT`), console
  subsystem, ASLR and DEP.
- **MinGW-w64 (cross-compile, run from this folder):**
  `x86_64-w64-mingw32-windres AppWrapCliShim.rc -O coff -o AppWrapCliShim.res.o`
  then
  `x86_64-w64-mingw32-gcc -O2 -static -municode -o AppWrap.Cli.exe AppWrapCliShim.c AppWrapCliShim.res.o`

The current binary was rebuilt with MSVC19.44.35207 and Windows SDK10.0.26100.0 after the implementation gate on 2026-11-28. The x64 `BuildCliShim.cmd` uses the verified `vcvars64.bat` initializer and treats warnings as errors. `cli-provenance.json` records the exact source/resource/icon hashes, tool path, flags, resulting binary hash and retained build evidence; the earlier MinGW artifact is historical. Static PE inspection establishes x64 and system-DLL imports, not complete runtime compatibility.

## UpgradeGuard

See `UpgradeGuard/README.md` for the preinstall guard's source, build and
provenance.
