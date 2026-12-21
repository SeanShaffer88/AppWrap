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
