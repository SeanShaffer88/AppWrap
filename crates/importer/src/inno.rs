//! Conversion from a parsed Inno Setup project to an AppWrap manifest.
//!
//! Rules (mirror the Migration Assistant contract):
//! - Anything unsupported that affects install, upgrade, or uninstall is a
//!   `Blocked` finding and is never silently dropped.
//! - Anything that converted with changed meaning (or was dropped without
//!   changing install behavior) is a `Manual` finding.
//! - Everything is recorded with its source location.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use appwrap_core::condition::RegistryHive;
use appwrap_core::condition::{Architecture, Condition};
use appwrap_core::manifest::MigrationSection;
use appwrap_core::manifest::{
    Component, EnvironmentOperation, EnvironmentScope, EnvironmentVariable, FileAssociation,
    FinishAction, InstallOptions, InstallScope, LicenseInfo, PackageFile, PackageInfo,
    PackageManifest, RegistryEntry, RegistryValue, ShortcutDefinition, ShortcutLocation,
};
use appwrap_core::Version;

use crate::parse::{Entry, Parameter, ParsedProject};
use crate::preprocess::Preprocessor;
use crate::report::{
    ConvertedSummary, Finding, ImportOutcome, ImportReport, RecoveredIdentity, SourceLocation,
};

/// Inputs to the importer.
#[derive(Debug, Clone)]
pub struct ImportOptions {
    /// The .iss file to import.
    pub source: PathBuf,
    /// Root folder allowed for reads (includes, wildcard expansion). Defaults
    /// to the folder containing the .iss file.
    pub root: Option<PathBuf>,
}

struct Converter {
    findings: Vec<Finding>,
    files: Vec<PackageFile>,
    shortcuts: Vec<ShortcutDefinition>,
    components: Vec<Component>,
    registry: Vec<RegistryEntry>,
    environment: Vec<EnvironmentVariable>,
    associations: Vec<FileAssociation>,
    finish: Vec<FinishAction>,
    tasks: std::collections::BTreeMap<String, bool>, // task id -> default enabled
    summary: ConvertedSummary,
    identity: RecoveredIdentity,
    scope: InstallScope,
    architectures: Vec<Architecture>,
    min_windows: Option<Version>,
    default_dir: Option<(String, SourceLocation)>,
    launch_after_install: bool,
    root: PathBuf,
    iss_dir: PathBuf,
    source_display: String,
    license_file: Option<String>,
    main_executable: Option<String>,
    homepage_support: Option<String>,
    homepage_publisher: Option<String>,
    homepage_updates: Option<String>,
}

const FATAL_SECTIONS: &[(&str, &str)] = &[
    ("code", "[Code] Pascal is not supported; port install-time logic manually"),
    ("installdelete", "[InstallDelete] deletes files during install; no AppWrap equivalent exists"),
    ("uninstalldelete", "[UninstallDelete] deletes files during uninstall; the AppWrap uninstaller only removes files it owns"),
    ("dirs", "[Dirs] creates folders; AppWrap payloads carry files only"),
];

const INFO_SECTIONS: &[(&str, &str)] = &[
    ("languages", "Inno compiler languages were dropped; AppWrap packages ship one UI language per package today"),
    ("messages", "custom [Messages] were dropped; AppWrap uses its own built-in strings"),
    ("custommessages", "[CustomMessages] were dropped; replace {cm:…} references in mapped strings with plain text"),
    ("langoptions", "[LangOptions] was dropped; AppWrap wizards are left-to-right English"),
    ("types", "[Types] install-type selection is not supported; components default to checked unless fixed"),
];

fn new_identity() -> RecoveredIdentity {
    RecoveredIdentity::default()
}

fn sanitize_id(raw: &str, fallback: &str) -> (String, bool) {
    let mut out = String::with_capacity(raw.len());
    let mut last_dash = true;
    for byte in raw.bytes() {
        let c = byte as char;
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    let trimmed = if trimmed.len() > 80 {
        trimmed[..80].trim_end_matches('-').to_string()
    } else {
        trimmed
    };
    if trimmed.is_empty() {
        (fallback.to_string(), true)
    } else {
        (trimmed, false)
    }
}

fn is_wildcard(value: &str) -> bool {
    value.contains('*') || value.contains('?')
}

/// Translate an Inno constants-laden relative path into an AppWrap destination
/// segment list. Returns None (with a finding pushed by the caller) when the
/// constant is not supported.
fn destination_path(raw: &str, default_root: &str) -> Result<String, String> {
    let mut value = raw.trim().replace('/', "\\");
    // Strip surrounding quotes if any remain.
    value = value.trim_matches('"').to_string();
    let root_tokens: [(&str, &str); 4] = [
        ("{app}", "{app}"),
        ("{src}", "{app}"),
        ("{commonappdata}", "{programdata}"),
        ("{commonappdata64}", "{programdata}"),
    ];
    let lower = value.to_ascii_lowercase();
    for (inno, appwrap) in root_tokens {
        // String's Pattern impl is unstable (string_pattern); use &str methods only.
        let is_token = lower == inno
            || lower
                .strip_prefix(inno)
                .is_some_and(|rest| rest.starts_with('\\'));
        if is_token {
            let rest = value[inno.len()..].trim_start_matches('\\');
            let combined = if rest.is_empty() {
                appwrap.to_string()
            } else {
                format!("{appwrap}/{}", rest.replace('\\', "/"))
            };
            return Ok(combined);
        }
    }
    // Relative destination: anchor at the package root token.
    if !value.contains('{') {
        let combined = if default_root.is_empty() {
            value.replace('\\', "/")
        } else {
            format!("{default_root}/{}", value.replace('\\', "/"))
        };
        return Ok(combined);
    }
    Err(format!(
        "destination '{raw}' uses an Inno constant AppWrap does not support"
    ))
}

/// Tokenize an Inno `Parameters`-style string.
/// Join tokens back into a single command-line string, quoting any token
/// that contains whitespace (or embedded quotes). Used for the shortcut
/// `arguments` field, which is an unparsed Win32 command line.
fn join_arguments(args: &[String]) -> String {
    let mut out = String::new();
    for arg in args {
        if !out.is_empty() {
            out.push(' ');
        }
        if arg.is_empty() || arg.chars().any(char::is_whitespace) || arg.contains('"') {
            out.push('"');
            for ch in arg.chars() {
                if ch == '"' {
                    out.push_str("\\\"");
                } else {
                    out.push(ch);
                }
            }
            out.push('"');
        } else {
            out.push_str(arg);
        }
    }
    out
}

fn tokenize_arguments(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut has = false;
    for ch in raw.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                has = true;
            }
            ' ' | '\t' if !in_quotes => {
                if has {
                    out.push(std::mem::take(&mut current));
                    has = false;
                }
            }
            _ => {
                current.push(ch);
                has = true;
            }
        }
    }
    if has {
        out.push(current);
    }
    out
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    fn inner(p: &[char], t: &[char]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some('*') => inner(&p[1..], t) || (!t.is_empty() && inner(p, &t[1..])),
            Some('?') => !t.is_empty() && inner(&p[1..], &t[1..]),
            Some(c) => !t.is_empty() && t[0] == *c && inner(&p[1..], &t[1..]),
        }
    }
    inner(&p, &t)
}

/// Expand an Inno [Files] Source pattern into concrete relative payload paths
/// (root-relative). `recursive` mirrors `recursesubdirs`.
fn expand_wildcard(root: &Path, pattern: &str, recursive: bool) -> Result<Vec<PathBuf>, String> {
    let normalized = pattern.replace('\\', "/");
    let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
    if segments.contains(&"..") {
        return Err("source patterns may not contain '..'".to_string());
    }
    let wildcard_at = segments
        .iter()
        .position(|segment| is_wildcard(segment))
        .ok_or_else(|| "not a wildcard pattern".to_string())?;
    let prefix: PathBuf = segments[..wildcard_at].iter().collect();
    let base = root.join(&prefix);
    if !base.is_dir() {
        return Err(format!("source folder '{}' does not exist", base.display()));
    }
    let tail = &segments[wildcard_at..];
    let mut matched = Vec::new();
    collect_matches(&base, &base, tail, recursive, &mut matched)?;
    let mut relative: Vec<PathBuf> = matched.into_iter().map(|path| prefix.join(&path)).collect();
    relative.sort();
    relative.dedup();
    Ok(relative)
}

