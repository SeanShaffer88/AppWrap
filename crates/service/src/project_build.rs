//! Read-only projection of a Studio project. A plan does not authorize a build.
use std::path::Path;

use appwrap_core::manifest::{ManifestFormat, PackageManifest};
use appwrap_core::planner::{declared_install_impact, DeclaredInstallImpact};
use appwrap_core::studio_project::{ProjectFileKind, ProjectStore, StudioProject, PROJECT_SCHEMA};
use appwrap_core::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectBuildMode {
    #[default]
    Setup,
    Paf,
    Both,
}

/// The v1 editor stores these authored values as strings, including JSON text for
/// the optional PNG icon list. Keep this projection separate from compiler
/// requests: project files cannot provide local tool pins or output consent.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct PortableProject {
    output_mode: ProjectBuildMode,
    source_root: String,
    output: String,
    app_icon: String,
    png_icons: String,
    left_pane: String,
    installer_icon: String,
    launcher_ini: String,
    installer_ini: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PathHint {
    Missing,
    Relative,
    Absolute,
}

impl PathHint {
    fn from_authored(raw: &str) -> Self {
        if raw.trim().is_empty() {
            Self::Missing
        } else if Path::new(raw.trim()).is_absolute() {
            Self::Absolute
        } else {
            Self::Relative
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewRequirement {
    SetupSource,
    SetupOutput,
    SigningKey,
    RuntimeTemplate,
    PortableSource,
    PortableOutput,
    PinnedInstallerToolchain,
    PinnedLauncherToolchain,
    SharedSourceForBoth,
    DistinctOutputsAndReceipts,
    OutputReplacementReview,
}

/// Path classification is lexical only. No path value is returned or opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackagePathHints {
    pub source: PathHint,
    pub output: PathHint,
}

impl PackagePathHints {
    fn new(source: &str, output: &str) -> Self {
        Self {
            source: PathHint::from_authored(source),
            output: PathHint::from_authored(output),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectBuildPlan {
    pub schema_version: u32,
    pub mode: ProjectBuildMode,
    pub package_id: String,
    pub package_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<PackagePathHints>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_impact: Option<DeclaredInstallImpact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub portable: Option<PortablePathHints>,
    pub review_requirements: Vec<ReviewRequirement>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortablePathHints {
    #[serde(flatten)]
    pub paths: PackagePathHints,
    pub app_icon: PathHint,
    pub installer_icon: PathHint,
    pub left_pane: PathHint,
    pub custom_png_icons: bool,
    pub custom_launcher_ini: bool,
    pub custom_installer_ini: bool,
}

/// Read one bounded project file. This method does not create a project store
/// or open any source, output, tool, runtime or key named in the project.
pub fn load_plan(path: &Path) -> Result<ProjectBuildPlan> {
    let opened = ProjectStore::new(std::path::PathBuf::new())
        .open(path)
        // Do not echo project paths or parser input through a diagnostic.
        .map_err(|error| {
            use appwrap_core::studio_project::SaveFailureKind;
            Error::Validation(
                match error.kind {
                    SaveFailureKind::TooLarge => "The project file exceeds 8 MiB.",
                    SaveFailureKind::Invalid => "The file is not a supported AppWrap project.",
                    _ => "The AppWrap project file could not be read.",
                }
                .into(),
            )
        })?;
    if opened.kind != ProjectFileKind::Project {
        return Err(Error::Validation(
            "Expected a v1 AppWrap project document, not a package definition.".into(),
        ));
    }
    plan(&opened.project)
}

/// Project the same owned snapshot used by Studio's save and recovery. No IO.
pub fn plan(project: &StudioProject) -> Result<ProjectBuildPlan> {
    if project.appwrap_project != PROJECT_SCHEMA {
        return Err(Error::Validation(
            "Unsupported AppWrap project schema.".into(),
        ));
    }
    let format = match project.manifest.format.as_str() {
        "json" => ManifestFormat::Json,
        "toml" => ManifestFormat::Toml,
        _ => {
            return Err(Error::Validation(
                "The project package definition must be TOML or JSON.".into(),
            ))
        }
    };
    if project.manifest.text.len() > 4 * 1024 * 1024 {
        return Err(Error::Validation(
            "The project package definition exceeds 4 MiB.".into(),
        ));
    }
    let manifest = PackageManifest::parse(&project.manifest.text, format)
        .map_err(|_| Error::Validation("The project package definition is invalid.".into()))?;
    let portable = match project.studio.get("portable") {
        None => PortableProject::default(),
        Some(value) if value.is_object() => {
            serde_json::from_value(value.clone()).map_err(|_| {
                Error::Validation(
                    "The project PortableApps configuration has an unsupported mode or field type."
                        .into(),
                )
            })?
        }
        Some(_) => {
            return Err(Error::Validation(
                "The project PortableApps configuration must be an object.".into(),
            ))
        }
    };

    let mut review_requirements = vec![];
    use ReviewRequirement as Review;
    let setup = matches!(
        portable.output_mode,
        ProjectBuildMode::Setup | ProjectBuildMode::Both
    )
    .then(|| {
        review_requirements.extend([
            Review::SetupSource,
            Review::SetupOutput,
            Review::SigningKey,
            Review::RuntimeTemplate,
        ]);
        PackagePathHints::new(&project.build.source_root, &project.build.output_path)
    });
    let portable_hints = matches!(
        portable.output_mode,
        ProjectBuildMode::Paf | ProjectBuildMode::Both
    )
    .then(|| {
        review_requirements.extend([
            Review::PortableSource,
            Review::PortableOutput,
            Review::PinnedInstallerToolchain,
        ]);
        let custom_launcher_ini = !portable.launcher_ini.trim().is_empty();
        if custom_launcher_ini {
            review_requirements.push(Review::PinnedLauncherToolchain);
        }
        PortablePathHints {
            paths: PackagePathHints::new(&portable.source_root, &portable.output),
            app_icon: PathHint::from_authored(&portable.app_icon),
            installer_icon: PathHint::from_authored(&portable.installer_icon),
            left_pane: PathHint::from_authored(&portable.left_pane),
            custom_png_icons: !portable.png_icons.trim().is_empty(),
            custom_launcher_ini,
            custom_installer_ini: !portable.installer_ini.trim().is_empty(),
        }
    });
    if portable.output_mode == ProjectBuildMode::Both {
        review_requirements.extend([
            Review::SharedSourceForBoth,
            Review::DistinctOutputsAndReceipts,
        ]);
    }
    review_requirements.push(Review::OutputReplacementReview);
    let setup_impact = setup.as_ref().map(|_| declared_install_impact(&manifest));
    Ok(ProjectBuildPlan {
        schema_version: 1,
        mode: portable.output_mode,
        package_id: manifest.package.id,
        package_version: manifest.package.version.to_string(),
        setup_impact,
        setup,
        portable: portable_hints,
        review_requirements,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::fs;

    const MANIFEST: &str = r#"schema_version = 1
[package]
id = "demo"
name = "Demo App"
version = "1.2.3"
publisher = "Example"
"#;

    fn document() -> Value {
        json!({"appwrapProject": 1, "manifest": {"format": "toml", "text": MANIFEST}})
    }

    fn snapshot(value: Value) -> StudioProject {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn loads_legacy_v1_with_bom_without_writing_anything() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("old.awproj");
        let contents = format!("\u{feff}{}", document());
        fs::write(&path, &contents).unwrap();
        let plan = load_plan(&path).unwrap();
        assert_eq!(plan.mode, ProjectBuildMode::Setup);
        assert_eq!(plan.package_id, "demo");
        assert_eq!(plan.package_version, "1.2.3");
        assert_eq!(plan.setup.unwrap().source, PathHint::Missing);
        assert!(plan.portable.is_none());
        assert_eq!(fs::read_to_string(path).unwrap(), contents);
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }

    #[test]
    fn explicit_loader_rejects_bare_and_damaged_documents() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("not-a-project.awproj");
        for contents in [MANIFEST, "{", r#"{"appwrapProject":2}"#] {
            fs::write(&path, contents).unwrap();
            assert!(load_plan(&path).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), contents);
        }
        fs::File::create(&path)
            .unwrap()
            .set_len(8 * 1024 * 1024 + 1)
            .unwrap();
        assert!(load_plan(&path)
            .unwrap_err()
            .to_string()
            .contains("exceeds 8 MiB"));
    }

    #[test]
    fn uses_manifest_identity_for_both_and_exposes_only_live_review_needs() {
        let mut data = document();
        data["manifest"] = json!({"format": "json", "text": PackageManifest::parse(MANIFEST, ManifestFormat::Toml).unwrap().to_json().unwrap()});
        data["build"] = json!({"sourceRoot": r"E:\private\source", "outputPath": "relative.exe",
            "runtimeTemplate": "sensitive-runtime", "signingKey": "sensitive-key", "keyId": "sensitive-id"});
        data["studio"] = json!({"other": {"secret": "sensitive-unknown"}, "portable": {
            "outputMode": "both", "sourceRoot": r"E:\unprobed-portable", "output": r"X:\unprobed-output",
            "appId": "forged-id", "version": "0.0.0", "toolPins": "sensitive-pins",
            "expectedOutputs": "sensitive-consent", "launcherIni": "sensitive-ini",
            "appIcon": "relative.ico", "installerIcon": r"E:\private\icon.ico"
        }});
        let plan = plan(&snapshot(data)).unwrap();
        assert_eq!(plan.mode, ProjectBuildMode::Both);
        assert_eq!(plan.package_id, "demo");
        assert_eq!(plan.package_version, "1.2.3");
        assert!(plan
            .review_requirements
            .contains(&ReviewRequirement::SigningKey));
        assert!(plan
            .review_requirements
            .contains(&ReviewRequirement::PinnedLauncherToolchain));
        assert!(plan
            .review_requirements
            .contains(&ReviewRequirement::SharedSourceForBoth));
        let json = serde_json::to_value(plan).unwrap();
        assert_eq!(json["setup"]["source"], "absolute");
        assert_eq!(json["setup"]["output"], "relative");
        assert_eq!(json["portable"]["appIcon"], "relative");
        assert_eq!(json["portable"]["installerIcon"], "absolute");
        let text = json.to_string();
        for needle in ["private", "unprobed", "sensitive-", "forged-id"] {
            assert!(!text.contains(needle), "{text}");
        }
    }

    #[test]
    fn paf_does_not_require_setup_key_or_runtime() {
        let mut data = document();
        data["studio"] = json!({"portable": {"outputMode": "paf"}});
        let plan = plan(&snapshot(data)).unwrap();
        assert!(plan.setup.is_none());
        assert!(plan.setup_impact.is_none());
        assert!(serde_json::to_value(&plan)
            .unwrap()
            .get("setupImpact")
            .is_none());
        assert!(plan.portable.is_some());
        assert!(!plan
            .review_requirements
            .contains(&ReviewRequirement::SigningKey));
        assert!(!plan
            .review_requirements
            .contains(&ReviewRequirement::RuntimeTemplate));
        assert!(!plan
            .review_requirements
            .contains(&ReviewRequirement::PinnedLauncherToolchain));
    }

    #[test]
    fn setup_impact_is_deterministic_redacted_and_not_a_target_forecast() {
        let mut data = document();
        data["manifest"]["text"] = json!(format!(
            r#"{MANIFEST}
[install]
default_scope = "per_machine"

[[registry]]
id = "machine-value"
hive = "hklm"
path = 'Software\Example'
name = "secret-name"
value = {{ type = "string", data = "secret-value" }}

[[environment]]
name = "SECRET_ENV"
value = "secret-env-value"
scope = "machine"
operation = "set"

[[actions]]
id = "example-action"
name = "secret-action-name"
run_as = "elevated"
kind = {{ type = "executable", path = "secret-tool.exe", arguments = ["secret-argument"] }}
"#
        ));
        data["studio"] = json!({"portable": {"outputMode": "both"}});
        let project = snapshot(data);
        let first = serde_json::to_value(plan(&project).unwrap()).unwrap();
        let second = serde_json::to_value(plan(&project).unwrap()).unwrap();
        assert_eq!(first, second);
        let impact = &first["setupImpact"];
        assert_eq!(impact["defaultScope"], "per_machine");
        assert_eq!(
            impact["declaredEffects"],
            json!([
                {"kind": "registry_values", "count": 1},
                {"kind": "environment_variables", "count": 1},
                {"kind": "custom_actions", "count": 1}
            ])
        );
        assert_eq!(
            impact["elevationReview"],
            json!([
                "default_per_machine",
                "machine_registry",
                "machine_environment",
                "privileged_custom_action"
            ])
        );
        assert_eq!(impact["hasUninspectedExternalEffects"], true);
        assert_eq!(impact["isTargetForecast"], false);
        let rendered = first.to_string();
        assert!(!rendered.contains("secret-"));
        assert!(!rendered.contains("SECRET_ENV"));
    }

    #[test]
    fn rejects_wrong_known_types_schema_and_invalid_master_manifest() {
        for portable in [
            json!(null),
            json!([]),
            json!({"outputMode": "embedded"}),
            json!({"outputMode": false}),
            json!({"sourceRoot": 17}),
        ] {
            let mut data = document();
            data["studio"] = json!({"portable": portable});
            assert!(plan(&snapshot(data)).is_err());
        }
        let mut data = document();
        data["appwrapProject"] = json!(2);
        assert!(plan(&snapshot(data)).is_err());
        let mut data = document();
        data["manifest"]["text"] = json!("error = 'sensitive-unparsed-text'");
        assert!(!plan(&snapshot(data))
            .unwrap_err()
            .to_string()
            .contains("sensitive-unparsed-text"));
    }
}
