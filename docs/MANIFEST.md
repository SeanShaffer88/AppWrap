# Manifest reference

Manifests use schema version `1` and may be TOML or JSON. Unknown fields in security-sensitive structs are rejected. The canonical examples are `ui/examples/minimal.toml` and `ui/examples/advanced.toml`.

## Package

```toml
schema_version = 1

[package]
id = "sample"
name = "Sample App"
version = "1.2.3"
publisher = "Example Publisher"
description = "A local desktop application."
main_executable = "App.exe"

[package.license]
name = "MIT"
require_acceptance = false
file = "LICENSE.txt"   # optional; relative to the source root
```

When `require_acceptance = true` (the default), the runtime refuses to install unless the user accepted the license in the UI or the caller passed `--accept-license`. Acceptance is recorded in the install receipt as `license_accepted`, and updates carry the recorded acceptance forward. `require_acceptance = false` renders the license screen informational only. In the GUI, the acceptance button is enabled once the license has been read to the end (or when the license fits on screen without scrolling) and still requires the explicit “Accept & continue” click; simulation runs (`preview_install`, `--simulate`) never touch the host, so they do not demand acceptance but also never record one. The CLI exposes a single canonical flag (`--accept-license`), and the GUI request carries a single canonical field (`licenseAccepted`, mapped to `license_accepted`); headless MCP clients reach the same flag through `appwrap_command`.

`id` must be a stable identifier. Versions use semantic-version comparison. Set `install.architectures` to constrain the whole package, or use an `arch == x64` condition for architecture-specific files/components.

## Installation

For supported native per-user removal, a package can name user-owned
folders in the signed install options:

```toml
[install]
retain_on_uninstall = ["data"]
```

Use distinct top-level names with only ASCII letters, numbers, hyphens
and underscores. Do not put package files in these folders. Uninstall
keeps a declared folder without opening its contents and leaves the
installation root in place when needed. It still refuses an undeclared
entry, changed package file, or link that it encounters in its scan.
For an opted-in CrimsonInstall migration, the matching migration record
also identifies the two legacy recovery files to keep. The rule grants
no permission to remove or overwrite user files.

This does not authorize reinstall into an existing folder with no
installation receipt. Do not delete the retained data to work around a
refusal. Keep the existing distribution process until the supported
reinstall path is verified.


```toml
[install]
default_scope = "per_user"       # per_user | per_machine
default_dir = "{localappdata}/Programs/{app.id}"
launch_after_install = true
architectures = ["x64"]

[install.webview2]
required = true
# bundle = "assets/WebView2Setup.exe"
# fixed_runtime = "assets/webview2"
# allow_install_bundle = false
```

The runtime validates local roots and rejects UNC/network destinations. `install.default_dir` may contain `{localappdata}`, `{programfiles}`, `{programdata}`, `{app.id}`, and `{version}`; these are expanded by the runtime (never by string-splitting through a shell) before the installation begins, and unknown tokens are rejected rather than created literally on disk. Per-machine installation requires an elevated process. WebView2 can use an installed runtime, an embedded standalone installer, or an embedded fixed runtime.

For an application whose main window can be hidden in the notification area, an
application author may explicitly opt into a narrow automatic-upgrade close
contract in the signed incoming manifest:

```toml
[install]
upgrade_close_window_class = "TrayPadWindow"
# Optional: signed flag for starting the application in its notification area.
upgrade_hidden_restart_flag = "--tray"
```

Use the exact literal ASCII Win32 main-window class (letters, numbers, `_`, `-`,
`.`; up to 128 characters), not a title or wildcard. Requires a declared main
executable, signed payload and per-user default scope. The app must synchronously
save or veto closure when this window receives `WM_CLOSE`, also while hidden.
An admitted automatic upgrade still verifies the same signed owned predecessor,
main executable path, current Windows user/session and held process identity.
Only a unique unowned top-level window of the exact class can receive `WM_CLOSE`;
owned helper windows and other processes are excluded. Ambiguity or refusal to
exit stops the update before payload writes. Nothing is force-terminated. An
older compatible predecessor may lack this field; the incoming signed app can
opt into its own established close contract. Without the field, only the normal
visible-window graceful close policy applies.

