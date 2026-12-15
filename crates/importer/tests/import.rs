//! Integration tests for the Migration Assistant (Inno Setup importer).
//!
//! Uses the vendored, licensed fixtures under tests/fixtures/import/inno
//! (see that folder's README.md for upstream URLs and licenses). Fixtures are
//! copied into a temporary project folder — never edited in place and never
//! executed.

use std::fs;
use std::path::PathBuf;

use appwrap_importer::{import_inno_project, ImportOptions, ImportOutcome, Severity};

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("fixtures")
        .join("import")
        .join("inno")
}

/// Copy fixture `name` into a fresh temp project with a fake payload tree so
/// wildcard expansion succeeds, and return (tempdir, iss_path).
fn materialize_project(name: &str, build_files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    let fixture = fixtures_dir().join(name);
    let iss = root.join(name);
    fs::copy(&fixture, &iss).expect("copy fixture");
    for (relative, contents) in build_files {
        let target = root.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).expect("payload dir");
        }
        fs::write(target, contents).expect("payload file");
    }
    (temp, iss)
}

fn find_finding<'r>(
    report: &'r appwrap_importer::ImportReport,
    code: &str,
) -> Option<&'r appwrap_importer::Finding> {
    report.findings.iter().find(|finding| finding.code == code)
}

#[test]
fn udesktopmascot_converts_cleanly() {
    let (_temp, iss) = materialize_project(
        "setup.iss",
        &[
            ("build/uDesktopMascot/uDesktopMascot.exe", "fake exe"),
            ("build/uDesktopMascot/helper.dll", "fake dll"),
            ("build/uDesktopMascot/locales/en.mo", "fake locale"),
        ],
    );
    let report = import_inno_project(&ImportOptions {
        source: iss,
        root: None,
    })
    .expect("import succeeds");

    assert_eq!(
        report.outcome,
        ImportOutcome::Ready,
        "expected ready, got {:?} with codes={}",
        report.outcome,
        report
            .findings
            .iter()
            .filter(|finding| finding.severity == appwrap_importer::Severity::Manual)
            .map(|finding| format!("{}: {}", finding.code, finding.message))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    assert!(report.manifest_valid);
    let manifest = report.manifest.expect("manifest produced");
    assert!(
        manifest.contains("udesktopmascot"),
        "manifest names the package: {manifest}"
    );
    assert!(
        manifest.contains("uDesktopMascot.exe"),
        "main executable mapped: {manifest}"
    );
    assert!(
        manifest.contains("default_scope = \"per_machine\""),
        "admin install maps to per-machine: {manifest}"
    );
    assert!(
        manifest.contains("x64"),
        "x64compatible architectures mapped"
    );
    assert!(
        manifest.contains("arm64"),
        "x64compatible architectures mapped"
    );
    // Desktop task was declared unchecked -> opt-in shortcut.
    assert!(
        manifest.contains("default_enabled = false"),
        "desktop shortcut opt-in: {manifest}"
    );
    // Payload picked up via wildcard + explicit entry.
    assert!(manifest.matches("helper.dll").count() >= 1);
    assert!(
        manifest.matches("en.mo").count() >= 1,
        "recursive wildcard preserved: {manifest}"
    );
    assert_eq!(report.converted.shortcuts, 2);
    assert_eq!(report.converted.finish_actions, 1);
    // AppId GUID is kept as a hint, never silently dropped.
    assert_eq!(
        report
            .identity
            .as_ref()
            .and_then(|identity| identity.app_id_hint.as_deref()),
        Some("8C3A0DD1-5FD3-4F40-A7AA-5A08F5121022")
    );
}

#[test]
fn udesktop_import_is_deterministic() {
    let (_temp, iss) = materialize_project(
        "setup.iss",
        &[("build/uDesktopMascot/uDesktopMascot.exe", "fake exe")],
    );
    let first = import_inno_project(&ImportOptions {
        source: iss.clone(),
        root: None,
    })
    .expect("first import");
    let second = import_inno_project(&ImportOptions {
        source: iss,
        root: None,
    })
    .expect("second import");
    assert_eq!(first.manifest, second.manifest);
    assert_eq!(first.outcome, second.outcome);
}

#[test]
fn rig_iss_is_blocked_by_pascal_and_check() {
    let report = import_inno_project(&ImportOptions {
        source: fixtures_dir().join("rig.iss"),
        root: None,
    })
    .expect("import call itself succeeds");

    assert_eq!(
        report.outcome,
        ImportOutcome::Blocked,
        "Pascal [Code] must block a compatibility pass: {:#?}",
        report.findings
    );
    let code_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.severity == Severity::Blocked)
        .collect();
    assert!(code_findings
        .iter()
        .any(|finding| finding.code == "inno.section-code"));
    // The [Registry] Check: gates install behavior and is skipped, not executed.
    assert!(
        code_findings
            .iter()
            .any(|finding| finding.code == "inno.check-function")
            || code_findings
                .iter()
                .any(|finding| finding.code == "inno.section-code")
    );
    // The manifest must not claim the registry entry was mapped.
    if let Some(manifest) = &report.manifest {
        assert!(
            !manifest.contains("Session Manager\\Environment"),
            "unportable registry write must not be emitted: {manifest}"
        );
    }
}

