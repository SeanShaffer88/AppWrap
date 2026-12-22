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

Use `inspect` and `bundle` for two separate kinds of evidence. Neither
command establishes that the bundle is the intended package or an offline
installer. Before connecting recipes to execution, qualify the exact vendor
artifact, its redistribution terms, and clean-VM install behavior. Rehearse
cancel, failure, and restart cases separately.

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

## Check a declared offline bundle

    appwrap.exe --cli recipe bundle "E:\Projects\example-runtime.json" --json

Place the file at the declared relative path under the recipe's directory.
This optional command opens only an ordinary local EXE or MSI (up to 512
MiB) under guarded parent folders. It hashes the held file and stops before
signature inspection if the bytes do not match the declared SHA-256 pin.
A matching pin only shows that the bytes match this recipe, not that the
recipe itself came from a trusted source.

For matching bytes, AppWrap asks Windows to check the primary embedded
signature without UI, using cached chain and revocation data. If Windows
accepts it, AppWrap compares the verified signer's certificate subject
organization to the recipe's expected publisher. This is evidence under
the local Windows trust store, not a certificate pin or independent proof
of publisher identity. Missing trust evidence does not produce a pass.
The report omits the local bundle path, hash pin, and certificate name.

Read the report fields. Exit zero means the report was produced, not that
the bundle passed. Even matching bytes, cached trust, and a matching
subject organization do **not** establish the declared product, version,
architecture, redistribution rights, or offline installability. A signed
online bootstrapper is still an online bootstrapper. No installer is run,
added to a package, or authorized to run by this command.

References: [Windows trust policy options](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/ns-wintrust-wintrust_data)
and [WebView2 online versus offline installer](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution#deploying-the-evergreen-webview2-runtime).

### Offline Windows verification

The development CLI was exercised on Windows 11 x64 build 26200 with all
guest network adapters disconnected. A mismatched nonzero pin stopped
before signature inspection. Matching bytes on an unsigned synthetic
executable reported no signature. Matching bytes on a Microsoft-signed
WebView2 executable yielded cached Windows trust and a matching subject
organization. That executable was a signature fixture, not a setup bundle.
The verifier did not authorize or run any file. This run did not clear or
prime the Windows trust store and does not qualify a cold certificate cache,
redistribution, or offline installation.

See the [separate .NET offline install rehearsal](PREREQUISITE-OFFLINE-REHEARSAL.md) for the exact vendor fixture.
