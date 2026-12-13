# Migration Assistant

Use the Migration Assistant to review an existing installer project. It reads
the project. It does not run the old installer or any code in the project.

## Choose the project type

| Project | What AppWrap can do |
| --- | --- |
| Inno Setup (`.iss`) | Review a supported part of the project and write an AppWrap draft. It reports settings and code it cannot convert. |
| InstallForge (XML `.ifp`, project format 2.0) | Show the product name, version, publisher, default installation path, file and folder entries, and settings to review. It does not write a manifest or open the listed files. |
| NSIS (`.nsi`; development builds) | Review the declared product, install folder, requested permissions, and simple file references. It does not create a project or open the listed files. |
| WiX (`.wxs` with the WiX v4 XML namespace; development builds) | Review declared package settings, directories, features, and explicit file references in one source file. It does not create a project or open the listed files. |
| Advanced Installer (XML `.aip`; development builds) | Review selected product values, directory rows, and direct file references. It does not create a project or open the listed files. |
| Other formats, or only an old setup file | Start with the app folder or build output. Check the old settings alongside the new project rather than guessing. |

For an InstallForge review:

```powershell
AppWrap.exe --cli import .\MyApp.ifp --report .\installforge-review.json --json
```

AppWrap chooses the InstallForge reader for a `.ifp` filename. Use
`--from installforge` to select it explicitly. Keep the report path new. The
command does not replace an existing file. The other paths in the project
are shown as written, including variables and folders. This does not prove
the files exist or that the install path is correct.

Open older binary `.ifp` files in InstallForge and save an XML copy before
you try again. AppWrap does not convert InstallForge commands, registry
changes, prerequisites, license or serial checks, or updater behavior.
Use the review to rebuild the settings that your package needs.

## Review an NSIS script

```powershell
AppWrap.exe --cli import .\MyApp.nsi --report .\nsis-review.json --json
```

The command picks the NSIS reader from the `.nsi` extension. You can also
use `--from nsis`. Choose an existing script saved as UTF-8 or UTF-16 LE
with a byte order mark. Use a new file name for the report.

A file row shows the reference as written. When possible, it also shows
the preceding `SetOutPath` setting. Neither proves that the file exists
or that NSIS uses that folder at run time. AppWrap does not follow
includes, expand variables or wildcards, or run scripts and plugins.
It flags statements it cannot review. A report never creates a manifest
or proves an upgrade will work.

## Review a WiX source file

```powershell
AppWrap.exe --cli import .\Package.wxs --report .\wix-review.json --json
```

Use a UTF-8 WiX source file with the `http://wixtoolset.org/schemas/v4/wxs`
namespace. The command recognizes `.wxs` and accepts `--from wix` explicitly.
It lists the declared package name, publisher, version, scope, and upgrade
code when present. It lists directory IDs and features, and shows explicit
source files and their authored directory IDs. The IDs are not the actual
install paths. A reference in a fragment may not be part of the final MSI.

Review each source file on its own. The command does not load `.wixproj`
files, WiX 3 source, or MSI packages. It does not follow includes, check
referenced files, link fragments, expand variables, or run installer
actions. If the source contains conditional branches, the report omits
the inventory instead of mixing the branches. It does not write a new
project or certify an upgrade.

For WixSharp, use an existing `.wxs` file with the supported namespace,
not the C# source or the WixSharp build command. See the official
[WiX quick start](https://docs.firegiant.com/quick-start/) and
[Package reference](https://docs.firegiant.com/wix/schema/wxs/package/) for
the declarations shown here.

## Review an Advanced Installer project

```powershell
AppWrap.exe --cli import .\Setup.aip --report .\aip-review.json --json
```

Use a UTF-8 XML `.aip` file. The command recognizes the extension or accepts
`--from advanced-installer`. Keep the report path new. Check the declared
product name, version, publisher, upgrade code, directory rows, and direct
file references in the report. A directory ID or MSI file name is not an
installation path. The report does not prove that a file exists.

Review conditions, build variants, custom actions, removal rules, linked
files, and upgrade rules in Advanced Installer. This review does not
resolve properties or build settings, follow references, run code,
open MSI or EXE packages, or create an AppWrap project. It does not certify
an upgrade. AppWrap does not list files or directories for unknown project types.

## Save the Inno Setup draft

```powershell
AppWrap.exe --cli import .\MyApp.iss --output .\draft.toml --report .\import-review.json --json
```

Choose two different paths that do not already exist. AppWrap saves the
report first. If it cannot save the draft, the report remains available.
A report can show that a draft is not ready even if the command writes it.

When a file pattern such as `*.txt` searches subfolders, the draft keeps
the folder layout. Check the draft file list against the Inno Setup
build. AppWrap matches visible filenames, not Windows short names.

## Read the result

- **0:** AppWrap produced a draft with no blocked settings found. Review
  it and test on Windows. It is not proof of a safe upgrade.
- **6:** Manual work remains. InstallForge, NSIS, WiX, and Advanced Installer
  reviews cannot produce a project.
- **7:** Stop. The report identifies a feature or section that needs
  review before you continue.

After you make an AppWrap project, test a clean install and an upgrade
from the exact old package on a disposable Windows machine. Check that
your data survives, only one app entry appears, and uninstall works.

## Format evidence

The [InstallForge release notes](https://docs.installforge.net/release-notes/)
document the switch to XML. The [quick start guide](https://docs.installforge.net/getting-started/quick-start-guide/#program-files)
explains the file list and default path. XML structure was checked against
[an InstallForge 1.5.0 project](https://github.com/luomus/bird-identification/blob/89c4f4d08da5d1d6b9854d3f9f20d02cbf8bade5/app/app.ifp)
and [an InstallForge 1.6.1 project](https://github.com/tobfd/vocabulary_trainer/blob/6255bfd0c3413d0ec6fcb53c9141412f271b3092/installer/main.ifp).
Test fixtures are original, small samples. Neither external project was run.

The [NSIS scripting reference](https://nsis.sourceforge.io/Docs/Chapter4.html)
explains script format, output folders, file commands, and scope. Original
AppWrap test scripts cover these declarations and cases that need manual
review. No NSIS source is bundled or run.

The [Advanced Installer project guide](https://docs.advancedinstaller.com/projects.html)
describes the XML project format. This review was checked against selected
declarations in a [Simple 9.4 project](https://github.com/mcandre/lua-win/blob/1b7dd01a4aad044ce748a86fc65b446b58635add/Lua5.1-x64.aip),
a [Professional 18.9.1 project](https://github.com/AlbertMN/AssistantComputerControl/blob/51bfe427ba8fdb5014690ebef797c082378c5ff9/Advanced%20Installer/Advanced%20Installer.aip),
and the vendor's [Enterprise 12.3.1 Browse for File example](https://docs.advancedinstaller.com/qa-browse-for-file.html#3-sample-project).
The Enterprise sample triggered action and removal warnings. None of
these projects were built or run. Tests also use original XML samples;
the current Freeware version is not yet verified.

For other tools, see the [migration source map](MIGRATION-SOURCES.md) and the [Clickteam guided rebuild](MIGRATION-CLICKTEAM.md).