fn collect_matches(
    dir: &Path,
    base: &Path,
    tail: &[&str],
    recursive: bool,
    matched: &mut Vec<PathBuf>,
) -> Result<(), String> {
    if matched.len() > 5000 {
        return Err("wildcard expands to more than 5000 files; declare files explicitly".into());
    }
    let entries = fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", dir.display()))?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|error| error.to_string())?;
        if file_type.is_dir() {
            if recursive {
                collect_matches(&path, base, tail, recursive, matched)?;
            }
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let relative = path
            .strip_prefix(base)
            .map_err(|_| "source escapes the project root".to_string())?
            .to_path_buf();
        let parts: Vec<String> = relative
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        if match_tail(tail, &parts, recursive, 0, 0) {
            matched.push(relative);
        }
    }
    Ok(())
}

fn match_tail(tail: &[&str], parts: &[String], recursive: bool, ti: usize, pi: usize) -> bool {
    if ti >= tail.len() {
        return pi >= parts.len();
    }
    let current = tail[ti];
    if pi >= parts.len() {
        return false;
    }
    if recursive && is_wildcard(current) && ti + 1 == tail.len() {
        // Search subfolders with the same filename filter. Inno's *.* also
        // matches files without an extension.
        return parts
            .last()
            .is_some_and(|name| current == "*.*" || glob_match(current, name));
    }
    if recursive && is_wildcard(current) && ti + 1 < tail.len() {
        for end in (pi + 1)..=parts.len() {
            if match_tail(tail, parts, recursive, ti + 1, end) {
                return true;
            }
        }
        return false;
    }
    if glob_match(current, &parts[pi]) {
        return match_tail(tail, parts, recursive, ti + 1, pi + 1);
    }
    false
}

impl Converter {
    fn new(root: PathBuf, iss_dir: PathBuf, source_display: String) -> Self {
        Self {
            iss_dir,
            license_file: None,
            main_executable: None,
            homepage_support: None,
            homepage_publisher: None,
            homepage_updates: None,
            findings: Vec::new(),
            files: Vec::new(),
            shortcuts: Vec::new(),
            components: Vec::new(),
            registry: Vec::new(),
            environment: Vec::new(),
            associations: Vec::new(),
            finish: Vec::new(),
            tasks: std::collections::BTreeMap::new(),
            summary: ConvertedSummary::default(),
            identity: new_identity(),
            scope: InstallScope::PerMachine,
            architectures: Vec::new(),
            min_windows: None,
            default_dir: None,
            launch_after_install: true,
            root,
            source_display,
        }
    }

    fn loc(entry: &Entry, key: Option<&str>) -> SourceLocation {
        SourceLocation {
            file: entry.location.file.clone(),
            line: entry.location.line,
            section: entry.section.clone(),
            key: key.map(str::to_string),
        }
    }

    fn parameter<'e>(entry: &'e Entry, key: &str) -> Option<&'e Parameter> {
        entry.get(key)
    }

    fn resolve(
        &mut self,
        preprocessor: &Preprocessor,
        entry: &Entry,
        parameter: &Parameter,
    ) -> Option<String> {
        let location = Self::loc(entry, Some(&parameter.key));
        let (value, findings) = preprocessor.resolve_value(&parameter.value, &location);
        self.findings.extend(findings);
        if value.contains("{#") {
            return None;
        }
        Some(value)
    }

    fn entry_conditions(
        &mut self,
        entry: &Entry,
        preprocessor: &Preprocessor,
    ) -> Option<Condition> {
        // `ArchitecturesInstallIn64BitMode` / `ArchitecturesAllowed` on an
        // entry gates the entry by CPU architecture.
        let arch_param = Entry::get(entry, "ArchitecturesAllowed")
            .or_else(|| Entry::get(entry, "ArchitecturesInstallIn64BitMode"))
            .map(|p| self.resolve(preprocessor, entry, p));
        let mut condition: Option<Condition> = None;
        if let Some(Some(raw)) = arch_param {
            match parse_architecture_list(&raw) {
                Some(Value::Many(archs)) => {
                    if archs.len() == 1 {
                        condition = Some(Condition::Arch(archs[0]));
                    } else {
                        condition = Some(Condition::Any(
                            archs.into_iter().map(Condition::Arch).collect(),
                        ));
                    }
                }
                _ => {
                    self.findings.push(Finding::manual(
                        "inno.entry-architectures",
                        format!("could not map ArchitecturesAllowed '{raw}' on entry"),
                        Some(Self::loc(entry, Some("ArchitecturesAllowed"))),
                    ));
                }
            }
        }
        if let Some(param) = Entry::get(entry, "MinVersion") {
            self.findings.push(Finding::manual(
                "inno.entry-minversion",
                "per-entry MinVersion has no AppWrap equivalent and was not applied; review this entry manually",
                Some(Self::loc(entry, Some(&param.key))),
            ));
        }
        if let Some(param) = Entry::get(entry, "Languages") {
            self.findings.push(Finding::manual(
                "inno.entry-languages",
                "per-entry Languages gating has no AppWrap equivalent and was not applied; review this entry manually",
                Some(Self::loc(entry, Some(&param.key))),
            ));
        }
        condition
    }

    /// A `Check:` parameter blocks the entry: it is unverifiable here and
    /// affects what gets installed, so it is reported and the entry skipped.
    fn check_blocks(&mut self, entry: &Entry) -> bool {
        if let Some(param) = Entry::get(entry, "Check") {
            self.findings.push(Finding::blocked(
                "inno.check-function",
                format!(
                    "entry is gated by Check: {} — an Inno code path that is evaluated at install time; it cannot be ported automatically",
                    param.value
                ),
                Some(Self::loc(entry, Some("Check"))),
            ));
            true
        } else {
            false
        }
    }
}

enum Value {
    Many(Vec<Architecture>),
}

fn parse_architecture_list(raw: &str) -> Option<Value> {
    let tokens: Vec<String> = raw
        .split([',', ' ', ';', '"'])
        .filter(|token| !token.is_empty())
        .map(|token| token.to_ascii_lowercase())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let mut archs = Vec::new();
    for token in tokens {
        match token.as_str() {
            "x86" | "i386" | "intel" => archs.push(Architecture::X86),
            "x64" => archs.push(Architecture::X64),
            "x64compatible" => {
                archs.push(Architecture::X64);
                archs.push(Architecture::Arm64);
            }
            "arm64" | "arm64compatible" => archs.push(Architecture::Arm64),
            "x86compatible" => archs.push(Architecture::X86),
            "any" | "x86any" => {}
            _ => return None,
        }
    }
    archs.sort_by_key(|arch| arch.label());
    archs.dedup();
    if archs.is_empty() {
        return Some(Value::Many(vec![]));
    }
    Some(Value::Many(archs))
}

