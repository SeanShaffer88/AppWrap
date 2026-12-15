fn main() {
    println!("cargo:rustc-check-cfg=cfg(appwrap_setup_msi)");
    println!("cargo:rerun-if-env-changed=APPWRAP_SETUP_MSI");
    println!("cargo:rerun-if-env-changed=APPWRAP_SETUP_SHA256");
    println!("cargo:rerun-if-env-changed=APPWRAP_SETUP_PRODUCT");
    println!("cargo:rerun-if-env-changed=APPWRAP_SETUP_PACKAGE_CODE");
    match (
        std::env::var_os("APPWRAP_SETUP_MSI"),
        std::env::var_os("APPWRAP_SETUP_SHA256"),
    ) {
        (None, None) => {}
        (Some(file), Some(digest)) => {
            let file = std::path::PathBuf::from(file);
            let digest = digest.to_str().expect("Expected a SHA-256 hex digest");
            assert!(
                file.is_absolute() && file.is_file(),
                "Expected an absolute MSI path"
            );
            assert!(digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()));
            for key in ["APPWRAP_SETUP_PRODUCT", "APPWRAP_SETUP_PACKAGE_CODE"] {
                let id = std::env::var(key)
                    .expect("Use scripts/build_ribbon_setup.py for verified MSI identity");
                assert!(
                    id.len() == 38
                        && id.bytes().enumerate().all(|(i, c)| match i {
                            0 => c == b'{',
                            37 => c == b'}',
                            9 | 14 | 19 | 24 => c == b'-',
                            _ => c.is_ascii_hexdigit(),
                        }),
                    "Expected a braced GUID in {key}"
                );
            }
            println!("cargo:rerun-if-changed={}", file.display());
            println!("cargo:rustc-cfg=appwrap_setup_msi");
        }
        _ => panic!("Set APPWRAP_SETUP_MSI and APPWRAP_SETUP_SHA256 together"),
    }
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if msvc && std::env::var_os("APPWRAP_SETUP_MSI").is_some() {
        // Use Tauri's existing resource compiler, including the application icon.
        // Explicit asInvoker avoids legacy Windows setup elevation heuristics.
        let windows = tauri_build::WindowsAttributes::new().app_manifest(
            r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
            <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
                <security><requestedPrivileges>
                    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
                </requestedPrivileges></security>
            </trustInfo>
            <dependency><dependentAssembly>
                <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls"
                    version="6.0.0.0" publicKeyToken="6595b64144ccf1df"
                    processorArchitecture="*" language="*"/>
            </dependentAssembly></dependency>
            </assembly>"#,
        );
        tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
            .expect("Failed to build Windows resources for ribbon Setup");
    } else {
        tauri_build::build();
    }
    if msvc {
        // The pinned Tauri build emits this compiled resource for bins only.
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        let resource = out.join("resource.lib");
        assert!(resource.is_file(), "Missing Tauri Windows resources");
        println!("cargo:rustc-link-arg-examples={}", resource.display());
    }
}
