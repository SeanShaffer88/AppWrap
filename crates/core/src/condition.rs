use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::{Error, Result, Version};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Architecture {
    X86,
    X64,
    Arm64,
    Any,
}

impl Architecture {
    pub fn current() -> Self {
        match std::env::consts::ARCH {
            "x86_64" => Self::X64,
            "x86" => Self::X86,
            "aarch64" => Self::Arm64,
            _ => Self::Any,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::X86 => "x86",
            Self::X64 => "x64",
            Self::Arm64 => "arm64",
            Self::Any => "any",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Condition {
    Always(bool),
    /// Compact expression, for example `os >= 10.0.22631 and arch == x64`.
    Expression(String),
    /// Structured form for generated manifests and UI editing.
    All(Vec<Condition>),
    Any(Vec<Condition>),
    Not(Box<Condition>),
    OsVersion(VersionComparison),
    Arch(Architecture),
    Component(String),
    Feature(String),
    Registry {
        hive: RegistryHive,
        path: String,
        name: String,
        value: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionComparison {
    #[serde(rename = ">=")]
    AtLeast,
    #[serde(rename = ">")]
    Greater,
    #[serde(rename = "<=")]
    AtMost,
    #[serde(rename = "<")]
    Less,
    #[serde(rename = "==")]
    Equal,
    #[serde(rename = "!=")]
    NotEqual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistryHive {
    Hkcu,
    Hklm,
}

#[derive(Debug, Clone)]
pub struct EvaluationContext {
    pub os_version: Version,
    pub architecture: Architecture,
    pub components: BTreeMap<String, bool>,
    pub features: BTreeMap<String, bool>,
    pub per_machine: bool,
    pub elevated: bool,
    pub registry: BTreeMap<String, String>,
}

impl Default for EvaluationContext {
    fn default() -> Self {
        Self {
            os_version: Version::parse("10.0.22631").unwrap(),
            architecture: Architecture::current(),
            components: BTreeMap::new(),
            features: BTreeMap::new(),
            per_machine: false,
            elevated: false,
            registry: BTreeMap::new(),
        }
    }
}

impl Condition {
    pub fn evaluate(&self, context: &EvaluationContext) -> bool {
        match self {
            Self::Always(value) => *value,
            Self::Expression(expression) => {
                evaluate_expression(expression, context).unwrap_or(false)
            }
            Self::All(items) => items.iter().all(|item| item.evaluate(context)),
            Self::Any(items) => items.iter().any(|item| item.evaluate(context)),
            Self::Not(item) => !item.evaluate(context),
            Self::OsVersion(comparison) => match comparison {
                VersionComparison::AtLeast => context.os_version >= Version::parse("10.0").unwrap(),
                VersionComparison::Greater => context.os_version > Version::parse("10.0").unwrap(),
                VersionComparison::AtMost => context.os_version <= Version::parse("10.0").unwrap(),
                VersionComparison::Less => context.os_version < Version::parse("10.0").unwrap(),
                VersionComparison::Equal => context.os_version == Version::parse("10.0").unwrap(),
                VersionComparison::NotEqual => {
                    context.os_version != Version::parse("10.0").unwrap()
                }
            },
            Self::Arch(architecture) => {
                *architecture == Architecture::Any || context.architecture == *architecture
            }
            Self::Component(id) => context.components.get(id).copied().unwrap_or(false),
            Self::Feature(feature) => context.features.get(feature).copied().unwrap_or(false),
            Self::Registry {
                hive,
                path,
                name,
                value,
            } => context
                .registry
                .get(&format!("{}:{}\\{}:{}", hive.label(), path, name, value))
                .map(|actual| actual.eq_ignore_ascii_case(value))
                .unwrap_or(false),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Always(value) => value.to_string(),
            Self::Expression(value) => value.clone(),
            Self::All(items) => items
                .iter()
                .map(Self::describe)
                .collect::<Vec<_>>()
                .join(" and "),
            Self::Any(items) => format!(
                "({})",
                items
                    .iter()
                    .map(Self::describe)
                    .collect::<Vec<_>>()
                    .join(" or ")
            ),
            Self::Not(item) => format!("not ({})", item.describe()),
            Self::OsVersion(comparison) => format!("os {}", comparison.label()),
            Self::Arch(arch) => format!("arch == {}", arch.label()),
            Self::Component(id) => format!("component '{id}' selected"),
            Self::Feature(id) => format!("feature '{id}' enabled"),
            Self::Registry { path, name, .. } => format!("registry {path}\\{name} matches"),
        }
    }
}

impl RegistryHive {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hkcu => "HKCU",
            Self::Hklm => "HKLM",
        }
    }
}

impl VersionComparison {
    pub fn label(self) -> &'static str {
        match self {
            Self::AtLeast => ">=",
            Self::Greater => ">",
            Self::AtMost => "<=",
            Self::Less => "<",
            Self::Equal => "==",
            Self::NotEqual => "!=",
        }
    }
}

fn evaluate_expression(expression: &str, context: &EvaluationContext) -> Result<bool> {
    let normalized = expression.trim().to_ascii_lowercase();
    for operator in [" and ", " && "] {
        if let Some((left, right)) = normalized.split_once(operator) {
            return Ok(evaluate_expression(left, context)? && evaluate_expression(right, context)?);
        }
    }
    for operator in [" or ", " || "] {
        if let Some((left, right)) = normalized.split_once(operator) {
            return Ok(evaluate_expression(left, context)? || evaluate_expression(right, context)?);
        }
    }
    let value = normalized.trim_matches(|c| c == '(' || c == ')');
    if value == "true" {
        return Ok(true);
    }
    if value == "false" {
        return Ok(false);
    }
    if value == "per-machine" || value == "per_machine" {
        return Ok(context.per_machine);
    }
    if value == "elevated" {
        return Ok(context.elevated);
    }
    if let Some(arch) = value.strip_prefix("arch") {
        let arch = arch.trim().trim_start_matches(['=', '!']).trim();
        let matches = Architecture::parse(arch)? == context.architecture;
        return Ok(if value.contains("!=") {
            !matches
        } else {
            matches
        });
    }
    if let Some(os) = value.strip_prefix("os") {
        for operator in [">=", "<=", "==", "!=", ">", "<"] {
            if let Some(version) = os.trim().strip_prefix(operator) {
                let version = Version::parse(version.trim())?;
                return Ok(match operator {
                    ">=" => context.os_version >= version,
                    "<=" => context.os_version <= version,
                    ">" => context.os_version > version,
                    "<" => context.os_version < version,
                    "==" => context.os_version == version,
                    "!=" => context.os_version != version,
                    _ => unreachable!(),
                });
            }
        }
    }
    if let Some(component) = value.strip_prefix("component:") {
        return Ok(context
            .components
            .get(component.trim())
            .copied()
            .unwrap_or(false));
    }
    if let Some(feature) = value.strip_prefix("feature:") {
        return Ok(context
            .features
            .get(feature.trim())
            .copied()
            .unwrap_or(false));
    }
    Err(Error::message(format!(
        "unsupported condition expression '{expression}'"
    )))
}

impl Architecture {
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "x86" | "i686" => Ok(Self::X86),
            "x64" | "amd64" => Ok(Self::X64),
            "arm64" | "aarch64" => Ok(Self::Arm64),
            "any" => Ok(Self::Any),
            _ => Err(Error::message(format!("unknown architecture '{value}'"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_compact_conditions() {
        let context = EvaluationContext {
            architecture: Architecture::X64,
            per_machine: true,
            elevated: true,
            ..EvaluationContext::default()
        };
        assert!(
            Condition::Expression("os >= 10 and arch == x64 and elevated".into())
                .evaluate(&context)
        );
        assert!(!Condition::Expression("arch == x86".into()).evaluate(&context));
        assert!(Condition::All(vec![
            Condition::Arch(Architecture::X64),
            Condition::Not(Box::new(Condition::Arch(Architecture::X86))),
        ])
        .evaluate(&context));
    }
}
