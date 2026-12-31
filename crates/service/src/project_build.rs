//! Read-only projection of a Studio project. A plan does not authorize a build.
use std::path::Path;

use appwrap_core::manifest::{ManifestFormat, PackageManifest};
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
    let (manifest, portable) = parse_project(project)?;
    Ok(plan_for_mode(
        project,
        &manifest,
        &portable,
        portable.output_mode,
    ))
}

fn parse_project(project: &StudioProject) -> Result<(PackageManifest, PortableProject)> {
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

    Ok((manifest, portable))
}

fn plan_for_mode(
    project: &StudioProject,
    manifest: &PackageManifest,
    portable: &PortableProject,
    mode: ProjectBuildMode,
) -> ProjectBuildPlan {
    let mut review_requirements = vec![];
    use ReviewRequirement as Review;
    let setup = matches!(mode, ProjectBuildMode::Setup | ProjectBuildMode::Both).then(|| {
        review_requirements.extend([
            Review::SetupSource,
            Review::SetupOutput,
            Review::SigningKey,
            Review::RuntimeTemplate,
        ]);
        PackagePathHints::new(&project.build.source_root, &project.build.output_path)
    });
    let portable_hints =
        matches!(mode, ProjectBuildMode::Paf | ProjectBuildMode::Both).then(|| {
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
    if mode == ProjectBuildMode::Both {
        review_requirements.extend([
            Review::SharedSourceForBoth,
            Review::DistinctOutputsAndReceipts,
        ]);
    }
    review_requirements.push(Review::OutputReplacementReview);
    ProjectBuildPlan {
        schema_version: 1,
        mode,
        package_id: manifest.package.id.clone(),
        package_version: manifest.package.version.to_string(),
        setup,
        portable: portable_hints,
        review_requirements,
    }
}

/// Authored strings only: no canonicalization, path disclosure or proof that
/// the corresponding filesystem objects are identical or different.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthoredPathRelation {
    Missing,
    SameTrimmedSpelling,
    DifferentTrimmedSpelling,
}

impl AuthoredPathRelation {
    fn compare(left: &str, right: &str) -> Self {
        match (left.trim(), right.trim()) {
            ("", _) | (_, "") => Self::Missing,
            (left, right) if left == right => Self::SameTrimmedSpelling,
            _ => Self::DifferentTrimmedSpelling,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupDeclarationCategory {
    Files,
    Prerequisites,
    Registry,
    Environment,
    Associations,
    Shortcuts,
    ShortcutRenames,
    Services,
    FirewallRules,
    Actions,
    Plugins,
    FinishActions,
    InstallFinishActions,
    RetainedDirectories,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupDeclarationCount {
    pub category: SetupDeclarationCategory,
    pub count: usize,
}

/// All these aspects require evidence outside the authored snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModeComparisonUnknown {
    PayloadEquivalence,
    PortablePackageIdentity,
    PortableIntegrationEquivalence,
    SourceIdentity,
    OutputIdentity,
    TargetOsAndElevation,
    ResolvedInstallRoot,
    AppliedIntegrations,
    Ownership,
    DataRetention,
    Upgrade,
    Relocation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectModeComparison {
    pub schema_version: u32,
    pub original_mode: ProjectBuildMode,
    pub setup_plan: ProjectBuildPlan,
    pub paf_plan: ProjectBuildPlan,
    pub common_requirements: Vec<ReviewRequirement>,
    pub setup_only_requirements: Vec<ReviewRequirement>,
    pub paf_only_requirements: Vec<ReviewRequirement>,
    pub both_only_requirements: Vec<ReviewRequirement>,
    pub source_spelling: AuthoredPathRelation,
    pub output_spelling: AuthoredPathRelation,
    /// Declaration counts are not selected files or actual applied effects,
    /// and do not imply equivalent PortableApps behavior.
    pub setup_declarations: Vec<SetupDeclarationCount>,
    pub not_reviewed: Vec<ModeComparisonUnknown>,
    pub build_authorized: bool,
    pub upgrade_verified: bool,
    pub relocation_verified: bool,
}

/// Compare only the two existing plan projections from one parsed project
/// snapshot. Portable folder inspection, tool readiness, effective paths,
/// payload correspondence and host behavior require separate evidence.
pub fn compare_modes(project: &StudioProject) -> Result<ProjectModeComparison> {
    let (manifest, portable) = parse_project(project)?;
    let setup_plan = plan_for_mode(project, &manifest, &portable, ProjectBuildMode::Setup);
    let paf_plan = plan_for_mode(project, &manifest, &portable, ProjectBuildMode::Paf);
    let both_plan = plan_for_mode(project, &manifest, &portable, ProjectBuildMode::Both);
    let shared = &setup_plan.review_requirements;
    let other = &paf_plan.review_requirements;
    let common_requirements = shared
        .iter()
        .filter(|requirement| other.contains(requirement))
        .copied()
        .collect();
    let setup_only_requirements = shared
        .iter()
        .filter(|requirement| !other.contains(requirement))
        .copied()
        .collect();
    let paf_only_requirements = other
        .iter()
        .filter(|requirement| !shared.contains(requirement))
        .copied()
        .collect();
    let both_only_requirements = both_plan
        .review_requirements
        .iter()
        .filter(|requirement| !shared.contains(requirement) && !other.contains(requirement))
        .copied()
        .collect();

    use SetupDeclarationCategory as Category;
    let setup_declarations = [
        (Category::Files, manifest.files.len()),
        (Category::Prerequisites, manifest.prerequisites.len()),
        (Category::Registry, manifest.registry.len()),
        (Category::Environment, manifest.environment.len()),
        (Category::Associations, manifest.associations.len()),
        (Category::Shortcuts, manifest.install.shortcuts.len()),
        (
            Category::ShortcutRenames,
            manifest.install.shortcut_renames.len(),
        ),
        (Category::Services, manifest.services.len()),
        (Category::FirewallRules, manifest.firewall.len()),
        (Category::Actions, manifest.actions.len()),
        (Category::Plugins, manifest.plugins.len()),
        (Category::FinishActions, manifest.finish.len()),
        (
            Category::InstallFinishActions,
            manifest.install.finish.len(),
        ),
        (
            Category::RetainedDirectories,
            manifest.install.retain_on_uninstall.len(),
        ),
    ]
    .into_iter()
    .map(|(category, count)| SetupDeclarationCount { category, count })
    .collect();
    use ModeComparisonUnknown as Unknown;
    Ok(ProjectModeComparison {
        schema_version: 1,
        original_mode: portable.output_mode,
        setup_plan,
        paf_plan,
        common_requirements,
        setup_only_requirements,
        paf_only_requirements,
        both_only_requirements,
        source_spelling: AuthoredPathRelation::compare(
            &project.build.source_root,
            &portable.source_root,
        ),
        output_spelling: AuthoredPathRelation::compare(
            &project.build.output_path,
            &portable.output,
        ),
        setup_declarations,
        not_reviewed: vec![
            Unknown::PayloadEquivalence,
            Unknown::PortablePackageIdentity,
            Unknown::PortableIntegrationEquivalence,
            Unknown::SourceIdentity,
            Unknown::OutputIdentity,
            Unknown::TargetOsAndElevation,
            Unknown::ResolvedInstallRoot,
            Unknown::AppliedIntegrations,
            Unknown::Ownership,
            Unknown::DataRetention,
            Unknown::Upgrade,
            Unknown::Relocation,
        ],
        build_authorized: false,
        upgrade_verified: false,
        relocation_verified: false,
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
    fn compares_existing_mode_plans_without_changing_the_project_or_disclosing_paths() {
        let mut data = document();
        data["manifest"]["text"] = json!(format!(
            "{MANIFEST}\n[install]\nretain_on_uninstall = ['Data']\n\n[[install.shortcuts]]\nname = 'sensitive-shortcut'\ntarget = 'file.txt'\nlocation = 'desktop'\n\n[[components]]\nid = 'core'\nname = 'Core'\n\n[[files]]\nsource = 'sensitive-source-file.txt'\ndestination = '{{app}}/file.txt'\ncomponent = 'core'\n"
        ));
        data["build"] = json!({
            "sourceRoot": "sensitive-source",
            "outputPath": "sensitive-output.exe",
            "signingKey": "sensitive-key",
            "runtimeTemplate": "sensitive-runtime"
        });
        data["studio"] = json!({"portable": {
            "outputMode": "both",
            "sourceRoot": "sensitive-source",
            "output": "sensitive-output.exe",
            "appId": "sensitive-forged-id",
            "launcherIni": "sensitive-ini",
            "toolPins": "sensitive-pins"
        }});
        PackageManifest::parse(
            data["manifest"]["text"].as_str().unwrap(),
            ManifestFormat::Toml,
        )
        .expect("comparison fixture must be a valid declared package");
        let original = snapshot(data.clone());
        let before = serde_json::to_vec(&original).unwrap();
        let report = compare_modes(&original).unwrap();
        assert_eq!(report.original_mode, ProjectBuildMode::Both);
        assert_eq!(serde_json::to_vec(&original).unwrap(), before);
        data["studio"]["portable"]["outputMode"] = json!("setup");
        assert_eq!(report.setup_plan, plan(&snapshot(data.clone())).unwrap());
        data["studio"]["portable"]["outputMode"] = json!("paf");
        assert_eq!(report.paf_plan, plan(&snapshot(data)).unwrap());
        use AuthoredPathRelation as Relation;
        use ReviewRequirement as Review;
        assert_eq!(report.source_spelling, Relation::SameTrimmedSpelling);
        assert_eq!(report.output_spelling, Relation::SameTrimmedSpelling);
        assert_eq!(
            report.common_requirements,
            vec![Review::OutputReplacementReview]
        );
        assert_eq!(
            report.setup_only_requirements,
            vec![
                Review::SetupSource,
                Review::SetupOutput,
                Review::SigningKey,
                Review::RuntimeTemplate
            ]
        );
        assert_eq!(
            report.paf_only_requirements,
            vec![
                Review::PortableSource,
                Review::PortableOutput,
                Review::PinnedInstallerToolchain,
                Review::PinnedLauncherToolchain
            ]
        );
        assert_eq!(
            report.both_only_requirements,
            vec![
                Review::SharedSourceForBoth,
                Review::DistinctOutputsAndReceipts
            ]
        );
        use SetupDeclarationCategory as Category;
        for category in [
            Category::Files,
            Category::Shortcuts,
            Category::RetainedDirectories,
        ] {
            assert!(report
                .setup_declarations
                .contains(&SetupDeclarationCount { category, count: 1 }));
        }
        assert!(report
            .not_reviewed
            .contains(&ModeComparisonUnknown::PayloadEquivalence));
        assert!(report
            .not_reviewed
            .contains(&ModeComparisonUnknown::PortableIntegrationEquivalence));
        assert!(report
            .not_reviewed
            .contains(&ModeComparisonUnknown::ResolvedInstallRoot));
        assert!(
            !report.build_authorized && !report.upgrade_verified && !report.relocation_verified
        );
        assert!(!serde_json::to_string(&report)
            .unwrap()
            .contains("sensitive-"));
    }

    #[test]
    fn comparison_counts_signed_shortcut_rename_without_changing_manifest_or_authorizing_upgrade() {
        let authored = format!(
            "{MANIFEST}\n[install]\ndefault_scope = 'per_user'\n\n[security]\nrequire_payload_signature = true\n\n[[install.shortcuts]]\nname = 'New Fixture'\ntarget = '{{app}}/App.exe'\nlocation = 'desktop'\n\n[[install.shortcut_renames]]\nlocation = 'desktop'\nprevious_name = 'Old Fixture'\nname = 'New Fixture'\n\n[[components]]\nid = 'core'\nname = 'Core'\n\n[[files]]\nsource = 'App.exe'\ndestination = '{{app}}/App.exe'\ncomponent = 'core'\n"
        );
        let manifest = PackageManifest::parse(&authored, ManifestFormat::Toml).unwrap();
        let canonical = serde_json::to_string(&manifest).unwrap();
        let roundtrip = PackageManifest::parse(&canonical, ManifestFormat::Json).unwrap();
        assert_eq!(
            roundtrip.install.shortcut_renames,
            manifest.install.shortcut_renames
        );
        for (format, text) in [("toml", authored), ("json", canonical)] {
            let mut data = document();
            data["manifest"] = json!({ "format":format, "text":text });
            data["studio"] = json!({"portable":{"outputMode":"both"}});
            let project = snapshot(data);
            let before = serde_json::to_vec(&project).unwrap();
            let report = compare_modes(&project).unwrap();
            assert_eq!(serde_json::to_vec(&project).unwrap(), before);
            use SetupDeclarationCategory as Category;
            assert!(report.setup_declarations.contains(&SetupDeclarationCount {
                category: Category::Shortcuts,
                count: 1,
            }));
            assert!(report.setup_declarations.contains(&SetupDeclarationCount {
                category: Category::ShortcutRenames,
                count: 1,
            }));
            assert!(report
                .not_reviewed
                .contains(&ModeComparisonUnknown::Upgrade));
            assert!(!report.build_authorized && !report.upgrade_verified);
            assert!(!serde_json::to_string(&report)
                .unwrap()
                .contains("Old Fixture"));
        }
    }

    #[test]
    fn comparison_preserves_missing_declarations_and_different_authored_spelling() {
        let legacy = snapshot(document());
        let report = compare_modes(&legacy).unwrap();
        assert_eq!(report.original_mode, ProjectBuildMode::Setup);
        assert_eq!(report.source_spelling, AuthoredPathRelation::Missing);
        assert_eq!(report.output_spelling, AuthoredPathRelation::Missing);
        assert_eq!(
            report.paf_plan.portable.unwrap().paths.source,
            PathHint::Missing
        );
        for mode in ["setup", "paf", "both"] {
            let mut data = document();
            data["build"] = json!({"sourceRoot":"one", "outputPath":"one.exe"});
            data["studio"] = json!({"portable": {
                "outputMode": mode, "sourceRoot": "ONE", "output": "other.exe"
            }});
            let project = snapshot(data);
            let before = serde_json::to_vec(&project).unwrap();
            let report = compare_modes(&project).unwrap();
            assert_eq!(report.original_mode, plan(&project).unwrap().mode);
            assert_eq!(
                report.source_spelling,
                AuthoredPathRelation::DifferentTrimmedSpelling
            );
            assert_eq!(
                report.output_spelling,
                AuthoredPathRelation::DifferentTrimmedSpelling
            );
            assert!(report
                .not_reviewed
                .contains(&ModeComparisonUnknown::SourceIdentity));
            assert_eq!(serde_json::to_vec(&project).unwrap(), before);
        }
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
            let project = snapshot(data);
            assert!(plan(&project).is_err());
            assert!(compare_modes(&project).is_err());
        }
        let mut data = document();
        data["appwrapProject"] = json!(2);
        let invalid_schema = snapshot(data);
        assert!(plan(&invalid_schema).is_err());
        assert!(compare_modes(&invalid_schema).is_err());
        let mut data = document();
        data["manifest"]["text"] = json!("error = 'sensitive-unparsed-text'");
        let invalid_manifest = snapshot(data);
        assert!(!plan(&invalid_manifest)
            .unwrap_err()
            .to_string()
            .contains("sensitive-unparsed-text"));
        assert!(!compare_modes(&invalid_manifest)
            .unwrap_err()
            .to_string()
            .contains("sensitive-unparsed-text"));
    }
}
