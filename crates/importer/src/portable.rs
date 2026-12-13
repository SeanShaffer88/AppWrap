//! Metadata-only review for an existing PortableApps.com project.
//! It does not interpret installer or launcher settings or read payload files.

use std::collections::BTreeMap;
use std::fs::{self, Metadata, OpenOptions};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use serde::Serialize;

const APPINFO: &str = "App/AppInfo/appinfo.ini";
const LIMIT: u64 = 128 * 1024;
const FIELDS: [(&str, &str); 8] = [
    ("format", "type"),
    ("format", "version"),
    ("details", "appid"),
    ("details", "name"),
    ("version", "packageversion"),
    ("version", "displayversion"),
    ("control", "start"),
    ("control", "icons"),
];

#[derive(Debug, Default, Serialize)]
pub struct PortableFolder {
    pub app_id: Option<String>,
    pub name: Option<String>,
    pub format_version: Option<String>,
    pub package_version: Option<String>,
    pub display_version: Option<String>,
    pub declared_start: Option<String>,
    pub launcher: &'static str,
    pub menu_icons: Option<u16>,
    pub app_icon: &'static str,
    pub installer_settings: &'static str,
    pub launcher_settings: &'static str,
    pub help: &'static str,
    pub findings: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct PortableReview {
    schema_version: u8,
    pub current: PortableFolder,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous: Option<PortableFolder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comparison: Option<&'static str>,
}

pub fn review_portable_folders(current: &Path, previous: Option<&Path>) -> PortableReview {
    let current = review_folder(current);
    let previous = previous.map(review_folder);
    let comparison = previous.as_ref().map(|previous| {
        let (Some(current_id), Some(previous_id)) = (&current.app_id, &previous.app_id) else {
            return "identity_unconfirmed";
        };
        if !current_id.eq_ignore_ascii_case(previous_id) {
            return "different_app_ids";
        }
        if current_id != previous_id {
            return "app_id_case_changed";
        }
        let current_version = current.package_version.as_deref().and_then(package_version);
        let previous_version = previous
            .package_version
            .as_deref()
            .and_then(package_version);
        match (current_version, previous_version) {
            (Some(current), Some(previous)) if current > previous => "newer_version",
            (Some(current), Some(previous)) if current == previous => "same_version",
            (Some(_), Some(_)) => "older_version",
            _ => "version_unconfirmed",
        }
    });
    PortableReview {
        schema_version: 1,
        current,
        previous,
        comparison,
    }
}

fn review_folder(selected: &Path) -> PortableFolder {
    let mut folder = PortableFolder {
        launcher: "not_checked",
        app_icon: "not_checked",
        installer_settings: "not_checked",
        launcher_settings: "not_checked",
        help: "not_checked",
        ..PortableFolder::default()
    };
    let root = match project_root(selected) {
        Ok(root) => root,
        Err(finding) => {
            folder.findings.push(finding);
            return folder;
        }
    };
    let data = match read_appinfo(&root).and_then(parse) {
        Ok(data) => data,
        Err(finding) => {
            folder.findings.push(finding);
            return folder;
        }
    };
    let field = |section, key| {
        data.get(&(section, key))
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    };
    if !field("format", "type").is_some_and(|v| v.eq_ignore_ascii_case("PortableApps.comFormat")) {
        folder.findings.push("unknown_format");
        return folder;
    }
    folder.format_version = field("format", "version").map(str::to_owned);
    folder.app_id = field("details", "appid")
        .filter(|v| valid_app_id(v))
        .map(str::to_owned);
    if folder.app_id.is_none() {
        folder.findings.push("invalid_or_missing_app_id");
    }
    folder.name = field("details", "name").map(str::to_owned);
    if folder.name.is_none() {
        folder.findings.push("missing_name");
    }
    folder.package_version = field("version", "packageversion")
        .filter(|v| package_version(v).is_some())
        .map(str::to_owned);
    if folder.package_version.is_none() {
        folder.findings.push("invalid_or_missing_package_version");
    }
    folder.display_version = field("version", "displayversion").map(str::to_owned);
    folder.menu_icons = field("control", "icons").and_then(|v| v.parse::<u16>().ok());
    if folder.menu_icons.is_some_and(|n| n > 1) {
        folder.findings.push("additional_launchers_not_reviewed");
    }
    if let Some(raw) = field("control", "start") {
        let path = raw.replace('\\', "/");
        if path.to_ascii_lowercase().ends_with(".exe") && path.split('/').all(normal_component) {
            folder.launcher = existence(&root, &path, false);
            folder.declared_start = Some(path);
        } else {
            folder.launcher = "unsupported_declaration";
        }
    } else {
        folder.launcher = "not_declared";
    }
    if folder.launcher != "present" {
        folder.findings.push("launcher_not_confirmed");
    }
    folder.app_icon = existence(&root, "App/AppInfo/appicon.ico", false);
    folder.installer_settings = existence(&root, "App/AppInfo/installer.ini", false);
    folder.launcher_settings = existence(&root, "App/AppInfo/Launcher", true);
    folder.help = existence(&root, "help.html", false);
    if folder.app_icon != "present" {
        folder.findings.push("app_icon_not_confirmed");
    }
    folder
}

fn package_version(value: &str) -> Option<[u16; 4]> {
    let mut version = [0; 4];
    let mut fields = value.split('.');
    for part in &mut version {
        let field = fields.next()?;
        if field.is_empty() || !field.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *part = field.parse().ok()?;
    }
    fields.next().is_none().then_some(version)
}

fn valid_app_id(value: &str) -> bool {
    value != "."
        && value.len() <= 128
        && normal_component(value)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+' | b'_'))
}

fn normal_component(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let dos_device = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|n| {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    !name.is_empty()
        && name.len() <= 255
        && name.trim() == name
        && !name.ends_with('.')
        && !dos_device
        && !name.chars().any(|c| {
            c.is_control()
                || matches!(
                    c,
                    ':' | '*' | '?' | '"' | '<' | '>' | '|' | '%' | '\\' | '/'
                )
        })
}

fn project_root(selected: &Path) -> Result<PathBuf, &'static str> {
    let absolute = std::path::absolute(selected).map_err(|_| "invalid_project_folder")?;
    // Reject explicit UNC or device paths before probing them. Check again
    // after resolution, since a drive path can resolve to a different type.
    #[cfg(windows)]
    if !disk_path(&absolute) {
        return Err("invalid_project_folder");
    }
    if !fs::symlink_metadata(&absolute).is_ok_and(|m| m.is_dir() && !link(&m)) {
        return Err("invalid_project_folder");
    }
    let root = absolute
        .canonicalize()
        .map_err(|_| "invalid_project_folder")?;
    #[cfg(windows)]
    if !disk_path(&root) {
        return Err("invalid_project_folder");
    }
    Ok(root)
}

#[cfg(windows)]
fn disk_path(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

fn link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

fn probe(
    root: &Path,
    relative: &str,
    directory: bool,
) -> Result<(PathBuf, Metadata), &'static str> {
    let mut path = root.to_path_buf();
    let mut segments = relative.split('/').peekable();
    while let Some(component) = segments.next() {
        if !normal_component(component) {
            return Err("not_checked");
        }
        path.push(component);
        let metadata = fs::symlink_metadata(&path).map_err(|error| {
            if error.kind() == ErrorKind::NotFound {
                "missing"
            } else {
                "unreadable"
            }
        })?;
        if link(&metadata) {
            return Err("linked_path");
        }
        let last = segments.peek().is_none();
        if if last && !directory {
            !metadata.is_file()
        } else {
            !metadata.is_dir()
        } {
            return Err("unexpected_entry_type");
        }
        if last {
            return Ok((path, metadata));
        }
    }
    Err("not_checked")
}

fn existence(root: &Path, relative: &str, directory: bool) -> &'static str {
    probe(root, relative, directory)
        .map(|_| "present")
        .unwrap_or_else(|status| status)
}