impl Converter {
    fn handle_setup(&mut self, entry: &Entry, preprocessor: &Preprocessor) {
        let parameter = entry
            .parameters
            .first()
            .expect("setup entries have one parameter");
        let key = parameter.key.clone();
        let location = Self::loc(entry, Some(&key));
        let Some(value) = self.resolve(preprocessor, entry, parameter) else {
            return;
        };
        let value = value.trim().to_string();
        match key.to_ascii_lowercase().as_str() {
            "appid" => {
                let guid = value.trim_matches('{').trim_end_matches('}').to_string();
                self.identity.app_id_hint = Some(guid.clone());
                self.findings.push(Finding::info(
                    "inno.appid-hint",
                    format!("AppId GUID '{guid}' recorded as a hint; AppWrap packages are identified by package.id and carry no GUID"),
                ));
            }
            "appname" => {
                self.identity.name = value;
            }
            "appversion" => {
                self.identity.version = value;
            }
            "apppublisher" => {
                self.identity.publisher = value;
            }
            "apppublisherurl" | "appsupporturl" | "appupdatesurl" => {
                if !value.is_empty() {
                    match key.to_ascii_lowercase().as_str() {
                        "apppublisherurl" => self.homepage_publisher = Some(value),
                        "appsupporturl" => self.homepage_support = Some(value),
                        _ => self.homepage_updates = Some(value),
                    }
                }
            }
            "defaultdirname" => {
                self.default_dir = Some((value, location));
            }
            "defaultgroupname" => {
                self.findings.push(Finding::info(
                    "inno.startmenu-group",
                    format!("DefaultGroupName '{value}' is flattened: AppWrap Start Menu shortcuts are created at the Start Menu root"),
                ));
            }
            "privilegesrequired" => {
                self.scope = match value.to_ascii_lowercase().as_str() {
                    "lowest" | "none" | "lowestprivileges" => InstallScope::PerUser,
                    _ => InstallScope::PerMachine,
                };
            }
            "privilegesrequiredoverridesallowed" => {
                if !value.is_empty() {
                    self.findings.push(Finding::manual(
                        "inno.scope-overrides",
                        "This draft uses the declared install scope. Review any scope override and confirm the folder used by an existing install.",
                        Some(location),
                    ));
                }
            }
            "architecturesallowed" | "architecturesinstallin64bitmode" => {
                match parse_architecture_list(&value) {
                    Some(Value::Many(archs)) => self.architectures = archs,
                    None => self.findings.push(Finding::manual(
                        "inno.architectures",
                        format!("could not parse '{key}={value}'; architectures not restricted"),
                        Some(location),
                    )),
                }
            }
            "minversion" => {
                // Inno MinVersion is "major.minor" or "major.minor.build" or a
                // space-separated pair for win64. Keep the first.
                let first = value.split_whitespace().next().unwrap_or(&value);
                match Version::parse(first) {
                    Ok(version) => self.min_windows = Some(version),
                    Err(error) => self.findings.push(Finding::manual(
                        "inno.minversion",
                        format!("could not parse MinVersion '{value}': {error}"),
                        Some(location),
                    )),
                }
            }
            "licensefile" => {
                let mapped = map_asset_path(
                    &value,
                    &self.source_display,
                    &self.root,
                    &mut self.findings,
                    &location,
                );
                self.license_file = Some(mapped.replace('\\', "/"));
                self.findings.push(Finding::manual(
                    "inno.license-file",
                    "LicenseFile mapped to package.license.file; confirm the file exists relative to your payload root at compile time",
                    Some(location),
                ));
            }
            "uninstalldisplayicon" => {
                if let Some(exe) = executable_basename(&value) {
                    self.main_executable = Some(exe.clone());
                    self.findings.push(Finding::info(
                        "inno.main-executable",
                        format!("main executable detected as '{exe}' (from UninstallDisplayIcon)"),
                    ));
                } else {
                    self.findings.push(Finding::manual(
                        "inno.main-executable",
                        format!("UninstallDisplayIcon '{value}' is not an executable; package.main_executable not set"),
                        Some(location),
                    ));
                }
            }
            // Known-safe no-ops or cosmetic settings.
            "compression"
            | "solidcompression"
            | "wizardstyle"
            | "outputdir"
            | "outputbasefilename"
            | "disableprogramgrouppage"
            | "disabledirpage"
            | "disablewelcomepage"
            | "showlanguagedialog"
            | "setuplogging"
            | "uninstalldisplayname"
            | "createappdatalink"
            | "versioninfoversion"
            | "versioninfoproductname"
            | "versioninfoproductversion"
            | "versioninfoproducttextversion"
            | "versioninfocompany"
            | "versioninfodescription"
            | "versioninfocopyright"
            | "changesenvironment"
            | "appvername"
            | "appmutex"
            | "appmodified"
            | "closeapplications"
            | "restartapplications"
            | "useexclusivefileinstall"
            | "autopf"
            | "disablefinishedpage"
            | "disableupdatetext"
            | "allownoicons"
            | "appcopyright"
            | "apprefunrequired"
            | "fixedfontfamily"
            | "removeappdatafolder"
            | "signactual"
            | "signtool"
            | "signupdate"
            | "setupiconfile"
            | "uninstallable"
            | "updateuninstall"
            | "versioninfoversionfileversion"
            | "winverwarning"
            | "oldfileslive"
            | "showuninstallprogress"
            | "signeduninstaller"
            | "usecmd"
            | "updateuninstalllogfile"
            | "password"
            | "encryption"
            | "appcomments"
            | "appupdatesurlci" => {
                self.findings.push(Finding::info(
                    "inno.setup-ignored",
                    format!("{key}={value} has no AppWrap equivalent (or is cosmetic); it was not carried over"),
                ));
            }
            _ => {
                self.findings.push(Finding::manual(
                    "inno.setup-unknown",
                    format!("unknown [Setup] key '{key}' — review manually"),
                    Some(location),
                ));
            }
        }
    }
}

fn map_default_dir(
    raw: &str,
    scope: InstallScope,
    location: &SourceLocation,
    findings: &mut Vec<Finding>,
) -> String {
    let value = raw.trim().replace('/', "\\");
    let lower = value.to_ascii_lowercase();
    const LOCAL_APP_DATA_PREFIX: &str = "{localappdata}\\";
    if lower
        .strip_prefix(LOCAL_APP_DATA_PREFIX)
        .is_some_and(|rest| !rest.is_empty() && !rest.contains(['{', '}']))
    {
        // Inno and AppWrap use the same non-roaming per-user folder.
        return format!(
            "{}{}",
            LOCAL_APP_DATA_PREFIX,
            &value[LOCAL_APP_DATA_PREFIX.len()..]
        );
    }
    const AUTO_PF_PREFIX: &str = "{autopf}\\";
    if scope == InstallScope::PerUser
        && lower
            .strip_prefix(AUTO_PF_PREFIX)
            .is_some_and(|rest| !rest.is_empty() && !rest.contains(['{', '}']))
    {
        findings.push(Finding::manual(
            "inno.autopf-user-folder",
            "The draft uses LocalAppData\\Programs for Inno's per-user Programs folder. Confirm this folder if Windows redirected it or the previous install used a different folder.",
            Some(location.clone()),
        ));
        return format!(
            "{{localappdata}}\\Programs\\{}",
            &value[AUTO_PF_PREFIX.len()..]
        );
    }
    let (token, rest) = if lower.contains("{autopf}")
        || lower.contains("{commonpf}")
        || lower.contains("{pf}")
        || lower.contains("{pf32}")
    {
        let split = value.find('\\').unwrap_or(value.len());
        (
            "{programfiles}",
            value[split..].trim_start_matches('\\').to_string(),
        )
    } else if lower.strip_prefix("{userappdata}").is_some() {
        (
            "{localappdata}",
            value["{userappdata}".len()..]
                .trim_start_matches('\\')
                .to_string(),
        )
    } else if lower.strip_prefix("{commonappdata}").is_some() {
        (
            "{programdata}",
            value["{commonappdata}".len()..]
                .trim_start_matches('\\')
                .to_string(),
        )
    } else if value.contains('{') {
        findings.push(Finding::manual(
            "inno.defaultdir-constant",
            format!("DefaultDirName '{value}' uses an unsupported constant; defaulting to {{programfiles}} — edit install.default_dir"),
            None,
        ));
        let split = value.find('\\').unwrap_or(value.len());
        (
            "{programfiles}",
            value[split..].trim_start_matches('\\').to_string(),
        )
    } else {
        ("{programfiles}", value.clone())
    };
    let combined = if rest.is_empty() {
        format!("{token}\\")
    } else {
        format!("{token}\\{rest}")
    };
    if token == "{localappdata}" {
        findings.push(Finding::info(
            "inno.defaultdir-roaming",
            format!("DefaultDirName '{value}' is Roaming AppData; AppWrap maps it to {local} (local) — confirm", local = combined),
        ));
    }
    combined
}

/// Map an Inno asset path (LicenseFile) to the manifest's license.file field.
/// The field is interpreted relative to the payload source root at compile
/// time, so we keep the relative path and flag absolute ones.
fn map_asset_path(
    raw: &str,
    _source: &str,
    _root: &Path,
    findings: &mut Vec<Finding>,
    location: &SourceLocation,
) -> String {
    let value = raw.trim().replace('/', "\\");
    let trimmed = value.trim_start_matches(".\\").to_string();
    if Path::new(&trimmed).is_absolute() || trimmed.contains(':') {
        findings.push(Finding::manual(
            "inno.asset-absolute",
            format!("asset path '{value}' is absolute; use a path relative to the payload root"),
            Some(location.clone()),
        ));
    }
    if trimmed.to_ascii_lowercase().contains("{sys}") || trimmed.contains('{') {
        findings.push(Finding::manual(
            "inno.asset-constant",
            format!("asset path '{value}' uses an Inno constant; AppWrap does not expand constants here"),
            Some(location.clone()),
        ));
    }
    trimmed
}

fn executable_basename(raw: &str) -> Option<String> {
    let value = raw.trim().replace('/', "\\");
    let value = value.trim_matches('"');
    let file = value.rsplit('\\').next()?;
    if file.to_ascii_lowercase().ends_with(".exe") {
        Some(file.to_string())
    } else {
        None
    }
}

