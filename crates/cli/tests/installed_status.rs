#![cfg(windows)]

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::{json, Value};

fn check(temp: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_appwrap-cli"))
        .args(["installed-status", "--app-id", "test-app", "--json"])
        .args(args)
        .env("LOCALAPPDATA", temp.join("user"))
        .env("PROGRAMDATA", temp.join("machine"))
        .env("APPWRAP_HEADLESS", "1")
        .output()
        .unwrap()
}

fn report(temp: &Path, args: &[&str]) -> Value {
    let result = check(temp, args);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}

fn install_record(temp: &Path, base: &str, scope: &str, version: &str) {
    let state = temp.join(base).join("AppWrap/State/test-app");
    fs::create_dir_all(&state).unwrap();
    let root = temp.join(format!("{base}-private-install"));
    let receipt = json!({
        "schema_version": 1, "app_id": "test-app", "name": "Synthetic",
        "version": version, "publisher": "Synthetic", "install_root": root,
        "scope": scope, "installed_at": 0, "uninstaller": state.join("Uninstall.exe"),
        "estimated_size": 0, "component_ids": [],
        "previous_version": null, "rollback_available": false
    });
    let journal = json!({
        "schema_version": 1, "app_id": "test-app", "version": version,
        "previous_version": null, "stage": "complete", "install_root": root,
        "staging_root": state.join("Staging"), "started_at": 0, "updated_at": 0,
        "completed_files": {}, "created_paths": [], "registry_backup": state.join("backup.json"),
        "profile_path": null,
    });
    for (name, data) in [
        ("install-receipt.json", receipt),
        ("install-journal.json", journal),
    ] {
        fs::write(state.join(name), serde_json::to_vec(&data).unwrap()).unwrap();
    }
}

#[test]
fn native_console_reports_both_scopes_and_never_creates_a_log() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let empty = report(root, &[]);
    assert_eq!(empty["result"], "no_record");
    assert!(fs::read_dir(root).unwrap().next().is_none());
    install_record(root, "user", "per-user", "1.13.0");
    install_record(root, "machine", "per-machine", "2.0.0");
    let both = report(root, &[]);
    assert_eq!(both["result"], "multiple");
    assert_eq!(
        both["scopes"][0],
        json!({"scope":"per-user","evidence":"completed_record","version":"1.13.0"})
    );
    assert_eq!(
        both["scopes"][1],
        json!({"scope":"per-machine","evidence":"completed_record","version":"2.0.0"})
    );
    let machine = report(root, &["--scope", "machine"]);
    assert_eq!(machine["result"], "recorded");
    assert_eq!(machine["scopes"].as_array().unwrap().len(), 1);
    assert_eq!(machine["scopes"][0]["scope"], "per-machine");
    let log = root.join("forbidden.log");
    let refused = check(root, &["--log", log.to_str().unwrap()]);
    assert_ne!(refused.status.code(), Some(0));
    assert!(!log.exists());
    assert!(!root.join("user/AppWrap/run.log").exists());
    assert!(!root.join("user-private-install").exists());
}

#[test]
fn unreadable_machine_record_does_not_confirm_a_single_scope() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    install_record(root, "user", "per-user", "1.13.0");
    install_record(root, "machine", "per-machine", "2.0.0");
    let journal = root.join("machine/AppWrap/State/test-app/install-journal.json");
    fs::write(&journal, b"not a journal").unwrap();
    let mixed = report(root, &[]);
    assert_eq!(mixed["result"], "unconfirmed");
    assert_eq!(mixed["scopes"][0]["evidence"], "completed_record");
    assert_eq!(mixed["scopes"][1]["evidence"], "unconfirmed");
    assert!(mixed["scopes"][1].get("version").is_none());
    assert_eq!(fs::read(&journal).unwrap(), b"not a journal");
}
