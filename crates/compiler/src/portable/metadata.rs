use super::{build, plain_local, relative, PortableRequest};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const APP_INFO: &str = "App/AppInfo/appinfo.ini";
const INSTALLER: &str = "App/AppInfo/installer.ini";
pub(super) const FORBIDDEN: &[&str] = &[
    "App/AppInfo/Custom.nsh",
    "App/AppInfo/Launcher/Custom.nsh",
    "App/AppInfo/Launcher/Debug.nsh",
    "Other/Source/PortableApps.comInstallerCustom.nsh",
    "Other/Source/PortableApps.comInstallerPluginCustom.nsh",
    "Other/Source/PortableApps.comInstallerDriveFreeSpaceCustom.nsh",
    "Other/Source/PortableApps.comLauncherCustom.nsh",
    "Other/Source/PortableApps.comLauncherDebug.nsh",
];

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LicenseFlags {
    pub shareable: Option<bool>,
    pub open_source: Option<bool>,
    pub freeware: Option<bool>,
    pub commercial_use: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortableMetadata {
    pub name: Option<String>,
    pub publisher: Option<String>,
    pub homepage: Option<String>,
    pub category: Option<String>,
    pub license: Option<LicenseFlags>,
    pub package_version: Option<String>,
    pub language: Option<String>,
    pub launcher_exe: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableInspection {
    pub app_info_ini: String,
    pub launcher_ini: Option<String>,
    pub installer_ini: Option<String>,
    pub app_id: Option<String>,
    pub name: Option<String>,
    pub display_version: Option<String>,
    pub package_version: Option<String>,
    pub publisher: Option<String>,
    pub homepage: Option<String>,
    pub category: Option<String>,
    pub license: LicenseFlags,
    pub launcher_exe: Option<String>,
    pub program_executable: Option<String>,
    pub language: Option<String>,
    pub splash_time: Option<u32>,
    pub registry_mode: &'static str,
    pub data_directory: &'static str,
    pub start_menu_folder: Option<String>,
}

fn parse_value(text: &str, section: &str, key: &str) -> Option<String> {
    build::ini_value(text, section, key).filter(|s| !s.is_empty())
}

fn boolean(text: &str, section: &str, key: &str) -> Option<bool> {
    match parse_value(text, section, key)?
        .to_ascii_lowercase()
        .as_str()
    {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn read(path: &Path) -> Result<String, String> {
    plain_local(path, false)?;
    build::read_ini(path).map_err(|e| e.to_string())
}

fn read_optional(path: &Path) -> Result<Option<String>, String> {
    // Walk existing parents first; never probe descendants of a reparse point.
    let parent = path.parent().ok_or("Expected a metadata path")?;
    if parent.file_name().is_some_and(|name| name == "Launcher") {
        let base = parent.parent().ok_or("Expected AppInfo")?;
        plain_local(base, true)?;
        match std::fs::symlink_metadata(parent) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            _ => plain_local(parent, true)?,
        }
    } else {
        plain_local(parent, true)?;
    }
    match std::fs::symlink_metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => read(path).map(Some),
    }
}

pub fn inspect(source: &Path) -> Result<PortableInspection, String> {
    let app_info_ini = read(&source.join(APP_INFO))?;
    let value = |section, key| parse_value(&app_info_ini, section, key);
    let app_id = value("Details", "AppID");
    let launcher_ini = match &app_id {
        Some(id) if app_id_valid(id) => read_optional(
            &source
                .join("App/AppInfo/Launcher")
                .join(format!("{id}.ini")),
        )?,
        _ => None,
    };
    let installer_ini = read_optional(&source.join(INSTALLER))?;
    let launcher = launcher_ini.as_deref().unwrap_or_default();
    Ok(PortableInspection {
        name: value("Details", "Name"),
        display_version: value("Version", "DisplayVersion"),
        package_version: value("Version", "PackageVersion"),
        publisher: value("Details", "Publisher"),
        homepage: value("Details", "Homepage"),
        category: value("Details", "Category"),
        license: LicenseFlags {
            shareable: boolean(&app_info_ini, "License", "Shareable"),
            open_source: boolean(&app_info_ini, "License", "OpenSource"),
            freeware: boolean(&app_info_ini, "License", "Freeware"),
            commercial_use: boolean(&app_info_ini, "License", "CommercialUse"),
        },
        launcher_exe: value("Control", "Start"),
        program_executable: parse_value(launcher, "Launch", "ProgramExecutable"),
        language: value("Details", "Language"),
        splash_time: parse_value(launcher, "Launch", "SplashTime").and_then(|s| s.parse().ok()),
        registry_mode: match boolean(launcher, "Activate", "Registry") {
            Some(true) => "enabled",
            Some(false) => "disabled",
            None => "not-declared",
        },
        app_info_ini,
        app_id,
        launcher_ini,
        installer_ini,
        data_directory: "Data",
        start_menu_folder: None,
    })
}

fn app_id_valid(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        && !reserved_windows_name(id)
}

fn reserved_windows_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ((stem.starts_with("COM") || stem.starts_with("LPT"))
        && matches!(
            stem.get(3..),
            Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        ))
}

fn validated_value(value: &str) -> Result<&str, String> {
    let value = value.trim();
    if value.encode_utf16().count() > 512
        || value
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | '$' | '\x60'))
    {
        return Err("Metadata fields must be single lines of at most 512 UTF-16 units without compiler-control syntax.".into());
    }
    Ok(value)
}

