#![cfg(windows)]

use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn recipe_command(action: &str, path: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_appwrap-cli"))
        .args(["recipe", action, "--json"])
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
    let out = recipe_command("validate", &recipe_path);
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

    let inspected = recipe_command("inspect", &recipe_path);
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    let output = String::from_utf8(inspected.stdout).unwrap();
    let target: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(target["targetEvaluated"], true);
    assert_eq!(target["artifactVerified"], false);
    let evidence = target["evidence"].as_array().unwrap();
    assert_eq!(evidence.len(), 2);
    assert_eq!(evidence[0]["scope"], "machine32_bit_view");
    assert_eq!(evidence[1]["scope"], "machine64_bit_view");
    for item in evidence {
        assert_eq!(item["architecture"], "x64");
    }
    assert!(!output.contains("not-installed"));
    assert!(!absent_bundle.exists());
    assert_eq!(fs::read(&recipe_path).unwrap(), bytes);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    let outside = tempfile::tempdir().unwrap();
    let linked = outside.path().join("alias.json");
    fs::hard_link(&recipe_path, &linked).unwrap();
    assert!(!recipe_command("validate", &linked).status.success());
    assert!(!recipe_command("inspect", &linked).status.success());
    assert!(!recipe_command("validate", &recipe_path).status.success());
    assert_eq!(fs::read(&recipe_path).unwrap(), bytes);
}

#[test]
fn bundle_hash_mismatch_stops_before_signature_and_match_does_not_imply_trust() {
    use appwrap_core::integrity::sha256_hex;

    let temp = tempfile::tempdir().unwrap();
    let artifacts = temp.path().join("deps");
    fs::create_dir(&artifacts).unwrap();
    let recipe_path = temp.path().join("recipe.json");
    let artifact = artifacts.join("synthetic-unsigned.exe");
    fs::copy(env!("CARGO_BIN_EXE_appwrap-cli"), &artifact).unwrap();
    let bytes = fs::read(&artifact).unwrap();
    let mut recipe = json!({
        "schemaVersion":1, "recipeId":"offline-runtime", "revision":1,
        "product":"webview2_evergreen", "architecture":"x64", "required":true,
        "version":{"kind":"exact","version":"123.0.0.1"},
        "delivery":{"kind":"offline_bundle","file":"deps/synthetic-unsigned.exe",
                    "sha256":"ab".repeat(32),"publisher":"microsoft_corporation"}
    });
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_appwrap-cli"))
            .args(["recipe", "bundle", "--json"])
            .arg(&recipe_path)
            .output()
            .unwrap()
    };
    fs::write(&recipe_path, serde_json::to_vec(&recipe).unwrap()).unwrap();
    let first = run();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let report: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(report["bytes"], "mismatch");
    assert_eq!(report["signature"], "not_checked");
    assert_eq!(report["publisher"], "not_checked");
    assert!(report["windowsStatus"].is_null());

    let pin = sha256_hex(&bytes);
    recipe["delivery"]["sha256"] = json!(pin);
    let declaration = serde_json::to_vec(&recipe).unwrap();
    fs::write(&recipe_path, &declaration).unwrap();
    let signed_check = run();
    assert!(
        signed_check.status.success(),
        "{}",
        String::from_utf8_lossy(&signed_check.stderr)
    );
    let report: Value = serde_json::from_slice(&signed_check.stdout).unwrap();
    assert_eq!(report["bytes"], "match");
    assert_eq!(report["signature"], "no_signature_found");
    assert_eq!(report["publisher"], "not_checked");
    assert_eq!(report["productIdentityVerified"], false);
    assert_eq!(report["offlineInstallabilityVerified"], false);
    assert_eq!(report["launchAuthorized"], false);
    let stdout = String::from_utf8(signed_check.stdout).unwrap();
    assert!(!stdout.contains("synthetic-unsigned"));
    assert!(!stdout.contains(&pin));
    assert_eq!(fs::read(&recipe_path).unwrap(), declaration);
    assert_eq!(fs::read(&artifact).unwrap(), bytes);
    assert_eq!(fs::read_dir(&artifacts).unwrap().count(), 1);

    let outside = tempfile::tempdir().unwrap();
    fs::hard_link(&artifact, outside.path().join("alias.exe")).unwrap();
    let linked = run();
    assert!(!linked.status.success());
    assert!(!String::from_utf8_lossy(&linked.stderr).contains("synthetic-unsigned"));
}
