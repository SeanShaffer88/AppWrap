#![cfg(windows)]

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn invoke(selected: &Path, local: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_appwrap-cli"));
    command
        .arg("paf-review")
        .arg(selected)
        .arg("--json")
        .env("LOCALAPPDATA", local)
        .env("APPWRAP_HEADLESS", "1");
    command
}

#[test]
fn paf_review_through_windows_cli_reads_only_selected_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let selected = temp.path().join("Demo Portable");
    let local = temp.path().join("no-app-state");
    let info = selected.join("App/AppInfo/AppInfo.INI");
    fs::create_dir_all(info.parent().unwrap()).unwrap();
    let data = "\u{feff}[Format]\r\nType=PortableApps.comFormat\r\n[Details]\r\nAppID=Demo\r\nName=Demo Portable\r\n[Version]\r\nPackageVersion=2.0.0.0\r\n[Control]\r\nStart=Demo.exe\r\nIcons=2\r\nStart2=do-not-read\r\n[Unknown]\r\nInternalSecret=do-not-export\r\n";
    fs::write(&info, data).unwrap();
    let start = selected.join("Demo.exe");
    fs::write(&start, b"not an executable").unwrap();
    let keep = selected.join("Data/private.txt");
    fs::create_dir_all(keep.parent().unwrap()).unwrap();
    fs::write(&keep, b"do-not-export-data").unwrap();
    fs::write(
        selected.join("App/AppInfo/installer.ini"),
        b"do-not-export-settings",
    )
    .unwrap();

    let output = invoke(&selected, &local).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    let json: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["current"]["app_id"], "Demo");
    assert_eq!(json["current"]["launcher"], "present");
    assert_eq!(json["current"]["menu_icons"], 2);
    assert_eq!(json["current"]["installer_settings"], "present");
    assert!(!text.contains("do-not-"));
    assert!(!text.contains(selected.to_string_lossy().as_ref()));
    assert!(!local.exists());
    assert_eq!(fs::read_to_string(&info).unwrap(), data);
    assert_eq!(fs::read(start).unwrap(), b"not an executable");
    assert_eq!(fs::read(keep).unwrap(), b"do-not-export-data");

    let log = temp.path().join("must-not-create");
    let denied = invoke(&selected, &local)
        .arg("--log")
        .arg(&log)
        .output()
        .unwrap();
    assert!(!denied.status.success());
    assert!(!log.exists());
    assert!(!local.exists());
}

#[test]
fn refuses_network_path_before_opening_it() {
    let temp = tempfile::tempdir().unwrap();
    let selected = Path::new(r"\\appwrap-inert-test.invalid\never-resolve");
    let output = invoke(selected, temp.path()).output().unwrap();
    assert!(output.status.success());
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["current"]["findings"][0], "invalid_project_folder");
}