fn set_value(text: &mut String, section: &str, key: &str, value: &str) -> Result<(), String> {
    let value = validated_value(value)?;
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut in_section = false;
    let mut section_seen = false;
    let mut last = None;
    let mut matches = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            in_section = name.eq_ignore_ascii_case(section);
            if in_section && std::mem::replace(&mut section_seen, true) {
                return Err(format!("Duplicate [{section}] sections are not supported."));
            }
        } else if in_section
            && line
                .split_once('=')
                .is_some_and(|(candidate, _)| candidate.trim().eq_ignore_ascii_case(key))
        {
            matches.push(index);
        }
        if in_section {
            last = Some(index + 1);
        }
    }
    if matches.len() > 1 {
        return Err(format!(
            "Duplicate [{section}] {key} keys are not supported."
        ));
    }
    let assignment = format!("{key}={value}");
    if let Some(index) = matches.first() {
        lines[*index] = assignment;
    } else if let Some(index) = last {
        lines.insert(index, assignment);
    } else {
        lines.push(String::new());
        lines.push(format!("[{section}]"));
        lines.push(assignment);
    }
    *text = lines.join("\r\n") + "\r\n";
    Ok(())
}

pub(super) fn effective_app_info(
    source: &Path,
    request: &PortableRequest,
) -> Result<String, String> {
    let mut text = read(&source.join(APP_INFO))?;
    if let Some(draft) = &request.metadata {
        for (section, key, value) in [
            ("Details", "AppID", Some(request.app_id.as_str())),
            ("Version", "DisplayVersion", Some(request.version.as_str())),
            ("Details", "Name", draft.name.as_deref()),
            ("Details", "Publisher", draft.publisher.as_deref()),
            ("Details", "Homepage", draft.homepage.as_deref()),
            ("Details", "Category", draft.category.as_deref()),
            ("Details", "Language", draft.language.as_deref()),
            (
                "Version",
                "PackageVersion",
                draft.package_version.as_deref(),
            ),
            ("Control", "Start", draft.launcher_exe.as_deref()),
        ] {
            if let Some(value) = value {
                set_value(&mut text, section, key, value)?;
            }
        }
        if let Some(license) = &draft.license {
            for (key, value) in [
                ("Shareable", license.shareable),
                ("OpenSource", license.open_source),
                ("Freeware", license.freeware),
                ("CommercialUse", license.commercial_use),
            ] {
                if let Some(value) = value {
                    set_value(
                        &mut text,
                        "License",
                        key,
                        if value { "true" } else { "false" },
                    )?;
                }
            }
        }
    }
    Ok(text)
}

