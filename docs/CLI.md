# CLI reference

The desktop executable exposes the CLI after `--cli`:

```powershell
appwrap.exe --cli <command> [options]
```

Run `appwrap.exe --cli --help` for the built-in command list. Commands share the same compiler/runtime and Studio service libraries as the Tauri UI. `--json` produces deterministic JSON output for every command; errors are redacted JSON on stderr with `code`, `message`, and `exitCode`. Without `--json`, errors remain plain text. `--verbose` adds event detail to the local log.

The complete public command set is:

```text
keygen validate analyze scan source-hints recipe environment compile inspect verify preview sandbox
install uninstall installed-status check-update update self-update rollback delta sign recommend
plugins receipt template open-output log telemetry finish paf-review project
```

All operations default to offline/local behavior. `analyze`, `scan`,
`environment`, `receipt`, `template`, `log`, and `open-output` expose the same
services used by Studio Review and automation. For AI-client access through MCP,
see [MCP server reference](MCP.md).

## Inspect local executable hints

    appwrap.exe --cli source-hints "E:\Builds\Example" --json

Available in the development build. Reads a selected fixed-drive folder using
the Studio metadata guard. It reports evidence, not prerequisites or target
state. See [source metadata](SOURCE-FOLDER-METADATA.md#offline-runtime-evidence-in-development-builds).

## Validate a prerequisite recipe

    appwrap.exe --cli recipe validate "E:\Projects\runtime.json" --json

In development builds, this validates the selected declaration without opening its optional bundle or checking the target. See [local prerequisite recipes](PREREQUISITE-RECIPES.md).

## Inspect runtime registrations

    appwrap.exe --cli recipe inspect "E:\Projects\runtime.json" --json

In development builds, this checks the local Windows registrations described
by a recipe. Read the report's status; a successful command only means that a
report was produced. No bundle is opened, trusted, or run. See
[registration evidence and limits](PREREQUISITE-RECIPES.md#inspect-local-windows-registrations).


### Check an offline bundle

    appwrap.exe --cli recipe bundle "E:\Projects\runtime.json" --json

An explicit development-only check of declared SHA-256 bytes, cached Windows
signature trust, and the trusted signer's subject organization. This does not
run or authorize an installer. See [offline bundle evidence and limits](PREREQUISITE-RECIPES.md#check-a-declared-offline-bundle).

## Review a saved project

```powershell
appwrap.exe --cli --json project plan ".\Example.awproj"
```

This reads the selected project but does not open files it references or
authorize a build. In development builds after 1.16.0, Setup and Both reports
include `setupImpact`: declared effect categories, elevation review reasons, and
a flag for opaque external effects. These counts include optional entries;
they are not a forecast of target behavior. PortableApps-only plans omit this
Setup-specific summary. Existing analysis exposes the same summary under
`declaredSetupImpact`.

## Review a PortableApps folder

Run this command from a development build. Select an already unpacked
PortableApps folder, not a .paf.exe installer.

    appwrap.exe --cli paf-review "E:\Packages\ExamplePortable" --json
    appwrap.exe --cli paf-review "E:\Packages\New\ExamplePortable" --previous "E:\Packages\Old\ExamplePortable" --json

The report reads the fixed `App/AppInfo/appinfo.ini` file. It shows the app
ID, package version, main launcher path, and whether standard project files
are present. With two folders, it compares the declared IDs and the four
parts of the package version. An ID change or case change needs review.
Use existing project folders that no other process is editing.

A successful command means AppWrap produced a report, not that the project
is ready to ship. Check `current.findings` and, if present,
`previous.findings` and `comparison`. On Windows, this reader rejects explicit
network paths and linked project entries. It accepts UTF-8 and UTF-16 LE
with a byte order mark. For other encodings, review a copy saved in UTF-8.

AppWrap does not open the launcher, read user settings, read scripts,
change project files, write a log, or run Setup. It does not compare
payload contents, verify embedded icons, or qualify an upgrade. This
command is not exposed through MCP. See the
[PortableApps.com format](https://portableapps.com/development/portableapps.com_format).

## Keys and manifests

```powershell
appwrap --cli keygen release.key [--overwrite]
appwrap --cli validate package.toml [--json]
appwrap --cli recommend package.toml [--json]
```

`keygen` prints the public key and writes the private key locally, protected with Windows DPAPI (current user) and an owner-only ACL on Windows. Plain-hex keys written by older versions remain readable. Keep private keys out of source control. `validate` parses TOML or JSON, validates the schema, and reports package/file/component counts without reading payload files.

## Compile and inspect

```powershell
appwrap --cli compile package.toml --root source --output Sample-Setup.exe `
  --runtime appwrap.exe --signing-key release.key --key-id release `
  [--hardware-id id] [--overwrite]

appwrap --cli inspect Sample-Setup.exe [--json]
appwrap --cli verify Sample-Setup.exe [--trusted-key hex] [--json]
appwrap --cli plugins Sample-Setup.exe [--json]
```

Compilation creates `Sample-Setup.exe` and `Sample-Setup.build.json`. Existing outputs are protected unless `--overwrite` is supplied. `verify` fails when a payload signature is required but the signer is not pinned. `inspect` reports trust metadata without requiring a pinned key.

## Analysis, scanning, and receipts

```powershell
appwrap --cli analyze package.toml --root source --output Sample-Setup.exe `
  --signing-key release.key [--runtime appwrap.exe] [--key-id release] `
  [--hardware-id id] [--json]
appwrap --cli scan source [--json]
appwrap --cli environment [--json]
appwrap --cli receipt verify Sample-Setup.receipt.json [--json]
appwrap --cli receipt save Sample-Setup.exe Sample-Setup.build.json [--json]
```

`analyze` returns blocking issues, warnings, file inputs, compatibility forecast,
and install/reversibility plans using the Studio Review service. It does not
build or change Windows. `scan` skips symlinks and rejects folders above 10,000
files rather than silently producing an incomplete selection. `environment`
reports local tool/runtime availability; it does not download prerequisites.

## Scan an app folder

```powershell
AppWrap.exe --cli scan .\MyApp --json
```

The scan lists regular files without opening or changing them. It shows
top-level `.exe` names in `launchCandidates`. Check
`suggestedMainExecutable` before choosing it. AppWrap does not choose
automatically if there is more than one candidate or the name looks like
an installer, updater, or uninstaller.

AppWrap skips links, junctions, and other Windows reparse entries. The
`skippedLinks` count tells you when they were not included. If needed,
copy the actual files into the source folder. The scan stops and returns
an error instead of a partial list if it exceeds 10,000 files, 30,000
entries, or 48 folder levels.

## Team templates and diagnostics

```powershell
appwrap --cli template list [--json]
appwrap --cli template export package.toml team-template.json `
  [--name "Team starter"] [--template-version 2.0.0]
appwrap --cli template import team-template.json copy.toml [--overwrite]
appwrap --cli open-output Sample-Setup.exe
appwrap --cli log path [--json]
appwrap --cli log tail [--lines 100] [--json]
```

Template export/import is local JSON and validates schema version 1, the embedded
manifest, required fields, and validation rules. The output extension must match
the template's TOML/JSON format. Existing files require `--overwrite`. Do not put
private keys or credentials in templates.

The default redacted JSONL diagnostic log is
`%LOCALAPPDATA%\AppWrap\Logs\run.log`; portable mode redirects it below the
package's `Data` directory. CLI runs append start/completion/error events and
install events. `--log <file>` selects another log. Logs are never opened
automatically in CLI, MCP, CI, or loops.

## Preview and install

```powershell
appwrap --cli preview Sample-Setup.exe [--dir folder] [--scope user|machine] `
  [--component id] [--json]

appwrap --cli install Sample-Setup.exe [--silent|--quiet|--silent-update] `
  [--dir folder] [--scope user|machine] [--component id] `
  [--shortcut name=on|off] [--resume] [--simulate] [--launch|--no-launch] `
  [--verbose] [--log file] [--trusted-key hex] [--allow-untrusted] `
  [--accept-license] `
  [--approve-action id] [--approve-plugin id] [-- app arguments]
```

`preview` runs the planner and integrity verification in simulation mode and does not mutate the destination. A per-machine install triggers UAC elevation when necessary. Approval flags are required for privileged actions/plugins; `--allow-untrusted` is an explicit risk decision and should be limited to independently verified packages. When the manifest requires license acceptance and the user has not accepted it, the install fails with an error naming `--accept-license`; acceptance is persisted in the install receipt.

Uninstall uses the original installer or its retained staging assets:

```powershell
appwrap --cli uninstall --app-id sample --scope user [--silent]
```

## Check AppWrap install records

```powershell
appwrap --cli installed-status --app-id sample --json
appwrap --cli installed-status --app-id sample --scope user --json
```

Use the package ID from its manifest. Without `--scope`, AppWrap checks both
the current user and all-users records. With `--scope user` or `--scope machine`,
it checks only that scope. It does not ask for administrator permission or
write a log, and it does not start or remove an app.

Exit code 0 means the check ran. Read `result` in the JSON:

| Result | What it means |
| --- | --- |
| `recorded` | One completed record matches the package ID, version, and scope. |
| `multiple` | Both scopes have completed records. AppWrap does not choose one. |
| `no_record` | AppWrap found no records in the requested scope or scopes. Other installers may still have installed the app. |
| `unconfirmed` | A record is missing, incomplete, unreadable, or does not agree with the other record. AppWrap does not report a version for that scope. |

The command checks records, not installed files, Windows registration, or
package signatures. A completed record alone is not a repair or uninstall
check. The command is not available through MCP.

## Updates and rollback

```powershell
appwrap --cli check-update Sample-Setup.exe [--json]
appwrap --cli update Sample-Setup.exe [--silent]
appwrap --cli self-update Sample-Setup.exe [--silent]
appwrap --cli rollback list Sample-Setup.exe [--json]
appwrap --cli rollback to Sample-Setup.exe 1.0.0
```

Manual rollback needs the receipt and uninstaller saved by the upgrade. If either
is missing or changed, AppWrap refuses before it touches the install.

Updates are discovered from signed local feeds. Rollback never selects a version newer than the installed version.

## Review an installer project

Use [Migration Assistant](MIGRATION-ASSISTANT.md) to inspect a project without
running the old installer. Inno Setup can produce a draft. InstallForge XML
format 2.0, NSIS scripts, and WiX source files produce a review only in current development builds.
Use different new paths for the report and manifest. AppWrap saves the report first.

## Same-app migration from CrimsonInstall

A package that declares `[migration.crimson_install]` (see the manifest reference) can adopt an existing CrimsonInstall installation of the same application in place instead of installing a duplicate:

```powershell
appwrap --cli migrate Sample-Setup.exe [--json] [--trusted-key hex] [--allow-untrusted]
```

`migrate` is read-only: it verifies the package, then probes the machine for the declared installation and reports whether it would be adopted — with the verified install folder, scope, and a keep/replace/remove summary in `--json` mode, or every verification failure listed if the installation cannot be adopted. It never modifies registry, files, or the install folder. The actual adoption happens during `install`: the existing folder (including the user's scope, custom location, data, associations, and shortcuts) is upgraded in place, and only after the AppWrap receipt and Apps & Features entry are registered does the installer retire the CrimsonInstall entry. If verification fails, the install proceeds exactly as if the package declared nothing — the unknown-folder receipt check is not relaxed. If the adoption fails part way through, the migration restores the previous installation from its pre-install backup; the old copy and its uninstaller stay usable.

## Delta and signing

```powershell
appwrap --cli delta create base.bin target.bin patch.awdelta
appwrap --cli delta apply base.bin patch.awdelta output.bin

appwrap --cli sign Sample-Setup.exe --signtool signtool.exe --certificate cert.pfx `
  [--password-env APPWRAP_SIGNING_PASSWORD] [--timestamp-url https-url]
```

The delta format copies matching 4 KiB blocks and stores authenticated literals for the remainder. Authenticode is a separate post-compilation step for Windows SmartScreen/Publisher display; it does not replace the embedded Ed25519 payload signature.

## Telemetry and finish actions

```powershell
appwrap --cli telemetry status|enable|disable|clear [--directory folder]
appwrap --cli finish Sample-Setup.exe 0 [--allow-untrusted] [-- arguments]
```

Telemetry is local-only and off by default. Finish-action indices are zero-based and refer to the manifest finish-action list. Finish actions re-validate their target against the receipt-rooted installation and require the payload signer to be pinned (externally or via the manifest); pass `--allow-untrusted` only for independently verified packages.

## Exit codes

- `0`: success (including a successful interactive elevation handoff)
- `1`: command or validation failure
- `5`: elevation was required but could not be launched; MCP/headless clients
  always receive this code without an elevation prompt

Structured error categories are `message`, `io`, `json`, `toml`,
`toml_serialize`, `validation`, `format`, `integrity`, `crypto`, `cancelled`,
and `elevation_required`.
