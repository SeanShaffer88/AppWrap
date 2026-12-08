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
name = "nord"
mode = "dark"
```

Built-in UI themes are Nord, Dracula, Catppuccin, and Light. Custom themes may be imported as validated JSON; custom CSS is applied only in the current UI session.