fn executable_path(value: &str) -> Option<PathBuf> {
    if !relative(value)
        || !value.to_ascii_lowercase().ends_with(".exe")
        || value.contains(['%', '<', '>', '"', '|', '?', '*'])
        || value.split(['/', '\\']).any(reserved_windows_name)
    {
        return None;
    }
    Some(value.split(['/', '\\']).collect())
}

pub(super) fn check_app_info(
    source: &Path,
    request: &PortableRequest,
    text: &str,
) -> Result<(), String> {
    build::checked_literal_ini(text).map_err(|e| e.to_string())?;
    let value = |section, key| parse_value(text, section, key);
    if value("Format", "Type").as_deref() != Some("PortableApps.comFormat")
        || value("Format", "Version").is_none()
    {
        return Err("appinfo.ini needs a PortableApps.comFormat type and version.".into());
    }
    if !app_id_valid(&request.app_id) {
        return Err("Use an App ID with ASCII letters, digits, hyphens, or underscores; device names are not allowed.".into());
    }
    if value("Details", "AppID").as_deref() != Some(&request.app_id)
        || value("Version", "DisplayVersion").as_deref() != Some(&request.version)
    {
        return Err(
            "Portable metadata identity and display version must match the project.".into(),
        );
    }
    if request.metadata.is_some() {
        for key in ["Name", "Publisher", "Homepage", "Category", "Language"] {
            if value("Details", key).is_none() {
                return Err(format!("PortableApps metadata needs [Details] {key}."));
            }
        }
        let package_version = value("Version", "PackageVersion").unwrap_or_default();
        let parts: Vec<_> = package_version.split('.').collect();
        if parts.len() != 4
            || parts.iter().any(|p| {
                p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || p.parse::<u16>().is_err()
            })
        {
            return Err(
                "Package version must contain four integers from 0 to 65535 (e.g., 1.2.0.0)."
                    .into(),
            );
        }
        for key in ["Shareable", "OpenSource", "Freeware", "CommercialUse"] {
            if boolean(text, "License", key).is_none() {
                return Err(format!(
                    "PortableApps metadata needs true or false for [License] {key}."
                ));
            }
        }
    }
    let start = value("Control", "Start").ok_or("Select a Launcher EXE in [Control] Start.")?;
    let path = executable_path(&start)
        .ok_or("Launcher EXE must name a relative .exe path in the portable folder.")?;
    let generated = format!("{}.exe", request.app_id);
    if request.launcher_ini.is_some() && !start.eq_ignore_ascii_case(&generated) {
        return Err(format!(
            "With PAL selected, Launcher EXE must be {generated}."
        ));
    }
    if request.launcher_ini.is_none() {
        plain_local(&source.join(path), false).map_err(|e| format!("Launcher EXE: {e}"))?;
    }
    if let Some(config) = &request.launcher_ini {
        let target = parse_value(config, "Launch", "ProgramExecutable")
            .ok_or("Launcher.ini needs [Launch] ProgramExecutable.")?;
        let path = executable_path(&target).ok_or("ProgramExecutable must be a relative .exe path under App. Dynamic paths need separate PAL qualification.")?;
        plain_local(&source.join("App").join(path), false)
            .map_err(|e| format!("Launcher program under App: {e}"))?;
    }
    if request.installer_ini.is_none() {
        if let Some(installer) = read_optional(&source.join(INSTALLER))? {
            build::checked_literal_ini(&installer).map_err(|e| format!("Installer.ini: {e}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const INI: &str = "[Format]\nType=PortableApps.comFormat\nVersion=3.9\n\
[Details]\nName=Fixture\nAppID=FixturePortable\nPublisher=Example\nHomepage=https://example.invalid\nCategory=Utilities\nLanguage=English\n\
[License]\nShareable=false\nOpenSource=true\nFreeware=true\nCommercialUse=true\n\
[Version]\nPackageVersion=1.0.0.0\nDisplayVersion=1.0.0\n\
[Control]\nStart=FixturePortable.exe\n\
[Future]\n; keep this comment\nUnknownKey=kept\n";

    fn fixture() -> (tempfile::TempDir, PortableRequest) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // Windows canonicalization adds a verbatim prefix; portable entry points
        // intentionally require a conventional local drive path.
        #[cfg(windows)]
        let root = PathBuf::from(root.to_string_lossy().trim_start_matches("\\\\?\\"));
        fs::create_dir_all(root.join("App/AppInfo/Launcher")).unwrap();
        fs::write(root.join(APP_INFO), INI).unwrap();
        fs::write(root.join("FixturePortable.exe"), b"inert fixture").unwrap();
        fs::write(root.join("App/Main.exe"), b"inert fixture").unwrap();
        fs::write(
            root.join("App/AppInfo/Launcher/FixturePortable.ini"),
            "[Launch]\nProgramExecutable=Main.exe\nSplashTime=320\n[Activate]\nRegistry=false\n",
        )
        .unwrap();
        let request = PortableRequest {
            app_id: "FixturePortable".into(),
            version: "1.0.0".into(),
            source_root: root,
            output: PathBuf::new(),
            metadata: None,
            app_icon: None,
            installer_icon: None,
            png_icons: vec![],
            left_pane: None,
            launcher_ini: None,
            installer_ini: None,
            toolchain_directory: None,
            installer_toolchain: None,
            launcher_toolchain: None,
        };
        (dir, request)
    }

    #[test]
    fn inspect_reads_metadata_and_launcher_without_modifying_files() {
        let (_dir, request) = fixture();
        let result = inspect(&request.source_root).unwrap();
        assert_eq!(result.name.as_deref(), Some("Fixture"));
        assert_eq!(result.license.open_source, Some(true));
        assert_eq!(result.program_executable.as_deref(), Some("Main.exe"));
        assert_eq!(result.registry_mode, "disabled");
        assert_eq!(result.splash_time, Some(320));
        assert_eq!(result.data_directory, "Data");
        assert_eq!(result.installer_ini, None);
        assert_eq!(
            fs::read_to_string(request.source_root.join(APP_INFO)).unwrap(),
            INI
        );
    }

    #[test]
    fn format_edits_are_inert_and_preserve_unknown_keys_without_tools() {
        let (_dir, mut request) = fixture();
        request.toolchain_directory = Some(request.source_root.join("absent"));
        request.version = "2.0.0".into();
        request.metadata = Some(PortableMetadata {
            name: Some("Portable café".into()),
            package_version: Some("2.0.0.0".into()),
            ..Default::default()
        });
        let validated = super::super::validate_format(&request);
        assert!(validated.valid, "{:?}", validated.diagnostics);
        let ini = validated.app_info_ini.unwrap();
        assert!(ini.contains("Name=Portable café"));
        assert!(ini.contains("DisplayVersion=2.0.0"));
        assert!(ini.contains("UnknownKey=kept") && ini.contains("; keep this comment"));
        assert_eq!(
            fs::read_to_string(request.source_root.join(APP_INFO)).unwrap(),
            INI
        );
        assert!(
            !super::super::plan_portable(&request)
                .readiness
                .build_available
        );
    }

    #[test]
    fn rejects_metadata_injection_and_missing_or_escaping_launcher() {
        let (_dir, mut request) = fixture();
        request.metadata = Some(PortableMetadata {
            name: Some("Nice\n[Control]\nStart=Other.exe".into()),
            ..Default::default()
        });
        assert!(!super::super::validate_format(&request).valid);
        request.metadata = None;
        for target in ["../Main.exe", "Missing.exe", "CON.exe", "C:\\Main.exe"] {
            request.launcher_ini = Some(format!("[Launch]\nProgramExecutable={target}\n"));
            assert!(!super::super::validate_format(&request).valid, "{target}");
        }
        request.launcher_ini = Some("[Launch]\nProgramExecutable=Main.exe\n".into());
        assert!(super::super::validate_format(&request).valid);
        request.launcher_ini = Some(
            "[Launch]\nProgramExecutable=Main.exe\n[Activate]\nRegistry=true\n$bad=foo\n".into(),
        );
        assert!(!super::super::validate_format(&request).valid);
    }
}
