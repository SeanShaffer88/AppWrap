## Summary

What changed for the user, and why?

## Workflow and product checks

See [the design standard](../docs/WORKFLOW-PARITY.md) for AppWrap’s canonical vocabulary and acceptance requirements.

- [ ] This is an original, clean-room implementation. It does not copy Clickteam assets, colors, or dialog text.
- [ ] I checked the affected workflow and options against a named reference version. I marked each claim Verified, Partial, Planned, or Not applicable and recorded evidence.
- [ ] The three-step default stays simple. Full Setup and Advanced preserve the same schema-driven project without dropping options.
- [ ] The affected UI is accessible, keyboard-first, high-DPI-aware, and localization-ready. Limits are recorded.
- [ ] The change remains Windows-native, offline-first, portable-aware, free/open-source, and free of paid tiers, outbound telemetry, adware, and bundleware.
- [ ] For PAF changes: validation is separate from Build; the log, output path, and final checksum are available. I recorded which upgrade, data, and registry behaviors were verified.

## Code and safety checks

- [ ] The change is typed, explicit, modular, cohesive, and self-documenting. It keeps dependencies and coupling low and isolates side effects.
- [ ] Changed paths are defensive, fail-fast, Unicode-safe, long-path-safe, path-traversal-safe, and least-privilege. Errors are observable and auditable.
- [ ] Repeat, interruption, rollback, and migration behavior is tested where affected. Claims of atomicity, backward compatibility, deterministic or reproducible builds, and signed output cite applicable evidence.
- [ ] Build inputs and outputs are versioned and checksum-verified where affected. Record checks, environment, and unverified limits below.

## Verification

List the tested revision, checks that passed, and checks that were not run.
