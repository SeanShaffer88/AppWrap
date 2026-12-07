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
