//! Metadata-only PortableApps lookup. INI values are never evaluated.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;

use serde::Serialize;

use super::{open_ordinary, ordinary_name, pe, MAX_PATH_UNITS};

const MAX_INI_BYTES: u64 = 128 * 1024;
const MAX_ICON_BYTES: u64 = 1024 * 1024;
const MAX_RELATIVE_PARTS: usize = 12;
const PAF_FORMAT: &str = "PortableApps.comFormat";

type Keys = &'static [(&'static str, &'static str)];
const APPINFO_KEYS: Keys = &[
    ("Format", "Type"),
    ("Details", "AppID"),
    ("Details", "Name"),
    ("Details", "Publisher"),
    ("Details", "Description"),
    ("Version", "PackageVersion"),
    ("Version", "DisplayVersion"),
    ("Control", "Start"),
];
const LAUNCHER_KEYS: Keys = &[
    ("Launch", "ProgramExecutable"),
    ("Launch", "ProgramExecutable64"),
];

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableAppsMetadata {
    pub app_id: String,
    pub app_only_selection: bool,
    pub name: Option<String>,
    pub package_version: Option<String>,
    pub display_version: Option<String>,
    pub publisher: Option<String>,
    pub description: Option<String>,
    pub start: Option<String>,
    pub launcher_config_path: Option<String>,
    pub program_executable: Option<String>,
    pub program_executable64: Option<String>,
    pub icon_path: Option<String>,
}

type Ini = BTreeMap<(&'static str, &'static str), String>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProbeError {
    Absent,
    Unsupported,
}

pub(super) fn discover(root: &Path, warnings: &mut Vec<String>) -> Option<PortableAppsMetadata> {
    let (app_dir, info_dir, mut ini) = match read_ini(root, "App/AppInfo/appinfo.ini", APPINFO_KEYS)
    {
        Ok(info) => ("App/", "App/AppInfo", info),
        Err(ProbeError::Absent) => match read_ini(root, "AppInfo/appinfo.ini", APPINFO_KEYS) {
            Ok(info) => ("", "AppInfo", info),
            Err(ProbeError::Absent) => return None,
            Err(ProbeError::Unsupported) => {
                warnings.push(
                    "PortableApps appinfo.ini was not readable as bounded local metadata.".into(),
                );
                return None;
            }
        },
        Err(ProbeError::Unsupported) => {
            warnings.push(
                "PortableApps appinfo.ini was not readable as bounded local metadata.".into(),
            );
            return None;
        }
    };
    if !ini
        .get(&("Format", "Type"))
        .is_some_and(|s| s.eq_ignore_ascii_case(PAF_FORMAT))
    {
        warnings.push("The appinfo.ini file does not declare the PortableApps format.".into());
        return None;
    }
    let Some(app_id) = ini.remove(&("Details", "AppID")).filter(|s| valid_id(s)) else {
        warnings.push("The PortableApps AppID is missing or unsupported.".into());
        return None;
    };
    let start_value = ini.remove(&("Control", "Start"));
    let declared_start = start_value.as_deref().and_then(exe_relative);
    if start_value.is_some() && declared_start.is_none() {
        warnings.push(
            "The PortableApps Start declaration is not a supported literal executable path.".into(),
        );
    }
    let start = if app_dir.is_empty() {
        // A payload-only App folder selection does not authorize reading its parent.
        None
    } else {
        confirmed_exe(root, "", declared_start.as_deref(), warnings)
    };

    // PortableApps Launcher finds this INI by the launcher's basename. For a
    // payload-only folder the declared basename is still an inert lookup key.
    // With no usable declaration, fall back to the AppID name.
    let launcher_basename = declared_start
        .as_deref()
        .and_then(|path| {
            Path::new(path)
                .file_stem()?
                .to_str()
                .filter(|stem| ordinary_name(OsStr::new(stem)))
        })
        .unwrap_or(&app_id);
    let launcher_path = format!("{info_dir}/Launcher/{launcher_basename}.ini");
    let mut launcher_config_path = None;
    let mut program_executable = None;
    let mut program_executable64 = None;
    match read_ini(root, &launcher_path, LAUNCHER_KEYS) {
        Ok(launch) => {
            launcher_config_path = Some(launcher_path);
            program_executable = confirmed_exe(
                root,
                app_dir,
                launch
                    .get(&("Launch", "ProgramExecutable"))
                    .map(String::as_str),
                warnings,
            );
            program_executable64 = confirmed_exe(
                root,
                app_dir,
                launch
                    .get(&("Launch", "ProgramExecutable64"))
                    .map(String::as_str),
                warnings,
            );
        }
        Err(ProbeError::Unsupported) => {
            warnings.push(
                "The PortableApps launcher INI was not readable as bounded local metadata.".into(),
            );
        }
        Err(ProbeError::Absent) => {}
    }
    let package_version = ini
        .remove(&("Version", "PackageVersion"))
        .filter(|version| {
            let mut parts = version.split('.');
            (0..4).all(|_| {
                parts.next().is_some_and(|p| {
                    p.bytes().all(|c| c.is_ascii_digit()) && p.parse::<u16>().is_ok()
                })
            }) && parts.next().is_none()
        });
    Some(PortableAppsMetadata {
        app_id,
        app_only_selection: app_dir.is_empty(),
        name: ini.remove(&("Details", "Name")).and_then(display),
        package_version,
        display_version: ini.remove(&("Version", "DisplayVersion")).and_then(display),
        publisher: ini.remove(&("Details", "Publisher")).and_then(display),
        description: ini.remove(&("Details", "Description")).and_then(display),
        start,
        launcher_config_path,
        program_executable,
        program_executable64,
        icon_path: first_icon(root, info_dir),
    })
}

