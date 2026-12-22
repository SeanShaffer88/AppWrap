pub mod archive;
pub mod condition;
pub mod crypto;
pub mod delta;
pub mod error;
pub mod health;
pub mod i18n;
pub mod integrity;
pub mod journal;
pub mod logging;
pub mod manifest;
pub mod paths;
pub mod planner;
pub mod plugin;
pub mod portability_analysis;
pub mod prerequisite_recipe;
pub mod preview;
pub mod profiler;
pub mod recommend;
#[cfg(any(test, feature = "retained-removal-pilot-tests"))]
#[doc(hidden)]
pub mod retained_removal_record;
pub mod studio_project;
pub mod telemetry;
pub mod theme;
pub mod update;
pub mod version;

pub use condition::{Architecture, Condition, EvaluationContext};
pub use error::{Error, Result};
pub use manifest::{ManifestFormat, PackageManifest};
pub use version::Version;

#[cfg(test)]
pub mod tests {
    pub const MINIMAL_MANIFEST: &str = r#"
schema_version = 1

[package]
id = "sample"
name = "Sample App"
version = "1.0.0"
publisher = "AppWrap Tests"

[package.license]
name = "MIT"
require_acceptance = false

[[components]]
id = "core"
name = "Core application"
required = true
default = true
features = ["desktop", "shortcuts"]

[[components]]
id = "extras"
name = "Optional extras"
default = false
features = ["samples", "optional"]

[[files]]
source = "App.exe"
destination = "{app}/App.exe"
component = "core"
size = 1024

[[files]]
source = "extras.txt"
destination = "{app}/extras.txt"
component = "extras"
size = 10
"#;
}
