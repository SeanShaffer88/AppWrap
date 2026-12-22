#![cfg(windows)]

use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn validate(path: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_appwrap-cli"))
        .args(["recipe", "validate", "--json"])
        .arg(path)
        .output()
        .unwrap()
}

#[test]
fn validates_only_the_selected_recipe_and_never_opens_the_declared_bundle() {
    let dir = tempfile::tempdir().unwrap();
    let recipe_path = dir.path().join("runtime.json");
    let absent_bundle = dir.path().join("not-installed.exe");
    let recipe = json!({
        "schemaVersion":1, "recipeId":"offline-runtime", "revision":1,
        "product":"dotnet_runtime", "architecture":"x64", "required":true,
        "version":{"kind":"exact","version":"8.0.12"},
        "delivery":{"kind":"offline_bundle","file":"not-installed.exe",
                    "sha256":"ab".repeat(32),"publisher":"microsoft_corporation"}
    });
    let bytes = serde_json::to_vec(&recipe).unwrap();
    fs::write(&recipe_path, &bytes).unwrap();
    let out = validate(&recipe_path);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let output = String::from_utf8(out.stdout).unwrap();
    let result: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(result["declarationValid"], true);
    assert_eq!(result["artifactVerified"], false);
    assert_eq!(result["targetEvaluated"], false);
    assert!(!output.contains("not-installed"));
    assert!(!absent_bundle.exists());
    assert_eq!(fs::read(&recipe_path).unwrap(), bytes);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

    let outside = tempfile::tempdir().unwrap();
    let linked = outside.path().join("alias.json");
    fs::hard_link(&recipe_path, &linked).unwrap();
    assert!(!validate(&linked).status.success());
    assert!(!validate(&recipe_path).status.success());
    assert_eq!(fs::read(&recipe_path).unwrap(), bytes);
}