The optional signed `upgrade_hidden_restart_flag` is one literal ASCII
`--flag` (letters, digits, hyphens or underscores, beginning with a letter after
the two dashes). It requires the class contract above and a verified prior
package that declares that same flag or a signed Startup shortcut targeting
the same main executable with exactly that argument. The exact root's hidden
state is observed before requesting its graceful close. When all verified
roots were hidden, the installed app is restarted with the flag. Visible or
legacy restarts use no arguments; a closed application stays closed. Mixed
root visibility is refused before payload writes. The same proven flag is
used for a safe pre-write recovery reopen. No previous process command line is
copied; no arbitrary flags, scripts, or shell interpolation are allowed.
This contract does not preserve unsaved memory, minimize state, or any other
application-specific state; the app remains responsible for saving its data.
Requires AppWrap 1.16.4 or later to build.

## Compression

```toml
[compression]
algorithm = "zstd"                # none | zstd | lz4
chunk_size = 1048576              # 1 byte through 64 MiB
level = 9
```

Hardware-bound packages use authenticated ChaCha20-Poly1305 chunk encryption. The hardware secret is never embedded in the manifest or build record.

## Components and files

```toml
[[components]]
id = "core"
name = "Application"
required = true
default = true
depends_on = []
features = ["desktop"]

[[components]]
id = "samples"
name = "Sample projects"
default = false
depends_on = ["core"]
features = ["samples"]

[[files]]
source = "App.exe"
destination = "{app}/App.exe"
component = "core"
executable = true
# size = 12345
# sha256 = "<64 hex characters>"
```

Sources must remain below the compile source root. Destinations support `{app}`, `{localappdata}`, `{programdata}`, and `{programfiles}`. Required components cannot be removed; dependency and OS/architecture conditions are enforced by the Rust planner.

An explicit install selection must name components in the package and include every required component. AppWrap adds their declared dependencies, including transitive dependencies, and rejects the request if a required component or a dependency of a compatible selected component is incompatible with the current conditions. It reports the incompatible component and the dependent when known, instead of silently omitting the dependency and installing its dependent payload or actions. This admission check occurs before install state or files are changed. Standalone incompatible optional choices retain their condition filtering without pulling dependencies needed only by the filtered choice. A compatible component explicitly included in the selection or required by a compatible selected component remains selected; unselected optional components remain optional. Historical receipt/inventory reconstruction for removal and upgrade review retains its existing policy.

## Conditions

Conditions can be compact expressions:

```toml
condition = "os >= 10.0.22631 and arch == x64"
```

Compact expressions support boolean operators, OS/architecture comparisons, component/feature selection, and registry checks. The typed condition model in `crates/core/src/condition.rs` is also available for generated JSON manifests.

## Shortcuts

```toml
[[install.shortcuts]]
name = "Sample App"
target = "{app}/App.exe"
location = "start_menu"          # desktop | start_menu | startup
arguments = ""
default_enabled = true
```

## Actions

```toml
[[actions]]
id = "register"
name = "Register application"
phase = "install"                # install | uninstall | both
run_as = "elevated"              # invoker | elevated | system
require_approval = true
timeout_seconds = 300
rollback = { type = "executable", path = "assets/unregister.exe", arguments = [] }

[actions.kind]
type = "executable"
path = "assets/register.exe"
arguments = []
```

Action kinds are `executable`, `power_shell`, `plugin`, and `delay`. Executables/scripts are run with argument vectors, not a shell command string. Package actions run only after payload verification and explicit approval when required.

## Plugins

```toml
[[plugins]]
id = "example-plugin"
name = "Example Plugin"
path = "assets/example.dll"
sha256 = "<64 hex characters>"
abi_version = 1
enabled = true
```

Plugins are Windows x64 DLLs implementing `appwrap-plugin-api`. They are opt-in and require explicit approval.

## Finish actions

```toml
[[install.finish]]
type = "run"
target = "{app}/App.exe"
arguments = []
description = "Launch Sample App"

[[install.finish]]
type = "open_folder"
path = "{app}"
description = "Open installation folder"
```

Other types are `open_url`, `rollback`, and `custom`. Finish actions resolve against the installation receipt root.

Finish actions are validated at compile time and re-validated at execution time:

- `run.target` must be a relative path or a token-rooted path using `{app}`, `{localappdata}`, `{programdata}`, or `{programfiles}`. Absolute, drive-letter, UNC, traversal, and unknown-token targets are rejected. The target is resolved from the installed root and confined to it.
- `open_url.url` must be an absolute http(s) URL without embedded credentials.
- `open_folder.path` may name the token root itself or a relative/token-rooted location below it.
- `custom.action` must reference an action id declared in the manifest.

