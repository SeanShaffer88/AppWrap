# Offline source-cache audit

Last updated: 2026-12-07.

## Scope and result

The sandbox used an ignored directory source at `.cache/github-sources` because registry downloads were unavailable. The audit covered every package directory selected by the root lockfile.

| Check | Result |
| --- | --- |
| Cached package directories | 492 |
| Directories selected by the current `Cargo.lock` | 491 |
| Files covered by checksum maps | 33,743 |
| Lock-selected package checksum fields matching `Cargo.lock` | 491 / 491 |
| Mapped file hashes matching | 33,743 / 33,743 |
| Directories with provenance records | 492 / 492 |
| Formerly version-adjusted directories | 11, all replaced with exact-version upstream sources |
| Formerly provenance-less directories | 121, all reconciled; 120 GitHub commits confirmed, 1 GitLab commit unchecked |

This verifies internal consistency of the offline mirror. It does **not** prove byte-for-byte identity with the published `.crate` archives, because those archives could not be downloaded in the sandbox.

## Exact-version source replacements

Each package below was previously represented by source from a different version with only the manifest version changed. It was replaced with source whose own manifest declares the required version.

| Package | Upstream repository | Ref | Ref type |
| --- | --- | --- | --- |
| `android_system_properties 0.1.7` | `nical/android_system_properties` | `1b32e5e5e1e0449438ed4cbc3f8a1418ad17c07c` | commit |
| `curve25519-dalek-derive 0.1.1` | `dalek-cryptography/curve25519-dalek` | `derive-0.1.1` | tag |
| `fiat-crypto 0.2.9` | `kayabaNerve/fiat-crypto` | `df9fd50a432fc43c29d20330599e1c828555a99c` | commit |
| `ipnet 2.12.3` | `krisprice/ipnet` | `2993c8b05f14a72bc7c719059be1bc2117087ac3` | commit |
| `jiff-core 0.1.8` | `BurntSushi/jiff` | `6cc92cfe001b0a0fa1cc97925bcfbc3b5c687809` | commit |
| `regex-automata 0.4.19` | `rust-lang/regex` | `1.13.2` | tag |
| `regex-syntax 0.8.12` | `rust-lang/regex` | `1.13.2` | tag |
| `sync_wrapper 1.0.3` | `Actyx/sync_wrapper` | `e6c43736820be4432ffcb54567cbfede44952245` | commit |
| `toml 1.2.3+spec-1.1.0` | `toml-rs/toml` | `toml-v1.2.3` | tag |
| `toml_edit 0.25.21+spec-1.1.0` | `toml-rs/toml` | `v0.25.21` | tag |
| `toml_parser 1.1.7+spec-1.1.0` | `toml-rs/toml` | `toml_parser-v1.1.7` | tag |

The regex packages were taken from the `regex 1.13.2` tag, which contains those exact subcrate versions. The Jiff core package was taken from the commit where `jiff-core` declares `0.1.8`.

The cache retains one historical unused directory, `embed-resource 2.5.2`; the Tauri build selects `embed-resource 3.0.12`, so the older directory is not selected by the current lockfile.

After replacement, the full Windows-GNU all-target check, release cross-build, and 22 platform-neutral tests passed again.

## Provenance restoration

The 121 directories without `.appwrap-source.json` records all contained crate-vendor `.cargo_vcs_info.json` metadata. Their records were reconstructed from that metadata plus the package manifest repository URL.

- 120 referenced GitHub commits were confirmed through the GitHub API.
- `libredox 0.1.25` references `https://gitlab.redox-os.org/redox-os/libredox.git`; that host was outside the sandbox network allowlist, so its commit was recorded but not independently checked.
- Existing vendor-snapshot provenance records were retained as vendor provenance, not relabeled as upstream verification.

## Remaining limitation

Before a production release, fetch the locked registry packages through normal Cargo infrastructure on a networked machine and verify the published `.crate` checksums. The local mirror is suitable for reproducible sandbox checks only.
