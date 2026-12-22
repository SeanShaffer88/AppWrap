use appwrap_core::{
    logging::{redact_diagnostic, RunLog},
    Error,
};
use serde::Serialize;
use std::sync::Mutex;

const SCHEMA_VERSION: u8 = 1;
const MAX_DETAIL_BYTES: usize = 768;

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BuildComponent {
    WindowsInstaller,
    PortableApps,
    Combined,
}

impl BuildComponent {
    pub(crate) fn portable(includes_setup: bool) -> Self {
        if includes_setup {
            Self::Combined
        } else {
            Self::PortableApps
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::WindowsInstaller => "windows_installer",
            Self::PortableApps => "portable_apps",
            Self::Combined => "combined",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Severity {
    Error,
    Info,
}

impl Severity {
    fn label(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Info => "info",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum BuildSetting {
    Format,
    RuntimeTemplate,
    Output,
}

/// Versioned Studio-only IPC rejection. CLI and MCP retain their own contracts.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BuildDiagnostic {
    schema_version: u8,
    severity: Severity,
    code: &'static str,
    component: BuildComponent,
    message: &'static str,
    suggestion: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    setting: Option<BuildSetting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<String>,
}

impl BuildDiagnostic {
    pub(crate) fn from_error(component: BuildComponent, error: Error) -> Self {
        let (message, suggestion) = match &error {
            Error::Validation(_) => (
                "The build settings or inputs did not pass validation.",
                "Review the reported details, correct the inputs and run the build again.",
            ),
            Error::PublicationReserved { .. } => (
                "This destination is reserved by an active or interrupted build.",
                "Wait for an active build, or choose a different destination. Keep retained files for review.",
            ),
            Error::Json(_) | Error::Toml(_) | Error::TomlSerialize(_) => (
                "AppWrap could not read or serialize build configuration.",
                "Check the selected format and project syntax, then validate again.",
            ),
            Error::Io { .. } => (
                "The build could not read or write a file.",
                "Check file availability, permissions, locks and free space before retrying.",
            ),
            Error::Format(_) => (
                "A build input uses an unsupported package or archive format.",
                "Check the selected input or runtime template before retrying.",
            ),
            Error::Integrity(_) => (
                "Build integrity verification failed.",
                "Check the selected inputs and trusted local tools. Do not use an unverified output.",
            ),
            Error::Crypto(_) => (
                "The build could not complete its signing or authentication checks.",
                "Check the selected signing key and package settings. Do not copy private keys into a report.",
            ),
            Error::Cancelled => (
                "The build was cancelled.",
                "Review the selected outputs before retrying.",
            ),
            Error::ElevationRequired => (
                "A build operation required administrator permissions.",
                "Check the destination permissions. Prefer a folder writable by your account.",
            ),
            Error::Message(_) => (
                "The build stopped before AppWrap could confirm success.",
                "Review the details and any retained recovery evidence before retrying.",
            ),
        };
        Self {
            schema_version: SCHEMA_VERSION,
            severity: if matches!(error, Error::Cancelled) {
                Severity::Info
            } else {
                Severity::Error
            },
            code: if matches!(error, Error::PublicationReserved { .. }) {
                "output_reserved"
            } else {
                error.code()
            },
            component,
            message,
            suggestion,
            setting: matches!(error, Error::PublicationReserved { .. })
                .then_some(BuildSetting::Output),
            details: match error {
                // Report locations but never quote full configuration documents or key data.
                Error::Json(error) => Some(format!(
                    "JSON line {}, column {}.",
                    error.line(),
                    error.column()
                )),
                Error::Toml(error) => error
                    .span()
                    .map(|range| format!("TOML byte range {}–{}.", range.start, range.end)),
                Error::TomlSerialize(_)
                | Error::Crypto(_)
                | Error::Cancelled
                | Error::ElevationRequired => None,
                // Existing build errors may reference a retained tool log, but we do
                // not open, read or append the vendor log to the Studio log.
                other => normalized_detail(&other.to_string()),
            },
        }
    }

    pub(crate) fn at(
        component: BuildComponent,
        error: Error,
        setting: BuildSetting,
        message: &'static str,
        suggestion: &'static str,
    ) -> Self {
        let mut diagnostic = Self::from_error(component, error);
        diagnostic.setting = Some(setting);
        diagnostic.message = message;
        diagnostic.suggestion = suggestion;
        diagnostic
    }

    pub(crate) fn worker_failed(component: BuildComponent) -> Self {
        // An opaque worker error can include unwinding or developer details.
        Self {
            schema_version: SCHEMA_VERSION,
            severity: Severity::Error,
            code: "worker_failed",
            component,
            message: "The build worker stopped unexpectedly.",
            suggestion: "Review recovery information and existing outputs before retrying.",
            setting: None,
            details: None,
        }
    }

    fn write_log(&self, log: &RunLog) -> std::io::Result<()> {
        let mut entry = format!(
            "Studio build v{} [{} / {}] {} {}",
            self.schema_version,
            self.component.label(),
            self.code,
            self.message,
            self.suggestion
        );
        if let Some(details) = &self.details {
            entry.push(' ');
            entry.push_str(details);
        }
        log.write(self.severity.label(), &entry)
    }

    pub(crate) fn record(self) -> Self {
        // RunLog owns a per-instance writer; serialize these Studio command
        // entries while allowing a later event to retry after a log-open error.
        static WRITES: Mutex<()> = Mutex::new(());
        if let Ok(_guard) = WRITES.lock() {
            if let Ok(Some(log)) = RunLog::open_default() {
                let _ = self.write_log(&log);
            }
        }
        self
    }
}

fn normalized_detail(raw: &str) -> Option<String> {
    // Redact before truncating, so a long key/token is not cut into a
    // recognizable fragment. Strip terminal controls and bidi formatting.
    let redacted = redact_diagnostic(raw);
    let visible: String = redacted
        .chars()
        .map(|ch| {
            if ch.is_control()
                || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                ' '
            } else {
                ch
            }
        })
        .collect();
    let mut text = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.len() > MAX_DETAIL_BYTES {
        let mut end = MAX_DETAIL_BYTES - '…'.len_utf8();
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
    }
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn retained_publication_reservation_never_claims_recovery() {
        let error = Error::PublicationReserved {
            lock: "fixture.appwrap-publish.lock".into(),
        };
        assert_eq!(error.code(), "validation");
        let diagnostic = BuildDiagnostic::from_error(BuildComponent::Combined, error);
        let json = serde_json::to_value(diagnostic).unwrap();
        assert_eq!(json["code"], "output_reserved");
        assert_eq!(json["setting"], "output");
        assert!(json["message"]
            .as_str()
            .unwrap()
            .contains("active or interrupted"));
        assert!(json["suggestion"]
            .as_str()
            .unwrap()
            .contains("Keep retained files"));
    }

    #[test]
    fn versioned_build_contract_preserves_core_category_and_setting() {
        let diagnostic = BuildDiagnostic::at(
            BuildComponent::WindowsInstaller,
            Error::Validation("Format must be TOML or JSON.".into()),
            BuildSetting::Format,
            "Unsupported manifest format.",
            "Select TOML or JSON.",
        );
        assert_eq!(
            serde_json::to_value(diagnostic).unwrap(),
            json!({
                "schemaVersion": 1, "severity": "error", "code": "validation",
                "component": "windows_installer", "setting": "format",
                "message": "Unsupported manifest format.", "suggestion": "Select TOML or JSON.",
                "details": "invalid package manifest: Format must be TOML or JSON."
            })
        );
    }

    #[test]
    fn portable_component_and_worker_failure_do_not_depend_on_error_text() {
        for (paired, expected) in [(false, "portable_apps"), (true, "combined")] {
            let component = BuildComponent::portable(paired);
            let worker = serde_json::to_value(BuildDiagnostic::worker_failed(component)).unwrap();
            assert_eq!(worker["component"], expected);
            assert_eq!(worker["code"], "worker_failed");
            assert!(worker.get("details").is_none());
            let cancelled =
                serde_json::to_value(BuildDiagnostic::from_error(component, Error::Cancelled))
                    .unwrap();
            assert_eq!(cancelled["code"], "cancelled");
            assert_eq!(cancelled["severity"], "info");
        }
    }

    #[test]
    fn details_are_bounded_redacted_and_logged_as_one_timestamped_entry() {
        let raw = format!("password=sample-fixture\r\n\u{202e}{}", "铝".repeat(400));
        let diagnostic =
            BuildDiagnostic::from_error(BuildComponent::Combined, Error::Validation(raw));
        let detail = diagnostic.details.as_ref().unwrap();
        assert!(detail.len() <= MAX_DETAIL_BYTES && detail.ends_with('…'));
        assert!(detail.contains("[REDACTED]"));
        assert!(!detail.contains("sample-fixture"));
        assert!(!detail
            .chars()
            .any(|ch| matches!(ch, '\r' | '\n' | '\u{202e}')));
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("run.log");
        let log = RunLog::open(path.clone()).unwrap();
        diagnostic.write_log(&log).unwrap();
        let output = std::fs::read_to_string(path).unwrap();
        assert_eq!(output.lines().count(), 1);
        let line: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert!(line["timestamp"].as_str().unwrap().ends_with('Z'));
        assert_eq!(line["level"], "error");
        assert!(line["message"]
            .as_str()
            .unwrap()
            .contains("combined / validation"));
        assert!(!output.contains("sample-fixture"));
    }

    #[test]
    fn parser_configuration_text_and_crypto_details_are_not_logged_or_serialized() {
        let toml = toml_error("unrelated_value = 'private-fixture'\ninvalid = [");
        let parsed = BuildDiagnostic::from_error(BuildComponent::WindowsInstaller, toml);
        assert!(!serde_json::to_string(&parsed)
            .unwrap()
            .contains("private-fixture"));
        let signing = BuildDiagnostic::from_error(
            BuildComponent::WindowsInstaller,
            Error::Crypto("private-fixture".into()),
        );
        assert!(signing.details.is_none());
    }

    fn toml_error(text: &str) -> Error {
        appwrap_core::manifest::PackageManifest::parse(
            text,
            appwrap_core::manifest::ManifestFormat::Toml,
        )
        .unwrap_err()
    }
}
