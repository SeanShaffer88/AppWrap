use std::collections::BTreeMap;

use super::{exact_version, Constraint, RecipeReview};
use crate::Architecture;
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationScope {
    Machine32BitView,
    Machine64BitView,
    CurrentUser,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationStatus {
    MatchingRegistration,
    VersionOutsideConstraint,
    ArchitectureUnverified,
    NotRegisteredInCheckedLocations,
    Indeterminate,
    UnsupportedPlatform,
}

impl RegistrationStatus {
    pub fn message(&self) -> &'static str {
        match self {
            Self::MatchingRegistration => {
                "A registration matches the requested version and architecture."
            }
            Self::VersionOutsideConstraint => "No observed registered version matches the request.",
            Self::ArchitectureUnverified => {
                "A registered version matches, but its architecture was not verified."
            }
            Self::NotRegisteredInCheckedLocations => {
                "No qualifying registration was found in the checked locations."
            }
            Self::Indeterminate => "The registry evidence was incomplete.",
            Self::UnsupportedPlatform => "Local registration checks are available on Windows only.",
        }
    }
}

pub struct RegistrationInput {
    pub scope: RegistrationScope,
    // None means the registration does not establish binary architecture.
    pub architecture: Option<Architecture>,
    pub versions: Vec<String>,
    pub complete: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RegistrationEvidence {
    scope: RegistrationScope,
    architecture: Option<Architecture>,
    versions: Vec<String>,
    complete: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetReview {
    pub status: RegistrationStatus,
    target_evaluated: bool,
    artifact_verified: bool,
    evidence: Vec<RegistrationEvidence>,
}

impl RecipeReview {
    /// Review registration evidence, not loadability, binary identity, or installation success.
    pub fn assess_registrations(
        &self,
        observations: Option<Vec<RegistrationInput>>,
    ) -> TargetReview {
        let Some(observations) = observations else {
            return TargetReview {
                status: RegistrationStatus::UnsupportedPlatform,
                target_evaluated: false,
                artifact_verified: false,
                evidence: vec![],
            };
        };
        let matches = |number| match &self.version {
            Constraint::Exact { version } => {
                exact_version(self.product, version).is_ok_and(|v| number == v)
            }
            Constraint::Range { minimum, maximum } => {
                exact_version(self.product, minimum).is_ok_and(|v| number >= v)
                    && maximum.as_deref().is_none_or(|max| {
                        exact_version(self.product, max).is_ok_and(|v| number <= v)
                    })
            }
        };
        let mut matched = false;
        let mut unknown_arch = false;
        let mut saw_version = false;
        let mut incomplete = observations.is_empty();
        let evidence = observations
            .into_iter()
            .map(|input| {
                let mut complete = input.complete;
                let mut versions = BTreeMap::new();
                for version in input.versions {
                    if self.product == super::RuntimeProduct::WebView2Evergreen
                        && (version.is_empty() || version == "0.0.0.0")
                    {
                        continue;
                    }
                    let Ok(number) = exact_version(self.product, &version) else {
                        complete = false;
                        continue;
                    };
                    versions.insert(number, version);
                    if input.architecture == Some(self.architecture) {
                        saw_version = true;
                        matched |= matches(number);
                    } else if input.architecture.is_none() {
                        saw_version = true;
                        unknown_arch |= matches(number);
                    }
                }
                if input.architecture.is_none() || input.architecture == Some(self.architecture) {
                    incomplete |= !complete;
                }
                RegistrationEvidence {
                    scope: input.scope,
                    architecture: input.architecture,
                    versions: versions.into_values().collect(),
                    complete,
                }
            })
            .collect();
        let status = if matched {
            RegistrationStatus::MatchingRegistration
        } else if unknown_arch {
            RegistrationStatus::ArchitectureUnverified
        } else if incomplete {
            RegistrationStatus::Indeterminate
        } else if saw_version {
            RegistrationStatus::VersionOutsideConstraint
        } else {
            RegistrationStatus::NotRegisteredInCheckedLocations
        };
        TargetReview {
            status,
            target_evaluated: true,
            artifact_verified: false,
            evidence,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prerequisite_recipe::validate_recipe;
    use serde_json::json;

    fn recipe(product: &str, min: &str, max: &str) -> RecipeReview {
        validate_recipe(
            &serde_json::to_vec(&json!({
                "schemaVersion":1, "recipeId":"runtime-evidence", "revision":1,
                "product":product, "architecture":"x64", "required":true,
                "version":{"kind":"range","minimum":min,"maximum":max},
                "delivery":{"kind":"detect_only"}
            }))
            .unwrap(),
        )
        .unwrap()
    }

    fn input(
        scope: RegistrationScope,
        arch: Option<Architecture>,
        versions: &[&str],
        complete: bool,
    ) -> RegistrationInput {
        RegistrationInput {
            scope,
            architecture: arch,
            versions: versions.iter().map(|s| (*s).to_owned()).collect(),
            complete,
        }
    }

    #[test]
    fn dotnet_requires_matching_architecture_and_inclusive_numeric_range() {
        use RegistrationScope::*;
        let recipe = recipe("dotnet_desktop", "8.0.2", "8.0.10");
        let registered = |arch, values: &[&str]| input(Machine32BitView, Some(arch), values, true);
        for version in ["8.0.2", "8.0.10"] {
            let report =
                recipe.assess_registrations(Some(vec![registered(Architecture::X64, &[version])]));
            assert!(matches!(
                report.status,
                RegistrationStatus::MatchingRegistration
            ));
        }
        let report = recipe.assess_registrations(Some(vec![
            registered(Architecture::X86, &["8.0.3"]),
            registered(Architecture::X64, &["8.0.1", "8.0.11"]),
        ]));
        assert!(matches!(
            report.status,
            RegistrationStatus::VersionOutsideConstraint
        ));
        let report = recipe.assess_registrations(Some(vec![
            registered(Architecture::X86, &["8.0.3"]),
            registered(Architecture::X64, &[]),
        ]));
        assert!(matches!(
            report.status,
            RegistrationStatus::NotRegisteredInCheckedLocations
        ));
        let report = recipe.assess_registrations(Some(vec![input(
            Machine64BitView,
            Some(Architecture::X64),
            &[],
            false,
        )]));
        assert!(matches!(report.status, RegistrationStatus::Indeterminate));
        assert!(matches!(
            recipe.assess_registrations(None).status,
            RegistrationStatus::UnsupportedPlatform
        ));
    }

    #[test]
    fn evergreen_ignores_empty_or_zero_and_keeps_scope_and_architecture_limit() {
        use RegistrationScope::*;
        let recipe = recipe("webview2_evergreen", "123.0.0.1", "124.0.0.1");
        let report = recipe.assess_registrations(Some(vec![
            input(Machine32BitView, None, &["0.0.0.0"], true),
            input(CurrentUser, None, &[""], true),
        ]));
        assert!(matches!(
            report.status,
            RegistrationStatus::NotRegisteredInCheckedLocations
        ));
        let report = recipe.assess_registrations(Some(vec![
            input(Machine32BitView, None, &["0.0.0.0"], true),
            input(CurrentUser, None, &["123.0.9.1"], true),
        ]));
        assert!(matches!(
            report.status,
            RegistrationStatus::ArchitectureUnverified
        ));
        assert_eq!(report.evidence[1].versions, ["123.0.9.1"]);
        let report = recipe.assess_registrations(Some(vec![input(
            CurrentUser,
            None,
            &["123.0.9.1 beta"],
            true,
        )]));
        assert!(matches!(report.status, RegistrationStatus::Indeterminate));
        assert!(report.evidence[0].versions.is_empty());
        assert!(!report.artifact_verified);
    }
}
