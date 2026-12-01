# Audit Remediation UI Contract

Preview: `AppWrap-IDE-Branding-Preview-2026-11-28.html`, delivered in the task outputs. This is a design artifact, not runtime evidence. No interface verification has run.

Use the existing native WPF controls and FluentGruv v1.3.0 semantic resources from ThemeCatalog and docs/DESIGN.md. Preserve all seven palettes and Windows high contrast. No new UI framework, account, web service or telemetry. The frontend-ui-engineering skill's Design System Adherence and Meaningful Empty/Error States rules guide this mockup; user tests-last overrides its early execution checklist.

- Standard remains an easy linear guided workflow. Advanced exposes document/project navigation and full supported configuration. Complexity and artifact targets are independent. Switching either preserves inactive choices and all document/invalid/pending drafts.
- One ProjectSession owns all authoring values. Document editors retain state outside WPF controls. Project Save/Open/Save As and Save/Discard/Cancel operate on the complete project. Save Project describes the atomic project record; explicit source export/write remains distinguishable.
- The source choice distinguishes wrapping a raw program folder from building an existing PAF layout. Source folders can be read-only; project save location is independent.
- Branding offers application/launcher icon, supported installer-icon override, and installer left-pane art. Show normalized crop/dimensions and applicable targets. PAF exports retain artwork and a consumable offline compilation recipe. Project configuration and wizard selectors share canonical values; no stale overwrite.
- Use a converted-image preview from the same conversion used in builds. Mockup artwork is illustrative; the product shows actual selected bytes. Do not display Verified until corresponding evidence exists.
- Provide effective build plan, generated-source preview, source/line diagnostics and a local operation timeline. Show Used/Overridden/Unsupported/Review Required effects. Concise summaries and expandable details serve ordinary and expert users.
- Test controls identify the actual isolation/host-observation boundary, coverage, process completion, cancellation, cleanup and recovery. Unavailable isolation fails closed. Not Run and Incomplete remain visible results.
- Readable default body18 DIP, labels/code at least16 DIP, dense spacing, keyboard focus, paging/search/line navigation. No owned scrollbars; long/unbounded content uses pages. Native file dialogs retain OS behavior.
- Start maximized. Restored resizing is horizontal only, with monitor-work-area height and a content-safe minimum width. Appearance stays adjacent to Cancel/Exit. Adapt narrow/short layouts through paging rather than hiding required controls.

The preview illustrates navigation and state semantics; exact native placement can adapt to available work area while preserving these constraints. Final WPF layout, keyboard, DPI, actual generated installer graphics and accessibility verification occur only after all implementation is complete.
