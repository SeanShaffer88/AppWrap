# CLI reference

The desktop executable exposes the CLI after `--cli`:

```powershell
appwrap.exe --cli <command> [options]
```

Run `appwrap.exe --cli --help` for the built-in command list. Commands share the same compiler/runtime libraries as the Tauri UI. `--json` produces structured output where supported; `--verbose` enables local JSONL logging.

## Keys and manifests

```powershell
appwrap --cli keygen release.key [--overwrite]
appwrap --cli validate package.toml [--json]
appwrap --cli recommend package.toml [--json]
```

`keygen` prints the public key and writes the private key locally. Keep private keys out of source control. `validate` parses TOML or JSON, validates the schema, and reports package/file/component counts without reading payload files.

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

## Preview and install

```powershell
appwrap --cli preview Sample-Setup.exe [--dir folder] [--scope user|machine] `
  [--component id] [--json]

appwrap --cli install Sample-Setup.exe [--silent|--quiet|--silent-update] `
  [--dir folder] [--scope user|machine] [--component id] `
  [--shortcut name=on|off] [--resume] [--simulate] [--launch|--no-launch] `
  [--verbose] [--log file] [--trusted-key hex] [--allow-untrusted] `
  [--approve-action id] [--approve-plugin id] [-- app arguments]
```

`preview` runs the planner and integrity verification in simulation mode and does not mutate the destination. A per-machine install triggers UAC elevation when necessary. Approval flags are required for privileged actions/plugins; `--allow-untrusted` is an explicit risk decision and should be limited to independently verified packages.

Uninstall uses the original installer or its retained staging assets:

```powershell
appwrap --cli uninstall --app-id sample --scope user [--silent]
```

## Updates and rollback

```powershell
appwrap --cli check-update Sample-Setup.exe [--json]
appwrap --cli update Sample-Setup.exe [--silent]
appwrap --cli self-update Sample-Setup.exe [--silent]
appwrap --cli rollback list Sample-Setup.exe [--json]
appwrap --cli rollback to Sample-Setup.exe 1.0.0
```

Updates are discovered from signed local feeds. Rollback never selects a version newer than the installed version.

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
appwrap --cli finish Sample-Setup.exe 0 [-- arguments]
```

Telemetry is local-only and off by default. Finish-action indices are zero-based and refer to the manifest finish-action list.

## Exit codes

- `0`: success (including a successful elevation handoff)
- `1`: command or validation failure
- `5`: elevation was required and the elevated process could not be launched