fn valid_id(value: &str) -> bool {
    value.len() <= 128
        && ordinary_name(OsStr::new(value))
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'+' | b'_'))
}

fn display(s: String) -> Option<String> {
    let s: String = s
        .chars()
        .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .collect();
    (!s.trim().is_empty()).then(|| s.trim().to_string())
}

fn relative_parts(path: &str) -> Option<Vec<&str>> {
    if path.encode_utf16().take(MAX_PATH_UNITS + 1).count() > MAX_PATH_UNITS {
        return None;
    }
    let parts: Vec<&str> = path
        .split(['/', '\\'])
        .take(MAX_RELATIVE_PARTS + 1)
        .collect();
    if parts.len() > MAX_RELATIVE_PARTS
        || parts.iter().any(|&part| {
            part.len() > 255
                || part.trim() != part
                || part.contains(['$', '%'])
                || !ordinary_name(OsStr::new(part))
        })
    {
        return None;
    }
    Some(parts)
}

fn exe_relative(value: &str) -> Option<String> {
    let path = relative_parts(value)?.join("/");
    Path::new(&path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        .then_some(path)
}

fn confirmed_exe(
    root: &Path,
    prefix: &str,
    value: Option<&str>,
    warnings: &mut Vec<String>,
) -> Option<String> {
    let value = value?;
    if let Some(relative) = exe_relative(value) {
        let path = format!("{prefix}{relative}");
        if let Ok(file) = scoped_open(root, &path) {
            if pe::inspect(&file.file).is_some() {
                return Some(path);
            }
        }
    }
    let warning =
        "A PortableApps executable declaration could not be confirmed in the selected folder.";
    if !warnings.iter().any(|item| item == warning) {
        warnings.push(warning.into());
    }
    None
}

struct ScopedFile {
    _ancestors: Vec<File>,
    file: File,
}

/// The caller retains the selected root and its ancestors. Keep path-level
/// handles for each child folder alive while inspecting the leaf.
fn scoped_open(root: &Path, relative: &str) -> Result<ScopedFile, ProbeError> {
    let parts = relative_parts(relative).ok_or(ProbeError::Unsupported)?;
    let (name, parents) = parts.split_last().ok_or(ProbeError::Unsupported)?;
    let mut current = root.to_path_buf();
    let mut ancestors = Vec::with_capacity(parents.len());
    let map = |error: std::io::Error| match error.kind() {
        ErrorKind::NotFound => ProbeError::Absent,
        _ => ProbeError::Unsupported,
    };
    for parent in parents {
        current.push(parent);
        ancestors.push(open_ordinary(&current, true).map_err(map)?);
    }
    current.push(name);
    let file = open_ordinary(&current, false).map_err(map)?;
    Ok(ScopedFile {
        _ancestors: ancestors,
        file,
    })
}

fn read_bounded(root: &Path, relative: &str, max: u64) -> Result<Vec<u8>, ProbeError> {
    let file = scoped_open(root, relative)?;
    if file
        .file
        .metadata()
        .map_err(|_| ProbeError::Unsupported)?
        .len()
        > max
    {
        return Err(ProbeError::Unsupported);
    }
    let mut bytes = Vec::new();
    (&file.file)
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ProbeError::Unsupported)?;
    if bytes.len() as u64 > max {
        return Err(ProbeError::Unsupported);
    }
    Ok(bytes)
}

