use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let icon = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("icon.ico")
        .canonicalize()
        .expect("missing AppWrap portable launcher icon");
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let base = version.split('-').next().unwrap_or(&version);
    let parts = base.split('.').collect::<Vec<_>>();
    let numeric = match parts.as_slice() {
        [major, minor, patch] => format!("{major}, {minor}, {patch}, 0"),
        [major, minor, patch, revision] => format!("{major}, {minor}, {patch}, {revision}"),
        _ => panic!("unsupported AppWrap package version: {version}"),
    };
    let template = fs::read_to_string("windows.rc").expect("missing Windows resource template");
    let resource = template
        .replace("@FILEVERSION@", &numeric)
        .replace("@PRODUCTVERSION@", &numeric)
        .replace("@FILEVERSION_STRING@", base)
        .replace("@ICON@", &icon.to_string_lossy().replace('\\', "/"));
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("windows.rc");
    fs::write(&output, resource).expect("cannot write Windows resource");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile(output, embed_resource::NONE)
            .manifest_optional()
            .expect("failed to embed AppWrap portable icon");
    }
    println!("cargo:rerun-if-changed=windows.rc");
    println!("cargo:rerun-if-changed=icon.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
}