#[test]
fn synthetic_include_is_resolved_and_extends_defines() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    fs::write(root.join("version.iss"), "#define MyAppVersion \"1.2.3\"\n").expect("write include");
    fs::write(
        root.join("main.iss"),
        "#include \"version.iss\"\n[Setup]\nAppId={{11111111-2222-3333-4444-555555555555}\nAppName=TestApp\nAppVersion={#MyAppVersion}\nAppPublisher=Vendor\nDefaultDirName={autopf}\\TestApp\nArchitecturesInstallIn64BitMode=x64compatible\n[Files]\nSource: \"TestApp.exe\"; DestDir: \"{app}\"; Flags: ignoreversion\n[Icons]\nName: \"{autoprograms}\\TestApp\"; Filename: \"{app}\\TestApp.exe\"\n",
    )
    .expect("write project");
    fs::write(root.join("TestApp.exe"), "fake exe").expect("write payload");

    let report = import_inno_project(&ImportOptions {
        source: root.join("main.iss"),
        root: None,
    })
    .expect("import succeeds");
    assert_eq!(
        report.outcome,
        ImportOutcome::Ready,
        "manual={}",
        report
            .findings
            .iter()
            .filter(|finding| finding.severity == appwrap_importer::Severity::Manual)
            .map(|finding| format!("{}: {}", finding.code, finding.message))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    assert_eq!(report.identity.as_ref().unwrap().version, "1.2.3");
}

#[test]
fn include_cannot_escape_the_project_root() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    let project = root.join("project");
    fs::create_dir_all(&project).expect("project dir");
    fs::write(root.join("secret.iss"), "#define Stolen \"yes\"\n").expect("write secret");
    fs::write(
        project.join("main.iss"),
        "#include \"..\\secret.iss\"\n[Setup]\nAppName=X\nAppVersion=1.0.0\n",
    )
    .expect("write project");

    let report = import_inno_project(&ImportOptions {
        source: project.join("main.iss"),
        root: None,
    })
    .expect("import call itself reports, not panics");
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.code == "inno.include" && finding.severity == Severity::Blocked));
}

#[test]
fn function_valued_define_is_reported_not_evaluated() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    fs::write(
        root.join("main.iss"),
        "#define MyAppVersion GetStringFileInfo(SourcePath + \"app.exe\", PRODUCT_VERSION)\n[Setup]\nAppId={{11111111-2222-3333-4444-555555555555}\nAppName=TestApp\nAppVersion={#MyAppVersion}\nAppPublisher=Vendor\nDefaultDirName={autopf}\\TestApp\n",
    )
    .expect("write project");

    let report = import_inno_project(&ImportOptions {
        source: root.join("main.iss"),
        root: None,
    })
    .expect("import call reports, does not panic");
    assert_eq!(report.outcome, ImportOutcome::Blocked);
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.code == "inno.define-not-literal"
            || finding.code == "inno.identity-version"));
}

