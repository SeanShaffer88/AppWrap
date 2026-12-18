# AppWrap Workflow and Option Parity

## Product promise

**Workflow-compatible and option-equivalent with Install Creator 2 Pro,
with an original UI and implementation.** Users should recognize the order of
work, find an equivalent for the options they need, and finish without knowing
AppWrap internals. AppWrap does not copy Clickteam icons, colors, dialog text,
code, artwork, or other assets. This clean-room goal does not imply project-file
interchange, copying the interface, or verified parity today.

Keep **Choose Files → Name Your App → Review and Build** as the default.
Closing Welcome opens the same project in Advanced. Apply the detailed sequence
below to **Full Setup**, not to the default three-step wizard. Both paths edit
the same project; switching paths must not drop settings.

## Interface structure

| Area | Design target | PortableApps.com tailoring |
|---|---|---|
| Menu and toolbar | File, Edit, Project, Build, Validate, Help; keep common commands easy to find. | Add **Validate PortableApps Format** and **Build PAF**. Validation never runs Build. |
| Left navigation | Keep AppWrap’s original icon rail and readable hover/focus labels. Group project sections in a predictable order. | Give **PortableApps.com** a project page before Build; distinguish settings for Setup and PAF. |
| Property editor | Context-sensitive controls for the current page or selected item. Use the same title, spacing, label, and help conventions throughout. | Show PAF fields, explain which output they affect, and put validation feedback beside the relevant field. |
| Bottom log and status | Summarize state; keep detailed build log, warnings, and errors available without crowding the editor. | Show the PAF validation result, output path, checksums, and build log once available. |
| Full Setup Wizard | Project → Files → Shortcuts → Registry/Config → Uninstall → Installer Options → Build. Keep optional steps skippable. | Insert **PortableApps** before Build. Preserve the selected output when switching between Full Setup and Advanced. |

## PortableApps.com page

These are acceptance requirements. Existing support for building from a
prepared PAF folder is not evidence that AppWrap can author all of these
fields or that any package preserves data during upgrade.

| Group | Required controls and behavior |
|---|---|
| App identity | AppID, Name, Version, Publisher, Homepage, Category, License. Show the generated or imported `appinfo.ini` and identify fields with errors. |
| Launcher and artwork | App Icon, Launcher EXE, Start Menu Folder, and language and splash options. Use original AppWrap styling around package-supplied artwork. |
| Package layout | Install Directory and Data Directory. Keep bundled app files separate from user data; describe which folders are preserved. |
| Installer options | Show the selected installer options and whether registry-free mode is configured. Do not promise registry-free behavior without runtime evidence for that package. |
| Validation and delivery | Validate paths and PortableApps Format separately from building. State missing dependencies and validation limits. Build to an explicit `.paf.exe` path and report the checksum from the finished output. |

## What we can claim today

- The current draft keeps the three-step flow as the default, with optional
  Advanced settings and Full Setup. It does **not** yet provide the target
  Full Setup ordering, menu groups, or a dedicated PortableApps navigation
  entry before Build.
- The current PortableApps editor accepts an existing portable folder, artwork,
  output path, launcher/installer INI settings, and pinned local tools. It
  checks offline readiness. Full metadata authoring, a unified validation
  report, and package-specific runtime behavior are separate parity work.
- Track each behavior as **Verified**, **Partial**, **Planned**, or **Not
  applicable**. For Verified, record the reference edition, test input,
  observed behavior, and AppWrap revision. A similar label is not enough.
  Record actual differences and distinguish installer-payload signing from
  Windows Authenticode signing.

## Canonical vocabulary

Use these words for requirements and review. Use them as product claims only
when the relevant behavior is verified.

**Product:** Free / open-source / no paid tier; Windows-native; offline-first;
no telemetry; no bundleware / no adware; portable-aware; workflow-compatible;
feature-equivalent; clean-room / original implementation; project-based;
wizard-driven; schema-driven; deterministic; reproducible; transactional;
rollback-capable; atomic install/uninstall; accessible; keyboard-first;
high-DPI-aware; localization-ready; secure-by-default; least-privilege;
audit-friendly; signed-build-capable; backward-compatible; extensible.

**Code:** Clean; modular; cohesive; low-coupling; self-documenting; typed;
explicit; defensive; fail-fast; deterministic; idempotent; atomic;
immutable-by-default; pure where possible; side-effect-isolated; testable;
observable; auditable; dependency-minimal; reproducible-build; Unicode-safe;
long-path-safe; path-traversal-safe; checksum-verified; versioned;
migration-safe; themeable; extensible.

**Meaning of critical claims:** “No telemetry” means no telemetry leaves the
machine; optional diagnostics are local and off by default. “Reproducible” means
the stated inputs, tool versions and flags can reproduce the artifact under
the documented conditions, not just that a receipt exists. “Atomic
install/uninstall” is a target with tested failure boundaries, not a claim
that every Windows file and registry action is one transaction.
