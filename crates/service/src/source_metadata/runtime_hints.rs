//! Candidate-local dependency evidence. These are declarations/clues, not
//! runtime requirements, target readiness, or authorization to install anything.

use super::{open_ordinary, ordinary_name};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::io::Read;
use std::path::Path;

const MAX_CONFIG_BYTES: u64 = 64 * 1024;
const MAX_FRAMEWORKS: usize = 8;

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeHints {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dot_net: Option<DotNetHint>,
    /// Only an ordinary file with this name beside this candidate was observed.
    pub adjacent_webview2_loader: bool,
    #[serde(skip_serializing_if = "RuntimeImports::is_empty")]
    pub imports: RuntimeImports,
}

impl RuntimeHints {
    pub(super) fn is_empty(&self) -> bool {
        self.dot_net.is_none() && !self.adjacent_webview2_loader && self.imports.is_empty()
    }
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeImports {
    #[serde(skip_serializing_if = "ImportHints::is_empty")]
    pub load_time: ImportHints,
    #[serde(skip_serializing_if = "ImportHints::is_empty")]
    pub delay_load: ImportHints,
}

impl RuntimeImports {
    fn is_empty(&self) -> bool {
        self.load_time.is_empty() && self.delay_load.is_empty()
    }
}

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImportHints {
    pub webview2: bool,
    pub visual_cpp: bool,
}

impl ImportHints {
    fn is_empty(&self) -> bool {
        !self.webview2 && !self.visual_cpp
    }
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DotNetHint {
    SharedFrameworks {
        frameworks: Vec<Framework>,
        #[serde(rename = "rollForward", skip_serializing_if = "Option::is_none")]
        roll_forward: Option<RollForward>,
    },
    IncludedFrameworks,
    Unclassified,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Framework {
    name: FrameworkName,
    version: String,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
enum FrameworkName {
    #[serde(rename = "Microsoft.NETCore.App")]
    NetCore,
    #[serde(rename = "Microsoft.WindowsDesktop.App")]
    WindowsDesktop,
    #[serde(rename = "Microsoft.AspNetCore.App")]
    AspNetCore,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum RollForward {
    Disable,
    LatestPatch,
    Minor,
    LatestMinor,
    Major,
    LatestMajor,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    runtime_options: RuntimeOptions,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeOptions {
    framework: Option<Framework>,
    frameworks: Option<Vec<Framework>>,
    included_frameworks: Option<Vec<Framework>>,
    roll_forward: Option<RollForward>,
}

fn valid_framework(framework: &Framework) -> bool {
    let v = &framework.version;
    if v.len() > 64
        || !v
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
    {
        return false;
    }
    let valid_suffix = |suffix: &str| {
        suffix.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    };
    appwrap_core::version::Version::parse(v).is_ok_and(|version| {
        version.numbers.len() == 3
            && version.prerelease.as_deref().is_none_or(valid_suffix)
            && version.build.as_deref().is_none_or(valid_suffix)
    })
}

fn dot_net_config(bytes: &[u8]) -> DotNetHint {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let Ok(Config {
        runtime_options: opts,
    }) = serde_json::from_slice(bytes)
    else {
        return DotNetHint::Unclassified;
    };
    if let Some(included) = opts.included_frameworks {
        return if opts.framework.is_none()
            && opts.frameworks.is_none()
            && (1..=MAX_FRAMEWORKS).contains(&included.len())
            && included.iter().all(valid_framework)
        {
            DotNetHint::IncludedFrameworks
        } else {
            DotNetHint::Unclassified
        };
    }
    let frameworks = match (opts.framework, opts.frameworks) {
        (Some(single), None) => vec![single],
        (None, Some(group)) => group,
        _ => return DotNetHint::Unclassified,
    };
    if !(1..=MAX_FRAMEWORKS).contains(&frameworks.len())
        || !frameworks.iter().all(valid_framework)
        || frameworks
            .iter()
            .enumerate()
            .any(|(i, item)| frameworks[..i].iter().any(|prior| prior.name == item.name))
    {
        return DotNetHint::Unclassified;
    }
    DotNetHint::SharedFrameworks {
        frameworks,
        roll_forward: opts.roll_forward,
    }
}

/// Called under the retained directory chain of the guarded metadata scanner.
/// Never look in other folders, follow a link, or run the candidate or loader.
pub(super) fn inspect_adjacent(executable: &Path, imports: RuntimeImports) -> RuntimeHints {
    let Some((directory, stem)) = executable
        .parent()
        .zip(executable.file_stem().and_then(OsStr::to_str))
    else {
        return RuntimeHints {
            imports,
            ..RuntimeHints::default()
        };
    };
    let name = format!("{stem}.runtimeconfig.json");
    let dot_net = ordinary_name(OsStr::new(&name))
        .then(|| open_ordinary(&directory.join(name), false).ok())
        .flatten()
        .map(|file| {
            let mut bytes = Vec::new();
            if file
                .take(MAX_CONFIG_BYTES + 1)
                .read_to_end(&mut bytes)
                .is_err()
                || bytes.len() as u64 > MAX_CONFIG_BYTES
            {
                DotNetHint::Unclassified
            } else {
                dot_net_config(&bytes)
            }
        });
    RuntimeHints {
        imports,
        dot_net,
        adjacent_webview2_loader: open_ordinary(&directory.join("WebView2Loader.dll"), false)
            .is_ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const SHARED: &[u8] = br#"{"runtimeOptions":{"framework":{"name":"Microsoft.WindowsDesktop.App","version":"8.0.0"},"rollForward":"Minor"}}"#;
    const INCLUDED: &[u8] = br#"{"runtimeOptions":{"includedFrameworks":[{"name":"Microsoft.NETCore.App","version":"8.0.2"}]}}"#;

    #[test]
    fn distinguishes_shared_included_and_ambiguous_declarations() {
        let shared = dot_net_config(SHARED);
        let serialized = serde_json::to_value(shared).unwrap();
        assert_eq!(serialized["kind"], "shared_frameworks");
        assert_eq!(serialized["rollForward"], "Minor");
        assert_eq!(
            serialized["frameworks"][0]["name"],
            "Microsoft.WindowsDesktop.App"
        );
        assert_eq!(serialized["frameworks"][0]["version"], "8.0.0");
        assert!(matches!(dot_net_config(br#"{"runtimeOptions":{"framework":{"name":"Microsoft.NETCore.App","version":"8.0.0-preview.1+build.2"}}}"#), DotNetHint::SharedFrameworks { .. }));
        let mut with_bom = b"\xef\xbb\xbf".to_vec();
        with_bom.extend(INCLUDED);
        assert_eq!(dot_net_config(&with_bom), DotNetHint::IncludedFrameworks);
        for malformed in [
            br#"{"runtimeOptions":{"framework":{"name":"Microsoft.NETCore.App","version":"8.0.0"},"frameworks":[]}}"#.as_slice(),
            br#"{"runtimeOptions":{"includedFrameworks":[]}}"#,
            br#"{"runtimeOptions":{"framework":{"name":"Microsoft.NETCore.App","version":"8.0.0"},"includedFrameworks":[]}}"#,
            br#"{"runtimeOptions":{"framework":{"name":"Microsoft.NETCore.App","version":"8.0.0+payload<unsafe>"}}}"#,
            br#"{"runtimeOptions":{"framework":{"name":"Microsoft.NETCore.App","version":"8.0.0+"}}}"#,
            br#"{"runtimeOptions":{"framework":{"name":"Microsoft.NETCore.App","version":"8.0.0+a+b"}}}"#,
            br#"{"runtimeOptions":{"framework":{"name":"Microsoft.NETCore.App","version":"8.0.0-foo..bar"}}}"#,
            br#"{"runtimeOptions":{"framework":{"name":"unrelated","version":"8.0.0"}}}"#,
            br#"{"runtimeOptions":{"framework":{"name":"Microsoft.NETCore.App","version":"8.0.0"},"rollForward":"bad"}}"#,
            br#"{"runtimeOptions":{"framework":{"name":"Microsoft.NETCore.App","version":"8.0.0"},"framework":{"name":"Microsoft.NETCore.App","version":"9.0.0"}}}"#,
        ] {
            assert_eq!(dot_net_config(malformed), DotNetHint::Unclassified);
        }
    }

    #[test]
    fn guarded_source_scan_binds_evidence_to_the_matching_candidate_and_directory() {
        use super::super::{inspect_studio_source, pe, StudioSourceInspection};
        use crate::source_inspection::ScanControl;

        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        let other = p.join("other");
        fs::create_dir(&other).unwrap();
        for exe in [
            p.join("App.exe"),
            other.join("App.exe"),
            p.join("Agent.exe"),
            p.join("Big.exe"),
        ] {
            fs::write(exe, pe::tests::icon_fixture()).unwrap();
        }
        fs::write(p.join("App.runtimeconfig.json"), SHARED).unwrap();
        fs::write(other.join("App.runtimeconfig.json"), INCLUDED).unwrap();
        fs::write(p.join("NotAnApp.runtimeconfig.json"), SHARED).unwrap();
        fs::write(p.join("WebView2Loader.dll"), b"filename evidence only").unwrap();

        let outside = tempfile::tempdir().unwrap();
        let external_file = outside.path().join("Other.runtimeconfig.json");
        fs::write(&external_file, SHARED).unwrap();
        fs::hard_link(&external_file, p.join("Agent.runtimeconfig.json")).unwrap();
        fs::hard_link(
            p.join("WebView2Loader.dll"),
            other.join("WebView2Loader.dll"),
        )
        .unwrap();
        // Keep the root loader ordinary while the other side stays hard-linked.
        fs::remove_file(p.join("WebView2Loader.dll")).unwrap();
        fs::write(p.join("WebView2Loader.dll"), b"filename evidence only").unwrap();
        fs::hard_link(
            other.join("WebView2Loader.dll"),
            outside.path().join("loader-copy.dll"),
        )
        .unwrap();
        fs::write(
            p.join("Big.runtimeconfig.json"),
            vec![b' '; MAX_CONFIG_BYTES as usize + 1],
        )
        .unwrap();

        let result = inspect_studio_source(
            p.to_str().unwrap(),
            &ScanControl::new(std::time::Duration::from_secs(10)),
        )
        .unwrap();
        let StudioSourceInspection::Complete { metadata, .. } = result else {
            panic!("inspection unexpectedly canceled");
        };
        let find = |path| {
            &metadata
                .candidates
                .iter()
                .find(|candidate| candidate.relative_path == path)
                .unwrap()
                .runtime_hints
        };
        assert!(matches!(
            find("App.exe").dot_net,
            Some(DotNetHint::SharedFrameworks { .. })
        ));
        assert!(find("App.exe").adjacent_webview2_loader);
        assert_eq!(
            find("other/App.exe").dot_net,
            Some(DotNetHint::IncludedFrameworks)
        );
        assert!(!find("other/App.exe").adjacent_webview2_loader);
        assert!(find("Agent.exe").dot_net.is_none());
        assert_eq!(find("Big.exe").dot_net, Some(DotNetHint::Unclassified));
        assert!(!serde_json::to_string(&metadata)
            .unwrap()
            .contains("NotAnApp"));
        assert_eq!(fs::read(external_file).unwrap(), SHARED);
    }
}
