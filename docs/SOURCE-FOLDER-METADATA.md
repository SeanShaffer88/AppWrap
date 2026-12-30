# Windows source-folder metadata lookup

Studio can call `discover_source_metadata` with `{ "sourceDir": "<absolute Windows source folder>" }`. The command only inspects candidates in that folder; it does not pick the entry point or replace project fields. Each candidate reports a slash-separated relative path, PE architecture (`x86`, `x64`, `arm64` or `unknown`), and nullable name, version, publisher and description. The report includes `truncated` and `warnings`. If several executables are listed, let the user choose.

The lookup accepts ordinary, readable directories on a directly mapped fixed local Windows volume. It skips linked, offline, and unreadable entries. It does not open an application as executable code, use the Windows image loader, run an installer, read sidecar resource DLLs, or launch a shell. The scan is bounded to four levels below the selected directory, 1,024 directory entries, 48 executable probes and 24 candidates. Each probe reads up to 96 KiB for version/icon metadata and up to 24 KiB more for import evidence in small ranges; the executable itself may be large. Matching runtime configuration reads are capped at 64 KiB per candidate. Results are ordered by depth and then path. A truncated report is not an exhaustive inventory.

Fields come from one PE VERSIONINFO resource. The product version is preferred, then the file version, then the fixed numeric file version. Missing, malformed or unsupported metadata remains blank. Manufacturer-provided version strings and publisher text are suggestions, not signature or provenance proof. The probe does not qualify whether the file can actually run or whether it is the project's intended main executable. Executable icon resources and sidecar resources are not extracted.

A candidate can also report `applicationIcon: { width, height, bitDepth }`. This is a description of one bounded, numeric PE icon group entry whose referenced image resource has a matching PNG or uncompressed DIB header. It is not a preview or a guarantee of valid pixels. AppWrap does not decode, write, or choose an icon for packaging, and the image may not be the one Windows displays. The lookup checks the lowest numeric group, at most 16 entries, and the selected language or a neutral image. Missing, unsupported, inconsistent, out-of-bounds, or over-budget icon metadata stays null. These reads share the existing 96 KiB budget with version metadata.

## Existing PortableApps folders

The same report has a nullable `portableApps` object. Select the package root, or select its `App` payload folder to inspect metadata without reading its parent. `appOnlySelection` is true for this payload-only layout and false for a selected package root. AppWrap recognizes a bounded `App/AppInfo/appinfo.ini` (or `AppInfo/appinfo.ini` from an App-only selection) that declares the PortableApps format and an ordinary AppID. It reports the literal name, publisher, description, package version and display version when present. AppWrap reads UTF-8 and BOM-marked UTF-16, and refuses overlarge INI files or duplicate metadata keys instead of guessing.

For an in-scope package root, `start` is the confirmed literal `[Control] Start` path. The command inspects only the matching ordinary launcher INI under `AppInfo/Launcher`, using the declared executable basename or AppID if unavailable. `programExecutable` and `programExecutable64` come from the `ProgramExecutable` and `ProgramExecutable64` keys under `[Launch]`; both are returned as paths relative to the selected source folder only when they point to ordinary executable images. AppWrap does not evaluate variables, arguments, alternate launch conditions, dependencies, registry settings or scripts. The [PortableApps Launcher reference](https://github.com/PortableApps/Launcher/blob/master/Other/Source/Manual/ref/launcher.ini/launch.rst) explains the launcher's own execution rules; those rules are not invoked by this probe.

`iconPath` is a bounded, ordinary, relative standard icon candidate from AppInfo. AppWrap checks the ICO directory or PNG header and checks the file's size; it does not decode or send icon bytes. It is a path suggestion, not proof of valid pixels or a safe later file open after the tree changes. Nothing here establishes payload trust or compatibility.

## Combined Studio inspection and cancellation

Use `inspect_studio_source({ sourceRoot, scanId })` for executable/PortableApps metadata and a payload inventory from the same selected ordinary local root. A complete response is `{ status: "complete", metadata, inventory }`. `inventory` has the existing scan fields: `root`, `files`, `totalBytes`, `skippedLinks`, `launchCandidates`, and `suggestedMainExecutable`. The combined route holds the selected root and ordinary child directories open while walking them; it does not follow linked directories or read payload bytes for inventory. The two reports are not a filesystem snapshot, and later compilation independently validates its inputs. The existing inventory limits still apply (10,000 files, 30,000 entries and depth 48). Limit failures do not return a partial inventory.

Generate a new, unique `scanId` for each request (1–64 ASCII letters, digits, hyphens or underscores). `cancel_studio_source({ scanId })` returns `{ status: "requested" }` for a running scan owned by the same webview, or `{ status: "pending" }` to also cover a cancel that arrives just before registration. Early-cancel IDs expire after 10 seconds; the process permits at most four active scans and 32 early-cancel entries. A canceled inspection returns `{ status: "canceled", reason: "requested" }`, or `reason: "deadline"` after its 30-second cooperative deadline. Cancellation is checked between entries and bounded metadata stages; it cannot forcibly interrupt an individual Windows filesystem operation. It does not revoke an already completed response. Ignore stale responses in the UI using the request generation. The old Studio commands and CLI/MCP scans keep their existing contracts.

## Offline runtime evidence in development builds

Studio shows read-only hints for the selected executable, not a prescription to
install a prerequisite. Inspect the same guarded metadata directly with:

    appwrap.exe --cli source-hints "E:\Builds\Example" --json

- A matching `<executable>.runtimeconfig.json` beside the executable can declare
  known .NET shared frameworks and requested three-part numeric versions with
  optional nonempty dot-separated prerelease/build identifiers. AppWrap shows declared
  values and a recognized top-level roll-forward setting; it does not resolve
  the actual runtime selected on another PC. Included-framework metadata is
  distinguished from shared prerequisites. Missing or unclassified metadata does
  not rule out .NET (including single-file applications).
- An ordinary adjacent `WebView2Loader.dll` name is only a clue. Bounded PE
  imports and RVA-based delay imports give stronger, separate evidence of the
  executable naming the loader or recognized Visual C++ DLLs. They do not prove
  installed runtimes, minimum versions, transitive imports, dynamic loading,
  matching DLL architecture, or fixed versus Evergreen deployment.
- The guarded scan does not execute a file, follow a link, auto-change a
  manifest, or check/download/install a runtime. See [Microsoft's .NET runtime
  selection](https://learn.microsoft.com/en-us/dotnet/core/versions/selection),
  [WebView2 distribution](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution),
  and [PE format](https://learn.microsoft.com/en-us/windows/win32/debug/pe-format).

## Declared file review

The shared package analysis used by Studio, CLI and MCP now opens the selected
absolute fixed-local source root and each declared file or asset through the
same ordinary-file policy as the guarded source inspection. Links, reparse
points, offline entries, device aliases, and multiply linked files are refused.
A blocked input or asset is reported under the existing error codes
`missing-input` or `missing-asset`; a failed payload hash is a blocking
`input-unreadable` issue. No fallback reads a linked target.

Directories are held while their selected file is inspected. The payload size,
SHA-256 and bounded UTF-8 credential scan use the same opened file handle; the
credential scan is limited to files at most 1 MiB. Assets use the same source
scope and text limit. This review does not run, copy, build, or write the source.
It is not a filesystem sandbox, an exhaustive security scan, a proof of ACL
ownership, a stable snapshot of all files, a guarantee against every concurrent
or privileged writer, or proof of the bytes later used by a compiler. Explicit
runtime/key/output locations retain their existing independent checks.
