use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::manifest::PackageManifest;
use crate::planner::InstallPlan;
use crate::{Error, Result};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct VirtualNode {
    pub path: String,
    pub kind: VirtualNodeKind,
    pub size: u64,
    pub component: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VirtualNodeKind {
    File,
    Directory,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PreviewResult {
    pub root: String,
    pub nodes: Vec<VirtualNode>,
    pub total_bytes: u64,
    pub file_count: usize,
    pub component_count: usize,
    pub warnings: Vec<String>,
}

/// Computes a live, read-only virtual filesystem preview. It never touches the
/// requested destination and is also the basis for sandbox simulation mode.
pub fn preview(
    _manifest: &PackageManifest,
    plan: &InstallPlan,
    root: &PathBuf,
) -> Result<PreviewResult> {
    let mut nodes = Vec::new();
    let mut directories = BTreeMap::<String, bool>::new();
    let mut total_bytes = 0u64;
    for file in &plan.files {
        let relative = file
            .destination
            .replace("{app}", "")
            .replace(
                "{localappdata}",
                &crate::paths::local_app_data()?.to_string_lossy(),
            )
            .replace(
                "{programdata}",
                &crate::paths::program_data()?.to_string_lossy(),
            )
            .replace(
                "{programfiles}",
                &crate::paths::program_files()?.to_string_lossy(),
            )
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_owned();
        if relative.is_empty() {
            return Err(Error::Validation(
                "file destination resolves to the install root".into(),
            ));
        }
        let mut prefix = String::new();
        for part in relative.split('/').peekable() {
            let path = if prefix.is_empty() {
                part.to_owned()
            } else {
                format!("{prefix}/{part}")
            };
            let is_last = path == relative;
            if !is_last {
                directories.insert(path.clone(), true);
            } else {
                nodes.push(VirtualNode {
                    path: path.clone(),
                    kind: VirtualNodeKind::File,
                    size: file.size.unwrap_or(0),
                    component: file.component.clone(),
                });
                total_bytes = total_bytes.saturating_add(file.size.unwrap_or(0));
            }
            prefix = path;
        }
    }
    for path in directories.keys() {
        nodes.push(VirtualNode {
            path: path.clone(),
            kind: VirtualNodeKind::Directory,
            size: 0,
            component: None,
        });
    }
    nodes.sort_by(|left, right| left.path.cmp(&right.path));
    let mut warnings = Vec::new();
    if plan.files.iter().any(|file| file.size.is_none()) {
        warnings.push("Some file sizes are unknown until the package is compiled.".into());
    }
    Ok(PreviewResult {
        root: root.to_string_lossy().into_owned(),
        file_count: plan.files.len(),
        component_count: plan.components.len(),
        total_bytes,
        nodes,
        warnings,
    })
}
