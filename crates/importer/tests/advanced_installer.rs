use std::fs;

use appwrap_importer::{
    preview_advanced_installer_project, ImportOptions, ImportOutcome, ImportReport,
};

fn review(source: &[u8]) -> Result<ImportReport, String> {
    let work = tempfile::tempdir().unwrap();
    let path = work.path().join("Setup.AIP");
    fs::write(&path, source).unwrap();
    let result = preview_advanced_installer_project(&ImportOptions {
        source: path.clone(),
        root: None,
    });
    assert_eq!(fs::read(&path).unwrap(), source);
    assert_eq!(fs::read_dir(work.path()).unwrap().count(), 1);
    result
}

#[test]
fn literal_declarations_are_review_only_and_keep_line_numbers() {
    // Original fixture, not emitted by or copied from the vendor.
    let report = review(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<DOCUMENT Type="Advanced Installer" version="18.9.1" Modules="simple" RootPath=".">
 <COMPONENT cid="caphyon.advinst.msicomp.MsiPropsComponent">
  <ROW Property="ProductName" Value="Oil &amp; Ink"/>
  <ROW Property="ProductVersion" Value="1.2.3"/>
  <ROW Property="Manufacturer" Value="Birch Press"/>
 </COMPONENT>
 <COMPONENT cid="caphyon.advinst.msicomp.MsiDirsComponent">
  <ROW Directory="APPDIR" Directory_Parent="TARGETDIR" DefaultDir="APPDIR:."/>
 </COMPONENT>
 <COMPONENT cid="caphyon.advinst.msicomp.MsiFilesComponent">
  <ROW File="sample.txt" SourcePath="absent\sample.txt" FileName="sample.txt" Component_="Main"/>
 </COMPONENT>
</DOCUMENT>"#,
    )
    .unwrap();
    assert_eq!(report.outcome, ImportOutcome::ManualWork);
    assert_eq!(report.outcome.exit_code(), 6);
    let details = report.advanced_installer_review.unwrap();
    let identity = report.identity.unwrap();
    assert_eq!(identity.name, "Oil & Ink");
    assert_eq!(identity.version, "1.2.3");
    assert_eq!(identity.publisher, "Birch Press");
    assert!(identity.id.is_empty());
    assert_eq!(
        details.directories[0].parent_id.as_deref(),
        Some("TARGETDIR")
    );
    assert_eq!(details.files[0].line, 12);
    assert_eq!(details.files[0].source, r"absent\sample.txt");
    assert_eq!(details.files[0].component_id.as_deref(), Some("Main"));
    assert!(report.manifest.is_none());
    assert!(!report.manifest_valid);
    assert_eq!(report.converted.files, 0);
}

#[test]
fn actions_removal_and_dynamic_rows_are_flagged_without_echoing_private_values() {
    let report = review(br#"<DOCUMENT Type="Advanced Installer" version="12.3.1" Modules="enterprise">
 <COMPONENT cid="caphyon.advinst.msicomp.MsiPropsComponent">
  <ROW Property="ProductName" Value="Not reliable" MultiBuildValue="private-anchor"/>
  <ROW Property="Manufacturer" Value="First publisher"/>
  <ROW Property="Manufacturer" Value="Other publisher"/>
  <ROW Property="Password" Value="private-anchor"/>
 </COMPONENT>
 <COMPONENT cid="caphyon.advinst.msicomp.MsiCustActComponent"><ROW Action="private-anchor"/></COMPONENT>
 <COMPONENT cid="caphyon.advinst.msicomp.MsiRemoveFileComponent"><ROW FileName="private-anchor"/></COMPONENT>
 <COMPONENT cid="caphyon.advinst.msicomp.FragmentComponent"><ROW Path="private-anchor"/></COMPONENT>
 <COMPONENT cid="caphyon.advinst.msicomp.MsiCompsComponent"><ROW Component="Core" Condition="Known"/></COMPONENT>
 <COMPONENT cid="caphyon.advinst.msicomp.MsiFilesComponent">
  <ROW File="placeholder" SourcePath="&lt;private-anchor&gt;"/>
  <ROW File="conditional" SourcePath="private-anchor" Condition="BUILD"/>
  <ROW File="actual" SourcePath="not-opened.txt"/>
 </COMPONENT>
</DOCUMENT>"#).unwrap();
    assert_eq!(report.outcome, ImportOutcome::Blocked);
    assert!(report.identity.is_none());
    assert!(!serde_json::to_string(&report)
        .unwrap()
        .contains("private-anchor"));
    assert_eq!(
        report
            .advanced_installer_review
            .as_ref()
            .unwrap()
            .files
            .len(),
        1
    );
    for code in [
        "aip.unresolved-property",
        "aip.duplicate-property",
        "aip.actions",
        "aip.removal",
        "aip.external",
        "aip.conditional-row",
        "aip.unresolved-file",
    ] {
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.code == code && finding.location.is_some()),
            "{code}"
        );
    }
    assert!(report.manifest.is_none());
}

