use appwrap_importer::{preview_wix_project, ImportOptions, ImportOutcome};
use std::fs;

fn inspect(source: &[u8]) -> Result<appwrap_importer::ImportReport, String> {
    let work = tempfile::tempdir().unwrap();
    let path = work.path().join("Project.WXS");
    fs::write(&path, source).unwrap();
    let result = preview_wix_project(&ImportOptions {
        source: path.clone(),
        root: None,
    });
    assert_eq!(fs::read(&path).unwrap(), source);
    result
}

#[test]
fn explicit_package_inventory_keeps_names_and_directory_ids() {
    let report = inspect(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<w:Wix xmlns:w="http://wixtoolset.org/schemas/v4/wxs">
  <w:Package Name="Book &amp; Pen" Manufacturer="Orchard" Version="1.2.3" Scope="perUser">
    <w:StandardDirectory Id="LocalAppDataFolder">
      <w:Directory Id="Program" Name="Book and Pen">
        <w:Component Id="Core">
          <w:File Source="path\does-not-exist.exe" Name="BookAndPen.exe"/>
        </w:Component>
      </w:Directory>
    </w:StandardDirectory>
    <w:Feature Id="Main" Title="Main program"/>
  </w:Package>
</w:Wix>"#,
    )
    .unwrap();
    assert_eq!(report.outcome, ImportOutcome::ManualWork);
    assert!(report.manifest.is_none());
    assert!(!report.manifest_valid);
    assert_eq!(report.identity.unwrap().name, "Book & Pen");
    let wix = report.wix_review.unwrap();
    assert_eq!(wix.declared_scope.as_deref(), Some("perUser"));
    assert_eq!(
        wix.directories[1].parent_id.as_deref(),
        Some("LocalAppDataFolder")
    );
    assert_eq!(wix.features[0].id, "Main");
    assert_eq!(wix.files[0].directory_id.as_deref(), Some("Program"));
    assert_eq!(wix.files[0].line, 7);
}

#[test]
fn fragment_and_unresolved_state_block_compatibility_without_opening_files() {
    let report = inspect(br#"<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs" xmlns:ext="https://invalid.example/schema">
 <?include unavailable.wxi?>
 <Package Name="$(var.ProductName)" Manufacturer="North" Version="1.2.3">
   <MajorUpgrade DowngradeErrorMessage="manual"/>
   <Feature Id="Main"><ComponentGroupRef Id="Core"/></Feature>
   <CustomAction Id="RunOldThing" ExeCommand="local-fixture-secret"/>
 </Package>
 <Fragment>
   <ComponentGroup Id="Core" Directory="APPDIR">
     <Component Id="Unresolved" Directory="$(var.Folder)">
       <File Source="unresolved.txt"/>
       <File Source="!(bindpath.assets)\media.bin"/>
       <ext:File Source="not-a-wix-file.dll"/>
     </Component>
     <Component Id="Direct">
       <File Source="direct.txt"/>
     </Component>
   </ComponentGroup>
 </Fragment>
</Wix>"#).unwrap();
    assert_eq!(report.outcome, ImportOutcome::Blocked);
    let rendered = serde_json::to_string(&report).unwrap();
    assert!(!rendered.contains("local-fixture-secret"));
    assert!(!rendered.contains("not-a-wix-file"));
    assert!(!rendered.contains("unavailable.wxi"));
    assert_eq!(report.identity.unwrap().name, "");
    let wix = report.wix_review.unwrap();
    assert_eq!(wix.files.len(), 2);
    assert!(wix.files[0].directory_id.is_none());
    assert_eq!(wix.files[1].directory_id.as_deref(), Some("APPDIR"));
    for code in [
        "wix.preprocessor",
        "wix.upgrade",
        "wix.link-required",
        "wix.custom-action",
        "wix.fragment",
        "wix.file-source",
        "wix.extension",
    ] {
        assert!(
            report
                .findings
                .iter()
                .any(|item| item.code == code && item.location.is_some()),
            "{code}"
        );
    }
}

#[test]
fn conditional_source_never_mixes_branch_inventories() {
    let report = inspect(
        br#"<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs">
 <Package Name="Conditional" Version="1.0.0" Manufacturer="Shop">
   <?if $(var.Optional)?>
     <File Source="option-a.exe"/>
   <?else?>
     <File Source="option-b.exe"/>
   <?endif?>
 </Package>
</Wix>"#,
    )
    .unwrap();
    assert_eq!(report.outcome, ImportOutcome::Blocked);
    assert!(report.identity.is_none());
    assert!(report.wix_review.unwrap().files.is_empty());
    assert!(report
        .findings
        .iter()
        .any(|item| item.code == "wix.conditional-inventory"));
}

#[test]
fn wrong_namespace_malformed_xml_and_document_types_are_rejected() {
    for source in [
        br#"<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi"><Product/></Wix>"#.as_slice(),
        br#"<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs"><Package></Wix>"#.as_slice(),
        br#"<!DOCTYPE Wix><Wix xmlns="http://wixtoolset.org/schemas/v4/wxs"/>"#.as_slice(),
        br#"<?xml version="1.0" encoding="UTF-16"?><Wix xmlns="http://wixtoolset.org/schemas/v4/wxs"/>"#.as_slice(),
        br#"<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs"/><Wix/>"#.as_slice(),
    ] {
        assert!(inspect(source).is_err());
    }
    assert!(inspect(&vec![b'x'; 4 * 1024 * 1024 + 1])
        .unwrap_err()
        .contains("4 MiB"));
}

#[test]
fn format_and_containment_do_not_follow_another_project() {
    let work = tempfile::tempdir().unwrap();
    let root = work.path().join("selected");
    fs::create_dir(&root).unwrap();
    let path = work.path().join("elsewhere.wxs");
    fs::write(
        &path,
        r#"<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs"/>"#,
    )
    .unwrap();
    assert!(preview_wix_project(&ImportOptions {
        source: path,
        root: Some(root.clone())
    })
    .unwrap_err()
    .contains("inside the selected project root"));
    assert!(preview_wix_project(&ImportOptions {
        source: root.join("A.wixproj"),
        root: None
    })
    .unwrap_err()
    .contains(".wxs source"));
}
