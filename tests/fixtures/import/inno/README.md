# Inno Setup import fixtures

These are **real, licensed** Inno Setup projects used to develop and test the
Migration Assistant importer (`appwrap import`). They are byte-identical copies
of the upstream files; they are test inputs only and never built or executed.

## `setup.iss` — uDesktopMascot

- Upstream: <https://github.com/MidraLab/uDesktopMascot> (`setup.iss`,
  branch `develop`, commit `f00728d9040176469ee9a04092bf7205a5cb887f`).
- License: Apache License 2.0 (<https://github.com/MidraLab/uDesktopMascot/blob/develop/LICENSE>).
  Copyright MidraLab.
- Exercises: literal `#define`s, `[Tasks]` with `Flags: unchecked`, `[Files]`
  with wildcards and `recursesubdirs createallsubdirs`, `[Icons]` with a task-
  gated desktop shortcut, `[Run]` with `nowait postinstall skipifsilent`,
  `x64compatible` architectures.

## `rig.iss` — r-lib/rig (The R Installation Manager)

- Upstream: <https://github.com/r-lib/rig> (`rig.iss`, branch `main`, commit
  `fdbb675a056806ba44acae86a60be3ae62af19c9`).
- License: MIT (<https://github.com/r-lib/rig/blob/main/LICENSE>).
  Copyright Gabor Csardi.
- Exercises the **blocked** path: `[Code]` Pascal (`NeedsAddPath`, `GHPath`,
  `CurStepChanged`), a custom `Check:` on a `[Registry]` entry, and an
  `expandsz` value the importer must not guess. The report must refuse to
  claim the project is migrated and list exactly what a human must port.