impl Converter {
    fn handle_files(&mut self, project: &ParsedProject, preprocessor: &Preprocessor) {
        for entry in project.entries_in("files") {
            if self.check_blocks(entry) {
                continue;
            }
            let source_param = Self::parameter(entry, "Source").cloned();
            let dest_param = Self::parameter(entry, "DestDir").cloned();
            let dest_name = Self::parameter(entry, "DestName").cloned();
            let Some(source_param) = source_param else {
                self.findings.push(Finding::blocked(
                    "inno.files-missing-source",
                    "[Files] entry without Source",
                    Some(entry.location.clone()),
                ));
                continue;
            };
            let source = match self.resolve(preprocessor, entry, &source_param) {
                Some(value) => value,
                None => continue,
            };
            let condition = self.entry_conditions(entry, preprocessor);
            let component_ids: Vec<String> = Self::parameter(entry, "Components")
                .map(|p| {
                    p.value
                        .split([',', ' '])
                        .filter(|t| !t.is_empty())
                        .map(|t| t.trim().to_ascii_lowercase())
                        .collect()
                })
                .unwrap_or_default();
            if component_ids.len() > 1 {
                self.findings.push(Finding::manual(
                    "inno.entry-components-multi",
                    "entry lists multiple components; AppWrap maps only the first (others dropped)",
                    Some(entry.location.clone()),
                ));
            }
            let component = component_ids.first().cloned();
            let flags = Entry::get(entry, "Flags")
                .map(|p| {
                    p.value
                        .split_whitespace()
                        .map(|t| t.to_ascii_lowercase())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if flags.iter().any(|flag| flag == "external") {
                self.findings.push(Finding::blocked(
                    "inno.files-external",
                    "Source with Flags: external ships a file from outside the project; the payload must be self-contained",
                    Some(entry.location.clone()),
                ));
                continue;
            }
            let recursive = flags
                .iter()
                .any(|flag| flag == "recursesubdirs" || flag == "createallsubdirs");
            let overwrite = flags.iter().any(|flag| flag == "ignoreversion");
            for flag in &flags {
                match flag.as_str() {
                    "ignoreversion" | "recursesubdirs" | "createallsubdirs" | "promptifolder" => {}
                    "onlyifdoesntexist" => self.findings.push(Finding::manual(
                        "inno.files-onlyifnotexist",
                        "onlyifdoesntexist has no AppWrap equivalent; payload files are always written on install",
                        Some(entry.location.clone()),
                    )),
                    "deleteafterinstall" => self.findings.push(Finding::manual(
                        "inno.files-deleteafterinstall",
                        "deleteafterinstall is unsupported; wire a post-install cleanup action explicitly if this matters",
                        Some(entry.location.clone()),
                    )),
                    "uninsneveruninstall" => self.findings.push(Finding::manual(
                        "inno.files-keep",
                        "uninsneveruninstall is unsupported; the AppWrap uninstaller removes everything the package records as installed",
                        Some(entry.location.clone()),
                    )),
                    "comparetimestamp" | "comparetime" | "solidbreak" | "signonce" | "nocompression" | "restartreplace" | "sharedfile" | "shared" => {
                        self.findings.push(Finding::info(
                            "inno.files-flag-ignored",
                            format!("Flags: {flag} has no AppWrap equivalent; install-time comparison rules are governed by upgrade semantics instead"),
                        ));
                    }
                    other => self.findings.push(Finding::manual(
                        "inno.files-flag-unknown",
                        format!("unknown [Files] flag '{other}' — review manually"),
                        Some(entry.location.clone()),
                    )),
                }
            }
            let destination_prefix = match dest_param.as_ref() {
                Some(p) => match self.resolve(preprocessor, entry, p) {
                    Some(value) => value,
                    None => continue,
                },
                None => "{app}".to_string(),
            };
            let dest_name = match dest_name.as_ref() {
                Some(p) => match self.resolve(preprocessor, entry, p) {
                    Some(value) => Some(value),
                    None => continue,
                },
                None => None,
            };

            let mut sources: Vec<PathBuf> = Vec::new();
            if is_wildcard(&source) {
                // Read-only expansion against the source root.
                let root_relative = match relativize_against(&source, &self.iss_dir, &self.root) {
                    Ok(relativized) => relativized,
                    Err(message) => {
                        self.findings.push(Finding::manual(
                            "inno.files-source-outside-root",
                            format!("{message}; pass --root <folder> covering the project"),
                            Some(entry.location.clone()),
                        ));
                        continue;
                    }
                };
                match expand_wildcard(
                    &self.root,
                    &root_relative.to_string_lossy().replace('\\', "/"),
                    recursive,
                ) {
                    Ok(expanded) => sources = expanded,
                    Err(message) => {
                        self.findings.push(Finding::manual(
                            "inno.files-wildcard",
                            format!("could not expand '{source}': {message}"),
                            Some(entry.location.clone()),
                        ));
                        continue;
                    }
                }
                if sources.is_empty() {
                    self.findings.push(Finding::manual(
                        "inno.files-wildcard-empty",
                        format!(
                            "wildcard '{source}' matched nothing under {}",
                            self.root.display()
                        ),
                        Some(entry.location.clone()),
                    ));
                }
            } else {
                match relativize_against(&source, &self.iss_dir, &self.root) {
                    Ok(relative) => sources.push(relative),
                    Err(message) => {
                        self.findings.push(Finding::manual(
                            "inno.files-source-outside-root",
                            format!("{message}; pass --root <folder> covering the project"),
                            Some(entry.location.clone()),
                        ));
                        continue;
                    }
                }
            }

            for payload in sources {
                let file_name = dest_name.clone().unwrap_or_else(|| {
                    payload
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
                let sub_path = if is_wildcard(&source) && recursive {
                    // Preserve the directory layout under the concrete prefix of
                    // the resolved (root-relative) pattern.
                    let resolved = relativize_against(&source, &self.iss_dir, &self.root)
                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_default();
                    match wildcard_relative(&resolved, &payload) {
                        Some(relative) => relative,
                        None => file_name.clone(),
                    }
                } else {
                    file_name.clone()
                };
                let destination = match destination_path(
                    &format!(
                        "{}\\{}",
                        destination_prefix.trim_end_matches('\\'),
                        sub_path.replace('/', "\\")
                    ),
                    "{app}",
                ) {
                    Ok(value) => value,
                    Err(message) => {
                        self.findings.push(Finding::manual(
                            "inno.files-dest",
                            message,
                            Some(entry.location.clone()),
                        ));
                        continue;
                    }
                };
                let size = fs::metadata(self.root.join(&payload)).map(|m| m.len()).ok();
                self.files.push(PackageFile {
                    source: payload,
                    destination,
                    component: component.clone(),
                    condition: condition.clone().unwrap_or(Condition::Always(true)),
                    sha256: None,
                    size,
                    executable: file_name.to_ascii_lowercase().ends_with(".exe"),
                    overwrite,
                });
                self.summary.files += 1;
            }
        }
    }
}

fn wildcard_relative(pattern: &str, payload: &Path) -> Option<String> {
    // Files matched by the pattern keep their path segments below the concrete
    // prefix. Compute it from the pattern's static prefix.
    let normalized = pattern.replace('\\', "/");
    let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
    let wildcard_at = segments.iter().position(|segment| is_wildcard(segment))?;
    let prefix_components = wildcard_at;
    let payload_parts: Vec<String> = payload
        .iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    if payload_parts.len() <= prefix_components {
        return None;
    }
    Some(payload_parts[prefix_components..].join("/"))
}

/// Join `iss_dir` with an Inno (backslash) relative source path lexically.
fn lexical_join(iss_dir: &Path, pattern: &str) -> PathBuf {
    let mut joined = PathBuf::new();
    for component in iss_dir.components() {
        joined.push(component.as_os_str());
    }
    for component in pattern.replace('\\', "/").split('/') {
        match component {
            "" | "." => {}
            ".." => {
                if !joined.pop() {
                    joined.push("..");
                }
            }
            other => joined.push(other),
        }
    }
    joined
}

/// Lexical relative path from `base` to `path` (both absolute-ish, components).
fn lexical_relative(base: &Path, path: &Path) -> Option<PathBuf> {
    let base_parts: Vec<_> = base.components().collect();
    let path_parts: Vec<_> = path.components().collect();
    if path_parts.len() >= base_parts.len()
        && base_parts
            .iter()
            .zip(path_parts.iter())
            .all(|(a, b)| a == b)
    {
        let mut relative = PathBuf::new();
        for component in &path_parts[base_parts.len()..] {
            relative.push(component.as_os_str());
        }
        return Some(relative);
    }
    None
}

/// Inno sources are relative to the .iss file's folder (or absolute). The
/// result must stay inside `--root`/the default source root. Returns the
/// root-relative payload path.
fn relativize_against(source: &str, iss_dir: &Path, root: &Path) -> Result<PathBuf, String> {
    let normalized = source.replace('\\', "/");
    let drive_absolute = normalized.len() >= 2
        && normalized.as_bytes()[1] == b':'
        && normalized.as_bytes()[0].is_ascii_alphabetic();
    if normalized.starts_with('/') || normalized.starts_with("//") || drive_absolute {
        return Err(format!(
            "source '{source}' is absolute; keep payload sources inside the project"
        ));
    }
    let absolute = lexical_join(iss_dir, &normalized);
    lexical_relative(root, &absolute).ok_or_else(|| {
        format!(
            "source '{source}' resolves outside the source root {}",
            root.display()
        )
    })
}

impl Converter {
    fn handle_tasks(&mut self, project: &ParsedProject, preprocessor: &Preprocessor) {
        for entry in project.entries_in("tasks") {
            let Some(name_param) = Self::parameter(entry, "Name").cloned() else {
                continue;
            };
            let Some(name) = self.resolve(preprocessor, entry, &name_param) else {
                continue;
            };
            // "checkedonce" (default) keeps the task checked; "unchecked"
            // starts it unchecked — this mirrors an opt-in shortcut.
            let unchecked = Entry::get(entry, "Flags")
                .map(|p| {
                    p.value
                        .split_whitespace()
                        .any(|t| t.eq_ignore_ascii_case("unchecked"))
                })
                .unwrap_or(false);
            self.tasks.insert(name.to_ascii_lowercase(), !unchecked);
        }
    }

    fn handle_components(&mut self, project: &ParsedProject, preprocessor: &Preprocessor) {
        let mut used: BTreeSet<String> = BTreeSet::new();
        for entry in project.entries_in("components") {
            let Some(name_param) = Self::parameter(entry, "Name").cloned() else {
                continue;
            };
            let Some(name) = self.resolve(preprocessor, entry, &name_param) else {
                continue;
            };
            let description = Self::parameter(entry, "Description")
                .and_then(|p| self.resolve(preprocessor, entry, p))
                .map(|d| strip_cm(&d))
                .unwrap_or_default();
            let fixed = Entry::get(entry, "Flags")
                .map(|p| {
                    p.value
                        .split_whitespace()
                        .any(|t| t.eq_ignore_ascii_case("fixed"))
                })
                .unwrap_or(false);
            // Inno sub-components use `parent\child`; AppWrap ids are flat.
            let (id, mangled) = sanitize_id(name.replace('\\', "-").as_str(), "component");
            if mangled || id != name.to_ascii_lowercase() {
                self.findings.push(Finding::manual(
                    "inno.component-id",
                    format!("component '{name}' was renamed to id '{id}' to satisfy AppWrap id rules; update payload references accordingly"),
                    Some(entry.location.clone()),
                ));
            }
            if !used.insert(id.clone()) {
                self.findings.push(Finding::manual(
                    "inno.component-duplicate",
                    format!("duplicate component id '{id}' after sanitizing; later entry wins"),
                    Some(entry.location.clone()),
                ));
                self.components.retain(|component| component.id != id);
            }
            let condition = self
                .entry_conditions(entry, preprocessor)
                .unwrap_or(Condition::Always(true));
            self.components.push(Component {
                id: id.clone(),
                name: if description.is_empty() {
                    id.clone()
                } else {
                    strip_cm(&description)
                },
                description,
                default: true,
                required: fixed,
                condition,
                depends_on: Vec::new(),
                features: Vec::new(),
                size_hint: 0,
            });
            self.summary.components += 1;
        }
    }

    fn handle_icons(&mut self, project: &ParsedProject, preprocessor: &Preprocessor) {
        for entry in project.entries_in("icons") {
            if self.check_blocks(entry) {
                continue;
            }
            let Some(name_param) = Self::parameter(entry, "Name").cloned() else {
                self.findings.push(Finding::blocked(
                    "inno.icons-missing-name",
                    "[Icons] entry without Name",
                    Some(entry.location.clone()),
                ));
                continue;
            };
            let Some(raw_name) = self.resolve(preprocessor, entry, &name_param) else {
                continue;
            };
            let (location_kind, object_name) = match split_icon_name(&raw_name) {
                Some(value) => value,
                None => {
                    self.findings.push(Finding::manual(
                        "inno.icons-name",
                        format!("could not interpret Inno icon path '{raw_name}'"),
                        Some(entry.location.clone()),
                    ));
                    continue;
                }
            };
            if object_name.is_empty() {
                continue;
            }
            let target = Self::parameter(entry, "Filename")
                .cloned()
                .and_then(|p| self.resolve(preprocessor, entry, &p));
            let Some(target) = target else {
                self.findings.push(Finding::blocked(
                    "inno.icons-missing-target",
                    "[Icons] entry without Filename",
                    Some(entry.location.clone()),
                ));
                continue;
            };
            let is_url = target.to_ascii_lowercase().starts_with("http://")
                || target.to_ascii_lowercase().starts_with("https://");
            if is_url {
                self.findings.push(Finding::manual(
                    "inno.icons-url",
                    format!("URL shortcut '{object_name}' -> '{target}' has no AppWrap shortcut; add it to your Apps & Features post-install notes or documentation"),
                    Some(entry.location.clone()),
                ));
                continue;
            }
            if let Some(param) = Self::parameter(entry, "Components") {
                self.findings.push(Finding::manual(
                    "inno.icons-component",
                    "component-gated shortcuts cannot be expressed (AppWrap shortcuts have no component field); the shortcut is created with its default enabled state",
                    Some(Self::loc(entry, Some(&param.key))),
                ));
            }
            let condition = self.entry_conditions(entry, preprocessor);
            let arguments = match Self::parameter(entry, "Parameters") {
                Some(p) => match self.resolve(preprocessor, entry, p) {
                    Some(raw) => tokenize_arguments(&raw),
                    None => {
                        self.findings.push(Finding::manual(
                            "inno.icons-arguments",
                            "Parameters could not be resolved; shortcut arguments dropped",
                            Some(Self::loc(entry, Some("Parameters"))),
                        ));
                        Vec::new()
                    }
                },
                None => Vec::new(),
            };
            let working_dir = match Self::parameter(entry, "WorkingDir") {
                Some(p) => match self.resolve(preprocessor, entry, p) {
                    Some(raw) => Some(
                        raw.replace('/', "\\")
                            .trim_end_matches(['\\', '/'])
                            .to_string(),
                    ),
                    None => {
                        self.findings.push(Finding::manual(
                            "inno.icons-workingdir",
                            "WorkingDir could not be resolved; shortcut working directory not set",
                            Some(Self::loc(entry, Some("WorkingDir"))),
                        ));
                        None
                    }
                },
                None => None,
            };
            let icon = match Self::parameter(entry, "IconFilename") {
                Some(p) => match self.resolve(preprocessor, entry, p) {
                    Some(raw) => Some(raw.replace('/', "\\")),
                    None => {
                        self.findings.push(Finding::manual(
                            "inno.icons-icon",
                            "IconFilename could not be resolved; shortcut icon not set",
                            Some(Self::loc(entry, Some("IconFilename"))),
                        ));
                        None
                    }
                },
                None => None,
            };
            // Shortcuts gated by an Inno task start disabled when that task
            // was declared unchecked (e.g. "desktopicon").
            let task_param = Self::parameter(entry, "Tasks").map(|p| p.value.clone());
            let mut default_enabled = true;
            if let Some(tasks) = &task_param {
                for task in tasks.split([',', ' ']).filter(|t| !t.is_empty()) {
                    let key = task.to_ascii_lowercase();
                    if let Some(enabled) = self.tasks.get(&key) {
                        default_enabled = *enabled;
                    }
                }
            }
            let (target, note) = map_shortcut_target(&target);
            if let Some(note) = note {
                self.findings.push(Finding::info("inno.icons-target", note));
            }
            self.shortcuts.push(ShortcutDefinition {
                name: object_name.clone(),
                target,
                location: location_kind,
                arguments: join_arguments(&arguments),
                working_dir,
                icon,
                condition: condition.unwrap_or(Condition::Always(true)),
                default_enabled,
            });
            self.summary.shortcuts += 1;
        }
    }

    fn handle_registry(&mut self, project: &ParsedProject, preprocessor: &Preprocessor) {
        for entry in project.entries_in("registry") {
            if self.check_blocks(entry) {
                continue;
            }
            let root_param = Self::parameter(entry, "Root").cloned();
            let Some(root_param) = root_param else {
                self.findings.push(Finding::blocked(
                    "inno.registry-missing-root",
                    "[Registry] entry without Root",
                    Some(entry.location.clone()),
                ));
                continue;
            };
            let hive = match root_param.value.to_ascii_uppercase().as_str() {
                "HKLM" | "HKEY_LOCAL_MACHINE" => Some(RegistryHive::Hklm),
                "HKCU" | "HKEY_CURRENT_USER" => Some(RegistryHive::Hkcu),
                other => {
                    self.findings.push(Finding::manual(
                        "inno.registry-hive",
                        format!(
                            "registry hive '{other}' is not mapped (AppWrap writes HKLM/HKCU only)"
                        ),
                        Some(entry.location.clone()),
                    ));
                    None
                }
            };
            let subkey = match Self::parameter(entry, "Subkey") {
                Some(p) => match self.resolve(preprocessor, entry, p) {
                    Some(value) => value.trim().trim_start_matches('\\').replace('/', "\\"),
                    None => continue,
                },
                None => String::new(),
            };
            let value_type = Self::parameter(entry, "ValueType")
                .map(|p| p.value.trim().to_ascii_lowercase())
                .unwrap_or_else(|| "string".to_string());
            let value_name = match Self::parameter(entry, "ValueName") {
                Some(p) => match self.resolve(preprocessor, entry, p) {
                    Some(value) => value,
                    None => continue,
                },
                None => String::new(),
            };
            if value_name.contains("{#") || subkey.contains("{#") {
                continue; // unresolved define — findings already recorded
            }
            let value_data = match Self::parameter(entry, "ValueData") {
                Some(p) => match self.resolve(preprocessor, entry, p) {
                    Some(value) => value,
                    None => continue,
                },
                None => String::new(),
            };
            if value_name.is_empty() {
                self.findings.push(Finding::manual(
                    "inno.registry-default-value",
                    "entries writing the registry default value are not supported (AppWrap needs an explicit value name)",
                    Some(entry.location.clone()),
                ));
                continue;
            }
            if value_data.contains('{') {
                self.findings.push(Finding::manual(
                    "inno.registry-constants",
                    format!("ValueData '{value_data}' contains Inno constants; AppWrap writes registry values verbatim and cannot expand them here"),
                    Some(entry.location.clone()),
                ));
                continue;
            }
            let Some(hive) = hive else { continue };
            let flags: Vec<String> = Entry::get(entry, "Flags")
                .map(|p| {
                    p.value
                        .split_whitespace()
                        .map(|t| t.to_ascii_lowercase())
                        .collect()
                })
                .unwrap_or_default();
            for flag in &flags {
                match flag.as_str() {
                    "uninsdeletekey" | "uninsdeletevalue" | "uninsdeletevalues" => {}
                    "noerror" | "preserveengine" | "deletekey" | "createproxystubkey" => {
                        self.findings.push(Finding::info(
                            "inno.registry-flag-ignored",
                            format!("Flags: {flag} ignored (AppWrap semantics differ; review if the entry is load-bearing)"),
                        ));
                    }
                    other => self.findings.push(Finding::manual(
                        "inno.registry-flag-unknown",
                        format!("unknown [Registry] flag '{other}' — review manually"),
                        Some(entry.location.clone()),
                    )),
                }
            }
            let component: Option<String> = Self::parameter(entry, "Components").and_then(|p| {
                p.value
                    .split([',', ' '])
                    .find(|t| !t.is_empty())
                    .map(|t| t.trim().to_ascii_lowercase())
            });
            let condition = self
                .entry_conditions(entry, preprocessor)
                .unwrap_or(Condition::Always(true));
            let delete_on_uninstall = flags.iter().any(|f| {
                f == "uninsdeletekey" || f == "uninsdeletevalue" || f == "uninsdeletevalues"
            });
            // Environment-variable pattern: HKLM/HKCU ... Environment + expandsz
            let environment_candidate = (hive == RegistryHive::Hklm
                && subkey.eq_ignore_ascii_case(
                    "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment",
                ))
                || (hive == RegistryHive::Hkcu && subkey.eq_ignore_ascii_case("Environment"));
            if environment_candidate {
                match environment_from_registry_entry(
                    &value_name,
                    &value_type,
                    &value_data,
                    flags.clone(),
                ) {
                    Ok(entry_kind) => {
                        self.environment.push(EnvironmentVariable {
                            name: value_name.clone(),
                            value: entry_kind.0,
                            scope: if hive == RegistryHive::Hklm {
                                EnvironmentScope::Machine
                            } else {
                                EnvironmentScope::User
                            },
                            operation: entry_kind.1,
                            condition,
                            component,
                        });
                        self.summary.environment += 1;
                        continue;
                    }
                    Err(reason) => {
                        self.findings.push(Finding::manual(
                            "inno.registry-environment",
                            reason,
                            Some(entry.location.clone()),
                        ));
                        continue;
                    }
                }
            }
            let value = match registry_value(&value_type, &value_data) {
                Ok(value) => value,
                Err(reason) => {
                    self.findings.push(Finding::manual(
                        "inno.registry-value",
                        reason,
                        Some(entry.location.clone()),
                    ));
                    continue;
                }
            };
            let (id, mangled) = sanitize_id(
                &format!("{}-{}", subkey.replace(['\\', '/'], "-"), value_name),
                "registry",
            );
            let _ = mangled;
            self.registry.push(RegistryEntry {
                id,
                hive,
                path: subkey,
                name: value_name,
                value,
                condition,
                component,
                delete_on_uninstall,
            });
            self.summary.registry += 1;
        }
    }
}

fn strip_cm(raw: &str) -> String {
    let value = raw.trim();
    // {cm:LaunchProgram,Name} -> "Launch Name"
    if let Some(inner) = value
        .strip_prefix("{cm:")
        .and_then(|rest| rest.strip_suffix('}'))
    {
        if let Some(arg) = inner.strip_prefix("LaunchProgram,") {
            return format!("Launch {arg}");
        }
        if let Some((_, arg)) = inner.split_once(',') {
            return arg.to_string();
        }
        return inner.to_string();
    }
    value.to_string()
}

fn split_icon_name(raw: &str) -> Option<(ShortcutLocation, String)> {
    let value = raw.trim().replace('/', "\\");
    let (folder, name) = {
        let index = value.rfind('\\')?;
        (
            value[..index].to_ascii_lowercase(),
            value[index + 1..].to_string(),
        )
    };
    let location = match folder.trim_matches('{').trim_end_matches('}') {
        "autoprograms" | "userprograms" | "commonprograms" | "group" => ShortcutLocation::StartMenu,
        "autodesktop" | "userdesktop" | "commondesktop" => ShortcutLocation::Desktop,
        "autostartup" | "userstartup" | "commonstartup" => ShortcutLocation::Startup,
        _ => return None,
    };
    Some((location, name))
}

fn map_shortcut_target(raw: &str) -> (String, Option<String>) {
    let normalized = raw.replace('/', "\\");
    // {app}\foo.exe already matches AppWrap's shortcut target format.
    (normalized.clone(), None)
}

fn environment_from_registry_entry(
    name: &str,
    value_type: &str,
    data: &str,
    flags: Vec<String>,
) -> Result<(String, EnvironmentOperation), String> {
    if value_type != "expandsz" && value_type != "string" {
        return Err(format!(
            "environment variable '{name}' has ValueType '{value_type}'; only string/expandsz are supported"
        ));
    }
    let lowered = data.to_ascii_lowercase();
    if lowered.starts_with("{olddata};") {
        let remainder = data["{olddata};".len()..].to_string();
        if remainder.contains('{') {
            return Err(format!(
                "environment value '{remainder}' contains Inno constants; AppWrap does not expand constants"
            ));
        }
        let _ = flags;
        return Ok((remainder, EnvironmentOperation::Append));
    }
    if data.contains('{') {
        return Err(format!(
            "environment value '{data}' contains Inno constants; AppWrap does not expand constants"
        ));
    }
    Ok((data.to_string(), EnvironmentOperation::Set))
}

fn registry_value(value_type: &str, data: &str) -> Result<RegistryValue, String> {
    match value_type {
        "string" => Ok(RegistryValue::String(data.to_string())),
        "expandsz" => Ok(RegistryValue::ExpandString(data.to_string())),
        "dword" => parse_int(data)
            .map(|v| RegistryValue::DWord(v as u32))
            .ok_or_else(|| format!("ValueData '{data}' is not a valid dword")),
        "qword" => parse_int(data)
            .map(RegistryValue::QWord)
            .ok_or_else(|| format!("ValueData '{data}' is not a valid qword")),
        "binary" => {
            let cleaned: String = data
                .chars()
                .filter(|c| !c.is_whitespace() && *c != ',')
                .collect();
            if !cleaned.len().is_multiple_of(2) {
                return Err("binary ValueData must have an even number of hex digits".into());
            }
            let bytes: Result<Vec<u8>, _> = (0..cleaned.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&cleaned[i..i + 2], 16))
                .collect();
            Ok(RegistryValue::Binary(
                bytes.map_err(|_| "binary ValueData is not hex".to_string())?,
            ))
        }
        "multisz" => Ok(RegistryValue::MultiString(
            data.split(',')
                .map(|part| part.trim().trim_matches('"').to_string())
                .filter(|part| !part.is_empty())
                .collect(),
        )),
        other => Err(format!("ValueType '{other}' is not supported")),
    }
}

fn parse_int(data: &str) -> Option<u64> {
    let trimmed = data.trim().trim_matches('"');
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .or_else(|| trimmed.strip_prefix("$"))
    {
        u64::from_str_radix(hex, 16).ok()
    } else if let Some(hex) = trimmed.strip_prefix("#") {
        u64::from_str_radix(hex, 16).ok()
    } else {
        trimmed.parse::<u64>().ok()
    }
}

impl Converter {
    fn handle_run(&mut self, project: &ParsedProject, preprocessor: &Preprocessor) {
        for entry in project.entries_in("run") {
            if self.check_blocks(entry) {
                continue;
            }
            let Some(filename_param) = Self::parameter(entry, "Filename").cloned() else {
                continue;
            };
            let Some(filename) = self.resolve(preprocessor, entry, &filename_param) else {
                continue;
            };
            let flags: Vec<String> = Entry::get(entry, "Flags")
                .map(|p| {
                    p.value
                        .split_whitespace()
                        .map(|t| t.to_ascii_lowercase())
                        .collect()
                })
                .unwrap_or_default();
            let postinstall = flags.iter().any(|f| f == "postinstall");
            if !postinstall {
                self.findings.push(Finding::manual(
                    "inno.run-not-postinstall",
                    format!("[Run] entry '{filename}' is not postinstall; Inno runs it during other phases, which AppWrap finish actions do not model — ported to a finish action only with review"),
                    Some(entry.location.clone()),
                ));
            }
            if flags
                .iter()
                .any(|f| f == "runasoriginaluser" || f == "runascurrentuser")
            {
                self.findings.push(Finding::manual(
                    "inno.run-runas",
                    "runasoriginaluser/runascurrentuser has no AppWrap finish-action equivalent",
                    Some(entry.location.clone()),
                ));
            }
            if flags.iter().any(|f| f == "silent") {
                self.findings.push(Finding::manual(
                    "inno.run-silent",
                    "Inno runs this entry even in silent mode; AppWrap finish actions only run from the wizard's finish page and never run silently — behavior changes",
                    Some(entry.location.clone()),
                ));
            } else if flags.iter().any(|f| f == "skipifsilent") {
                self.findings.push(Finding::info(
                    "inno.run-skipifsilent",
                    "skipifsilent matches AppWrap finish-action semantics (finish actions never run during silent installs)",
                ));
            }
            let is_app_exe = filename
                .to_ascii_lowercase()
                .replace('/', "\\")
                .starts_with("{app}\\");
            if !is_app_exe {
                self.findings.push(Finding::manual(
                    "inno.run-target",
                    format!("[Run] target '{filename}' is not an exe under {{app}}; finish actions only launch installed-app files — port manually"),
                    Some(entry.location.clone()),
                ));
                continue;
            }
            let arguments = match Self::parameter(entry, "Parameters") {
                Some(p) => match self.resolve(preprocessor, entry, p) {
                    Some(raw) => tokenize_arguments(&raw),
                    None => {
                        self.findings.push(Finding::manual(
                            "inno.run-arguments",
                            "Parameters could not be resolved; finish-action arguments dropped",
                            Some(Self::loc(entry, Some("Parameters"))),
                        ));
                        Vec::new()
                    }
                },
                None => Vec::new(),
            };
            let description = Self::parameter(entry, "Description")
                .map(|p| {
                    let location = Self::loc(entry, Some(&p.key));
                    let (resolved, extra) = preprocessor.resolve_value_lenient(&p.value, &location);
                    self.findings.extend(extra);
                    resolved
                })
                .map(|raw| strip_cm(&raw))
                .filter(|value| !value.is_empty() && !value.contains("{#"))
                .unwrap_or_else(|| {
                    Path::new(filename.replace('/', "\\").as_str())
                        .file_stem()
                        .map(|stem| format!("Launch {}", stem.to_string_lossy()))
                        .unwrap_or_else(|| "Launch the application".to_string())
                });
            self.finish.push(FinishAction::Run {
                target: filename.replace('/', "\\"),
                arguments,
                description,
            });
            self.summary.finish_actions += 1;
        }
    }

    fn finalize(
        self,
        preprocessor_findings: Vec<Finding>,
        project: &ParsedProject,
    ) -> ImportReport {
        let mut findings = preprocessor_findings;
        // Converter findings (unknown [Setup] keys, [Registry] hives, [Run]
        // handling, icons, files, …) must surface in the report. Without this
        // they are computed and silently dropped.
        findings.extend(self.findings);
        for (section, reason) in FATAL_SECTIONS {
            if project.sections.contains_key(*section) {
                findings.push(Finding::blocked(
                    format!("inno.section-{section}"),
                    format!("[{section}] present: {reason}"),
                    None,
                ));
            }
        }
        for (section, reason) in INFO_SECTIONS {
            if project.sections.contains_key(*section) {
                findings.push(Finding::info(
                    format!("inno.section-{section}"),
                    format!("[{section}]: {reason}"),
                ));
            }
        }
        for section in project.sections.keys() {
            let known = [
                "setup",
                "files",
                "icons",
                "components",
                "tasks",
                "registry",
                "run",
            ]
            .contains(&section.as_str())
                || FATAL_SECTIONS
                    .iter()
                    .any(|(name, _)| *name == section.as_str())
                || INFO_SECTIONS
                    .iter()
                    .any(|(name, _)| *name == section.as_str());
            if !known {
                findings.push(Finding::manual(
                    "inno.unknown-section",
                    format!("[{section}] has no AppWrap equivalent; review its entries manually"),
                    None,
                ));
            }
        }

        // Default components when the project declares none: one required core
        // component so files have somewhere to live.
        let mut components = self.components;
        let mut synthesized_core = false;
        if components.is_empty() && !self.files.is_empty() {
            components.push(Component {
                id: "core".to_string(),
                name: "Application".to_string(),
                description: "The application and its required resources".to_string(),
                default: true,
                required: true,
                condition: Condition::Always(true),
                depends_on: Vec::new(),
                features: Vec::new(),
                size_hint: 0,
            });
            synthesized_core = true;
            findings.push(Finding::info(
                "inno.components-synthesized",
                "project declared no [Components]; synthesized a required 'core' component",
            ));
        }
        // Payload files without an explicit component belong to core.
        let files = self
            .files
            .into_iter()
            .map(|mut file| {
                if file.component.is_none() && synthesized_core {
                    file.component = Some("core".to_string());
                }
                file
            })
            .collect::<Vec<_>>();
        // Inno writes files in [Files] order; duplicate destinations overwrite.
        // Mirror that by keeping the last occurrence.
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut keep = vec![true; files.len()];
        for index in (0..files.len()).rev() {
            let key = files[index].destination.to_ascii_lowercase();
            if !seen.insert(key) {
                keep[index] = false;
            }
        }
        let dropped = keep.iter().filter(|keep| !**keep).count();
        let mut files = files;
        if dropped > 0 {
            let mut index = 0;
            files.retain(|_| {
                let keep_this = keep[index];
                index += 1;
                keep_this
            });
            findings.push(Finding::info(
                "inno.files-duplicate-destination",
                format!("{dropped} file(s) targeted the same destination as a later [Files] entry; matching Inno, the later entry wins"),
            ));
        }
        let first_executable = files.iter().find(|file| file.executable).and_then(|file| {
            Path::new(&file.destination)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        });

        let name = if self.identity.name.is_empty() {
            findings.push(Finding::manual(
                "inno.identity-name",
                "AppName missing; package.name needs review",
                None,
            ));
            "Imported application".to_string()
        } else {
            self.identity.name.clone()
        };
        let version_text = self.identity.version.clone();
        let version = match Version::parse(version_text.trim()) {
            Ok(version) => Some(version),
            Err(_) => {
                findings.push(Finding::blocked(
                    "inno.identity-version",
                    format!("AppVersion '{version_text}' is missing or not a valid version (expected 1.2.3); refusing to guess"),
                    None,
                ));
                None
            }
        };
        let homepage = self
            .homepage_support
            .clone()
            .or_else(|| self.homepage_publisher.clone())
            .or_else(|| self.homepage_updates.clone())
            .unwrap_or_default();
        if !homepage.is_empty()
            && !(homepage.starts_with("https://") || homepage.starts_with("http://"))
        {
            findings.push(Finding::manual(
                "inno.homepage",
                format!("URL '{homepage}' is not http(s); package.homepage not set"),
                None,
            ));
        }
        let homepage = if homepage.starts_with("https://") || homepage.starts_with("http://") {
            findings.push(Finding::info(
                "inno.homepage",
                format!("homepage set to '{homepage}' (AppSupportURL wins; other URLs from [Setup] were not carried over)"),
            ));
            homepage
        } else {
            String::new()
        };
        let (id, mangled) = sanitize_id(&name, "imported-app");
        if mangled || id != name.to_ascii_lowercase().replace(' ', "-") {
            findings.push(Finding::manual(
                "inno.package-id",
                format!("package.id derived as '{id}' from AppName; confirm it matches how this app is registered elsewhere before publishing"),
                None,
            ));
        }
        let publisher = if self.identity.publisher.is_empty() {
            findings.push(Finding::manual(
                "inno.identity-publisher",
                "AppPublisher missing; package.publisher needs review",
                None,
            ));
            "Unknown publisher".to_string()
        } else {
            self.identity.publisher.clone()
        };
        // Inno's automatic folder depends on scope, not directive order.
        let default_dir = self
            .default_dir
            .as_ref()
            .map(|(raw, location)| map_default_dir(raw, self.scope, location, &mut findings));
        if self.scope == InstallScope::PerUser {
            if let Some(dir) = &default_dir {
                if dir.to_ascii_lowercase().starts_with("{programfiles}")
                    || dir.to_ascii_lowercase().starts_with("{autopf}")
                {
                    findings.push(Finding::manual(
                        "inno.scope-dir-mismatch",
                        format!("PrivilegesRequired=lowest (per-user) but DefaultDirName is '{dir}' — a per-user install cannot write under Program Files; change one or the other"),
                        None,
                    ));
                }
            }
        }

        let install = InstallOptions {
            default_scope: self.scope,
            default_dir: default_dir.unwrap_or_else(|| {
                if self.scope == InstallScope::PerMachine {
                    "{programfiles}\\App".to_string() // placeholder, flagged below
                } else {
                    "{localappdata}\\Programs\\{app.id}".to_string()
                }
            }),
            allow_path_edit: true,
            allowed_roots: Vec::new(),
            architectures: self.architectures.clone(),
            min_windows: self.min_windows.clone(),
            shortcuts: self.shortcuts,
            shortcut_renames: Vec::new(),
            launch_after_install: self.launch_after_install,
            finish: self.finish,
            webview2: None,
            keep_previous_versions: 3,
            retain_on_uninstall: Vec::new(),
            upgrade_close_window_class: None,
            upgrade_hidden_restart_flag: None,
        };
        if self.default_dir.is_none() {
            findings.push(Finding::manual(
                "inno.default-dir",
                "DefaultDirName missing; install.default_dir placeholder used — edit before building",
                None,
            ));
        }

        let package = PackageInfo {
            id,
            name: name.clone(),
            version: version
                .clone()
                .unwrap_or_else(|| Version::parse("0.0.0").expect("valid fallback version")),
            publisher: publisher.clone(),
            description: String::new(),
            authors: Vec::new(),
            homepage: homepage.clone(),
            copyright: String::new(),
            license: LicenseInfo {
                name: "License".to_string(),
                file: self.license_file.clone().map(PathBuf::from),
                require_acceptance: false,
            },
            main_executable: self.main_executable.clone().or(first_executable),
        };

        let manifest = PackageManifest {
            schema_version: appwrap_core::manifest::MANIFEST_SCHEMA_VERSION,
            package,
            install,
            compression: appwrap_core::manifest::CompressionOptions::default(),
            theme: appwrap_core::manifest::ThemeOptions::default(),
            branding: appwrap_core::manifest::BrandingOptions::default(),
            update: appwrap_core::manifest::UpdateOptions::default(),
            security: appwrap_core::manifest::SecurityOptions::default(),
            telemetry: appwrap_core::manifest::TelemetryOptions::default(),
            components,
            files,
            prerequisites: Vec::new(),
            registry: self.registry,
            associations: self.associations,
            environment: self.environment,
            services: Vec::new(),
            firewall: Vec::new(),
            actions: Vec::new(),
            plugins: Vec::new(),
            finish: Vec::new(),
            migration: MigrationSection::default(),
        };

        // Stamp the license file captured earlier if any: handled per finding.
        // Validation gate — the manifest must be valid or the import cannot
        // be considered ready.
        let mut manifest_valid = true;
        if let Err(error) = manifest.validate() {
            manifest_valid = false;
            findings.push(Finding::blocked(
                "inno.manifest-invalid",
                format!("generated manifest failed AppWrap validation: {error}"),
                None,
            ));
        }
        let manifest_text = match manifest.to_toml() {
            Ok(text) => Some(text),
            Err(error) => {
                findings.push(Finding::blocked(
                    "inno.manifest-render",
                    format!("could not render manifest TOML: {error}"),
                    None,
                ));
                None
            }
        };
        let counts = crate::report::OutcomeCounts::from(findings.as_slice());
        let outcome = ImportOutcome::from_findings(&findings);
        let identity = if self.identity.name.is_empty() {
            None
        } else {
            Some(RecoveredIdentity {
                id: manifest.package.id.clone(),
                name: manifest.package.name.clone(),
                version: manifest.package.version.to_string(),
                publisher: manifest.package.publisher.clone(),
                app_id_hint: self.identity.app_id_hint.clone(),
            })
        };
        ImportReport {
            schema_version: 1,
            tool: "inno-setup".to_string(),
            source: self.source_display,
            outcome,
            counts,
            identity,
            converted: self.summary,
            manifest_valid,
            manifest: manifest_text,
            installforge_review: None,
            nsis_review: None,
            wix_review: None,
            advanced_installer_review: None,
            findings,
        }
    }
}

/// Import an Inno Setup `.iss` project. Read-only: nothing in the project is
/// executed, and nothing outside `root` is read.
pub fn import_inno_project(options: &ImportOptions) -> Result<ImportReport, String> {
    let source = options.source.as_path();
    let iss_dir = source
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    // Canonicalize the project directory the same way the root is
    // canonicalized: on Windows fs::canonicalize yields verbatim
    // (\\?\C:\…) paths, and lexical prefix comparisons between a verbatim
    // and a non-verbatim path never match — every payload source would be
    // reported as escaping the root.
    let iss_dir = fs::canonicalize(&iss_dir).unwrap_or(iss_dir);
    let root = options.root.clone().unwrap_or_else(|| iss_dir.clone());
    let canonical_root = fs::canonicalize(&root)
        .map_err(|error| format!("project root {}: {error}", root.display()))?;
    let display = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| source.to_string_lossy().into_owned());

    let mut preprocessor = Preprocessor::new();
    preprocessor
        .process(source, &canonical_root)
        .map_err(|error| error.to_string())?;
    let preprocessor_findings: Vec<Finding> = std::mem::take(&mut preprocessor.findings);

    let (project, syntax_findings) = crate::parse::parse_project(&preprocessor.lines);
    let mut findings = preprocessor_findings;
    findings.extend(syntax_findings);

    let mut converter = Converter::new(canonical_root.clone(), iss_dir, display);
    converter.handle_tasks(&project, &preprocessor);
    for entry in project.entries_in("setup") {
        converter.handle_setup(entry, &preprocessor);
    }
    converter.handle_components(&project, &preprocessor);
    converter.handle_files(&project, &preprocessor);
    converter.handle_icons(&project, &preprocessor);
    converter.handle_registry(&project, &preprocessor);
    converter.handle_run(&project, &preprocessor);
    Ok(converter.finalize(findings, &project))
}
