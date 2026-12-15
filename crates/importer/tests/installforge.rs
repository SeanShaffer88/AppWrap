use std::fs;

use appwrap_importer::{preview_installforge_project, ImportOptions, ImportOutcome};

// Original, inert fixture using structure observed in public .ifp projects.
const PROJECT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<InstallForgeProject>
  <Metadata productVersion="1.6.1" projectFileVersion="2.0"/>
  <ProductInformation>
    <Name>Example &amp; Sample</Name><Version>1.2</Version><CompanyName>Example Company</CompanyName>
  </ProductInformation>
  <InstallerConfiguration>
    <InstallationFiles defaultInstallationPath="&lt;ProgramFiles&gt;\&lt;AppName&gt;\" isDefaultInstallationPathAlterable ="true">
      <InstallationFile size="1 MB" type="exe">payload\example.exe</InstallationFile>
      <InstallationFile size="N/A" type="[Folder]">payload\docs\</InstallationFile>
    </InstallationFiles>
    <Commands/>
    <Registry/>
    <License isDialogEnabled="false"><Data>do not copy license text</Data></License>
  </InstallerConfiguration>
  <UninstallerConfiguration isPackaged="true"/>
  <VisualUpdateConfiguration isPackaged="false"/>
</InstallForgeProject>"#;

fn review(bytes: &[u8]) -> Result<appwrap_importer::ImportReport, String> {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("sample.ifp");
    fs::write(&source, bytes).unwrap();
    let result = preview_installforge_project(&ImportOptions {
        source: source.clone(),
        root: None,
    });
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    result
}

#[test]
fn reads_observed_schema_without_opening_payload() {
    let result = review(PROJECT.as_bytes()).unwrap();
    assert_eq!(result.outcome, ImportOutcome::ManualWork);
    assert_eq!(result.outcome.exit_code(), 6);
    assert!(result.manifest.is_none());
    assert!(!result.manifest_valid);
    assert_eq!(result.converted.files, 0);
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("do not copy"));
    let identity = result.identity.unwrap();
    assert_eq!(identity.name, "Example & Sample");
    assert_eq!(identity.version, "1.2");
    assert!(identity.id.is_empty());
    assert_eq!(identity.publisher, "Example Company");
    let summary = result.installforge_review.unwrap();
    assert_eq!(summary.compiler_version.as_deref(), Some("1.6.1"));
    assert_eq!(
        summary.default_install_path.as_deref(),
        Some(r"<ProgramFiles>\<AppName>\")
    );
    assert_eq!(summary.allow_path_edit, Some(true));
    assert_eq!(summary.files[0].path, r"payload\example.exe");
    assert_eq!(summary.files[0].line, 9);
    assert!(!summary.files[0].directory);
    assert!(summary.files[1].directory);
}

#[test]
fn flags_enabled_behaviors_without_quoting_commands_or_license() {
    let text = PROJECT
        .replace(
            "<Commands/>",
            "<Commands><Command executableFilePath=\"never log this command\"/></Commands>",
        )
        .replace("isDialogEnabled=\"false\"", "isDialogEnabled=\"true\"")
        .replace("isPackaged=\"false\"", "isPackaged=\"true\"");
    let result = review(text.as_bytes()).unwrap();
    assert_eq!(result.outcome, ImportOutcome::Blocked);
    assert_eq!(result.outcome.exit_code(), 7);
    for code in [
        "installforge.commands",
        "installforge.license",
        "installforge.updater",
    ] {
        assert!(result
            .findings
            .iter()
            .any(|finding| finding.code == code && finding.location.is_some()));
    }
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("never log"));
}

#[test]
fn unknown_version_returns_no_inventory() {
    let text = PROJECT.replace("projectFileVersion=\"2.0\"", "projectFileVersion=\"3.0\"");
    let result = review(text.as_bytes()).unwrap();
    assert_eq!(result.outcome, ImportOutcome::Blocked);
    assert!(result.installforge_review.is_none());
    assert!(result
        .findings
        .iter()
        .any(|finding| finding.code == "installforge.project-version"));
}

#[test]
fn unknown_sections_and_file_attributes_block_a_compatibility_pass() {
    let text = PROJECT
        .replace("<Commands/>", "<NotAnObservedSection/>")
        .replace("type=\"exe\"", "type=\"exe\" target=\"Other\"");
    let result = review(text.as_bytes()).unwrap();
    assert_eq!(result.outcome, ImportOutcome::Blocked);
    assert_eq!(result.installforge_review.unwrap().files.len(), 1);
    assert!(result
        .findings
        .iter()
        .any(|finding| finding.code == "installforge.unrecognized-section"));
    assert!(result
        .findings
        .iter()
        .any(|finding| finding.code == "installforge.unrecognized-file-entry"));
}

#[test]
fn rejects_invalid_xml_and_legacy_formats() {
    for text in [
        "<NotInstallForge/>",
        "an old non-XML installer project",
        "<InstallForgeProject><Metadata/></WrongClose>",
        "<InstallForgeProject/> <AnotherRoot/>",
        "<!DOCTYPE InstallForgeProject><InstallForgeProject/>",
        "<?bad instruction?><InstallForgeProject/>",
        "<InstallForgeProject><ProductInformation><Name>&notdefined;</Name></ProductInformation></InstallForgeProject>",
    ] {
        assert!(review(text.as_bytes()).is_err(), "{text:?}");
    }
}

#[test]
fn rejects_outside_source_and_oversize_input() {
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let source = other.path().join("sample.ifp");
    fs::write(&source, PROJECT).unwrap();
    assert!(preview_installforge_project(&ImportOptions {
        source,
        root: Some(root.path().to_owned()),
    })
    .unwrap_err()
    .contains("outside"));
    assert!(review(&vec![b' '; 4 * 1024 * 1024 + 1])
        .unwrap_err()
        .contains("limit"));
}

#[test]
fn accepts_utf8_bom_and_rejects_duplicate_identity_sections() {
    let with_bom = format!("\u{feff}{PROJECT}");
    assert_eq!(
        review(with_bom.as_bytes()).unwrap().identity.unwrap().name,
        "Example & Sample"
    );
    let with_duplicate = PROJECT.replace(
        "</ProductInformation>",
        "</ProductInformation><ProductInformation/>",
    );
    assert_eq!(
        review(with_duplicate.as_bytes()).unwrap().outcome,
        ImportOutcome::Blocked
    );
}