#[test]
fn unrecognized_module_and_processing_instruction_do_not_produce_a_mixed_inventory() {
    for (module, instruction, code) in [
        ("patch", "", "aip.unsupported-module"),
        (
            "simple",
            "<?include absent.aip?>",
            "aip.processing-instruction",
        ),
    ] {
        let document = format!(
            r#"<DOCUMENT Type="Advanced Installer" version="9.4" Modules="{module}">
        {instruction}
        <COMPONENT cid="caphyon.advinst.msicomp.MsiFilesComponent"><ROW File="x" SourcePath="absent.txt"/></COMPONENT>
        </DOCUMENT>"#
        );
        let report = review(document.as_bytes()).unwrap();
        assert_eq!(report.outcome, ImportOutcome::Blocked);
        assert!(report.advanced_installer_review.unwrap().files.is_empty());
        assert!(report.findings.iter().any(|finding| finding.code == code));
    }
}

#[test]
fn reject_wrong_root_encoding_entities_and_excessive_structure() {
    let root = r#"<DOCUMENT Type="Advanced Installer" version="9.4" Modules="simple"/>"#;
    for source in [
        format!("{root}{root}"),
        format!("<!DOCTYPE DOCUMENT SYSTEM 'absent.aip'>{root}"),
        format!("<?xml version='1.0' encoding='UTF-16'?>{root}"),
        "<DOCUMENT Type=\"Unrelated tool\" version=\"9.4\" Modules=\"simple\"/>".to_string(),
        "<DOCUMENT xmlns=\"urn:test\" Type=\"Advanced Installer\" version=\"9.4\"/>".to_string(),
        "<DOCUMENT Type=\"Advanced Installer\" version=\"9.4\"><COMPONENT></DOCUMENT>".to_string(),
        "<DOCUMENT Type=\"Advanced Installer\" version=\"&unsafe;\"/>".to_string(),
    ] {
        assert!(review(source.as_bytes()).is_err(), "{source}");
    }
    assert!(review(&vec![b'x'; 4 * 1024 * 1024 + 1])
        .unwrap_err()
        .contains("4 MiB"));
    let nested = format!(
        "<DOCUMENT Type='Advanced Installer' version='9.4' Modules='simple'>{}{}</DOCUMENT>",
        "<X>".repeat(32),
        "</X>".repeat(32)
    );
    assert!(review(nested.as_bytes())
        .unwrap_err()
        .contains("structure limits"));
}

#[test]
fn source_has_to_be_an_aip_inside_the_selected_root() {
    let work = tempfile::tempdir().unwrap();
    let root = work.path().join("selected");
    fs::create_dir(&root).unwrap();
    let path = work.path().join("outside.aip");
    fs::write(
        &path,
        b"<DOCUMENT Type='Advanced Installer' version='9.4' Modules='simple'/>",
    )
    .unwrap();
    assert!(preview_advanced_installer_project(&ImportOptions {
        source: path,
        root: Some(root.clone())
    })
    .unwrap_err()
    .contains("inside the selected project root"));
    assert!(preview_advanced_installer_project(&ImportOptions {
        source: root.join("package.msi"),
        root: None
    })
    .unwrap_err()
    .contains("not an MSI"));
}
