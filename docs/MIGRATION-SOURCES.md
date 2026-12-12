# Migration Assistant: source and package paths

Goal: help a developer bring an existing installer project into AppWrap without silently changing what it does. Use one review in Studio and the same report in the command line. A migration path can start with a project, an export, a list of files, or an old installer. Do not claim that AppWrap can open every project.

## Status and order

AppWrap 1.13.0 has a limited command-line Inno Setup importer. Current development builds also have read-only InstallForge XML, NSIS, and WiX source reviews. Other paths below are development targets unless explicitly marked available. A guided rebuild uses existing Studio controls; it does not parse the old project. Same-app CrimsonInstall adoption and a safe upgrade of a real installed app are separate tests.

1. Keep the common review safe. Leave inputs unchanged. Do not overwrite a project or report. Always show blockers, including when no project can be created. Present one path from an app folder or file list that works without the old compiler.
2. Build on the InstallForge XML, NSIS, and WiX source reviews while preserving Inno Setup support. Qualify the simplest conversions and add a fixture-backed Advanced Installer review next. Expand by measured coverage, not by the number of recognizable extensions.
3. Reuse an import path when a tool exports a known format. Use guided options when it does not. Offer a separate read-only MSI/MSIX inventory. Never treat a compiled package as a recovered authoring project or execute an old installer to inspect it.

## Source support map

| Source | First carryover path | What stays under review |
| --- | --- | --- |
| Inno Setup | Existing partial read-only `.iss` import. Keep the current report and add more fixtures. | Scripted actions, unresolved includes, and unsupported directives. |
| NSIS | [Review `.nsi` declarations](MIGRATION-ASSISTANT.md#review-an-nsis-script). Read simple file references without opening them. Do not generate a project. | Includes, macros, plugins, scripted control flow, and actual destinations. |
| [InstallForge](https://docs.installforge.net/release-notes/) | Read current XML `.ifp` versions in a limited adapter. Offer a guided rebuild for the older format. | Commands, registry values, conditional paths, signing, and updater settings. |
| Clickteam Install Creator and Pro | [Guided rebuild](MIGRATION-CLICKTEAM.md) from app files and reviewed old settings. | Direct project reading, Pro features, and existing-install identity need separate proof. |
| [Advanced Installer](https://docs.advancedinstaller.com/projects.html) | Read selected literal settings from tested XML `.aip` versions, or use a file/setting export. | Product types, custom tables, unresolved properties, prerequisites, and actions. |
| [WiX Toolset](https://docs.firegiant.com/wix/tutorial/sprint1/spike-explore-package/) | [Review `.wxs` declarations](MIGRATION-ASSISTANT.md#review-a-wix-source-file) in the WiX v4 XML namespace. Do not link files or generate a project. | Preprocessor inputs, fragments, extensions, custom actions, and Burn bundles. |
| [WixSharp](https://github.com/oleg-shilo/wixsharp/wiki/Developer%27s-Guide) | Review the `.wxs` output with the WiX v4 namespace that the developer already generated. | C# source is executable code. Do not run it or infer the output of arbitrary code. |
| [InstallShield](https://docs.revenera.com/installshield/helplibrary/ExportProj2Text.htm) | Start with a tested Basic MSI project saved as XML `.ism`. For a binary project, use the vendor's XML save option or rebuild from a file list. | InstallScript, Suites, bundled dependencies, custom actions, and unsupported project types. |
| [InstallAware](https://www.installaware.com/mhtml5/desktop/modifyingthescriptfile.htm) | Guided file list and reviewed settings; optionally compare a compiled MSI inventory. | MSIcode logic, includes, and commands. Do not execute or auto-translate the script. |
| [Setup Factory](https://www.indigorose.com/docs/suf/users_guide_chapter_4_actions_scripts_plugins.htm) | Guided source folder, file settings, and exported action text for review. | Direct `.suf` format reading, Lua actions, and plugins. |
| [DCP Setup Maker](https://devcompack.sourceforge.net/faq.html) | Have the developer generate IzPack `install.xml` without building the installer; reuse the IzPack path. | Native DCP projects and Java installers are not executed. |
| [IzPack](https://izpack.org/documentation/) | Read a tested Windows-only XML subset with explicit local files and destinations. | Java panels and listeners, remote or reference packs, conditions, and non-Windows behavior. |
| [MSI](https://learn.microsoft.com/en-us/windows/win32/msi/database-tables) or MSIX package only | Inventory package metadata, payload names, and identity separately. Prefer the original folder for rebuilding. | Authoring settings, signing material, scripts, and exact upgrade behavior cannot be inferred from this list. |

## Review before building

- Put each essential setting under **Carried over**, **Needs review**, or **Not supported**. Give the old setting or file location and a plain reason. Missing sources and unknown install destinations must block the build.
- Show app identity, files and destinations, shortcuts, install scope, what stays on upgrade, and what uninstall removes. Keep secrets out of reports. Before carrying over a custom action, have the developer review and explicitly rebuild it.
- Test each adapter with a fixture from the producer, a changed or malformed fixture, and a deliberately unsupported setting. Compare result and diagnostics through both Studio and CLI when both are available. Do not advertise arbitrary script support.
- Call an upgrade verified only after testing the exact old and new installers on disposable Windows. Check user data, rollback, one Installed Apps entry, uninstall, and supported silent behavior. A successful source read or a new clean install does not pass that test.
