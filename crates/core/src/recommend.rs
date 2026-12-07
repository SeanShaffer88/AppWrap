use std::collections::BTreeMap;
use std::path::Path;

use crate::condition::EvaluationContext;
use crate::manifest::PackageManifest;
use crate::{Error, Result};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ComponentRecommendation {
    pub component: String,
    pub score: f64,
    pub confidence: f64,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct RecommendationFeedback {
    pub selected: BTreeMap<String, u32>,
    pub rejected: BTreeMap<String, u32>,
}

/// A local, explainable recommender. It combines manifest metadata, dependency
/// closure, and optional on-device feedback. It performs no network requests and
/// never enables privileged components automatically.
pub fn recommend(
    manifest: &PackageManifest,
    context: &EvaluationContext,
    feedback: &RecommendationFeedback,
) -> Result<Vec<ComponentRecommendation>> {
    let mut output = Vec::new();
    for component in &manifest.components {
        if component.required || !component.condition.evaluate(context) {
            continue;
        }
        let mut score = if component.default { 0.55 } else { 0.15 };
        let mut reasons = Vec::new();
        if component.default {
            reasons.push("Enabled by the package author by default".into());
        }
        if !component.depends_on.is_empty() {
            score += 0.12;
            reasons.push(format!("Works with {}", component.depends_on.join(", ")));
        }
        for feature in &component.features {
            let normalized = feature.to_ascii_lowercase();
            if ["shell", "desktop", "shortcut", "start-menu"]
                .iter()
                .any(|keyword| normalized.contains(keyword))
            {
                score += 0.16;
                reasons.push(format!("Matches the requested {feature} experience"));
            }
            if ["runtime", "x64", "arm64", "windows"]
                .iter()
                .any(|keyword| normalized.contains(keyword))
            {
                score += 0.10;
                reasons.push(format!("Matches this system's {feature} capability"));
            }
            if ["optional", "extra", "sample", "debug"]
                .iter()
                .any(|keyword| normalized.contains(keyword))
            {
                score -= 0.18;
                reasons.push("Optional or diagnostic content".into());
            }
        }
        let selected = feedback.selected.get(&component.id).copied().unwrap_or(0) as f64;
        let rejected = feedback.rejected.get(&component.id).copied().unwrap_or(0) as f64;
        if selected + rejected > 0.0 {
            let local = (selected + 1.0) / (selected + rejected + 2.0);
            score = score * 0.7 + local * 0.3;
            reasons.push("Adjusted using local feedback from this device".into());
        }
        output.push(ComponentRecommendation {
            component: component.id.clone(),
            score: score.clamp(0.0, 1.0),
            confidence: (0.35 + reasons.len() as f64 * 0.12).min(0.95),
            reasons,
        });
    }
    output.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then(left.component.cmp(&right.component))
    });
    Ok(output)
}

pub fn load_feedback(path: impl AsRef<Path>) -> RecommendationFeedback {
    let path = path.as_ref();
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save_feedback(path: impl AsRef<Path>, feedback: &RecommendationFeedback) -> Result<()> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| Error::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    crate::journal::atomic_write_json(path, feedback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recommendations_are_explainable_and_sorted() {
        let manifest = toml::from_str(crate::tests::MINIMAL_MANIFEST).unwrap();
        let output = recommend(
            &manifest,
            &EvaluationContext::default(),
            &RecommendationFeedback::default(),
        )
        .unwrap();
        assert!(output.windows(2).all(|pair| pair[0].score >= pair[1].score));
        assert!(output.iter().all(|item| !item.reasons.is_empty()));
    }
}