fn read_appinfo(root: &Path) -> Result<String, &'static str> {
    let (path, metadata) = probe(root, APPINFO, false).map_err(|status| match status {
        "missing" => "missing_appinfo",
        "linked_path" => "linked_appinfo_path",
        _ => "unreadable_appinfo",
    })?;
    if metadata.len() > LIMIT {
        return Err("appinfo_too_large");
    }
    // Reconfirm containment and avoid following a replaced leaf on Windows.
    let real_path = path.canonicalize().map_err(|_| "unreadable_appinfo")?;
    #[cfg(windows)]
    let same_path = real_path
        .to_str()
        .zip(path.to_str())
        .is_some_and(|(actual, expected)| actual.eq_ignore_ascii_case(expected));
    #[cfg(not(windows))]
    let same_path = real_path == path;
    if !same_path || !real_path.starts_with(root) {
        return Err("linked_appinfo_path");
    }
    let mut opener = OpenOptions::new();
    opener.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opener.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = opener.open(&path).map_err(|_| "unreadable_appinfo")?;
    if !file.metadata().is_ok_and(|m| m.is_file() && !link(&m)) {
        return Err("linked_appinfo_path");
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "unreadable_appinfo")?;
    if bytes.len() as u64 > LIMIT {
        return Err("appinfo_too_large");
    }
    if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let (pairs, remainder) = rest.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err("unsupported_appinfo_encoding");
        }
        let words: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        String::from_utf16(&words).map_err(|_| "unsupported_appinfo_encoding")
    } else {
        let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| "unsupported_appinfo_encoding")
    }
}

