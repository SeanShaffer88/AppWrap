//! Read only AppWrap state records. This report is not evidence that the app
//! files or Installed Apps entry are intact, and cannot authorize removal.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use appwrap_core::journal::{InstallJournal, InstallReceipt, JournalStage};
use appwrap_core::manifest::InstallScope;
use appwrap_core::paths::{local_app_data, program_data};
use appwrap_core::{Error, Result};
use serde::{de::DeserializeOwned, Serialize};

const MAX_RECORD_BYTES: u64 = 4 * 1024 * 1024;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Evidence {
    NoRecord,
    CompletedRecord,
    Unconfirmed,
}

#[derive(Debug, Serialize)]
struct ScopeRecord {
    scope: &'static str,
    evidence: Evidence,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Report {
    schema_version: u8,
    app_id: String,
    result: &'static str,
    scopes: Vec<ScopeRecord>,
}

impl Report {
    pub(crate) fn summary(&self) -> String {
        let headline = match self.result {
            "recorded" => "AppWrap found one completed install record.",
            "multiple" => "AppWrap found completed install records in both scopes.",
            "no_record" => "AppWrap found no install record in the requested scope.",
            _ => "AppWrap could not confirm the install from its records.",
        };
        let mut summary = String::from(headline);
        summary.push('\n');
        for scope in &self.scopes {
            let detail = match (&scope.evidence, &scope.version) {
                (Evidence::CompletedRecord, Some(version)) => format!("recorded version {version}"),
                (Evidence::NoRecord, _) => "no record".into(),
                _ => "missing, incomplete, or unreadable records".into(),
            };
            summary.push_str(&format!("{}: {detail}\n", scope.scope));
        }
        summary.push_str("This check does not verify app files or Windows registration.\n");
        summary
    }
}

fn valid_app_id(id: &str) -> bool {
    // Use a single Windows path component. Refuse aliases (including trailing
    // dots) and DOS device names rather than probing a different application.
    let first_segment = id
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let device = matches!(first_segment.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (first_segment.len() == 4
            && (first_segment.starts_with("COM") || first_segment.starts_with("LPT"))
            && first_segment.as_bytes()[3].is_ascii_digit());
    !device
        && id.len() <= 80
        && !id.ends_with('.')
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

pub(crate) fn read(app_id: &str, selected: Option<InstallScope>) -> Result<Report> {
    if !valid_app_id(app_id) {
        return Err(Error::Validation(
            "app ID must be a safe Windows folder name".into(),
        ));
    }
    let scopes = match selected {
        Some(scope) => vec![scope],
        None => vec![InstallScope::PerUser, InstallScope::PerMachine],
    };
    let records = scopes
        .into_iter()
        .map(|scope| {
            let base = match scope {
                InstallScope::PerUser => local_app_data(),
                InstallScope::PerMachine => program_data(),
            };
            inspect_scope(base, app_id, scope)
        })
        .collect::<Vec<_>>();
    let result = if records
        .iter()
        .any(|scope| scope.evidence == Evidence::Unconfirmed)
    {
        "unconfirmed"
    } else {
        match records
            .iter()
            .filter(|scope| scope.evidence == Evidence::CompletedRecord)
            .count()
        {
            0 => "no_record",
            1 => "recorded",
            _ => "multiple",
        }
    };
    Ok(Report {
        schema_version: 1,
        app_id: app_id.into(),
        result,
        scopes: records,
    })
}

fn inspect_scope(base: Result<PathBuf>, app_id: &str, scope: InstallScope) -> ScopeRecord {
    let scope = scope.label();
    let (evidence, version) = base
        .map_err(|_| ())
        .and_then(|base| inspect_at(&base, app_id, scope))
        .unwrap_or((Evidence::Unconfirmed, None));
    ScopeRecord {
        scope,
        evidence,
        version,
    }
}

fn inspect_at(
    base: &Path,
    app_id: &str,
    scope: &str,
) -> std::result::Result<(Evidence, Option<String>), ()> {
    if !base.is_absolute() {
        return Err(());
    }
    let mut directory = base.to_path_buf();
    for segment in ["", "AppWrap", "State", app_id] {
        if !segment.is_empty() {
            directory.push(segment);
        }
        match fs::symlink_metadata(&directory) {
            Ok(meta)
                if meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok((Evidence::NoRecord, None));
            }
            _ => return Err(()),
        }
    }
    let receipt = read_record::<InstallReceipt>(&directory.join("install-receipt.json"))?;
    let journal = read_record::<InstallJournal>(&directory.join("install-journal.json"))?;
    match (receipt, journal) {
        (None, None) => Ok((Evidence::NoRecord, None)),
        (Some(receipt), Some(journal))
            if receipt.schema_version == 1
                && journal.schema_version == 1
                && receipt.app_id == app_id
                && journal.app_id == app_id
                && receipt.scope == scope
                && receipt.version.to_string() == journal.version.to_string()
                && receipt.install_root.is_absolute()
                && receipt.install_root == journal.install_root
                && journal.stage == JournalStage::Complete
                && journal.recovery.is_none() =>
        {
            Ok((Evidence::CompletedRecord, Some(receipt.version.to_string())))
        }
        _ => Ok((Evidence::Unconfirmed, None)),
    }
}

fn read_record<T: DeserializeOwned>(path: &Path) -> std::result::Result<Option<T>, ()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    if !metadata.is_file()
        || metadata.len() > MAX_RECORD_BYTES
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err(());
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| ())?;
    let meta = file.metadata().map_err(|_| ())?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(());
    }
    let mut bytes = Vec::new();
    file.take(MAX_RECORD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(());
    }
    serde_json::from_slice(&bytes).map(Some).map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use appwrap_core::Version;

    fn setup() -> (tempfile::TempDir, PathBuf, InstallReceipt, InstallJournal) {
        let temp = tempfile::tempdir().unwrap();
        let state = temp.path().join("AppWrap").join("State").join("demo");
        fs::create_dir_all(&state).unwrap();
        let root = temp.path().join("private-folder");
        let version: Version = Version::parse("1.13.0+build.41").unwrap();
        let receipt = InstallReceipt {
            schema_version: 1,
            app_id: "demo".into(),
            namespaced_arp: false,
            name: "Demo".into(),
            version: version.clone(),
            publisher: "Private fixture".into(),
            install_root: root.clone(),
            scope: "per-user".into(),
            installed_at: 1,
            uninstaller: state.join("Uninstall.exe"),
            estimated_size: 1,
            component_ids: vec![],
            previous_version: None,
            rollback_available: false,
            license_accepted: true,
            shortcut_choices: None,
            guarded_shortcut_identities: Default::default(),
        };
        let mut journal = InstallJournal::new(
            "demo",
            version,
            None,
            root,
            state.join("Staging"),
            state.join("backup.json"),
        );
        journal.stage = JournalStage::Complete;
        (temp, state, receipt, journal)
    }

    fn put(state: &Path, receipt: &InstallReceipt, journal: &InstallJournal) -> (Vec<u8>, Vec<u8>) {
        let receipt = serde_json::to_vec(receipt).unwrap();
        let journal = serde_json::to_vec(journal).unwrap();
        fs::write(state.join("install-receipt.json"), &receipt).unwrap();
        fs::write(state.join("install-journal.json"), &journal).unwrap();
        (receipt, journal)
    }

    #[test]
    fn status_reads_only_version_and_scope_and_never_changes_records() {
        let (temp, state, receipt, journal) = setup();
        let (r, j) = put(&state, &receipt, &journal);
        let result = inspect_scope(Ok(temp.path().to_path_buf()), "demo", InstallScope::PerUser);
        assert_eq!(result.evidence, Evidence::CompletedRecord);
        let text = serde_json::to_string(&result).unwrap();
        assert!(text.contains("1.13.0+build.41"));
        assert!(text.contains("per-user"));
        assert!(!text.contains("private-folder"));
        assert!(!text.contains("Private fixture"));
        assert_eq!(fs::read(state.join("install-receipt.json")).unwrap(), r);
        assert_eq!(fs::read(state.join("install-journal.json")).unwrap(), j);
        assert!(!receipt.install_root.exists());
    }

    #[test]
    fn status_does_not_confirm_failed_mismatched_or_large_records() {
        let (temp, state, receipt, mut journal) = setup();
        assert_eq!(
            inspect_at(temp.path(), "demo", "per-user").unwrap().0,
            Evidence::NoRecord
        );
        journal.stage = JournalStage::Integrating;
        put(&state, &receipt, &journal);
        assert_eq!(
            inspect_at(temp.path(), "demo", "per-user").unwrap().0,
            Evidence::Unconfirmed
        );
        journal.stage = JournalStage::Complete;
        journal.version = Version::parse("1.13.0+other").unwrap();
        put(&state, &receipt, &journal);
        assert_eq!(
            inspect_at(temp.path(), "demo", "per-user").unwrap().0,
            Evidence::Unconfirmed
        );
        journal.version = receipt.version.clone();
        put(&state, &receipt, &journal);
        assert_eq!(
            inspect_at(temp.path(), "demo", "per-machine").unwrap().0,
            Evidence::Unconfirmed
        );
        let oversized = fs::File::create(state.join("install-journal.json")).unwrap();
        oversized.set_len(MAX_RECORD_BYTES + 1).unwrap();
        assert!(inspect_at(temp.path(), "demo", "per-user").is_err());
    }

    #[test]
    fn status_refuses_aliased_state_names_before_reading() {
        for id in [
            "..",
            "../demo",
            "demo\\file",
            "demo.",
            "con",
            "Nul.txt",
            "LPT1.save",
            "demo:file",
        ] {
            assert!(!valid_app_id(id), "{id}");
        }
        assert!(valid_app_id("appwrap.tools-1_2"));
    }
}