fn read_ini(root: &Path, path: &str, keys: Keys) -> Result<Ini, ProbeError> {
    let bytes = read_bounded(root, path, MAX_INI_BYTES)?;
    let text = if let Some(data) = bytes
        .strip_prefix(&[0xff, 0xfe])
        .or_else(|| bytes.strip_prefix(&[0xfe, 0xff]))
    {
        if data.len() % 2 != 0 {
            return Err(ProbeError::Unsupported);
        }
        let le = bytes[0] == 0xff;
        let chars = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|entry| {
                let pair = [entry[0], entry[1]];
                if le {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            })
            .collect::<Vec<_>>();
        String::from_utf16(&chars).map_err(|_| ProbeError::Unsupported)?
    } else {
        std::str::from_utf8(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
            .map_err(|_| ProbeError::Unsupported)?
            .to_string()
    };
    let mut values = Ini::new();
    let mut section = "";
    for line in text.lines() {
        if line.len() > 4096 || line.chars().any(|c| c.is_control() && c != '\t') {
            return Err(ProbeError::Unsupported);
        }
        let line = line.trim();
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = s.trim();
        } else if let Some((key, value)) = line.split_once('=') {
            if let Some(known) = keys.iter().find(|(s, k)| {
                section.eq_ignore_ascii_case(s) && key.trim().eq_ignore_ascii_case(k)
            }) {
                let value = value.trim();
                if value.len() > 512
                    || value.chars().any(char::is_control)
                    || values.insert(*known, value.to_string()).is_some()
                {
                    return Err(ProbeError::Unsupported);
                }
            }
        } else {
            return Err(ProbeError::Unsupported);
        }
    }
    Ok(values)
}

fn first_icon(root: &Path, info_dir: &str) -> Option<String> {
    let ico_path = format!("{info_dir}/appicon.ico");
    if read_bounded(root, &ico_path, MAX_ICON_BYTES).is_ok_and(|data| ico_directory(&data)) {
        return Some(ico_path);
    }
    for size in [128u32, 32, 16, 256] {
        let path = format!("{info_dir}/appicon_{size}.png");
        if read_bounded(root, &path, MAX_ICON_BYTES).is_ok_and(|data| png_header(&data, size)) {
            return Some(path);
        }
    }
    None
}

fn ico_directory(bytes: &[u8]) -> bool {
    if !bytes.starts_with(&[0, 0, 1, 0]) || bytes.len() < 6 {
        return false;
    }
    let count = usize::from(u16::from_le_bytes([bytes[4], bytes[5]]));
    if !(1..=32).contains(&count) {
        return false;
    }
    let end = 6 + count * 16;
    bytes.get(6..end).is_some_and(|entries| {
        entries.as_chunks::<16>().0.iter().all(|entry| {
            let size =
                u32::from_le_bytes(entry[8..12].try_into().expect("fixed ICO directory entry"))
                    as usize;
            let offset =
                u32::from_le_bytes(entry[12..16].try_into().expect("fixed ICO directory entry"))
                    as usize;
            size >= 8
                && offset >= end
                && offset
                    .checked_add(size)
                    .is_some_and(|bound| bound <= bytes.len())
        })
    })
}

