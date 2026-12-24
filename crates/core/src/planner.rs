use std::collections::BTreeSet;

use crate::condition::EvaluationContext;
use crate::manifest::{CustomAction, PackageFile, PackageManifest, Prerequisite};
use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct InstallPlan {
    pub components: BTreeSet<String>,
    pub files: Vec<PackageFile>,
    pub prerequisites: Vec<Prerequisite>,
    pub actions: Vec<CustomAction>,
    pub estimated_bytes: u64,
    pub excluded: Vec<ExcludedItem>,
}

#[derive(Debug, Clone)]
pub struct ExcludedItem {
    pub id: String,
    pub reason: String,
}

pub fn create_plan(
    manifest: &PackageManifest,
    context: &EvaluationContext,
    selected_override: Option<&BTreeSet<String>>,
) -> Result<InstallPlan> {
    let mut components = match selected_override {
        Some(selected) => selected.clone(),
        None => manifest.selected_components(context)?,
    };
    for component in &manifest.components {
        if component.required && !components.contains(&component.id) {
            return Err(Error::Validation(format!(
                "required component '{}' cannot be deselected",
                component.id
            )));
        }
    }
    loop {
        let mut changed = false;
        for component in &manifest.components {
            if components.contains(&component.id) {
                for dependency in &component.depends_on {
                    changed |= components.insert(dependency.clone());
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut excluded = Vec::new();
    for component in &manifest.components {
        if !components.contains(&component.id) {
            excluded.push(ExcludedItem {
                id: component.id.clone(),
                reason: "not selected".into(),
            });
        } else if !component.condition.evaluate(context) {
            excluded.push(ExcludedItem {
                id: component.id.clone(),
                reason: component.condition.describe(),
            });
            components.remove(&component.id);
        }
    }
    let files = manifest
        .files
        .iter()
        .filter(|file| manifest.file_is_selected(file, &components, context))
        .cloned()
        .collect::<Vec<_>>();
    let prerequisites = manifest
        .prerequisites
        .iter()
        .filter(|item| selected(&item.component, &components, context, &item.condition))
        .cloned()
        .collect();
    let actions = manifest
        .actions
        .iter()
        .filter(|item| selected(&item.component, &components, context, &item.condition))
        .cloned()
        .collect();
    let estimated_bytes = files.iter().map(|file| file.size.unwrap_or(0)).sum();
    Ok(InstallPlan {
        components,
        files,
        prerequisites,
        actions,
        estimated_bytes,
        excluded,
    })
}

// This declaration-only view is shared by authoring surfaces. It is distinct
// from InstallPlan, which selects files and actions for a concrete target.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclaredInstallImpact {
    pub default_scope: crate::manifest::InstallScope,
    pub declared_effects: Vec<DeclaredEffect>,
    pub elevation_review: Vec<ElevationReview>,
    pub has_uninspected_external_effects: bool,
    pub is_target_forecast: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclaredEffect {
    pub kind: EffectKind,
    pub count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectKind {
    FileRules,
    Shortcuts,
    StartupShortcuts,
    RegistryValues,
    FileAssociations,
    EnvironmentVariables,
    Services,
    FirewallRules,
    PrerequisiteChecks,
    BundledPrerequisites,
    WebView2Configuration,
    CustomActions,
    PluginDeclarations,
    FinishActions,
    CrimsonInstallAdoption,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ElevationReview {
    DefaultPerMachine,
    MachineRegistry,
    MachineEnvironment,
    ServiceConfiguration,
    FirewallConfiguration,
    PrivilegedCustomAction,
    BundledInstaller,
}

/// Summarize authored declarations, including conditional and optional ones.
/// Counts are not actual operations or filesystem inventory, and no user path,
/// registry data, script, command argument, or credential is returned.
/// This does not inspect the build computer, grant consent, or verify rollback.
pub fn declared_install_impact(manifest: &PackageManifest) -> DeclaredInstallImpact {
    use crate::condition::RegistryHive;
    use crate::manifest::{
        ActionRunAs, CustomActionKind, EnvironmentScope, FinishAction, InstallScope,
        PrerequisiteKind, ShortcutLocation,
    };
    use EffectKind as Effect;
    use ElevationReview as Elevation;

    let startup = manifest
        .install
        .shortcuts
        .iter()
        .filter(|item| item.location == ShortcutLocation::Startup)
        .count();
    let bundles = manifest
        .prerequisites
        .iter()
        .filter(|item| item.bundle.is_some())
        .count();
    let webview2_bundle = manifest
        .install
        .webview2
        .as_ref()
        .is_some_and(|options| options.bundle.is_some() && options.allow_install_bundle);
    let finish = manifest.finish.iter().chain(&manifest.install.finish);
    let declared_effects = [
        (Effect::FileRules, manifest.files.len()),
        (
            Effect::Shortcuts,
            manifest.install.shortcuts.len() - startup,
        ),
        (Effect::StartupShortcuts, startup),
        (Effect::RegistryValues, manifest.registry.len()),
        (Effect::FileAssociations, manifest.associations.len()),
        (Effect::EnvironmentVariables, manifest.environment.len()),
        (Effect::Services, manifest.services.len()),
        (Effect::FirewallRules, manifest.firewall.len()),
        (Effect::PrerequisiteChecks, manifest.prerequisites.len()),
        (Effect::BundledPrerequisites, bundles),
        (
            Effect::WebView2Configuration,
            usize::from(manifest.install.webview2.is_some()),
        ),
        (Effect::CustomActions, manifest.actions.len()),
        (Effect::PluginDeclarations, manifest.plugins.len()),
        (Effect::FinishActions, finish.clone().count()),
        (
            Effect::CrimsonInstallAdoption,
            usize::from(manifest.migration.crimson_install.is_some()),
        ),
    ]
    .into_iter()
    .filter_map(|(kind, count)| (count > 0).then_some(DeclaredEffect { kind, count }))
    .collect();

    let elevation_review = [
        (
            Elevation::DefaultPerMachine,
            manifest.install.default_scope == InstallScope::PerMachine,
        ),
        (
            Elevation::MachineRegistry,
            manifest
                .registry
                .iter()
                .any(|item| item.hive == RegistryHive::Hklm),
        ),
        (
            Elevation::MachineEnvironment,
            manifest
                .environment
                .iter()
                .any(|item| item.scope == EnvironmentScope::Machine),
        ),
        (
            Elevation::ServiceConfiguration,
            !manifest.services.is_empty(),
        ),
        (
            Elevation::FirewallConfiguration,
            !manifest.firewall.is_empty(),
        ),
        (
            Elevation::PrivilegedCustomAction,
            manifest
                .actions
                .iter()
                .any(|item| item.run_as != ActionRunAs::Invoker),
        ),
        (Elevation::BundledInstaller, bundles > 0 || webview2_bundle),
    ]
    .into_iter()
    .filter_map(|(reason, applies)| applies.then_some(reason))
    .collect();

    let has_uninspected_external_effects = bundles > 0
        || !manifest.plugins.is_empty()
        || webview2_bundle
        || manifest.prerequisites.iter().any(|item| {
            matches!(
                item.kind,
                PrerequisiteKind::Command { .. } | PrerequisiteKind::PowerShell { .. }
            )
        })
        || manifest.actions.iter().any(|item| {
            !matches!(item.kind, CustomActionKind::Delay { .. }) || item.rollback.is_some()
        })
        || finish.into_iter().any(|item| {
            matches!(
                item,
                FinishAction::Run { .. }
                    | FinishAction::Custom { .. }
                    | FinishAction::OpenUrl { .. }
            )
        })
        || (manifest.install.launch_after_install && manifest.package.main_executable.is_some());

    DeclaredInstallImpact {
        default_scope: manifest.install.default_scope,
        declared_effects,
        elevation_review,
        has_uninspected_external_effects,
        is_target_forecast: false,
    }
}

fn selected(
    component: &Option<String>,
    components: &BTreeSet<String>,
    context: &EvaluationContext,
    condition: &crate::Condition,
) -> bool {
    condition.evaluate(context)
        && component
            .as_ref()
            .map(|id| components.contains(id))
            .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_components_cannot_be_removed() {
        let manifest: PackageManifest = toml::from_str(crate::tests::MINIMAL_MANIFEST).unwrap();
        let empty = BTreeSet::new();
        let error =
            create_plan(&manifest, &EvaluationContext::default(), Some(&empty)).unwrap_err();
        assert!(error.to_string().contains("required component"));
    }
}