type Fields = BTreeMap<(&'static str, &'static str), String>;

fn parse(text: String) -> Result<Fields, &'static str> {
    let mut section = String::new();
    let mut values = BTreeMap::new();
    for line in text.lines() {
        if line.len() > 4096 || line.chars().any(|c| c.is_control() && c != '\t') {
            return Err("invalid_appinfo_line");
        }
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = header.trim().to_ascii_lowercase();
            continue;
        }
        let (key, value) = line.split_once('=').ok_or("invalid_appinfo_line")?;
        if let Some(field) = FIELDS
            .iter()
            .find(|(expected, name)| *expected == section && key.trim().eq_ignore_ascii_case(name))
        {
            let value = value.trim();
            // Do not bring hidden/control text or long commands into a review.
            if value.len() > 512 || value.chars().any(char::is_control) {
                return Err("invalid_appinfo_value");
            }
            if values.insert(*field, value.to_owned()).is_some() {
                return Err("duplicate_appinfo_field");
            }
        }
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata(id: &str, version: &str, start: &str) -> String {
        format!(
            "; heading\n[fOrMat]\nTyPe=PortableApps.comFormat\nVersion=3.9\n\
            [Details]\nAppID={id}\nName=Demo Portable\n\
            [Version]\nPackageVersion={version}\nDisplayVersion=Express\n\
            [Control]\nIcons=1\nStart={start}\n"
        )
    }

    fn folder(root: &Path, metadata: impl AsRef<[u8]>) -> PathBuf {
        let info = root.join(APPINFO);
        fs::create_dir_all(info.parent().unwrap()).unwrap();
        fs::write(&info, metadata).unwrap();
        info
    }

    #[test]
    fn reads_two_folders_and_compares_four_numeric_version_parts() {
        let sample = tempfile::tempdir().unwrap();
        let current = sample.path().join("current");
        let previous = sample.path().join("previous");
        let ini = metadata("DemoPortable-Test+1", "1.0.10.0", r"bin\demo start.EXE");
        let info = folder(&current, &ini);
        folder(
            &previous,
            metadata("DemoPortable-Test+1", "1.0.9.12", "Demo.exe"),
        );
        let start = current.join("bin/demo start.EXE");
        fs::create_dir(start.parent().unwrap()).unwrap();
        fs::write(&start, b"inert, intentionally not a PE").unwrap();
        fs::write(current.join("App/AppInfo/appicon.ico"), b"not parsed").unwrap();
        fs::write(current.join("App/AppInfo/installer.ini"), b"not read").unwrap();

        let result = review_portable_folders(&current, Some(&previous));
        assert_eq!(result.comparison, Some("newer_version"));
        assert_eq!(result.current.launcher, "present");
        assert_eq!(result.current.app_icon, "present");
        assert_eq!(result.current.installer_settings, "present");
        assert_eq!(
            result.current.declared_start.as_deref(),
            Some("bin/demo start.EXE")
        );
        assert_eq!(result.previous.unwrap().launcher, "missing");
        assert_eq!(fs::read_to_string(info).unwrap(), ini);
        assert_eq!(fs::read(start).unwrap(), b"inert, intentionally not a PE");
    }

    #[test]
    fn refuses_ambiguous_or_unsupported_fields_without_resolving_commands() {
        for start in [
            r"..\outside.exe",
            r"C:\outside.exe",
            r"\\example.invalid\share\launch.exe",
            r#"launcher.exe" "argument"#,
            r"%APPDATA%\launcher.exe",
            "NUL.exe",
            "COM¹.exe",
            "file:stream.exe",
            "a . /demo.exe",
        ] {
            let tmp = tempfile::tempdir().unwrap();
            folder(tmp.path(), metadata("Demo", "1.2.3.4", start));
            let result = review_portable_folders(tmp.path(), None).current;
            assert_eq!(result.launcher, "unsupported_declaration", "{start}");
            assert!(result.declared_start.is_none(), "{start}");
        }
        let tmp = tempfile::tempdir().unwrap();
        let mut duplicate = metadata("Demo", "1.2.3.4", "Demo.exe");
        duplicate.push_str("[details]\nappid=Other\n");
        folder(tmp.path(), duplicate);
        let result = review_portable_folders(tmp.path(), None).current;
        assert_eq!(result.findings, ["duplicate_appinfo_field"]);
        assert!(result.app_id.is_none());
        assert_eq!(result.launcher, "not_checked");
    }

    #[test]
    fn never_classifies_a_separate_app_or_case_change_as_an_upgrade() {
        let root = tempfile::tempdir().unwrap();
        let older = root.path().join("old");
        let current = root.path().join("current");
        folder(&older, metadata("Demo", "1.2.3.4", "Demo.exe"));
        for (id, version, expected) in [
            ("Demo2", "2.0.0.0", "different_app_ids"),
            ("demo", "2.0.0.0", "app_id_case_changed"),
            ("Demo", "2.0.0", "version_unconfirmed"),
            ("Demo", "1.2.3.4", "same_version"),
            ("Demo", "1.2.3.0", "older_version"),
            ("NUL", "1.2.3.0", "identity_unconfirmed"),
        ] {
            folder(&current, metadata(id, version, "Demo.exe"));
            assert_eq!(
                review_portable_folders(&current, Some(&older)).comparison,
                Some(expected)
            );
        }
    }

    #[test]
    fn decodes_utf16_bom_and_reports_incomplete_or_oversized_sources() {
        let temp = tempfile::tempdir().unwrap();
        let empty = review_portable_folders(temp.path(), None);
        assert_eq!(empty.current.findings, ["missing_appinfo"]);
        let mut utf16 = vec![0xff, 0xfe];
        for word in metadata("Demo", "1.2.3.4", "Demo.exe").encode_utf16() {
            utf16.extend_from_slice(&word.to_le_bytes());
        }
        folder(temp.path(), utf16);
        assert_eq!(
            review_portable_folders(temp.path(), None)
                .current
                .app_id
                .as_deref(),
            Some("Demo")
        );
        folder(temp.path(), [0xff, 0xfe, 42]);
        assert_eq!(
            review_portable_folders(temp.path(), None).current.findings,
            ["unsupported_appinfo_encoding"]
        );
        folder(temp.path(), vec![b'x'; LIMIT as usize + 1]);
        assert_eq!(
            review_portable_folders(temp.path(), None).current.findings,
            ["appinfo_too_large"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn never_follows_linked_metadata_or_launcher_entries() {
        let temp = tempfile::tempdir().unwrap();
        let selected = temp.path().join("selected");
        let outside = temp.path().join("outside");
        let outside_info = folder(&outside, metadata("Demo", "1.2.3.4", "Demo.exe"));
        fs::create_dir_all(selected.join("App/AppInfo")).unwrap();
        std::os::unix::fs::symlink(outside_info, selected.join(APPINFO)).unwrap();
        let result = review_portable_folders(&selected, None);
        assert_eq!(result.current.findings, ["linked_appinfo_path"]);
        assert!(result.current.app_id.is_none());
    }
}