fn png_header(bytes: &[u8], size: u32) -> bool {
    bytes.len() >= 45
        && bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        && bytes[16..20] == size.to_be_bytes()
        && bytes[20..24] == size.to_be_bytes()
        && bytes[bytes.len() - 12..bytes.len() - 4] == *b"\0\0\0\0IEND"
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const HEADER: &str = "[Format]\nType=PortableApps.comFormat\n[Details]\nAppID=DemoPortable\nName=Demo Portable\nDescription=Demo project\nPublisher=Demo Studio\n[Version]\nPackageVersion=3.2.1.0\nDisplayVersion=3.2.1\n";

    fn ico() -> Vec<u8> {
        // One square uncompressed 32-bit DIB with an AND mask.
        let size = 40 + 16 * 16 * 4 + 16 * 4;
        let mut data = vec![0; 22 + size];
        data[..6].copy_from_slice(&[0, 0, 1, 0, 1, 0]);
        data[6] = 16;
        data[7] = 16;
        data[10..12].copy_from_slice(&1u16.to_le_bytes());
        data[12..14].copy_from_slice(&32u16.to_le_bytes());
        data[14..18].copy_from_slice(&(size as u32).to_le_bytes());
        data[18..22].copy_from_slice(&22u32.to_le_bytes());
        data[22..26].copy_from_slice(&40u32.to_le_bytes());
        data[26..30].copy_from_slice(&16u32.to_le_bytes());
        data[30..34].copy_from_slice(&32u32.to_le_bytes());
        data[34..36].copy_from_slice(&1u16.to_le_bytes());
        data[36..38].copy_from_slice(&32u16.to_le_bytes());
        data
    }

    #[test]
    fn reads_existing_layout_without_using_launcher_or_touching_sources() {
        let source = tempfile::tempdir().unwrap();
        let root = source.path();
        fs::create_dir_all(root.join("App/AppInfo/Launcher")).unwrap();
        fs::create_dir_all(root.join("App/Engine")).unwrap();
        let appinfo = format!("{HEADER}[Control]\nStart=CustomPortable.exe\n");
        fs::write(root.join("App/AppInfo/appinfo.ini"), &appinfo).unwrap();
        let launcher_text = "[Launch]\nProgramExecutable=Engine\\Demo.exe\nProgramExecutable64=Engine\\Demo64.exe\n";
        fs::write(
            root.join("App/AppInfo/Launcher/CustomPortable.ini"),
            launcher_text,
        )
        .unwrap();
        fs::write(root.join("App/AppInfo/appicon.ico"), ico()).unwrap();
        for name in [
            "CustomPortable.exe",
            "App/Engine/Demo.exe",
            "App/Engine/Demo64.exe",
        ] {
            fs::write(root.join(name), pe::fixture(0x8664, true)).unwrap();
        }

        let report = super::super::discover(root.to_str().unwrap()).unwrap();
        let paf = report.portable_apps.expect("PortableApps metadata");
        assert_eq!(paf.app_id, "DemoPortable");
        assert!(!paf.app_only_selection);
        assert_eq!(paf.name.as_deref(), Some("Demo Portable"));
        assert_eq!(paf.package_version.as_deref(), Some("3.2.1.0"));
        assert_eq!(paf.display_version.as_deref(), Some("3.2.1"));
        assert_eq!(paf.publisher.as_deref(), Some("Demo Studio"));
        assert_eq!(paf.description.as_deref(), Some("Demo project"));
        assert_eq!(paf.start.as_deref(), Some("CustomPortable.exe"));
        assert_eq!(
            paf.launcher_config_path.as_deref(),
            Some("App/AppInfo/Launcher/CustomPortable.ini")
        );
        assert_eq!(
            paf.program_executable.as_deref(),
            Some("App/Engine/Demo.exe")
        );
        assert_eq!(
            paf.program_executable64.as_deref(),
            Some("App/Engine/Demo64.exe")
        );
        assert_eq!(paf.icon_path.as_deref(), Some("App/AppInfo/appicon.ico"));
        assert_eq!(
            fs::read_to_string(root.join("App/AppInfo/appinfo.ini")).unwrap(),
            appinfo
        );
        assert_eq!(
            fs::read_to_string(root.join("App/AppInfo/Launcher/CustomPortable.ini")).unwrap(),
            launcher_text
        );

        let payload = super::super::discover(root.join("App").to_str().unwrap())
            .unwrap()
            .portable_apps
            .unwrap();
        assert!(payload.app_only_selection);
        assert!(payload.start.is_none());
        assert_eq!(
            payload.program_executable.as_deref(),
            Some("Engine/Demo.exe")
        );
        assert_eq!(payload.icon_path.as_deref(), Some("AppInfo/appicon.ico"));
    }

    #[test]
    fn absent_metadata_is_not_inferred() {
        let source = tempfile::tempdir().unwrap();
        let report = super::super::discover(source.path().to_str().unwrap()).unwrap();
        assert!(report.portable_apps.is_none());
        assert!(report
            .warnings
            .iter()
            .all(|line| !line.contains("PortableApps")));
    }

    #[test]
    fn limits_ambiguity_and_unverified_declarations() {
        let source = tempfile::tempdir().unwrap();
        let root = source.path();
        fs::create_dir_all(root.join("App/AppInfo/Launcher")).unwrap();
        fs::write(root.join("App/AppInfo/appinfo.ini"), HEADER).unwrap();
        let launcher_text =
            "[Launch]\nProgramExecutable=%PAL:AppDir%/Demo.exe\nProgramExecutable64=missing.exe\n";
        fs::write(
            root.join("App/AppInfo/Launcher/DemoPortable.ini"),
            launcher_text,
        )
        .unwrap();
        fs::write(root.join("App/AppInfo/appicon.ico"), b"inert non-icon").unwrap();
        let report = super::super::discover(root.to_str().unwrap()).unwrap();
        let paf = report.portable_apps.unwrap();
        assert_eq!(
            paf.launcher_config_path.as_deref(),
            Some("App/AppInfo/Launcher/DemoPortable.ini")
        );
        assert!(paf.program_executable.is_none() && paf.program_executable64.is_none());
        assert!(paf.icon_path.is_none());
        assert!(report
            .warnings
            .iter()
            .any(|line| line.contains("could not be confirmed")));

        fs::write(
            root.join("App/AppInfo/appinfo.ini"),
            format!("{HEADER}[Details]\nAppID=Ambiguous\n"),
        )
        .unwrap();
        assert!(super::super::discover(root.to_str().unwrap())
            .unwrap()
            .portable_apps
            .is_none());
        fs::write(
            root.join("App/AppInfo/appinfo.ini"),
            vec![b' '; MAX_INI_BYTES as usize + 1],
        )
        .unwrap();
        assert!(super::super::discover(root.to_str().unwrap())
            .unwrap()
            .portable_apps
            .is_none());
    }
}