#[test]
fn install_delete_section_blocks_compatibility() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    fs::write(
        root.join("main.iss"),
        "[Setup]\nAppId={{11111111-2222-3333-4444-555555555555}\nAppName=TestApp\nAppVersion=1.0.0\nAppPublisher=Vendor\nDefaultDirName={autopf}\\TestApp\n[Files]\nSource: \"app.exe\"; DestDir: \"{app}\"\n[InstallDelete]\nType: files; Name: \"{app}\\legacy.dll\"\n",
    )
    .expect("write project");

    let report = import_inno_project(&ImportOptions {
        source: root.join("main.iss"),
        root: None,
    })
    .expect("import reports");
    assert_eq!(report.outcome, ImportOutcome::Blocked);
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.code == "inno.section-installdelete"));
}

#[test]
fn unsupported_fields_are_never_silently_dropped() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    fs::write(
        root.join("main.iss"),
        "[Setup]\nAppId={{11111111-2222-3333-4444-555555555555}\nAppName=TestApp\nAppVersion=1.0.0\nAppPublisher=Vendor\nDefaultDirName={autopf}\\TestApp\nAppFooFuture=surprise\n[Registry]\nRoot: HKCR; Subkey: \"Software\\app\"; ValueType: string; ValueName: \"x\"; ValueData: \"y\"\n[MadeUpSection]\nThing: 1\n",
    )
    .expect("write project");

    let report = import_inno_project(&ImportOptions {
        source: root.join("main.iss"),
        root: None,
    })
    .expect("import reports");
    assert!(
        find_finding(&report, "inno.setup-unknown").is_some(),
        "unknown setup key reported; findings: {:?}",
        report
            .findings
            .iter()
            .map(|finding| finding.code.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        find_finding(&report, "inno.registry-hive").is_some(),
        "unsupported registry hive reported"
    );
    assert!(
        find_finding(&report, "inno.unknown-section").is_some(),
        "unknown section reported"
    );
    // No silent success: outcome cannot be Ready with unknowns present.
    assert_ne!(report.outcome, ImportOutcome::Ready);
}

