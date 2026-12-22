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
