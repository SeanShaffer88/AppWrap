use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::{Error, Result};

pub const SUPPORTED_LOCALES: &[&str] = &[
    "en-US", "de-DE", "es-ES", "fr-FR", "ja-JP", "pt-BR", "zh-CN",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Catalog(pub BTreeMap<String, String>);

#[derive(Debug, Clone)]
pub struct I18n {
    fallback: Catalog,
    catalogs: BTreeMap<String, Catalog>,
}

impl Default for I18n {
    fn default() -> Self {
        let fallback = Catalog(default_english());
        let mut catalogs = BTreeMap::new();
        catalogs.insert("en-US".into(), fallback.clone());
        Self { fallback, catalogs }
    }
}

impl I18n {
    pub fn with_locale(locale: &str) -> Self {
        let mut i18n = Self::default();
        i18n.set_locale(locale);
        i18n
    }

    pub fn set_locale(&mut self, locale: &str) {
        if let Some(catalog) = self.catalogs.get(locale) {
            self.fallback = catalog.clone();
        }
    }

    pub fn register(&mut self, locale: &str, catalog: Catalog) {
        self.catalogs.insert(locale.into(), catalog);
    }

    pub fn t(&self, key: &str) -> String {
        self.fallback
            .0
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_owned())
    }

    pub fn format(&self, key: &str, values: &[(&str, &str)]) -> String {
        let mut text = self.t(key);
        for (name, value) in values {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }
}

fn default_english() -> BTreeMap<String, String> {
    [
        ("app.title", "AppWrap"),
        ("common.next", "Next"),
        ("common.back", "Back"),
        ("common.cancel", "Cancel"),
        ("common.install", "Install"),
        ("common.finish", "Finish"),
        ("common.browse", "Browse"),
        ("common.close", "Close"),
        ("installer.welcome", "Welcome to the {name} setup"),
        ("installer.license", "License agreement"),
        ("installer.accept", "I accept the license agreement"),
        ("installer.components", "Choose components"),
        ("installer.path", "Installation folder"),
        ("installer.scope", "Installation scope"),
        ("installer.scope.user", "Install for the current user"),
        (
            "installer.scope.machine",
            "Install for all users (administrator required)",
        ),
        ("installer.shortcuts", "Shortcuts"),
        ("installer.prerequisites", "Checking prerequisites"),
        ("installer.ready", "Ready to install"),
        ("installer.installing", "Installing {name}"),
        ("installer.extracting", "Extracting files"),
        ("installer.configuring", "Configuring Windows integration"),
        ("installer.finished", "Installation complete"),
        ("installer.launch", "Launch {name}"),
        ("installer.rollback", "Roll back to the previous version"),
        (
            "installer.resume",
            "An interrupted installation was found. Resume it?",
        ),
        (
            "installer.simulate",
            "Simulate installation without changing Windows",
        ),
        ("installer.verbose", "Verbose logging"),
        ("update.available", "Version {version} is available locally"),
        ("update.none", "You are using the latest local version"),
        ("health.good", "Healthy"),
        ("health.warning", "Warning"),
        ("health.error", "Error"),
        ("compiler.title", "AppWrap Studio"),
        ("compiler.manifest", "Package definition"),
        ("compiler.build", "Build installer"),
        ("compiler.preview", "Live preview"),
        ("compiler.theme", "Appearance"),
        ("compiler.plugins", "Plugins"),
        ("compiler.validate", "Validate"),
        ("compiler.output", "Output installer"),
    ]
    .into_iter()
    .map(|(key, value)| (key.into(), value.into()))
    .collect()
}

pub fn parse_catalog(text: &str) -> Result<Catalog> {
    serde_json::from_str(text).map_err(Error::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_and_interpolates() {
        let i18n = I18n::default();
        assert_eq!(
            i18n.format("installer.welcome", &[("name", "Demo")]),
            "Welcome to the Demo setup"
        );
    }
}