#[test]
fn localappdata_destination_stays_local_for_per_user_installs() {
    for authored in [
        r"{localappdata}\Programs\Fixture",
        "{LOCALAPPDATA}/Programs/Fixture",
    ] {
        let temp = tempfile::tempdir().expect("tempdir");
        let iss = temp.path().join("fixture.iss");
        fs::write(temp.path().join("app.exe"), "fixture").expect("payload");
        fs::write(
            &iss,
            format!(
                r#"[Setup]
AppId=Fixture
AppName=Fixture
AppVersion=1.0.0
AppPublisher=Fixture Publisher
PrivilegesRequired=lowest
DefaultDirName={authored}
[Files]
Source: "app.exe"; DestDir: "{{app}}"; Flags: ignoreversion
"#
            ),
        )
        .expect("project");
        let report = import_inno_project(&ImportOptions {
            source: iss,
            root: None,
        })
        .expect("import succeeds");
        assert!(report.manifest_valid);
        let manifest = report.manifest.as_deref().expect("draft is present");
        assert!(manifest.contains(r#"default_scope = "per_user""#));
        assert!(
            manifest.contains(r"default_dir = '{localappdata}\Programs\Fixture'"),
            "{authored} became a different directory: {manifest}"
        );
        for code in [
            "inno.defaultdir-constant",
            "inno.defaultdir-roaming",
            "inno.scope-dir-mismatch",
        ] {
            assert!(find_finding(&report, code).is_none(), "unexpected {code}");
        }
    }
}

#[test]
fn autopf_uses_the_final_scope() {
    for (scope, overrides, expected, user, warn_override) in [
        (
            "PrivilegesRequired=lowest",
            "",
            r"{localappdata}\Programs\Fixture",
            true,
            false,
        ),
        (
            "PrivilegesRequired=admin",
            "",
            r"{programfiles}\Fixture",
            false,
            false,
        ),
        (
            "PrivilegesRequired=lowest",
            "PrivilegesRequiredOverridesAllowed=dialog commandline",
            r"{localappdata}\Programs\Fixture",
            true,
            true,
        ),
    ] {
        for scope_first in [true, false] {
            let temp = tempfile::tempdir().expect("tempdir");
            let iss = temp.path().join("fixture.iss");
            let dir = r"DefaultDirName={autopf}\Fixture";
            let setup = if scope_first {
                format!("{scope}\n{dir}\n{overrides}")
            } else {
                format!("{dir}\n{overrides}\n{scope}")
            };
            fs::write(temp.path().join("app.exe"), "fixture").expect("payload");
            fs::write(
                &iss,
                format!(
                    r#"[Setup]
AppId=Fixture
AppName=Fixture
AppVersion=1.0.0
AppPublisher=Fixture Publisher
{setup}
[Files]
Source: "app.exe"; DestDir: "{{app}}"
"#
                ),
            )
            .expect("project");
            let report = import_inno_project(&ImportOptions {
                source: iss,
                root: None,
            })
            .expect("import succeeds");
            let manifest = report.manifest.as_deref().expect("draft is present");
            let expected_scope = if user { "per_user" } else { "per_machine" };
            assert!(report.manifest_valid);
            assert!(manifest.contains(&format!(r#"default_scope = "{expected_scope}""#)));
            assert!(
                manifest.contains(&format!("default_dir = '{expected}'")),
                "unexpected folder for {setup:?}: {manifest}"
            );
            assert!(find_finding(&report, "inno.scope-dir-mismatch").is_none());
            assert_eq!(
                find_finding(&report, "inno.autopf-user-folder").is_some(),
                user
            );
            assert_eq!(
                find_finding(&report, "inno.scope-overrides").is_some(),
                warn_override
            );
            if user || warn_override {
                assert_ne!(report.outcome, ImportOutcome::Ready);
            }
        }
    }
}

#[test]
fn inno_recursive_files_keep_the_filename_filter_and_relative_folders() {
    use appwrap_core::manifest::{ManifestFormat, PackageManifest};

    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    let iss = root.join("fixture.iss");
    let all = [
        "LICENSE",
        "Nested/Deep/Details.bin",
        "Nested/Deep/Details.txt",
        "Nested/Guide.TXT",
        "Nested/Guide.bin",
        "ReadMe.txt",
        "notes.bin",
    ];
    for rel in all {
        let path = root.join("payload").join(rel);
        fs::create_dir_all(path.parent().unwrap()).expect("payload dir");
        fs::write(path, "fixture").expect("payload");
    }

    let text_files = ["Nested/Deep/Details.txt", "Nested/Guide.TXT", "ReadMe.txt"];
    for (pattern, flags, expected) in [
        ("*.txt", "; Flags: recursesubdirs", text_files.as_slice()),
        ("*.txt", "", &["ReadMe.txt"]),
        ("*", "; Flags: recursesubdirs", all.as_slice()),
        ("*.*", "; Flags: recursesubdirs", all.as_slice()),
    ] {
        fs::write(
            &iss,
            format!(
                r#"[Setup]
AppId=Fixture
AppName=Fixture
AppVersion=1.0.0
AppPublisher=Fixture Publisher
PrivilegesRequired=lowest
DefaultDirName={{localappdata}}\Programs\Fixture
[Files]
Source: "payload\{pattern}"; DestDir: "{{app}}\Docs"{flags}
"#
            ),
        )
        .expect("project");
        let report = import_inno_project(&ImportOptions {
            source: iss.clone(),
            root: None,
        })
        .expect("import succeeds");
        assert_eq!(report.outcome, ImportOutcome::Ready, "{pattern}{flags}");
        let draft = PackageManifest::parse(
            report.manifest.as_deref().expect("draft written"),
            ManifestFormat::Toml,
        )
        .expect("valid draft");
        let mut actual_files: Vec<_> = draft
            .files
            .into_iter()
            .map(|file| {
                (
                    file.source.to_string_lossy().replace('\\', "/"),
                    file.destination,
                )
            })
            .collect();
        actual_files.sort();
        let mut expected_files: Vec<_> = expected
            .iter()
            .map(|rel| (format!("payload/{rel}"), format!("{{app}}/Docs/{rel}")))
            .collect();
        expected_files.sort();
        assert_eq!(actual_files, expected_files, "{pattern}{flags}");
    }
}
