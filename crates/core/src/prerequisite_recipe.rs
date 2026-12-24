//! Versioned, declaration-only prerequisite recipes. This module cannot probe
//! the host, resolve artifact paths, verify a publisher, or run an installer.

use serde::{Deserialize, Serialize};

use crate::{Architecture, Error, Result};

pub const MAX_RECIPE_BYTES: usize = 16 * 1024;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Recipe {
    schema_version: u32,
    recipe_id: String,
    revision: u32,
    product: RuntimeProduct,
    architecture: Architecture,
    required: bool,
    version: Constraint,
    delivery: Delivery,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeProduct {
    #[serde(rename = "dotnet_runtime")]
    DotNetRuntime,
    #[serde(rename = "dotnet_desktop")]
    DotNetDesktop,
    #[serde(rename = "webview2_evergreen")]
    WebView2Evergreen,
}

impl RuntimeProduct {
    fn field_count(self) -> usize {
        match self {
            Self::DotNetRuntime | Self::DotNetDesktop => 3,
            Self::WebView2Evergreen => 4,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Constraint {
    Exact {
        version: String,
    },
    Range {
        minimum: String,
        maximum: Option<String>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Delivery {
    DetectOnly,
    OfflineBundle {
        file: String,
        sha256: String,
        publisher: Publisher,
    },
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Publisher {
    MicrosoftCorporation,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum DeliveryReview {
    DetectOnly,
    OfflineBundle { publisher: Publisher },
}

/// The report intentionally omits the authored bundle path and hash. Its
/// status concerns the recipe declaration, never the bytes or target machine.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeReview {
    schema_version: u32,
    recipe_id: String,
    revision: u32,
    product: RuntimeProduct,
    architecture: Architecture,
    required: bool,
    version: Constraint,
    delivery: DeliveryReview,
    declaration_valid: bool,
    artifact_verified: bool,
    target_evaluated: bool,
}

#[path = "prerequisite_registration.rs"]
pub mod registration;

impl RecipeReview {
    pub fn product(&self) -> RuntimeProduct {
        self.product
    }
    pub fn architecture(&self) -> Architecture {
        self.architecture
    }
}

fn invalid(message: &'static str) -> Error {
    Error::Validation(message.into())
}

/// Validated recipe fields for a separate, explicit bundle inspection.
pub struct BundleDeclaration {
    pub relative_file: String,
    pub sha256: String,
    pub publisher: Publisher,
}

pub fn validate_recipe(bytes: &[u8]) -> Result<RecipeReview> {
    decode_recipe(bytes).map(|(review, _)| review)
}

pub fn decode_recipe(bytes: &[u8]) -> Result<(RecipeReview, Option<BundleDeclaration>)> {
    if bytes.len() > MAX_RECIPE_BYTES {
        return Err(invalid("Prerequisite recipes must not exceed 16 KiB."));
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let recipe: Recipe = serde_json::from_slice(bytes)
        .map_err(|_| invalid("Expected a supported prerequisite recipe JSON object."))?;
    if recipe.schema_version != 1 || recipe.revision == 0 {
        return Err(invalid(
            "Use recipe schema version 1 and a positive revision.",
        ));
    }
    if !valid_id(&recipe.recipe_id) {
        return Err(invalid(
            "Recipe IDs must use lowercase ASCII letters, digits and internal hyphens.",
        ));
    }
    if recipe.architecture == Architecture::Any {
        return Err(invalid(
            "Choose the runtime architecture: x86, x64, or arm64.",
        ));
    }
    match &recipe.version {
        Constraint::Exact { version } => {
            exact_version(recipe.product, version)?;
        }
        Constraint::Range { minimum, maximum } => {
            let lower = exact_version(recipe.product, minimum)?;
            if let Some(maximum) = maximum {
                if exact_version(recipe.product, maximum)? < lower {
                    return Err(invalid(
                        "The maximum runtime version must not precede the minimum.",
                    ));
                }
            }
        }
    }
    let (delivery, bundle) = match recipe.delivery {
        Delivery::DetectOnly => (DeliveryReview::DetectOnly, None),
        Delivery::OfflineBundle {
            file,
            sha256,
            publisher,
        } => {
            if !valid_bundle_path(&file) {
                return Err(invalid(
                    "Use a plain package-relative .exe or .msi path with forward slashes.",
                ));
            }
            if sha256.len() != 64
                || !sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                || sha256.bytes().all(|byte| byte == b'0')
            {
                return Err(invalid(
                    "Provide a nonzero lowercase SHA-256 pin for the offline bundle.",
                ));
            }
            (
                DeliveryReview::OfflineBundle { publisher },
                Some(BundleDeclaration {
                    relative_file: file,
                    sha256,
                    publisher,
                }),
            )
        }
    };
    Ok((
        RecipeReview {
            schema_version: recipe.schema_version,
            recipe_id: recipe.recipe_id,
            revision: recipe.revision,
            product: recipe.product,
            architecture: recipe.architecture,
            required: recipe.required,
            version: recipe.version,
            delivery,
            declaration_valid: true,
            artifact_verified: false,
            target_evaluated: false,
        },
        bundle,
    ))
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.as_bytes()[0].is_ascii_lowercase()
        && id.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

fn exact_version(product: RuntimeProduct, text: &str) -> Result<[u32; 4]> {
    let bad =
        || invalid("Use a stable numeric version: three fields for .NET and four for WebView2.");
    let mut fields = text.split('.');
    let mut numbers = [0; 4];
    for value in &mut numbers[..product.field_count()] {
        let field = fields.next().ok_or_else(bad)?;
        if field.is_empty()
            || field.len() > 10
            || (field.len() > 1 && field.starts_with('0'))
            || !field.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(bad());
        }
        *value = field.parse::<u32>().map_err(|_| bad())?;
    }
    if fields.next().is_some() || numbers[0] == 0 {
        return Err(bad());
    }
    Ok(numbers)
}

fn valid_bundle_path(path: &str) -> bool {
    if path.len() > 240 || !(path.ends_with(".exe") || path.ends_with(".msi")) {
        return false;
    }
    let parts = path.split('/');
    parts.clone().count() <= 8
        && parts.into_iter().all(|part| {
            if part.is_empty()
                || part.len() > 64
                || part.starts_with('.')
                || part.ends_with('.')
                || !part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            {
                return false;
            }
            let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
            !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                && !(stem.len() == 4
                    && (stem.starts_with("COM") || stem.starts_with("LPT"))
                    && stem.as_bytes()[3].is_ascii_digit())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn dotnet() -> Value {
        json!({
            "schemaVersion": 1, "recipeId": "dotnet-desktop", "revision": 1,
            "product": "dotnet_desktop", "architecture": "x64", "required": true,
            "version": {"kind": "range", "minimum": "8.0.2", "maximum": "8.0.10"},
            "delivery": {"kind": "detect_only"}
        })
    }

    fn checked(value: &Value) -> Result<RecipeReview> {
        validate_recipe(&serde_json::to_vec(value).unwrap())
    }

    #[test]
    fn reviews_numeric_ranges_and_distinguishes_webview2_declaration_from_verification() {
        let approved = checked(&dotnet()).unwrap();
        assert_eq!(approved.product, RuntimeProduct::DotNetDesktop);
        assert!(!approved.target_evaluated);
        let mut recipe = dotnet();
        recipe["recipeId"] = json!("webview2-evergreen");
        recipe["product"] = json!("webview2_evergreen");
        recipe["version"] = json!({"kind":"exact", "version":"123.0.2400.1"});
        recipe["delivery"] = json!({
            "kind":"offline_bundle", "file":"local/private-setup.exe",
            "sha256":"ab".repeat(32), "publisher":"microsoft_corporation"
        });
        let review = serde_json::to_value(checked(&recipe).unwrap()).unwrap();
        assert_eq!(review["declarationValid"], true);
        assert_eq!(review["artifactVerified"], false);
        assert_eq!(review["targetEvaluated"], false);
        assert_eq!(review["delivery"]["kind"], "offline_bundle");
        assert!(!review.to_string().contains("private-setup"));
        assert!(!review.to_string().contains(&"ab".repeat(32)));
    }

    #[test]
    fn refuses_ambiguous_or_unsupported_versions_and_explicit_elevation_scripts() {
        let mut recipe = dotnet();
        for version in [
            "8.0",
            "08.0.3",
            "8.0.0.1",
            "8.0.0-preview",
            "8.0.4294967296",
        ] {
            recipe["version"] = json!({"kind":"exact", "version":version});
            assert!(checked(&recipe).is_err(), "{version}");
        }
        recipe["version"] = json!({"kind":"range", "minimum":"8.0.10", "maximum":"8.0.2"});
        assert!(checked(&recipe).is_err());
        for (key, value) in [
            ("schemaVersion", json!(2)),
            ("revision", json!(0)),
            ("architecture", json!("any")),
            ("arguments", json!(["-some-secret"])),
            ("recipeId", json!("trailing-")),
        ] {
            let mut invalid = dotnet();
            invalid[key] = value;
            assert!(!checked(&invalid)
                .unwrap_err()
                .to_string()
                .contains("some-secret"));
        }
        assert!(validate_recipe(&vec![b' '; MAX_RECIPE_BYTES + 1]).is_err());
        // Typed deserialization rejects duplicate keys instead of silently
        // choosing one declaration of a security-relevant field.
        let duplicate = format!("{{\"architecture\":\"x86\",{}", &dotnet().to_string()[1..]);
        assert!(validate_recipe(duplicate.as_bytes()).is_err());
    }

    #[test]
    fn rejects_paths_and_pins_that_cannot_describe_an_owned_offline_artifact() {
        let mut recipe = dotnet();
        for file in [
            "../Setup.exe",
            "C:/Setup.exe",
            "tools\\Setup.exe",
            "https://example.com/Setup.exe",
            "prereq/CON.exe",
            "prereq/LPT1.msi",
            "prereq//Setup.exe",
            "Setup.exe:payload",
            "payload.zip",
        ] {
            recipe["delivery"] = json!({
                "kind":"offline_bundle", "file":file, "sha256":"ab".repeat(32),
                "publisher":"microsoft_corporation"
            });
            assert!(checked(&recipe).is_err(), "{file}");
        }
        for pin in ["00".repeat(32), "AB".repeat(32), "a".repeat(63)] {
            recipe["delivery"] = json!({
                "kind":"offline_bundle", "file":"deps/Setup.exe", "sha256":pin,
                "publisher":"microsoft_corporation"
            });
            assert!(checked(&recipe).is_err());
        }
    }
}
