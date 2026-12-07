# Third-party notices

AppWrap depends on third-party Rust crates and Tauri/WebView2 platform components. Their exact versions and registry checksums are recorded in `Cargo.lock`. This file is a summary, not a replacement for the license texts distributed with those packages.

Major components include:

- **Tauri** — desktop shell and command bridge (MIT/Apache-2.0).
- **Serde / serde_json / TOML** — manifest and DTO serialization (MIT/Apache-2.0).
- **zstd / zstd-sys / lz4_flex** — payload compression (BSD/Apache-2.0/MIT, see crate licenses).
- **ed25519-dalek / ChaCha20-Poly1305 / SHA-2 / PBKDF2** — signatures, encryption, hashing, key derivation (Apache-2.0/MIT/BSD-style, see crate licenses).
- **windows-sys / windows crate / winreg** — Windows API and registry bindings (MIT/Apache-2.0).
- **libloading / zip / Rayon** — plugin loading, archive support, parallel verification (MIT/Apache-2.0/BSD-style, see crate licenses).

Microsoft WebView2 Runtime is a separate Microsoft component governed by its own license and distribution terms. It is not included in this repository. Generated installers may use an installed WebView2 runtime or an explicitly supplied offline bundle/fixed runtime.

Before redistribution, review all transitive dependency licenses and any notices required by the selected compression, cryptography, and Windows components.
