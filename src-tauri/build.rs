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
    tauri_build::build();
}
