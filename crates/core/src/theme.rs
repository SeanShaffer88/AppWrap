use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

use crate::{Error, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeTokens {
    pub surface: String,
    pub surface_raised: String,
    pub surface_sunken: String,
    pub text: String,
    pub text_muted: String,
    pub border: String,
    pub accent: String,
    pub accent_text: String,
    pub success: String,
    pub warning: String,
    pub danger: String,
}

impl ThemeTokens {
    pub fn validate(&self) -> Result<()> {
        for (name, value) in [
            ("surface", &self.surface),
            ("surface_raised", &self.surface_raised),
            ("surface_sunken", &self.surface_sunken),
            ("text", &self.text),
            ("text_muted", &self.text_muted),
            ("border", &self.border),
            ("accent", &self.accent),
            ("accent_text", &self.accent_text),
            ("success", &self.success),
            ("warning", &self.warning),
            ("danger", &self.danger),
        ] {
            validate_color(value)
                .map_err(|message| Error::Validation(format!("theme token {name}: {message}")))?;
        }
        Ok(())
    }

    pub fn css_variables(&self, mode: ThemeMode) -> String {
        let mut css = String::new();
        for (name, value) in [
            ("--surface", &self.surface),
            ("--surface-raised", &self.surface_raised),
            ("--surface-sunken", &self.surface_sunken),
            ("--text", &self.text),
            ("--text-muted", &self.text_muted),
            ("--border", &self.border),
            ("--accent", &self.accent),
            ("--accent-text", &self.accent_text),
            ("--success", &self.success),
            ("--warning", &self.warning),
            ("--danger", &self.danger),
        ] {
            css.push_str(&format!("{name}:{value};"));
        }
        css.push_str(&format!("color-scheme:{};", mode.label()));
        css
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "light dark",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeDefinition {
    pub name: String,
    pub mode: ThemeMode,
    pub tokens: ThemeTokens,
}

#[derive(Debug, Clone)]
pub struct ThemeCatalog {
    themes: BTreeMap<String, ThemeDefinition>,
    default: String,
}

impl Default for ThemeCatalog {
    fn default() -> Self {
        Self::new()
    }
}

impl ThemeCatalog {
    pub fn new() -> Self {
        let mut themes = BTreeMap::new();
        themes.insert(
            "nord".into(),
            ThemeDefinition {
                name: "Nord".into(),
                mode: ThemeMode::Dark,
                tokens: ThemeTokens {
                    surface: "#2e3440".into(),
                    surface_raised: "#3b4252".into(),
                    surface_sunken: "#272c36".into(),
                    text: "#eceff4".into(),
                    text_muted: "#d8dee9".into(),
                    border: "#4c566a".into(),
                    accent: "#88c0d0".into(),
                    accent_text: "#2e3440".into(),
                    success: "#a3be8c".into(),
                    warning: "#ebcb8b".into(),
                    danger: "#bf616a".into(),
                },
            },
        );
        themes.insert(
            "dracula".into(),
            ThemeDefinition {
                name: "Dracula".into(),
                mode: ThemeMode::Dark,
                tokens: ThemeTokens {
                    surface: "#282a36".into(),
                    surface_raised: "#343746".into(),
                    surface_sunken: "#21222c".into(),
                    text: "#f8f8f2".into(),
                    text_muted: "#c6c6d6".into(),
                    border: "#6272a4".into(),
                    accent: "#bd93f9".into(),
                    accent_text: "#282a36".into(),
                    success: "#50fa7b".into(),
                    warning: "#f1fa8c".into(),
                    danger: "#ff5555".into(),
                },
            },
        );
        themes.insert(
            "catppuccin".into(),
            ThemeDefinition {
                name: "Catppuccin".into(),
                mode: ThemeMode::Dark,
                tokens: ThemeTokens {
                    surface: "#1e1e2e".into(),
                    surface_raised: "#313244".into(),
                    surface_sunken: "#181825".into(),
                    text: "#cdd6f4".into(),
                    text_muted: "#bac2de".into(),
                    border: "#585b70".into(),
                    accent: "#cba6f7".into(),
                    accent_text: "#1e1e2e".into(),
                    success: "#a6e3a1".into(),
                    warning: "#f9e2af".into(),
                    danger: "#f38ba8".into(),
                },
            },
        );
        themes.insert(
            "light".into(),
            ThemeDefinition {
                name: "Light".into(),
                mode: ThemeMode::Light,
                tokens: ThemeTokens {
                    surface: "#f7f8fa".into(),
                    surface_raised: "#ffffff".into(),
                    surface_sunken: "#eef0f4".into(),
                    text: "#1f2937".into(),
                    text_muted: "#4b5563".into(),
                    border: "#cbd5e1".into(),
                    accent: "#2563eb".into(),
                    accent_text: "#ffffff".into(),
                    success: "#15803d".into(),
                    warning: "#a16207".into(),
                    danger: "#b91c1c".into(),
                },
            },
        );
        Self {
            themes,
            default: "nord".into(),
        }
    }

    pub fn names(&self) -> Vec<String> {
        self.themes.keys().cloned().collect()
    }

    pub fn default_name(&self) -> &str {
        &self.default
    }

    pub fn get(&self, name: &str) -> Option<&ThemeDefinition> {
        self.themes.get(&name.to_ascii_lowercase())
    }

    pub fn register_custom(&mut self, json: &str) -> Result<()> {
        let value: Value = serde_json::from_str(json)?;
        let name = value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("custom")
            .to_ascii_lowercase();
        let definition: ThemeDefinition = serde_json::from_value(value)?;
        definition.tokens.validate()?;
        self.themes.insert(name, definition);
        Ok(())
    }

    pub fn custom_tokens(&self) -> BTreeMap<String, String> {
        self.themes
            .iter()
            .map(|(key, theme)| (key.clone(), theme.tokens.css_variables(theme.mode)))
            .collect()
    }
}

fn validate_color(value: &str) -> std::result::Result<(), String> {
    let value = value.trim();
    let valid_hex = value.starts_with('#')
        && value.len().is_one_of(&[4, 5, 7, 9])
        && value[1..].bytes().all(|b| b.is_ascii_hexdigit());
    let valid_function = ["rgb(", "rgba(", "hsl(", "hsla(", "var("]
        .iter()
        .any(|prefix| value.starts_with(prefix));
    if valid_hex || valid_function {
        Ok(())
    } else {
        Err("expected a hex, rgb(a), hsl(a), or CSS variable color".into())
    }
}

trait OneOf {
    fn is_one_of(&self, values: &[usize]) -> bool;
}

impl OneOf for usize {
    fn is_one_of(&self, values: &[usize]) -> bool {
        values.contains(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nord_is_default_and_custom_validates() {
        let mut catalog = ThemeCatalog::new();
        assert!(catalog.get("nord").is_some());
        assert!(catalog.get("missing").is_none());
        let mut custom = catalog.get("nord").unwrap().clone();
        custom.name = "custom".into();
        custom.tokens.accent = "not-a-color".into();
        assert!(catalog
            .register_custom(&serde_json::to_string(&custom).unwrap())
            .is_err());
    }
}
