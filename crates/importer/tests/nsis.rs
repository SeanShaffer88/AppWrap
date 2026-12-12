use appwrap_importer::{preview_nsis_project, ImportOptions, ImportOutcome};
use std::fs;

fn inspect(source: &[u8]) -> Result<appwrap_importer::ImportReport, String> {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("example.NSI");
    fs::write(&file, source).unwrap();
    let result = preview_nsis_project(&ImportOptions {
        source: file.clone(),
        root: None,
    });
    assert_eq!(fs::read(&file).unwrap(), source);
    result
}

#[test]
fn simple_setup_reports_source_references_without_opening_them() {
    let project = br#"Name "Desk Note"
OutFile "Desk Note Setup.exe"
InstallDir "$PROGRAMFILES64\Desk Note"
RequestExecutionLevel admin
Section 'Main files'
  SetOutPath $INSTDIR
  File "unavailable folder\desk;note.exe"
  SetOutPath "$INSTDIR\documentation"
  File "manual.pdf"
SectionEnd
"#;
    let result = inspect(project).unwrap();
    assert_eq!(result.outcome, ImportOutcome::ManualWork);
    assert!(!result.manifest_valid);
    assert!(result.manifest.is_none());
    assert_eq!(result.identity.unwrap().name, "Desk Note");
    let review = result.nsis_review.unwrap();
    assert_eq!(review.requested_execution_level.as_deref(), Some("admin"));
    assert_eq!(
        review.declared_out_file.as_deref(),
        Some("Desk Note Setup.exe")
    );
    assert_eq!(
        review.declared_install_dir.as_deref(),
        Some(r"$PROGRAMFILES64\Desk Note")
    );
    assert_eq!(review.files.len(), 2);
    assert_eq!(review.files[0].path, r"unavailable folder\desk;note.exe");
    assert_eq!(review.files[0].line, 7);
    assert_eq!(
        review.files[0].preceding_out_path.as_deref(),
        Some("$INSTDIR")
    );
    assert_eq!(
        review.files[1].preceding_out_path.as_deref(),
        Some(r"$INSTDIR\documentation")
    );
}

#[test]
fn script_logic_and_includes_are_not_executed_or_inventoried() {
    let project = br#"Name "Desk Note"
!include "missing.nsh"
!macro AddOptional
  Section "Only a template"
    File "macro-only.exe"
  SectionEnd
!macroend
Section
  SetOutPath $INSTDIR
  File "plain.txt"
  /* hide the commented file
     File "comment-only.exe"
  */
  !ifdef EXTRA
    File "only-when-enabled.exe"
  !endif
  File /r "samples\*.*"
  File "path.exe" \
  "ignored.txt"
  File "after-unknown-path.txt"
SectionEnd
Function .onInit
  File "function-only.txt"
FunctionEnd
Section "Uninstall"
  Delete "$INSTDIR\plain.txt"
SectionEnd
"#;
    let result = inspect(project).unwrap();
    assert_eq!(result.outcome, ImportOutcome::Blocked);
    assert!(result.manifest.is_none());
    let files = result.nsis_review.unwrap().files;
    assert_eq!(
        files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        ["plain.txt", "after-unknown-path.txt"]
    );
    assert!(files[1].preceding_out_path.is_none());
    for code in [
        "nsis.preprocessor",
        "nsis.file-expression",
        "nsis.continuation",
        "nsis.function",
        "nsis.uninstall",
    ] {
        assert!(result
            .findings
            .iter()
            .any(|finding| finding.code == code && finding.location.is_some()));
    }
}

#[test]
fn supported_encoding_preserves_unicode_and_case_insensitive_directives() {
    let mut bytes = vec![0xff, 0xfe];
    for unit in
        "nAmE 'Cartes café'\r\nsEcTiOn\r\nSetOutPath $INSTDIR\r\nFile 'notes.txt'\r\nsEcTiOnEnD\r\n"
            .encode_utf16()
    {
        bytes.extend(unit.to_le_bytes());
    }
    let result = inspect(&bytes).unwrap();
    assert_eq!(result.identity.unwrap().name, "Cartes café");
    assert_eq!(result.nsis_review.unwrap().files[0].path, "notes.txt");
}

#[test]
fn unknown_destinations_and_repeated_settings_are_not_guessed() {
    let result = inspect(
        br#"Name "First"
Name "Second"
InstallDir "$LOCALAPPDATA\First"
InstallDir "$LOCALAPPDATA\Second"
Section
  SetOutPath "$INSTDIR"
  Call ChoosePath
  File "after-call.txt"
SectionEnd
"#,
    )
    .unwrap();
    assert_eq!(result.outcome, ImportOutcome::Blocked);
    assert!(result.identity.is_none());
    let review = result.nsis_review.unwrap();
    assert!(review.declared_install_dir.is_none());
    assert!(review.files[0].preceding_out_path.is_none());
}

#[test]
fn unsupported_and_truncated_script_shapes_fail_with_no_report() {
    for bad in [
        b"MZ\0binary".as_slice(),
        b"\xff\xfe\xff".as_slice(),
        b"Section\nFile demo.exe".as_slice(),
        b"Name example\n/* unfinished comment".as_slice(),
        b"!ifdef FLAG\nName conditional".as_slice(),
    ] {
        assert!(inspect(bad).is_err());
    }
    assert!(inspect(&vec![b'x'; 4097]).unwrap_err().contains("4096"));
    assert!(inspect(&vec![b'x'; 2 * 1024 * 1024 + 1])
        .unwrap_err()
        .contains("2 MiB"));
}

#[test]
fn declared_root_limits_input_without_following_paths_in_the_script() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("selected");
    let file = home.path().join("example.nsi");
    fs::create_dir(&root).unwrap();
    fs::write(&file, "Name Example").unwrap();
    let error = preview_nsis_project(&ImportOptions {
        source: file,
        root: Some(root),
    })
    .unwrap_err();
    assert!(error.contains("inside the selected project root"));
}
