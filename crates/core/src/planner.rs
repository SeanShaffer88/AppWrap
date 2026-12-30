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

/// Reconstruct the existing plan, including historical receipt selections.
/// New installation requests use `create_install_plan` for explicit admission.
pub fn create_plan(
    manifest: &PackageManifest,
    context: &EvaluationContext,
    selected_override: Option<&BTreeSet<String>>,
) -> Result<InstallPlan> {
    create_plan_with_admission(manifest, context, selected_override, false)
}

/// Reject an inconsistent explicit selection before admitting a new install.
/// Historical inventory/removal reconstruction remains deliberately separate.
pub fn create_install_plan(
    manifest: &PackageManifest,
    context: &EvaluationContext,
    selected_override: Option<&BTreeSet<String>>,
) -> Result<InstallPlan> {
    create_plan_with_admission(manifest, context, selected_override, true)
}

fn create_plan_with_admission(
    manifest: &PackageManifest,
    context: &EvaluationContext,
    selected_override: Option<&BTreeSet<String>>,
    install_admission: bool,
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
    // An incompatible optional root is filtered rather than admitted. Do
    // that before expanding its dependencies, or compatible components needed
    // only by the discarded root could contribute files and actions. A
    // compatible root can still reintroduce an incompatible dependency below
    // and must fail the existing admission check. Historical plans keep their
    // original expansion/filter order.
    let mut filtered_explicit = BTreeSet::new();
    if install_admission && selected_override.is_some() {
        for component in &manifest.components {
            if !component.required
                && !component.condition.evaluate(context)
                && components.remove(&component.id)
            {
                filtered_explicit.insert(component.id.clone());
            }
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
    // The default selector already validates the entire selected closure.
    // Explicit requests must not silently drop a selected dependency and
    // proceed with a compatible dependent's files or custom actions. The
    // desktop submits prefilled defaults as an explicit selection, so retain
    // the existing filtering of standalone incompatible optional choices.
    // Historical receipt reconstruction keeps its prior filter semantics.
    if install_admission && selected_override.is_some() {
        for id in &components {
            if !manifest
                .components
                .iter()
                .any(|component| &component.id == id)
            {
                return Err(Error::Validation(format!(
                    "selected component '{id}' is not in this package"
                )));
            }
        }
        for component in &manifest.components {
            if components.contains(&component.id) && !component.condition.evaluate(context) {
                if component.required {
                    return Err(Error::Validation(format!(
                        "required component '{}' is not compatible with this system: {}",
                        component.id,
                        component.condition.describe()
                    )));
                }
                if let Some(dependent) = manifest.components.iter().find(|candidate| {
                    components.contains(&candidate.id)
                        && candidate.condition.evaluate(context)
                        && candidate.depends_on.contains(&component.id)
                }) {
                    return Err(Error::Validation(format!(
                        "selected component '{}' requires incompatible component '{}': {}",
                        dependent.id,
                        component.id,
                        component.condition.describe()
                    )));
                }
            }
        }
    }
    let mut excluded = Vec::new();
    for component in &manifest.components {
        if !components.contains(&component.id) {
            excluded.push(ExcludedItem {
                id: component.id.clone(),
                reason: if filtered_explicit.contains(&component.id) {
                    component.condition.describe()
                } else {
                    "not selected".into()
                },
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
    let estimated_bytes = files.iter().try_fold(0_u64, |total, file| {
        total.checked_add(file.size.unwrap_or(0)).ok_or_else(|| {
            Error::Validation("The total declared size of selected files is too large.".into())
        })
    })?;
    Ok(InstallPlan {
        components,
        files,
        prerequisites,
        actions,
        estimated_bytes,
        excluded,
    })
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

    fn incompatible_dependency_manifest() -> PackageManifest {
        let mut manifest: PackageManifest = toml::from_str(crate::tests::MINIMAL_MANIFEST).unwrap();
        let mut dependent = manifest.components[1].clone();
        dependent.id = "dependent".into();
        dependent.name = "Optional dependent".into();
        dependent.required = false;
        dependent.default = false;
        dependent.depends_on = vec!["extras".into()];
        let dependency = &mut manifest.components[1];
        dependency.required = false;
        dependency.default = false;
        dependency.condition = crate::Condition::Always(false);
        manifest.components.push(dependent);
        let mut file = manifest.files[1].clone();
        file.component = Some("dependent".into());
        file.destination = "{app}/dependent.txt".into();
        manifest.files.push(file);
        manifest.actions.push(CustomAction {
            id: "dependent-action".into(),
            name: "Inert fixture action".into(),
            kind: crate::manifest::CustomActionKind::Delay { milliseconds: 1 },
            condition: crate::Condition::Always(true),
            component: Some("dependent".into()),
            run_as: Default::default(),
            phase: Default::default(),
            require_approval: true,
            timeout_seconds: 1,
            rollback: None,
        });
        manifest.prerequisites.push(Prerequisite {
            id: "dependent-prerequisite".into(),
            name: "Fixture prerequisite".into(),
            kind: crate::manifest::PrerequisiteKind::WebView2,
            required: true,
            condition: crate::Condition::Always(true),
            component: Some("dependent".into()),
            bundle: None,
            silent_args: Vec::new(),
        });
        manifest
    }

    #[test]
    fn explicitly_selected_dependent_cannot_omit_incompatible_dependency() {
        let manifest = incompatible_dependency_manifest();
        let requested = BTreeSet::from(["core".into(), "dependent".into()]);
        let error = create_install_plan(&manifest, &EvaluationContext::default(), Some(&requested))
            .unwrap_err();
        assert!(error.to_string().contains(
            "selected component 'dependent' requires incompatible component 'extras': false"
        ));

        // This reproduces the old behavior for historical receipt callers.
        // Do not inadvertently turn older recorded selections into admission
        // errors while reconstructing a removal/update inventory.
        let historical =
            create_plan(&manifest, &EvaluationContext::default(), Some(&requested)).unwrap();
        assert_eq!(historical.components, requested);
        assert!(historical
            .files
            .iter()
            .any(|file| file.component.as_deref() == Some("dependent")));
        assert!(historical.excluded.iter().any(|item| item.id == "extras"));
        assert_eq!(historical.actions[0].id, "dependent-action");
        assert_eq!(historical.prerequisites[0].id, "dependent-prerequisite");
    }

    #[test]
    fn explicit_install_allows_compatible_closure_and_transitive_dependencies() {
        let mut manifest = incompatible_dependency_manifest();
        let requested = BTreeSet::from(["core".into(), "dependent".into()]);
        let mut bridge = manifest.components[1].clone();
        bridge.id = "bridge".into();
        bridge.name = "Intermediate dependency".into();
        bridge.condition = crate::Condition::Always(true);
        bridge.depends_on = vec!["extras".into()];
        manifest.components[2].depends_on = vec!["bridge".into()];
        manifest.components.push(bridge);
        let context = EvaluationContext::default();
        let error = create_install_plan(&manifest, &context, Some(&requested)).unwrap_err();
        assert!(error
            .to_string()
            .contains("selected component 'bridge' requires incompatible component 'extras'"));

        manifest.components[1].condition = crate::Condition::Always(true);
        let active = create_install_plan(&manifest, &context, Some(&requested)).unwrap();
        let historical = create_plan(&manifest, &context, Some(&requested)).unwrap();
        assert_eq!(
            active.components,
            BTreeSet::from([
                "bridge".into(),
                "core".into(),
                "dependent".into(),
                "extras".into()
            ])
        );
        assert_eq!(active.components, historical.components);
        assert_eq!(active.estimated_bytes, historical.estimated_bytes);
        assert_eq!(
            active
                .files
                .iter()
                .map(|file| &file.destination)
                .collect::<Vec<_>>(),
            historical
                .files
                .iter()
                .map(|file| &file.destination)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            active
                .actions
                .iter()
                .map(|item| &item.id)
                .collect::<Vec<_>>(),
            historical
                .actions
                .iter()
                .map(|item| &item.id)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            active
                .prerequisites
                .iter()
                .map(|item| &item.id)
                .collect::<Vec<_>>(),
            historical
                .prerequisites
                .iter()
                .map(|item| &item.id)
                .collect::<Vec<_>>()
        );

        // Existing closure terminates for cycles. Keep its positive semantics.
        manifest.components[1].depends_on = vec!["dependent".into()];
        let cycle = create_install_plan(&manifest, &context, Some(&requested)).unwrap();
        assert_eq!(cycle.components, active.components);
    }

    #[test]
    fn unknown_or_incompatible_explicit_install_choices_fail_closed() {
        let mut manifest = incompatible_dependency_manifest();
        let context = EvaluationContext::default();
        for (requested, detail) in [
            (
                BTreeSet::from(["core".into(), "unknown".into()]),
                "selected component 'unknown' is not in this package",
            ),
            (
                BTreeSet::new(),
                "required component 'core' cannot be deselected",
            ),
        ] {
            let error = create_install_plan(&manifest, &context, Some(&requested)).unwrap_err();
            assert!(error.to_string().contains(detail));
        }
        manifest.components[0].condition = crate::Condition::Always(false);
        let required = BTreeSet::from(["core".into()]);
        assert!(create_install_plan(&manifest, &context, Some(&required))
            .unwrap_err()
            .to_string()
            .contains("required component 'core' is not compatible with this system"));
        // Default selection remains governed by manifest.selected_components.
        assert!(create_install_plan(&manifest, &context, None).is_err());
    }

    #[test]
    fn explicit_install_retains_standalone_optional_condition_filtering() {
        let mut manifest = incompatible_dependency_manifest();
        let context = EvaluationContext::default();
        let requested = BTreeSet::from(["core".into(), "extras".into()]);
        // Desktop sends untouched manifest defaults as an explicit array.
        manifest.components[1].default = true;
        let untouched_defaults =
            create_install_plan(&manifest, &context, Some(&requested)).unwrap();
        assert_eq!(
            untouched_defaults.components,
            BTreeSet::from(["core".into()])
        );
        assert!(untouched_defaults
            .excluded
            .iter()
            .any(|item| item.id == "extras"));
        assert_eq!(untouched_defaults.files.len(), 1);
        // A standalone manually selected optional has the same historical behavior.
        manifest.components[1].default = false;
        let manual = create_install_plan(&manifest, &context, Some(&requested)).unwrap();
        let historical = create_plan(&manifest, &context, Some(&requested)).unwrap();
        assert_eq!(manual.components, historical.components);
        assert_eq!(manual.files.len(), historical.files.len());
        assert_eq!(manual.estimated_bytes, historical.estimated_bytes);
        // If the dependent is also incompatible, neither should install.
        // The remaining compatible core is still a valid explicit plan.
        manifest.components[2].condition = crate::Condition::Always(false);
        let both = BTreeSet::from(["core".into(), "extras".into(), "dependent".into()]);
        let filtered = create_install_plan(&manifest, &context, Some(&both)).unwrap();
        assert_eq!(filtered.components, BTreeSet::from(["core".into()]));
        assert!(filtered.actions.is_empty() && filtered.prerequisites.is_empty());
    }

    #[test]
    fn explicit_install_does_not_reject_unselected_incompatible_options() {
        let manifest = incompatible_dependency_manifest();
        let context = EvaluationContext::default();
        let requested = BTreeSet::from(["core".into()]);
        let plan = create_install_plan(&manifest, &context, Some(&requested)).unwrap();
        assert_eq!(plan.components, requested);
        assert_eq!(plan.files.len(), 1);
        let default_plan = create_install_plan(&manifest, &context, None).unwrap();
        assert_eq!(default_plan.components, requested);
    }

    #[test]
    fn filtered_incompatible_optional_does_not_pull_unrequested_compatible_dependency() {
        let mut manifest = incompatible_dependency_manifest();
        manifest.components[1].condition = crate::Condition::Always(true);
        manifest.components[2].condition = crate::Condition::Always(false);
        manifest.components[2].default = true;
        manifest.actions[0].component = Some("extras".into());
        manifest.prerequisites[0].component = Some("extras".into());
        manifest.validate().unwrap();
        let context = EvaluationContext::default();
        let requested = BTreeSet::from(["core".into(), "dependent".into()]);
        let core = BTreeSet::from(["core".into()]);

        // The default selector filters incompatible roots before expansion.
        let default = create_install_plan(&manifest, &context, None).unwrap();
        assert_eq!(default.components, core);
        assert_eq!(default.files.len(), 1);
        assert!(default.actions.is_empty() && default.prerequisites.is_empty());

        // Historical receipt reconstruction must keep existing semantics.
        let historical = create_plan(&manifest, &context, Some(&requested)).unwrap();
        assert_eq!(
            historical.components,
            BTreeSet::from(["core".into(), "extras".into()])
        );
        assert_eq!(historical.files.len(), 2);
        assert_eq!(historical.actions[0].id, "dependent-action");
        assert_eq!(historical.prerequisites[0].id, "dependent-prerequisite");

        // A compatible dependency independently selected remains intentional.
        let independently_selected =
            BTreeSet::from(["core".into(), "dependent".into(), "extras".into()]);
        let independent =
            create_install_plan(&manifest, &context, Some(&independently_selected)).unwrap();
        assert_eq!(independent.components, historical.components);
        assert_eq!(independent.files.len(), 2);
        assert_eq!(independent.actions.len(), 1);
        assert_eq!(independent.prerequisites.len(), 1);

        let explicit = create_install_plan(&manifest, &context, Some(&requested)).unwrap();
        assert_eq!(explicit.components, default.components);
        assert_eq!(explicit.files.len(), 1);
        assert!(explicit.actions.is_empty() && explicit.prerequisites.is_empty());
        assert!(explicit
            .excluded
            .iter()
            .any(|item| item.id == "dependent" && item.reason == "false"));
    }

    #[test]
    fn discarded_optional_root_does_not_pull_transitive_orphans_but_shared_dependencies_remain() {
        let mut manifest = incompatible_dependency_manifest();
        manifest.components[1].condition = crate::Condition::Always(true);
        manifest.components[2].condition = crate::Condition::Always(false);
        let mut bridge = manifest.components[1].clone();
        bridge.id = "bridge".into();
        bridge.name = "Intermediate dependency".into();
        bridge.depends_on = vec!["extras".into()];
        manifest.components[2].depends_on = vec!["bridge".into()];
        manifest.components.push(bridge);
        let mut shared = manifest.components[1].clone();
        shared.id = "shared-consumer".into();
        shared.name = "Compatible consumer".into();
        shared.depends_on = vec!["extras".into()];
        manifest.components.push(shared);
        manifest.actions[0].component = Some("extras".into());
        manifest.prerequisites[0].component = Some("extras".into());
        manifest.validate().unwrap();
        let context = EvaluationContext::default();

        let discarded = BTreeSet::from(["core".into(), "dependent".into()]);
        let plan = create_install_plan(&manifest, &context, Some(&discarded)).unwrap();
        assert_eq!(plan.components, BTreeSet::from(["core".into()]));
        assert_eq!(plan.files.len(), 1);
        assert!(plan.actions.is_empty() && plan.prerequisites.is_empty());
        assert!(plan
            .excluded
            .iter()
            .any(|item| item.id == "bridge" && item.reason == "not selected"));
        assert!(plan
            .excluded
            .iter()
            .any(|item| item.id == "extras" && item.reason == "not selected"));
        assert!(plan
            .excluded
            .iter()
            .any(|item| item.id == "dependent" && item.reason == "false"));

        let selected =
            BTreeSet::from(["core".into(), "dependent".into(), "shared-consumer".into()]);
        let plan = create_install_plan(&manifest, &context, Some(&selected)).unwrap();
        assert_eq!(
            plan.components,
            BTreeSet::from(["core".into(), "extras".into(), "shared-consumer".into()])
        );
        assert_eq!(plan.files.len(), 2);
        assert_eq!(plan.actions[0].id, "dependent-action");
        assert_eq!(plan.prerequisites[0].id, "dependent-prerequisite");
        assert!(plan
            .excluded
            .iter()
            .any(|item| item.id == "bridge" && item.reason == "not selected"));

        let bridge_selected = BTreeSet::from(["core".into(), "dependent".into(), "bridge".into()]);
        let plan = create_install_plan(&manifest, &context, Some(&bridge_selected)).unwrap();
        assert_eq!(
            plan.components,
            BTreeSet::from(["core".into(), "extras".into(), "bridge".into()])
        );
        assert_eq!(plan.files.len(), 2);
        assert_eq!(plan.actions.len(), 1);
        assert_eq!(plan.prerequisites.len(), 1);
    }

    #[test]
    fn explicitly_filtered_optional_still_fails_if_needed_by_compatible_root() {
        let manifest = incompatible_dependency_manifest();
        let requested = BTreeSet::from(["core".into(), "dependent".into(), "extras".into()]);
        let error = create_install_plan(&manifest, &EvaluationContext::default(), Some(&requested))
            .unwrap_err();
        assert!(error.to_string().contains(
            "selected component 'dependent' requires incompatible component 'extras': false"
        ));
    }

    #[test]
    fn selected_declared_size_overflow_is_a_validation_error() {
        // Each number fits a TOML signed integer. Their selected sum does not
        // fit u64. This reproduces the declaration path without creating files.
        let declarations = crate::tests::MINIMAL_MANIFEST
            .replace("size = 1024", "size = 9223372036854775807")
            .replace("size = 10", "size = 9223372036854775807")
            .replace(
                "name = \"Optional extras\"",
                "name = \"Optional extras\"\nrequired = false",
            );
        let text = format!(
            "{declarations}\n[[files]]\nsource = 'boundary.txt'\ndestination = '{{app}}/boundary.txt'\ncomponent = 'core'\nsize = 1\n\n[[files]]\nsource = 'unknown.txt'\ndestination = '{{app}}/unknown.txt'\ncomponent = 'core'\n"
        );
        let mut manifest: PackageManifest = toml::from_str(&text).unwrap();
        manifest.validate().unwrap();
        let context = EvaluationContext::default();
        let both = BTreeSet::from(["core".into(), "extras".into()]);

        // Exact maximum is representable, and missing sizes still count as zero.
        let active = create_install_plan(&manifest, &context, Some(&both)).unwrap();
        let historical = create_plan(&manifest, &context, Some(&both)).unwrap();
        assert_eq!(active.estimated_bytes, u64::MAX);
        assert_eq!(historical.estimated_bytes, u64::MAX);

        manifest.files[2].size = Some(2);
        for result in [
            create_install_plan(&manifest, &context, Some(&both)),
            create_plan(&manifest, &context, Some(&both)),
        ] {
            let error = result.unwrap_err();
            assert!(matches!(error, Error::Validation(_)));
            assert!(error
                .to_string()
                .contains("The total declared size of selected files is too large."));
        }

        // The large optional file is not in a core-only plan.
        let core = BTreeSet::from(["core".into()]);
        let active = create_install_plan(&manifest, &context, Some(&core)).unwrap();
        assert_eq!(active.estimated_bytes, i64::MAX as u64 + 2);
        assert_eq!(active.files.len(), 3);
    }

    #[test]
    fn required_components_cannot_be_removed() {
        let manifest: PackageManifest = toml::from_str(crate::tests::MINIMAL_MANIFEST).unwrap();
        let empty = BTreeSet::new();
        let error =
            create_plan(&manifest, &EvaluationContext::default(), Some(&empty)).unwrap_err();
        assert!(error.to_string().contains("required component"));
    }
}