The finish step pins the payload signer (externally or via the manifest's `security.trusted_public_keys`); running finish actions from an unverified payload requires explicit user confirmation (`--allow-untrusted` on the CLI / the finish button in the UI).

## Branding and themes

```toml
[branding]
icon = "assets/icon.png"
banner = "assets/banner.png"
logo = "assets/logo.png"

[theme]
mode = "system"
use_system_accent = true
```

Classic Desktop is the built-in look. Setup follows Windows with `mode = "system"`. Set `mode = "light"` or `mode = "dark"` to use that mode instead. The Windows accent is optional. It does not set the text, button, or focus colors. Windows contrast themes keep their system colors and controls.

Studio accepts local JSON themes and session-only Custom CSS. These files change Studio, not a generated Setup or Uninstaller. Legacy `name`, `custom_json`, and `custom_css` fields still parse. They do not load themes or assets in Setup.

## Migration

A package may declare that it is the same application as an existing CrimsonInstall installation, so updates installed through CrimsonInstall are adopted in place instead of duplicated:

```toml
[migration.crimson_install]
program_name = "TrayNote"        # the CrimsonInstall package id / folder name
exe_name = "TrayNote.exe"        # the main executable CrimsonInstall installed
publisher = "Example Publisher"  # optional; must match install.json and the registry entry
```

`[migration.crimson_install]` is an assertion, not a hint. Before anything is changed the runtime verifies, and refuses adoption unless every check passes:

- The Apps & Features (uninstall) entry exists for `program_name` in exactly one hive — per-user (`HKCU`) or per-machine (`HKLM`). Finding both is a rejection.
- `DisplayName` matches `program_name`; `InstallLocation` names the install folder; `UninstallString` points at the `Uninstall.exe` inside that folder; a registered `DisplayIcon`, when present, stays inside it.
- The folder exists and contains the `install.json` CrimsonInstall wrote, the `exe_name`, and `Uninstall.exe`.
- `install.json` parses and agrees on `program_name`, `exe_name`, `install_dir`, and `scope` (the `HKCU`/`HKLM` hive it was found in), and — when declared — `publisher`.
- When `publisher` is declared, it must also match a non-empty registered `Publisher`.

Anything missing, mismatched, or ambiguous is rejected with every reason listed, and the folder is never adopted or overwritten — the unknown-folder receipt check is not relaxed. A rejected migration behaves exactly like a fresh install of the package.

A verified match is not enough if AppWrap cannot remove it. The current
adoption gate accepts only the exact default per-user folder for the AppWrap
package ID. For example, use package ID `ChatJimmyTray` to match the existing
`%LOCALAPPDATA%/Programs/ChatJimmyTray` folder. It refuses a different
path or all-users scope before changing the installation. Do not change
an already deployed AppWrap package ID to bypass this check.

On a verified, supported match the existing folder becomes the install root: scope, install location, data, associations, Run entries, and shortcuts are kept; the payload is upgraded in place with a full pre-install backup; and only after the AppWrap receipt and Apps & Features entry are registered does the migration retire the CrimsonInstall entry. `Uninstall.exe` is renamed aside (never deleted) and `install.json` is left untouched — a verbatim copy is kept in the `crimson-migration-backup.json` audit record in the state directory, along with the captured registry values, so the pre-migration registration can be inspected or restored. The legacy Start Menu "Uninstall <name>" shortcut (whose target moved) is removed; main-program shortcuts stay. Later uninstall can leave a predecessor’s main shortcut or sign-in entry behind. AppWrap does not claim ownership of these entries. Turn off a recognizable old sign-in entry in Windows Settings > Apps > Startup.

A failure before finalize rolls the whole adoption back to the pre-migration backup; a failure inside finalize compensates in reverse order (uninstaller renamed back, shortcut restored from its saved binary copy, uninstall key values rewritten from the audit record) and reports whatever it could not restore explicitly. The CrimsonInstall Apps & Features entry is deleted only after everything else in finalize has succeeded. Use `appwrap --cli migrate <installer.exe>` to preview the verification without installing.

A legacy entry can have the same Windows uninstall name as the AppWrap package ID. On a verified per-user migration, AppWrap creates a separate Windows entry before retiring the old one. The install folder and package ID do not change. Future upgrades and uninstall use the entry recorded by that installation. AppWrap still leaves inherited main-program shortcuts and sign-in entries in place. The uninstall notice does not mean that those entries were removed.
