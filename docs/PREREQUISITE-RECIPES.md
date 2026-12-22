# Local prerequisite recipes (v1)

In development builds:

    appwrap.exe --cli recipe validate "E:\Projects\example-runtime.json" --json

This checks the declaration, not installed software or a bundle. AppWrap opens
only the selected ordinary local JSON file (16 KiB maximum), not any file
named inside it. It does not contact a service, download, prompt for elevation,
check a signature, install, or remove anything. Nothing is added to the package
manifest. Existing manifest prerequisites are unchanged.

A manually managed .NET Desktop Runtime declaration:

```json
{
  "schemaVersion": 1,
  "recipeId": "dotnet-desktop",
  "revision": 1,
  "product": "dotnet_desktop",
  "architecture": "x64",
  "required": true,
  "version": {"kind": "range", "minimum": "8.0.2", "maximum": "8.0.10"},
  "delivery": {"kind": "detect_only"}
}
```

Products are `dotnet_runtime`, `dotnet_desktop`, and `webview2_evergreen`.
Choose `x86`, `x64`, or `arm64` explicitly; syntax validity does not
assert that a vendor product is distributed for that architecture. Set
`required` explicitly. Exact versions use
`{"kind":"exact","version":"8.0.2"}`. Ranges have an inclusive numeric minimum
and optional inclusive maximum. .NET versions have three fields; WebView2 has
four. Preview channels, floating versions, and guessing a vendor roll-forward
policy are outside this schema.

An `offline_bundle` delivery declaration takes a plain relative `file` path
(for example `deps/WebView2Setup.exe`), a nonzero lowercase `sha256` pin, and
`"publisher":"microsoft_corporation"`. The validator rejects URLs, traversal,
absolute or device paths, non-EXE/MSI files, shell arguments, unknown fields,
and incomplete pins. This does not prove contents or redistribution rights.
It does not bind a recipe to the actual captured installer. The JSON report
intentionally omits the bundle path and pin, and clearly reports
`artifactVerified: false` and `targetEvaluated: false`.

Next: establish typed target-detection evidence, independently verify bytes and
publisher, verify redistribution permissions, and rehearse failures with
synthetic installers before connecting recipes to execution.

## Inspect local Windows registrations

    appwrap.exe --cli recipe inspect "E:\Projects\example-runtime.json" --json

This uses the same file guard as `validate` and adds bounded, read-only
registration checks on this computer. It does not open the bundle.
The command succeeds if it produces a report. Read `status` to interpret it;
exit zero does not mean the prerequisite is installed.

- .NET: Inspect the requested architecture's registered shared framework in
  both HKLM registry views. Positive entries have numeric version names and
  installer marker DWORD 1. A matching registration does not prove its files
  still exist, can load, or are under the app's configured private .NET root.
- WebView2: Inspect Evergreen's documented HKLM (32-bit view) and current-user
  registrations independently. Empty and zero values are not versions; Edge
  preview channels and stray directories are not checked. A matching version
  reports `architecture_unverified` because the registry does not establish
  the binaries' architecture. It does not qualify an offline bundle.
- An incomplete query is reported as such. `not_registered_in_checked_locations`
  is not proof of absence on disk. Other users, unregistered distributions,
  app-local runtimes, and application start are out of scope.

`validate` still only checks the declaration. Neither command runs an
installer or changes the current installer runtime. Offline bundle
verification must separately establish byte identity, Windows publisher
trust, product identity, and offline capability.

References: [WebView2 registration and deployment](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution#detect-if-a-webview2-runtime-is-already-installed)
and [.NET runtime locations](https://learn.microsoft.com/en-us/dotnet/core/runtime-discovery/troubleshoot-app-launch).
