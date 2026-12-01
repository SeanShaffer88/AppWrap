
## Intent-based start flow

The native home page offers Windows setup, making a portable app folder, and packaging an already-portable application. Standard/Advanced remains a separate presentation choice. Setup's first source page optionally adds a PortableApps.com installer; a new unknown program requires an explicit existing-portable versus configure choice. Home/back retains the canonical session; replacement/reset/close keeps the existing Save/Discard/Cancel boundary.

`AppWrap.Core.Wizard.WorkflowStart` derives stable applicable steps and navigation hints from canonical `ProjectAuthoring.Targets`. Version-1 intent/readiness/step hints live in RawFields. Open/render/save never reduce saved target combinations. Advanced Project → Output Targets and the exact per-target output-path dialog retain all outputs, custom filenames and inactive/invalid drafts. Missing source inference carries pending card choices; saved project targets always win until an explicit workflow edit.

The source follows the approved `docs/start-page-workflow-contract.md` and shown start-page mockup. Added flow regression source and the pending render harness must be reviewed before the execution gate reopens; old-flow screenshots do not qualify the changed routes.
