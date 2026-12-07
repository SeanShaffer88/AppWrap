# Source availability

The complete source code for AppWrap's Rust workspace, Tauri application, command-line interface, UI, examples, documentation, and CI workflows is provided in this repository under the MIT license.

AppWrap does not bundle PortableApps.com launcher sources, Inno Setup, NSIS, WiX, 7-Zip, PortableApps infrastructure, or a .NET backend. Compression, archive handling, signing primitives, planning, and installer behavior are implemented in the workspace using the dependencies declared in `Cargo.toml` and `Cargo.lock`.

Third-party dependencies retain their respective licenses. See [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
