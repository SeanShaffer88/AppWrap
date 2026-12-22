# AppWrap supplemental release checklist

This checklist supplements the Zinc redesign. It does not authorize a tag or
release. Mark a test passed only on equivalent evidence with its exact source
or packaged bytes, test scope, and remaining limitations.

| Requirement | Evidence so far | Required follow-through |
| --- | --- | --- |
| One project format | Version 1 project save/recovery tests; actual desktop opened and built a v1 TrayPad project without changing it | Test nondefault historical projects and document any migration limits |
| Source detection | Bounded Windows PE and PortableApps readers; synthetic ambiguity and architecture override tests | Record per-field source, ordinary PE icon and runtime hints, canceled inputs, unknown and malformed files |
| Windows Setup | Exact 77d5bcc desktop built and verified TrayPad in an offline Windows 11 VM | Clean install, upgrade, uninstall and preserved user data on the final artifacts |
| PortableApps and Both | Official 3.9.26 compiler, pinned manifests, inert package read-back and failed/stale-output checks | Actual PortableApps wizard, launcher and relocation; native Studio Both submission |
| Relevant controls | Browser proves conditional disclosures at four sizes; existing hidden values are retained in the UI | Audit values for each backend and check old project round-trip |
| Transactional outputs | Temporary Setup output, safe replacement and existing Both publication journal | Exercise interruption, cancellation, concurrent builders, locks and insufficient space on final paths |
| Diagnostics | Existing local logs and build receipts; Studio shows concise success/error and opens output | Identify stable codes and recovery steps across both builders without exposing credentials |
| Windows access | Native keyboard opens the folder picker and Escape restores focus; browser scaling checks | Native Explorer drop, mixed DPI/Contrast theme, assistive technology, Unicode and long paths |
| Offline and compatibility | Locked local Windows build and official tooling from cached sources; hosted checks for previous tip | Repeat on final source and exact staged archives |
| Measurement | Layout and test evidence are available, not a performance baseline | Compare like-for-like action counts, startup, inspection, idle memory, build time, distribution size, dependency count |

Keep project data, source folders, previous successful packages and the live
installation out of release tests. Use only exact signed test fixtures and a
disposable Windows VM for installer and recovery checks. A synthetic negative
test may prove a validation rule; it does not prove a general security claim.

## Measured default-workspace density

At 820×600 and device scale 1 in the same local Chromium, the legacy Studio on
28ee60b showed 22 visible enabled authoring controls; the unified Studio on
e7745bf showed 9. This count covers items intersecting the viewport in the
authoring content or build/footer areas, excludes closed disclosures and hidden
or disabled elements, and uses the same stubbed native bridge with no source
selected. It is a screen-density measurement, not a native startup or task-time
benchmark. The remaining performance and action-count measurements are open.

To repeat this measurement, use the existing local Chromium/Playwright setup
from the layout regression tests. Run the following with each path pointing
to the relevant checkout's full UI folder:

    node scripts/measure-workspace-controls.mjs <legacy-ui-folder> <unified-ui-folder>

The script serves only those fixture files from an intercepted origin and
does not invoke a real build or modify project files.

## Build cancellation boundary

Studio sends cancellation only to the build registered to that window. The
compiler accepts it during preparation, then stops at a checkpoint. A large
file operation or an official PortableApps tool that has already started may
take until completion or the existing timeout to reach that checkpoint. A
cancellation accepted before final publication prevents destination replacement.
Once publication begins, Studio reports that it is too late and waits for the
real result. A cancelled PortableApps build may retain private staging evidence;
it neither promises deletion nor replays anything. This does not replace the
required restart, low-space, and installed-package qualification.

## Inferred Setup wizard artwork

For a new Studio project, AppWrap can use a supported embedded icon from the
selected primary executable when no custom wizard icon is set. Older projects
keep their original behavior until this option is enabled. The setting is saved
with the same build snapshot as the other inputs. Explicit wizard artwork
always wins. Unsupported images keep the default artwork.

During an opted-in build, the Windows scanner reads only an ordinary local
executable and generates one bounded ICO in memory. The Setup compiler checks
the size and hash of the actual captured executable before embedding the art.
Neither the source folder nor a saved project is modified. In Both mode this
affects only the Setup wizard, not PortableApps artwork. The EXE's Explorer icon
is separate and unchanged. This does not certify decoding on every platform or
layout.

## Combined source and low-space checks

Both packages use one captured source tree. If Studio supplies distinct authored
Setup and PortableApps roots, the build refuses before touching outputs. Use the
same root for both or build the packages separately. Older callers that omit an
explicit Setup root still request the single shared root.

The paired publication test injects the platform's filesystem-full error during
the last journal write and checks exact previous output bytes. This does not
exercise actual low free space on a mounted volume, storage quotas, or reboot
recovery.

## Shared project planning

The desktop and CLI now use the same read-only v1 project planner. For an
explicit project file, run:

    appwrap --cli --json project plan example.awproj

A plan reports package identity, output mode, path categories and review
requirements. It never opens the referenced files, starts a compiler, or
authorizes a key, runtime template, PortableApps tool, or replacement. The
existing CLI commands still accept their original manifest and flags. This is
a shared planning step, not a new CLI command for building an .awproj.
