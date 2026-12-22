//! Frozen offline PAL/PAF compilation and identity-bound multi-output publication.
//! No installer or application payload is executed by this adapter.
use super::*;
use crate::{CompileOptions, PublicationLocks};
use appwrap_core::journal::atomic_write_bytes;
use appwrap_core::{Error, PackageManifest, Result};
use std::time::{Duration, Instant};

const MAX_SOURCE_BYTES: u64 = 20 * 1024 * 1024 * 1024;
const MAX_SOURCE_FILES: usize = 100000;
#[cfg(windows)]
#[path = "windows_runner.rs"]
mod windows_runner;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupInput {
    /// Combined jobs compile from one captured root. An explicit authored
    /// Setup root is checked; older API calls omit it to request the shared root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_root: Option<PathBuf>,
    pub manifest_text: String,
    pub format: String,
    pub output: PathBuf,
    pub runtime_template: PathBuf,
    pub signing_key: PathBuf,
    pub key_id: String,
    pub hardware_id: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OutputIdentity {
    pub path: PathBuf,
    pub bytes: u64,
    pub sha256: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BuildRequest {
    pub portable: PortableRequest,
    pub setup: Option<SetupInput>,
    /// Exactly one consent entry per existing output AND receipt. Missing means absent.
    #[serde(default)]
    pub expected_outputs: Vec<OutputIdentity>,
    pub timeout_seconds: u64,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildResult {
    pub outputs: Vec<OutputIdentity>,
    pub recovery_journal: PathBuf,
    pub corresponding_source_directory: PathBuf,
    pub verification_level: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Publication {
    destination: PathBuf,
    prepared: PathBuf,
    backup: PathBuf,
    #[serde(deserialize_with = "deserialize_previous")]
    previous: Option<OutputIdentity>,
    candidate: OutputIdentity,
    state: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RecoveryMap {
    schema_version: u32,
    phase: String,
    members: Vec<Publication>,
}

fn deserialize_previous<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<OutputIdentity>, D::Error> {
    Option::deserialize(deserializer)
}

/// Maximum input size for the read-only journal summary.
pub const MAX_PUBLICATION_JOURNAL_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicationJournalSummary {
    pub schema_version: u32,
    pub recorded_phase: &'static str,
    pub member_count: usize,
    pub previous_identity_count: usize,
    pub recorded_prepared_count: usize,
    pub recorded_backed_up_count: usize,
    pub recorded_published_count: usize,
    pub limitation: &'static str,
}

/// Summarize only what a retained PAF or Both journal recorded. The input
/// may be stale, incomplete or untrusted. No recorded path is inspected or
/// returned; this does not identify which files are currently safe to use.
pub fn summarize_publication_journal(bytes: &[u8]) -> Result<PublicationJournalSummary> {
    if bytes.len() > MAX_PUBLICATION_JOURNAL_BYTES {
        return Err(invalid("Publication journal exceeds 1 MiB."));
    }
    let map: RecoveryMap = serde_json::from_slice(bytes)
        .map_err(|_| invalid("Publication journal is not valid schema JSON."))?;
    if map.schema_version != 1 || !matches!(map.members.len(), 2 | 4) {
        return Err(invalid(
            "Unknown publication journal version or member count.",
        ));
    }
    let recorded_phase = match map.phase.as_str() {
        "prepared" => "prepared",
        "complete" => "complete",
        "rolledBack" => "rolledBack",
        "recoveryRequired" => "recoveryRequired",
        _ => return Err(invalid("Unknown recorded publication phase.")),
    };
    let mut summary = PublicationJournalSummary {
        schema_version: map.schema_version,
        recorded_phase,
        member_count: map.members.len(),
        previous_identity_count: 0,
        recorded_prepared_count: 0,
        recorded_backed_up_count: 0,
        recorded_published_count: 0,
        limitation: "Recorded evidence only; current files and locks were not verified.",
    };
    let mut destinations = BTreeSet::new();
    let valid_identity = |identity: &OutputIdentity| {
        !identity.path.as_os_str().is_empty()
            && identity.sha256.len() == 64
            && identity.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    for member in &map.members {
        if member.destination.as_os_str().is_empty()
            || member.prepared.as_os_str().is_empty()
            || member.backup.as_os_str().is_empty()
            || !destinations.insert(&member.destination)
            || !valid_identity(&member.candidate)
        {
            return Err(invalid("Invalid recorded publication member."));
        }
        if let Some(previous) = &member.previous {
            if previous.path != member.destination || !valid_identity(previous) {
                return Err(invalid("Invalid recorded previous identity."));
            }
            summary.previous_identity_count += 1;
        }
        match member.state.as_str() {
            "prepared" => summary.recorded_prepared_count += 1,
            "backedUp" if member.previous.is_some() => summary.recorded_backed_up_count += 1,
            "published" => summary.recorded_published_count += 1,
            _ => {
                return Err(invalid(
                    "Unknown or invalid recorded publication member state.",
                ))
            }
        }
    }
    if recorded_phase == "complete" && summary.recorded_published_count != summary.member_count {
        return Err(invalid(
            "Completed journal does not record every member as published.",
        ));
    }
    Ok(summary)
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}
fn io(path: &Path, error: std::io::Error) -> Error {
    Error::Io {
        path: path.into(),
        source: error,
    }
}
fn checked(path: &Path, directory: bool) -> Result<()> {
    plain_local(path, directory).map_err(invalid)
}

/// Hash an explicitly selected regular local file. Never follows a leaf link.
pub fn output_identity(path: &Path) -> Result<OutputIdentity> {
    checked(path, false)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000).share_mode(1);
    }
    let mut file = options.open(path).map_err(|error| io(path, error))?;
    let metadata = file.metadata().map_err(|error| io(path, error))?;
    if !metadata.is_file() || metadata.len() > MAX_SOURCE_BYTES {
        return Err(invalid(
            "File identity requires a regular file within the 20 GiB limit.",
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use std::os::windows::io::AsRawHandle;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetFileInformationByHandle(
                handle: *mut std::ffi::c_void,
                information: *mut u32,
            ) -> i32;
        }
        let mut information = [0u32; 13];
        if metadata.file_attributes() & 0x400 != 0
            || unsafe { GetFileInformationByHandle(file.as_raw_handle(), information.as_mut_ptr()) }
                == 0
            || information[10] != 1
        {
            return Err(invalid("Linked file identity is not accepted."));
        }
    }
    let mut digest = Sha256::new();
    let mut bytes = 0u64;
    let mut buffer = [0u8; 65536];
    loop {
        let count = file.read(&mut buffer).map_err(|error| io(path, error))?;
        if count == 0 {
            break;
        }
        bytes = bytes
            .checked_add(count as u64)
            .ok_or_else(|| invalid("File length overflow"))?;
        if bytes > MAX_SOURCE_BYTES {
            return Err(invalid("File grew beyond its limit"));
        }
        digest.update(&buffer[..count]);
    }
    if bytes != metadata.len() {
        return Err(invalid("File changed length while hashing."));
    }
    Ok(OutputIdentity {
        path: path.into(),
        bytes,
        sha256: hex::encode(digest.finalize()),
    })
}

fn inventory(root: &Path) -> Result<Vec<PathBuf>> {
    checked(root, true)?;
    let mut pending = vec![root.to_path_buf()];
    let mut files = Vec::new();
    let mut directories = 0usize;
    while let Some(directory) = pending.pop() {
        directories += 1;
        if directories > MAX_SOURCE_FILES {
            return Err(invalid("Directory inventory limit exceeded."));
        }
        checked(&directory, true)?;
        for entry in fs::read_dir(&directory).map_err(|error| io(&directory, error))? {
            let entry = entry.map_err(|error| io(&directory, error))?;
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path).map_err(|error| io(&path, error))?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if metadata.file_attributes() & 0x400 != 0 {
                    return Err(invalid("Reparse points are not accepted in build trees."));
                }
            }
            if metadata.file_type().is_symlink() {
                return Err(invalid("Symbolic links are not accepted in build trees."));
            }
            if metadata.is_dir() {
                pending.push(path);
            } else if metadata.is_file() {
                files.push(path);
                if files.len() > MAX_SOURCE_FILES {
                    return Err(invalid("File inventory limit exceeded."));
                }
            } else {
                return Err(invalid("Unsupported filesystem member."));
            }
        }
    }
    files.sort();
    Ok(files)
}

/// A file-pin list is complete only if it covers every actual source/plugin/config file.
pub(super) fn verify_complete_closure(tool: &PortableToolchain) -> std::result::Result<(), String> {
    let files = inventory(&tool.root).map_err(|error| error.to_string())?;
    let expected = tool
        .files
        .iter()
        .map(|pin| pin.relative_path.replace('\\', "/").to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    let actual = files
        .iter()
        .map(|path| {
            path.strip_prefix(&tool.root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
                .to_ascii_lowercase()
        })
        .collect::<BTreeSet<_>>();
    if expected != actual {
        return Err(
            "Toolchain pins do not cover the exact complete file tree (extra or missing members)."
                .into(),
        );
    }
    Ok(())
}
fn copy_tree(source: &Path, destination: &Path) -> Result<Vec<OutputIdentity>> {
    let files = inventory(source)?;
    fs::create_dir(destination).map_err(|error| io(destination, error))?;
    let mut result = Vec::new();
    let mut total = 0u64;
    for path in files {
        let before = output_identity(&path)?;
        total = total
            .checked_add(before.bytes)
            .ok_or_else(|| invalid("Source budget overflow"))?;
        if total > MAX_SOURCE_BYTES {
            return Err(invalid("Source tree exceeds 20 GiB."));
        }
        let target = destination.join(
            path.strip_prefix(source)
                .map_err(|_| invalid("Source escaped root"))?,
        );
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| io(parent, error))?;
        }
        let mut input = File::open(&path).map_err(|error| io(&path, error))?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|error| io(&target, error))?;
        std::io::copy(&mut input, &mut output).map_err(|error| io(&target, error))?;
        output.sync_all().map_err(|error| io(&target, error))?;
        drop(output);
        let copied = output_identity(&target)?;
        let after = output_identity(&path)?;
        if before.bytes != copied.bytes || before.sha256 != copied.sha256 || before != after {
            return Err(invalid("Source changed during immutable capture."));
        }
        result.push(copied);
    }
    Ok(result)
}
fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| io(parent, error))?;
    }
    atomic_write_bytes(path, bytes)
}
fn utf16(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xfe];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}
fn read_ini(path: &Path) -> Result<String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| {
            file.take(MAX_CONFIG_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|error| io(path, error))?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(invalid(format!(
            "INI exceeds the 1 MiB limit: {}",
            path.display()
        )));
    }
    decode_ini(&bytes)
}
fn decode_ini(bytes: &[u8]) -> Result<String> {
    if bytes.starts_with(&[0xff, 0xfe]) {
        if !bytes.len().is_multiple_of(2) {
            return Err(invalid("Malformed UTF-16 INI"));
        }
        String::from_utf16(
            &bytes[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect::<Vec<_>>(),
        )
        .map_err(|_| invalid("Malformed UTF-16 INI"))
    } else {
        String::from_utf8(bytes.to_vec())
            .map(|text| text.trim_start_matches('\u{feff}').to_string())
            .map_err(|_| invalid("INI must be UTF-8 or UTF-16LE"))
    }
}
fn ini_value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut current = "";
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            current = &line[1..line.len() - 1];
        } else if current.eq_ignore_ascii_case(section) {
            if let Some((name, value)) = line.split_once('=') {
                if name.trim().eq_ignore_ascii_case(key) {
                    return Some(value.trim().to_owned());
                }
            }
        }
    }
    None
}
fn checked_literal_ini(text: &str) -> Result<()> {
    config(text).map_err(invalid)?;
    // The stock wizard writes values into NSIS !define strings. Until the
    // official literal encoder is adapted, reject compiler-control characters.
    if text.contains(['"', '$', '`']) || text.lines().any(|line| line.trim_start().starts_with('!'))
    {
        return Err(invalid(
            "INI contains unsupported NSIS interpolation/control syntax.",
        ));
    }
    Ok(())
}
fn pe(path: &Path) -> Result<()> {
    let mut file = File::open(path).map_err(|error| io(path, error))?;
    let mut header = [0u8; 64];
    file.read_exact(&mut header)
        .map_err(|error| io(path, error))?;
    if &header[..2] != b"MZ" {
        return Err(invalid("Compiler output is not a PE executable."));
    }
    use std::io::{Seek, SeekFrom};
    let offset = u32::from_le_bytes(header[60..64].try_into().unwrap());
    file.seek(SeekFrom::Start(offset as u64))
        .map_err(|error| io(path, error))?;
    let mut signature = [0; 4];
    file.read_exact(&mut signature)
        .map_err(|error| io(path, error))?;
    if signature != *b"PE\0\0" {
        return Err(invalid("Compiler output has an invalid PE signature."));
    }
    Ok(())
}

// A paired build snapshots the entire source, including files omitted from
// the Setup manifest. Reject the key before creating any retained work files.
fn check_key_location(source: &Path, key: &Path) -> Result<()> {
    checked(source, true)?;
    checked(key, false)?;
    let source = fs::canonicalize(source).map_err(|error| io(source, error))?;
    let resolved = fs::canonicalize(key).map_err(|error| io(key, error))?;
    if resolved.starts_with(source) {
        return Err(invalid(
            "Move the Setup signing key outside the portable source folder before building.",
        ));
    }
    // A hard link inside the source would put the same key there under a
    // different name. Windows file identity verification rejects linked files.
    #[cfg(windows)]
    output_identity(key)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fs::metadata(key).map_err(|error| io(key, error))?.nlink() != 1 {
            return Err(invalid("Linked Setup signing keys are not supported."));
        }
    }
    Ok(())
}

/// Compile to private files first. Existing outputs are never treated as authority.
pub fn compile(request: BuildRequest) -> Result<BuildResult> {
    compile_controlled(request, &crate::BuildControl::default())
}

/// Cooperatively stop between staged operations; an official tool already
/// running may continue until it exits or its existing timeout expires.
pub fn compile_controlled(
    request: BuildRequest,
    control: &crate::BuildControl,
) -> Result<BuildResult> {
    compile_controlled_with_wizard_icon(request, control, None)
}

/// In Both mode the generated Setup artwork must still match the executable
/// bytes copied into the private source snapshot. It does not change PAF art.
pub fn compile_controlled_with_wizard_icon(
    request: BuildRequest,
    control: &crate::BuildControl,
    wizard_icon: Option<crate::GeneratedWizardIcon<'_>>,
) -> Result<BuildResult> {
    control.checkpoint()?;
    if let Some(setup) = &request.setup {
        if let Some(root) = &setup.source_root {
            checked(root, true)?;
            checked(&request.portable.source_root, true)?;
            if !crate::same_path(root, &request.portable.source_root) {
                return Err(invalid("Both packages must use the same source folder. Select that folder for both or build them separately."));
            }
        }
        check_key_location(&request.portable.source_root, &setup.signing_key)?;
    }
    let plan = plan_portable(&request.portable);
    if !plan.readiness.build_available {
        return Err(invalid(
            plan.diagnostics
                .iter()
                .map(|item| item.message.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        ));
    }
    if !(1..=1800).contains(&request.timeout_seconds) {
        return Err(invalid("Compiler timeout must be 1..1800 seconds."));
    }
    let parent = request
        .portable
        .output
        .parent()
        .ok_or_else(|| invalid("Output parent missing"))?;
    checked(parent, true)?;
    let mut names = vec![
        request.portable.output.clone(),
        receipt_path(&request.portable.output),
    ];
    if let Some(setup) = &request.setup {
        let format = if setup.format == "json" {
            appwrap_core::manifest::ManifestFormat::Json
        } else if setup.format == "toml" {
            appwrap_core::manifest::ManifestFormat::Toml
        } else {
            return Err(invalid("Unknown Setup format"));
        };
        let manifest = PackageManifest::parse(&setup.manifest_text, format)?;
        if manifest.package.id != request.portable.app_id
            || manifest.package.version.to_string() != request.portable.version
        {
            return Err(invalid(
                "Both outputs require identical app ID and version.",
            ));
        }
        names.extend([setup.output.clone(), receipt_path(&setup.output)]);
    }
    let mut unique = BTreeSet::new();
    for path in &names {
        if !unique.insert(path.to_string_lossy().to_ascii_lowercase()) {
            return Err(invalid("Output/receipt destinations collide."));
        }
        checked(
            path.parent()
                .ok_or_else(|| invalid("Output parent missing"))?,
            true,
        )?;
        check_expected(path, &request.expected_outputs)?;
        if request.setup.as_ref().is_some_and(|setup| {
            crate::same_path(path, &setup.signing_key)
                || crate::same_path(path, &setup.runtime_template)
        }) {
            return Err(invalid(
                "Outputs cannot replace the Setup signing key or runtime.",
            ));
        }
        if path.starts_with(&request.portable.source_root) {
            return Err(invalid("Outputs cannot be inside source inputs."));
        }
    }
    if request
        .expected_outputs
        .iter()
        .any(|item| !names.contains(&item.path))
    {
        return Err(invalid(
            "Overwrite consent contains an unrelated destination.",
        ));
    }
    let stage = parent.join(format!(
        ".appwrap-portable-{}-{:016x}",
        std::process::id(),
        rand::random::<u64>()
    ));
    fs::create_dir(&stage).map_err(|error| io(&stage, error))?;
    // Retained on every failure; it contains compiler logs and immutable sources.
    let journal = stage.join("publication.json");
    write(
        &stage.join("REQUEST.json"),
        &serde_json::to_vec_pretty(&request)?,
    )?;
    control.checkpoint()?;
    let snapshot = stage.join("captured-source");
    let captured = copy_tree(&request.portable.source_root, &snapshot)?;
    write(
        &stage.join("source-inventory.json"),
        &serde_json::to_vec_pretty(&captured)?,
    )?;
    control.checkpoint()?;
    let package = stage.join("package");
    copy_tree(&snapshot, &package)?;
    let metadata_path = package.join("App/AppInfo/appinfo.ini");
    let metadata = read_ini(&metadata_path)?;
    checked_literal_ini(&metadata)?;
    if ini_value(&metadata, "Details", "AppID").as_deref() != Some(&request.portable.app_id)
        || ini_value(&metadata, "Version", "DisplayVersion").as_deref()
            != Some(&request.portable.version)
    {
        return Err(invalid(
            "Portable metadata identity/version does not match the build request.",
        ));
    }
    for forbidden in [
        "Other/Source/PortableApps.comInstallerCustom.nsh",
        "Other/Source/PortableApps.comInstallerPluginCustom.nsh",
        "Other/Source/PortableApps.comInstallerDriveFreeSpaceCustom.nsh",
        "Other/Source/PortableApps.comLauncherCustom.nsh",
        "Other/Source/PortableApps.comLauncherDebug.nsh",
        "App/AppInfo/Launcher/Custom.nsh",
        "App/AppInfo/Launcher/Debug.nsh",
    ] {
        if package.join(forbidden).exists() {
            return Err(invalid(
                "Auto-included custom compiler code is inert and cannot be built by this adapter.",
            ));
        }
    }
    for asset in &plan.assets {
        let target = package.join(&asset.package_path);
        let current = output_identity(&asset.source)?;
        if current.sha256 != asset.sha256 || current.bytes != asset.bytes {
            return Err(invalid("Selected artwork changed after validation."));
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| io(parent, error))?;
        }
        fs::copy(&asset.source, &target).map_err(|error| io(&target, error))?;
        if output_identity(&target)?.sha256 != asset.sha256 {
            return Err(invalid("Captured artwork hash mismatch."));
        }
    }
    if let Some(config) = &request.portable.installer_ini {
        checked_literal_ini(config)?;
        write(&package.join("App/AppInfo/installer.ini"), &utf16(config))?;
    }
    let existing_installer = package.join("App/AppInfo/installer.ini");
    if existing_installer.exists() {
        checked_literal_ini(&read_ini(&existing_installer)?)?;
    }
    if let Some(config) = &request.portable.launcher_ini {
        checked_literal_ini(config)?;
        if !config.is_ascii() {
            return Err(invalid("Stock PAL enumeration requires ASCII Launcher.ini in this adapter. Unicode rule text requires a qualified encoding adapter; no lossy conversion is performed."));
        }
        write(&package.join(&plan.launcher_ini_path), config.as_bytes())?;
    }
    let installer = request
        .portable
        .installer_toolchain
        .as_ref()
        .ok_or_else(|| invalid("Installer closure missing"))?;
    control.checkpoint()?;
    let installer_root = stage.join("installer-tool");
    copy_tree(&installer.root, &installer_root)?;
    let mut frozen_installer = installer.clone();
    frozen_installer.root = installer_root.clone();
    let mut dummy = plan_portable(&request.portable);
    if !super::verify_toolchain(&mut dummy, Some(&frozen_installer), false) {
        return Err(invalid("Captured Installer closure failed revalidation."));
    }
    if let Some(config) = &request.portable.launcher_ini {
        let launcher = request
            .portable
            .launcher_toolchain
            .as_ref()
            .ok_or_else(|| invalid("PAL closure missing"))?;
        let root = stage.join("launcher-tool");
        copy_tree(&launcher.root, &root)?;
        let mut frozen = launcher.clone();
        frozen.root = root.clone();
        if !super::verify_toolchain(&mut dummy, Some(&frozen), true) {
            return Err(invalid("Captured PAL closure failed revalidation."));
        }
        let name = ini_value(&metadata, "Details", "Name")
            .ok_or_else(|| invalid("Portable display name missing"))?;
        let mut args = vec![
            "/NOCONFIG".into(),
            format!("/DPACKAGE={}", package.display()),
            format!("/DNamePortable={name}"),
            format!("/DAppID={}", request.portable.app_id),
            "/DVersion=2.2.9.0".into(),
        ];
        if ini_value(config, "Activate", "XML").as_deref() == Some("true") {
            args.push("/DXML_ENABLED".into());
        }
        if ini_value(config, "Launch", "RunAsAdmin").as_deref() == Some("compile-force") {
            args.push("/DRUNASADMIN_COMPILEFORCE".into());
        }
        args.push(
            root.join("Other/Source/PortableApps.comLauncher.nsi")
                .to_string_lossy()
                .into_owned(),
        );
        control.checkpoint()?;
        run_tool(
            &root.join("App/NSIS/makensis.exe"),
            &args,
            &root.join("Other/Source"),
            &stage.join("pal-compile.log"),
            request.timeout_seconds,
        )?;
        pe(&package.join(format!("{}.exe", request.portable.app_id)))?;
    }
    for asset in plan
        .assets
        .iter()
        .filter(|asset| matches!(asset.role.as_str(), "leftPane" | "installerIcon"))
    {
        let captured_asset = package.join(&asset.package_path);
        let captured_identity = output_identity(&captured_asset)?;
        if captured_identity.sha256 != asset.sha256 || captured_identity.bytes != asset.bytes {
            return Err(Error::Integrity(format!(
                "Captured installer artwork changed before compilation: {}",
                captured_asset.display()
            )));
        }
        let target = installer_root.join(if asset.role == "leftPane" {
            "App/installer/PortableApps.comInstaller.bmp"
        } else {
            "App/installer/PortableApps.comInstaller.ico"
        });
        fs::copy(&captured_asset, &target).map_err(|error| io(&captured_asset, error))?;
        let copied = output_identity(&target)?;
        if copied.bytes != asset.bytes || copied.sha256 != asset.sha256 {
            return Err(Error::Integrity(
                "Private installer artwork copy failed verification".into(),
            ));
        }
    }
    // Stock 3.9.26 has four numeric comparisons against string booleans.
    // Fix only these in the captured GPL source, then rebuild the private
    // wizard with its own pinned compiler. The original closure is retained.
    let wizard_source = installer_root.join("Other/Source/InstallerWizard.nsi");
    let source = fs::read(&wizard_source).map_err(|error| io(&wizard_source, error))?;
    let utf16_source = source.starts_with(&[0xff, 0xfe]);
    let needle_ascii = b"$bolInteractiveMode = true";
    let replacement_ascii = b"$bolInteractiveMode == true";
    let (needle, replacement): (Vec<u8>, Vec<u8>) = if utf16_source {
        let encode = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        (
            encode("$bolInteractiveMode = true"),
            encode("$bolInteractiveMode == true"),
        )
    } else {
        (needle_ascii.to_vec(), replacement_ascii.to_vec())
    };
    let occurrences = source
        .windows(needle.len())
        .filter(|window| *window == needle)
        .count();
    if occurrences != 4 {
        return Err(invalid("Official wizard noninteractive patch anchor differs; refusing an unreviewed source variant."));
    }
    write(&stage.join("InstallerWizard.original.nsi"), &source)?;
    let mut patched = Vec::with_capacity(source.len() + occurrences);
    let mut cursor = 0usize;
    while let Some(relative) = source[cursor..]
        .windows(needle.len())
        .position(|window| window == needle)
    {
        let at = cursor + relative;
        patched.extend_from_slice(&source[cursor..at]);
        patched.extend_from_slice(&replacement);
        cursor = at + needle.len();
    }
    patched.extend_from_slice(&source[cursor..]);
    write(&wizard_source, &patched)?;
    write(
        &stage.join("InstallerWizard.patch.json"),
        &serde_json::to_vec_pretty(
            &serde_json::json!({"schemaVersion":1,"originalSha256":sha(&source),"patchedSha256":sha(&patched),"change":"four numeric boolean comparisons replaced by string comparisons; all other source bytes preserved"}),
        )?,
    )?;
    control.checkpoint()?;
    run_tool(
        &installer_root.join("App/nsis/makensis.exe"),
        &[
            "/NOCONFIG".into(),
            wizard_source.to_string_lossy().into_owned(),
        ],
        &installer_root.join("Other/Source"),
        &stage.join("installer-wizard-compile.log"),
        request.timeout_seconds,
    )?;
    pe(&installer_root.join("PortableApps.comInstaller.exe"))?;
    write(
        &installer_root.join("Data/settings.ini"),
        b"[InstallerWizard]\r\nInteractiveMode=0\r\nSkipWelcomePage=true\r\n",
    )?;
    // The official command-line wizard creates its own config/source resources.
    // All reads occur from captured, literal-only INI inputs in this private stage.
    control.checkpoint()?;
    run_tool(
        &installer_root.join("PortableApps.comInstaller.exe"),
        &[package.to_string_lossy().into_owned()],
        &installer_root,
        &stage.join("paf-compile.log"),
        request.timeout_seconds,
    )?;
    control.checkpoint()?;
    let compiler_log = installer_root.join("Data/PortableApps.comInstallerLog.txt");
    if compiler_log.exists() {
        let mut bytes = Vec::new();
        File::open(&compiler_log)
            .map_err(|error| io(&compiler_log, error))?
            .take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| io(&compiler_log, error))?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err(invalid("Official compiler log exceeds its bound."));
        }
        let ascii = bytes
            .iter()
            .copied()
            .filter(|byte| *byte != 0)
            .map(|byte| byte.to_ascii_uppercase())
            .collect::<Vec<_>>();
        if ascii.windows(6).any(|part| part == b"ERROR:") {
            return Err(invalid(format!(
                "Official Installer reported an error; source and raw log retained at {}",
                compiler_log.display()
            )));
        }
    }
    let mut produced = fs::read_dir(&stage)
        .map_err(|error| io(&stage, error))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(".paf.exe")
        })
        .collect::<Vec<_>>();
    if produced.len() != 1 {
        return Err(invalid(
            "Official Installer did not produce exactly one PAF; source/logs retained.",
        ));
    }
    let paf = produced.remove(0);
    pe(&paf)?;
    let identity = output_identity(&paf)?;
    let paf_receipt = stage.join("portable.receipt.json");
    write(
        &paf_receipt,
        &serde_json::to_vec_pretty(
            &serde_json::json!({"schemaVersion":1,"appId":request.portable.app_id,"version":request.portable.version,"output":request.portable.output,"sha256":identity.sha256,"bytes":identity.bytes,"verificationLevel":"Built","installationVerified":false,"runtimePortabilityVerified":false,"sourceInventory":"source-inventory.json","sourceDirectory":stage}),
        )?,
    )?;
    let mut pairs = vec![
        (paf, request.portable.output.clone()),
        (paf_receipt, receipt_path(&request.portable.output)),
    ];
    if let Some(setup) = &request.setup {
        let prepared = stage.join("setup.exe");
        let format = if setup.format == "json" {
            appwrap_core::manifest::ManifestFormat::Json
        } else {
            appwrap_core::manifest::ManifestFormat::Toml
        };
        let result = crate::prepare_setup_with_wizard_icon(
            CompileOptions {
                manifest_path: stage.join("setup.manifest"),
                source_root: snapshot,
                output: prepared.clone(),
                runtime_template: setup.runtime_template.clone(),
                signing_key: setup.signing_key.clone(),
                key_id: setup.key_id.clone(),
                hardware_id: setup.hardware_id.clone(),
                hardware_secret: None,
                overwrite: false,
            },
            &setup.manifest_text,
            format,
            control,
            |_| {},
            false,
            wizard_icon,
        )?;
        let mut record: serde_json::Value = serde_json::from_slice(
            &fs::read(&result.build_record).map_err(|error| io(&result.build_record, error))?,
        )?;
        record["output"] = serde_json::Value::String(setup.output.to_string_lossy().into_owned());
        write(&result.build_record, &serde_json::to_vec_pretty(&record)?)?;
        pairs.extend([
            (prepared, setup.output.clone()),
            (result.build_record, receipt_path(&setup.output)),
        ]);
    }
    control.enter_publication()?;
    publish(&pairs, &request.expected_outputs, &journal)?;
    Ok(BuildResult {
        outputs: names
            .iter()
            .map(|path| output_identity(path))
            .collect::<Result<Vec<_>>>()?,
        recovery_journal: journal,
        corresponding_source_directory: stage,
        verification_level: "Built (installation and runtime portability not verified)".into(),
    })
}
fn receipt_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.build.json", path.display()))
}
pub fn validate_output_destination(path: &Path) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("Output parent missing"))?;
    checked(parent, true)?;
    let name = path
        .file_name()
        .ok_or_else(|| invalid("Output filename missing"))?
        .to_string_lossy();
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if !relative(&name)
        || name.ends_with(['.', ' '])
        || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
    {
        return Err(invalid("Invalid output filename."));
    }
    Ok(())
}
fn check_expected(path: &Path, expected: &[OutputIdentity]) -> Result<()> {
    validate_output_destination(path)?;
    match fs::symlink_metadata(path) {
        Ok(_) => {
            let actual = output_identity(path)?;
            if expected.iter().filter(|item| item.path == path).count() != 1
                || !expected.iter().any(|item| item == &actual)
            {
                return Err(invalid(
                    "Existing output requires exact current SHA/length consent.",
                ));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if expected.iter().any(|item| item.path == path) {
                return Err(invalid("Previously reviewed output disappeared."));
            }
        }
        Err(error) => return Err(io(path, error)),
    }
    Ok(())
}
fn move_absent(source: &Path, destination: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn MoveFileW(old: *const u16, new: *const u16) -> i32;
        }
        let old = source
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let new = destination
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        if unsafe { MoveFileW(old.as_ptr(), new.as_ptr()) } == 0 {
            return Err(io(destination, std::io::Error::last_os_error()));
        }
    }
    #[cfg(not(windows))]
    {
        fs::hard_link(source, destination).map_err(|error| io(destination, error))?;
        fs::remove_file(source).map_err(|error| io(source, error))?;
    }
    Ok(())
}
fn matches_content(path: &Path, expected: &OutputIdentity) -> bool {
    output_identity(path)
        .is_ok_and(|actual| actual.sha256 == expected.sha256 && actual.bytes == expected.bytes)
}
fn publish(
    pairs: &[(PathBuf, PathBuf)],
    expected: &[OutputIdentity],
    journal: &Path,
) -> Result<()> {
    publish_with_journal(pairs, expected, journal, |path, map| {
        write(path, &serde_json::to_vec_pretty(map)?)
    })
}

fn publish_with_journal(
    pairs: &[(PathBuf, PathBuf)],
    expected: &[OutputIdentity],
    journal: &Path,
    persist: impl Fn(&Path, &RecoveryMap) -> Result<()>,
) -> Result<()> {
    let mut locks =
        PublicationLocks::acquire(pairs.iter().map(|(_, destination)| destination.as_path()))?;
    let mut map = RecoveryMap {
        schema_version: 1,
        phase: "prepared".into(),
        members: Vec::new(),
    };
    for (index, (prepared, destination)) in pairs.iter().enumerate() {
        check_expected(destination, expected)?;
        let candidate = output_identity(prepared)?;
        let sibling = destination.with_file_name(format!(
            ".appwrap-candidate-{}-{}-{}",
            std::process::id(),
            rand::random::<u64>(),
            index
        ));
        let mut input = File::open(prepared).map_err(|error| io(prepared, error))?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&sibling)
            .map_err(|error| io(&sibling, error))?;
        std::io::copy(&mut input, &mut output).map_err(|error| io(&sibling, error))?;
        output.sync_all().map_err(|error| io(&sibling, error))?;
        drop(output);
        if !matches_content(&sibling, &candidate) {
            return Err(invalid("Private publication candidate changed."));
        }
        map.members.push(Publication {
            destination: destination.clone(),
            prepared: sibling,
            backup: destination.with_file_name(format!(
                ".appwrap-pair-{}-{}-{}",
                std::process::id(),
                rand::random::<u64>(),
                index
            )),
            previous: expected
                .iter()
                .find(|item| item.path == *destination)
                .cloned(),
            candidate,
            state: "prepared".into(),
        });
    }
    persist(journal, &map)?;
    let result = (|| -> Result<()> {
        for index in 0..map.members.len() {
            let member = map.members[index].clone();
            check_expected(&member.destination, expected)?;
            if !matches_content(&member.prepared, &member.candidate) {
                return Err(invalid("Prepared candidate changed before commit."));
            }
            if let Some(previous) = &member.previous {
                move_absent(&member.destination, &member.backup)?;
                map.members[index].state = "backedUp".into();
                persist(journal, &map)?;
                if !matches_content(&member.backup, previous) {
                    return Err(invalid(
                        "Previous output backup failed identity verification.",
                    ));
                }
            }
            move_absent(&member.prepared, &member.destination)?;
            map.members[index].state = "published".into();
            persist(journal, &map)?;
            if !matches_content(&member.destination, &member.candidate) {
                return Err(invalid("Published candidate failed identity verification."));
            }
        }
        // Until the completion record is stored, publication remains
        // reversible. A failed final write uses the same verified rollback
        // as a failed member publication.
        map.phase = "complete".into();
        persist(journal, &map)
    })();
    if let Err(error) = result {
        let unresolved = restore_publication(&map.members);
        if !unresolved.is_empty() {
            locks.retain();
        }
        map.phase = if unresolved.is_empty() {
            "rolledBack"
        } else {
            "recoveryRequired"
        }
        .into();
        let details = if unresolved.is_empty() {
            "Previous output state verified".into()
        } else {
            unresolved.join("; ")
        };
        let evidence = match persist(journal, &map) {
            Ok(()) => format!("Exact identities retained in {}", journal.display()),
            Err(journal_error) => format!(
                "Could not record recovery phase: {journal_error}; last journal at {} may be stale",
                journal.display()
            ),
        };
        return Err(invalid(format!(
            "Publication stopped: {error}; recovery phase {}; {details}. {evidence}.",
            map.phase
        )));
    }
    Ok(())
}

fn restore_publication(members: &[Publication]) -> Vec<String> {
    let mut unresolved = Vec::new();
    for member in members.iter().rev() {
        let absent = |path: &Path| {
            fs::symlink_metadata(path)
                .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        };
        if member.state == "prepared" {
            let unchanged = member.previous.as_ref().map_or_else(
                || absent(&member.destination),
                |previous| matches_content(&member.destination, previous),
            );
            if !unchanged {
                unresolved.push(format!(
                    "Uncommitted destination changed: {}",
                    member.destination.display()
                ));
            }
            continue;
        }
        if member.state != "published" && member.state != "backedUp" {
            unresolved.push(format!(
                "Unknown publication state at {}",
                member.destination.display()
            ));
            continue;
        }
        // Never remove a usable candidate before proving that the original
        // bytes still exist in the exact recorded backup.
        if let Some(previous) = &member.previous {
            if !matches_content(&member.backup, previous) {
                unresolved.push(format!(
                    "Missing or changed backup; output retained: {}",
                    member.backup.display()
                ));
                continue;
            }
        }
        if member.state == "published" && !absent(&member.destination) {
            if !matches_content(&member.destination, &member.candidate) {
                unresolved.push(format!(
                    "Changed candidate preserved: {}",
                    member.destination.display()
                ));
                continue;
            }
            if let Err(error) = fs::remove_file(&member.destination) {
                unresolved.push(error.to_string());
                continue;
            }
        }
        if !absent(&member.destination) {
            unresolved.push(format!(
                "Recovery destination is not empty: {}",
                member.destination.display()
            ));
            continue;
        }
        if let Some(previous) = &member.previous {
            if let Err(error) = move_absent(&member.backup, &member.destination) {
                unresolved.push(error.to_string());
                continue;
            }
            if !matches_content(&member.destination, previous) {
                unresolved.push(format!(
                    "Restored output failed verification: {}",
                    member.destination.display()
                ));
            }
        }
    }
    unresolved
}

fn run_tool(
    executable: &Path,
    args: &[String],
    cwd: &Path,
    log: &Path,
    timeout: u64,
) -> Result<()> {
    #[cfg(windows)]
    {
        windows_runner::run(executable, args, cwd, log, timeout)
    }
    #[cfg(not(windows))]
    {
        checked(executable, false)?;
        checked(cwd, true)?;
        let output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(log)
            .map_err(|error| io(log, error))?;
        let error = output.try_clone().map_err(|error| io(log, error))?;
        let mut command = std::process::Command::new(executable);
        command
            .args(args)
            .current_dir(cwd)
            .env_remove("NSISDIR")
            .env_remove("NSIS_CONFIG")
            .stdin(std::process::Stdio::null())
            .stdout(output)
            .stderr(error);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn().map_err(|error| io(executable, error))?;
        let started = Instant::now();
        loop {
            match child.try_wait().map_err(|error| io(executable, error))? {
                Some(status) if status.success() => return Ok(()),
                Some(status) => {
                    return Err(invalid(format!(
                        "Compiler exited {status}; log {}",
                        log.display()
                    )))
                }
                None => {
                    if started.elapsed() > Duration::from_secs(timeout) {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(invalid(format!(
                            "Compiler timed out; private inputs/logs retained at {}",
                            log.display()
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_refuses_distinct_authored_source_roots_before_touching_outputs() {
        let root = tempfile::tempdir().unwrap();
        let setup_source = root.path().join("setup-source");
        let paf_source = root.path().join("paf-source");
        fs::create_dir(&setup_source).unwrap();
        fs::create_dir(&paf_source).unwrap();
        let setup = root.path().join("Fixture-Setup.exe");
        let paf = root.path().join("Fixture.paf.exe");
        fs::write(&setup, b"prior Setup").unwrap();
        fs::write(&paf, b"prior PAF").unwrap();
        let request: BuildRequest = serde_json::from_value(serde_json::json!({
            "portable": {
                "appId": "FixturePortable", "version": "1.0.0",
                "sourceRoot": paf_source, "output": paf
            },
            "setup": {
                "sourceRoot": setup_source,
                "manifestText": "not read", "format": "toml", "output": setup,
                "runtimeTemplate": "not opened", "signingKey": "not opened",
                "keyId": "fixture"
            },
            "timeoutSeconds": 1
        }))
        .unwrap();
        let error = compile(request).unwrap_err().to_string();
        assert!(error.contains("Both packages must use the same source folder"));
        assert_eq!(fs::read(&setup).unwrap(), b"prior Setup");
        assert_eq!(fs::read(&paf).unwrap(), b"prior PAF");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 4);
    }

    #[test]
    fn cancelled_portable_or_both_build_keeps_inputs_and_outputs_untouched() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        fs::create_dir(&source).unwrap();
        let sample = source.join("sample.txt");
        fs::write(&sample, b"input").unwrap();
        let paf = root.path().join("Fixture.paf.exe");
        let setup = root.path().join("Fixture-Setup.exe");
        fs::write(&paf, b"prior PAF").unwrap();
        fs::write(&setup, b"prior Setup").unwrap();
        for both in [false, true] {
            let request: BuildRequest = serde_json::from_value(serde_json::json!({
                "portable": {
                    "appId": "FixturePortable", "version": "1.0.0",
                    "sourceRoot": source, "output": paf
                },
                "setup": both.then(|| serde_json::json!({
                    "manifestText": "not read", "format": "toml", "output": setup,
                    "runtimeTemplate": "not opened", "signingKey": "not opened",
                    "keyId": "fixture"
                })),
                "timeoutSeconds": 1
            }))
            .unwrap();
            let gate = crate::BuildControl::default();
            assert_eq!(gate.request_cancel(), crate::CancelBuild::Requested);
            assert!(matches!(
                compile_controlled(request, &gate),
                Err(Error::Cancelled)
            ));
            assert_eq!(fs::read(&paf).unwrap(), b"prior PAF");
            assert_eq!(fs::read(&setup).unwrap(), b"prior Setup");
            assert_eq!(fs::read(&sample).unwrap(), b"input");
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 3);
        }
    }

    #[test]
    fn ini_read_checks_the_byte_limit_before_decoding() {
        let root = tempfile::tempdir().unwrap();
        for name in ["appinfo.ini", "installer.ini"] {
            let path = root.path().join(name);
            fs::write(&path, vec![b'a'; MAX_CONFIG_BYTES]).unwrap();
            assert_eq!(read_ini(&path).unwrap().len(), MAX_CONFIG_BYTES);
            fs::write(&path, vec![0xff; MAX_CONFIG_BYTES + 1]).unwrap();
            assert!(read_ini(&path).unwrap_err().to_string().contains("1 MiB"));
        }
    }

    #[test]
    fn paired_build_excludes_signing_keys_before_capture() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("payload");
        let nested = source.join("private");
        fs::create_dir_all(&nested).unwrap();
        let key = nested.join("release.key");
        fs::write(&key, b"fixture").unwrap();
        assert!(check_key_location(&source, &key).is_err());
        let external = root.path().join("release.key");
        fs::rename(&key, &external).unwrap();
        check_key_location(&source, &external).unwrap();
        fs::hard_link(&external, &key).unwrap();
        assert!(check_key_location(&source, &external).is_err());
    }

    #[test]
    fn rollback_requires_intact_backup_before_removing_candidate() {
        let root = tempfile::tempdir().unwrap();
        let destination = root.path().join("output");
        let backup = root.path().join("backup");
        fs::write(&destination, b"old").unwrap();
        let previous = output_identity(&destination).unwrap();
        fs::write(&destination, b"candidate").unwrap();
        let candidate = output_identity(&destination).unwrap();
        let member = Publication {
            destination: destination.clone(),
            prepared: root.path().join("prepared"),
            backup: backup.clone(),
            previous: Some(previous),
            candidate,
            state: "published".into(),
        };
        assert!(!restore_publication(std::slice::from_ref(&member)).is_empty());
        assert_eq!(fs::read(&destination).unwrap(), b"candidate");
        fs::write(&backup, b"wrong").unwrap();
        assert!(!restore_publication(&[member]).is_empty());
        assert_eq!(fs::read(&destination).unwrap(), b"candidate");
        assert_eq!(fs::read(&backup).unwrap(), b"wrong");
    }
    #[test]
    fn rollback_preserves_changed_candidate_and_restores_exact_original() {
        let root = tempfile::tempdir().unwrap();
        let destination = root.path().join("output");
        let backup = root.path().join("backup");
        fs::write(&backup, b"old").unwrap();
        let previous = output_identity(&backup).unwrap();
        fs::write(&destination, b"candidate").unwrap();
        let candidate = output_identity(&destination).unwrap();
        let member = Publication {
            destination: destination.clone(),
            prepared: root.path().join("prepared"),
            backup: backup.clone(),
            previous: Some(previous),
            candidate,
            state: "published".into(),
        };
        fs::write(&destination, b"foreign change").unwrap();
        assert!(!restore_publication(std::slice::from_ref(&member)).is_empty());
        assert_eq!(fs::read(&destination).unwrap(), b"foreign change");
        assert_eq!(fs::read(&backup).unwrap(), b"old");
        fs::write(&destination, b"candidate").unwrap();
        assert!(restore_publication(&[member]).is_empty());
        assert_eq!(fs::read(&destination).unwrap(), b"old");
        assert!(!backup.exists());
    }
    #[test]
    fn absent_output_consent_never_overwrites_existing_bytes() {
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("Demo.paf.exe");
        fs::write(&output, b"prior").unwrap();
        assert!(check_expected(&output, &[]).is_err());
        assert_eq!(fs::read(&output).unwrap(), b"prior");
        let consent = output_identity(&output).unwrap();
        assert!(check_expected(&output, std::slice::from_ref(&consent)).is_ok());
        fs::write(&output, b"changed").unwrap();
        assert!(check_expected(&output, &[consent]).is_err());
    }
    #[test]
    fn no_replace_move_preserves_late_arrival() {
        let root = tempfile::tempdir().unwrap();
        let staged = root.path().join("candidate");
        let output = root.path().join("Demo.paf.exe");
        fs::write(&staged, b"candidate").unwrap();
        fs::write(&output, b"late foreign output").unwrap();
        assert!(move_absent(&staged, &output).is_err());
        assert_eq!(fs::read(output).unwrap(), b"late foreign output");
        assert_eq!(fs::read(staged).unwrap(), b"candidate");
    }
    #[test]
    fn pair_preparation_failure_keeps_existing_pair() {
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("Demo.paf.exe");
        let receipt = receipt_path(&output);
        fs::write(&output, b"prior installer").unwrap();
        fs::write(&receipt, b"prior receipt").unwrap();
        let expected = vec![
            output_identity(&output).unwrap(),
            output_identity(&receipt).unwrap(),
        ];
        let new = root.path().join("new");
        fs::write(&new, b"new installer").unwrap();
        assert!(publish(
            &[
                (new, output.clone()),
                (root.path().join("missing"), receipt.clone())
            ],
            &expected,
            &root.path().join("map.json")
        )
        .is_err());
        assert_eq!(fs::read(output).unwrap(), b"prior installer");
        assert_eq!(fs::read(receipt).unwrap(), b"prior receipt");
    }

    #[cfg(windows)]
    fn interruption_pairs(root: &Path, count: usize) -> Vec<(PathBuf, PathBuf)> {
        [
            "Demo.paf.exe",
            "Demo.paf.exe.build.json",
            "Setup.exe",
            "Setup.exe.build.json",
        ]
        .into_iter()
        .take(count)
        .enumerate()
        .map(|(index, name)| (root.join(format!("input-{index}")), root.join(name)))
        .collect()
    }

    #[cfg(windows)]
    #[test]
    fn portable_publication_interruption_worker() {
        let Some(root) = std::env::var_os("APPWRAP_TEST_PORTABLE_INTERRUPTION_ROOT") else {
            return;
        };
        let mode = std::env::var("APPWRAP_TEST_PORTABLE_INTERRUPTION_POINT").unwrap();
        let root = PathBuf::from(root);
        let count = if root.join("input-3").is_file() { 4 } else { 2 };
        let pairs = interruption_pairs(&root, count);
        let expected: Vec<_> = pairs
            .iter()
            .map(|(_, destination)| output_identity(destination).unwrap())
            .collect();
        publish_with_journal(
            &pairs,
            &expected,
            &root.join("publication.json"),
            |path, map| {
                let stop = match (mode.as_str(), map.members[0].state.as_str()) {
                    ("before-first-record", "prepared") => Some(71),
                    ("before-backup-record", "backedUp") => Some(72),
                    _ => None,
                };
                if let Some(code) = stop {
                    // Exit without unwinding or running the lock guards. This
                    // fixture does not simulate a machine reboot or power loss.
                    std::process::exit(code);
                }
                write(path, &serde_json::to_vec_pretty(map)?)
            },
        )
        .unwrap();
        panic!("interruption worker reached the end of publication");
    }

    #[cfg(windows)]
    #[test]
    fn portable_interruption_between_journal_writes_retains_evidence_and_blocks_retry() {
        for count in [2, 4] {
            for (point, code) in [("before-first-record", 71), ("before-backup-record", 72)] {
                let root = tempfile::tempdir().unwrap();
                let pairs = interruption_pairs(root.path(), count);
                let journal = root.path().join("publication.json");
                for (index, (input, destination)) in pairs.iter().enumerate() {
                    fs::write(input, format!("candidate-content-{index}")).unwrap();
                    fs::write(destination, format!("previous-content-{index}")).unwrap();
                }
                let identities = |use_candidate: bool| -> Vec<_> {
                    pairs
                        .iter()
                        .map(|(input, destination)| {
                            output_identity(if use_candidate { input } else { destination })
                                .unwrap()
                        })
                        .collect()
                };
                let previous = identities(false);
                let candidates = identities(true);
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "portable::build::tests::portable_publication_interruption_worker",
                    ])
                    .env("APPWRAP_TEST_PORTABLE_INTERRUPTION_ROOT", root.path())
                    .env("APPWRAP_TEST_PORTABLE_INTERRUPTION_POINT", point)
                    .status()
                    .unwrap();
                assert_eq!(status.code(), Some(code));

                let snapshot = || -> Vec<OutputIdentity> {
                    let mut paths: Vec<_> = fs::read_dir(root.path())
                        .unwrap()
                        .map(|entry| entry.unwrap().path())
                        .collect();
                    paths.sort();
                    paths
                        .into_iter()
                        .map(|path| output_identity(&path).unwrap())
                        .collect()
                };
                let evidence = snapshot();
                let candidate_siblings: Vec<_> = evidence
                    .iter()
                    .filter(|item| {
                        item.path
                            .file_name()
                            .unwrap()
                            .to_string_lossy()
                            .starts_with(".appwrap-candidate-")
                    })
                    .collect();
                let backups: Vec<_> = evidence
                    .iter()
                    .filter(|item| {
                        item.path
                            .file_name()
                            .unwrap()
                            .to_string_lossy()
                            .starts_with(".appwrap-pair-")
                    })
                    .collect();
                assert_eq!(candidate_siblings.len(), count);
                for (index, (input, destination)) in pairs.iter().enumerate() {
                    assert_eq!(output_identity(input).unwrap(), candidates[index]);
                    let sibling = candidate_siblings
                        .iter()
                        .find(|item| {
                            item.path
                                .file_name()
                                .unwrap()
                                .to_string_lossy()
                                .ends_with(&format!("-{index}"))
                        })
                        .unwrap();
                    assert!(matches_content(&sibling.path, &candidates[index]));
                    assert!(destination.with_extension("appwrap-publish.lock").is_file());
                    if code == 72 && index == 0 {
                        assert!(!destination.exists());
                    } else {
                        assert_eq!(output_identity(destination).unwrap(), previous[index]);
                    }
                }
                if code == 71 {
                    assert!(!journal.exists());
                    assert!(backups.is_empty());
                } else {
                    assert_eq!(backups.len(), 1);
                    let record: RecoveryMap =
                        serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap();
                    assert_eq!(record.phase, "prepared");
                    assert_eq!(record.members.len(), count);
                    assert!(record
                        .members
                        .iter()
                        .all(|member| member.state == "prepared"));
                    assert_eq!(record.members[0].backup, backups[0].path);
                    assert_eq!(record.members[0].previous.as_ref(), Some(&previous[0]));
                    assert!(matches_content(&backups[0].path, &previous[0]));
                }

                let error = publish(&pairs, &previous, &journal).unwrap_err();
                assert!(error.to_string().contains("another or unfinished build"));
                assert_eq!(snapshot(), evidence, "retry must not change any evidence");
            }
        }
    }

    #[test]
    fn complete_pair_is_regular_and_journaled() {
        let root = tempfile::tempdir().unwrap();
        let installer = root.path().join("new-installer");
        let record = root.path().join("new-receipt");
        fs::write(&installer, b"installer").unwrap();
        fs::write(&record, b"receipt").unwrap();
        let output = root.path().join("Demo.paf.exe");
        let receipt = receipt_path(&output);
        let journal = root.path().join("publication.json");
        publish(
            &[(installer, output.clone()), (record, receipt.clone())],
            &[],
            &journal,
        )
        .unwrap();
        assert_eq!(output_identity(&output).unwrap().bytes, 9);
        assert_eq!(output_identity(&receipt).unwrap().bytes, 7);
        let map: RecoveryMap = serde_json::from_slice(&fs::read(journal).unwrap()).unwrap();
        assert_eq!(map.phase, "complete");
        assert!(map.members.iter().all(|member| member.state == "published"));
        let summary = summarize_publication_journal(&serde_json::to_vec(&map).unwrap()).unwrap();
        assert_eq!(summary.recorded_phase, "complete");
        assert_eq!(summary.member_count, 2);
        assert_eq!(summary.recorded_published_count, 2);
        assert_eq!(summary.previous_identity_count, 0);
    }

    #[test]
    fn journal_summary_is_bounded_strict_and_never_exposes_path_strings() {
        let member = serde_json::json!({
            "destination": "not-read/install.exe",
            "prepared": "not-read/prepared.exe",
            "backup": "not-read/backup.exe",
            "candidate": {"path": "not-read/candidate.exe", "bytes": 9, "sha256": "a".repeat(64)},
            "previous": null,
            "state": "published"
        });
        let mut receipt = member.clone();
        receipt["destination"] = "not-read/receipt.json".into();
        let map = serde_json::json!({
            "schemaVersion": 1,
            "phase": "recoveryRequired",
            "members": [member, receipt]
        });
        let summarize = |map: &serde_json::Value| {
            summarize_publication_journal(&serde_json::to_vec(map).unwrap())
        };
        let summary = summarize(&map).unwrap();
        assert_eq!(summary.recorded_phase, "recoveryRequired");
        assert!(summary.limitation.contains("not verified"));
        assert!(!serde_json::to_string(&summary)
            .unwrap()
            .contains("not-read"));
        for (key, replacement) in [
            ("phase", "unknown".into()),
            ("schemaVersion", 2.into()),
            ("members", serde_json::json!([])),
            ("unknown", "not-read/unknown".into()),
        ] {
            let mut bad = map.clone();
            bad[key] = replacement;
            assert!(!summarize(&bad)
                .unwrap_err()
                .to_string()
                .contains("not-read"));
        }
        let mut missing_previous = map.clone();
        missing_previous["members"][0]
            .as_object_mut()
            .unwrap()
            .remove("previous");
        assert!(summarize(&missing_previous).is_err());
        let mut bad_digest = map.clone();
        bad_digest["members"][0]["candidate"]["sha256"] = "invalid".into();
        assert!(summarize(&bad_digest).is_err());
        let mut incomplete = map.clone();
        incomplete["phase"] = "complete".into();
        incomplete["members"][0]["state"] = "prepared".into();
        assert!(summarize(&incomplete).is_err());
        assert!(
            summarize_publication_journal(br#"{"phase":"complete","phase":"prepared"}"#).is_err()
        );
        assert!(
            summarize_publication_journal(&vec![b' '; MAX_PUBLICATION_JOURNAL_BYTES + 1])
                .unwrap_err()
                .to_string()
                .contains("exceeds 1 MiB")
        );
    }

    #[test]
    fn standard_and_both_share_installer_and_receipt_reservations() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let setup = dir.join("Demo.exe");
        let setup_receipt = dir.join("Demo.build.json");
        let paf = dir.join("Demo.paf.exe");
        let paf_receipt = receipt_path(&paf);
        let staged = dir.join("staged");
        let staged_receipt = dir.join("staged-receipt");
        fs::write(&staged, b"installer").unwrap();
        fs::write(&staged_receipt, b"receipt").unwrap();
        let pairs = [
            (staged.clone(), paf.clone()),
            (staged_receipt.clone(), paf_receipt),
            (staged.clone(), setup.clone()),
            (staged_receipt.clone(), setup_receipt.clone()),
        ];
        let journal = dir.join("publication.json");
        // Both refuses another writer's receipt reservation even though its
        // installer locks are unrelated and no destination yet exists.
        let held = PublicationLocks::acquire([setup_receipt.as_path()]).unwrap();
        let error = publish(&pairs, &[], &journal).unwrap_err();
        assert!(error.to_string().contains("another or unfinished build"));
        assert!(!journal.exists());
        assert!(!setup.exists());
        assert!(!paf.exists());
        assert!(!setup.with_extension("appwrap-publish.lock").exists());
        assert!(setup_receipt
            .with_extension("appwrap-publish.lock")
            .exists());
        drop(held);
        // While Both owns all four destinations, Standard cannot publish
        // the same installer or an independently isolated receipt overlap.
        publish_with_journal(&pairs, &[], &journal, |path, map| {
            if map.phase == "prepared" && map.members.iter().all(|m| m.state == "prepared") {
                for (installer, record) in [
                    (setup.clone(), dir.join("disjoint.json")),
                    (dir.join("Other.exe"), setup_receipt.clone()),
                ] {
                    let error = crate::publish_verified_pair(
                        &staged,
                        &installer,
                        &staged_receipt,
                        &record,
                        false,
                        "overlap",
                    )
                    .unwrap_err();
                    assert!(error.to_string().contains("another or unfinished build"));
                    assert!(!installer.exists());
                    assert!(!record.exists());
                }
                let independent = dir.join("independent");
                fs::create_dir(&independent).unwrap();
                fs::copy(&staged, independent.join("staged")).unwrap();
                fs::copy(&staged_receipt, independent.join("staged-receipt")).unwrap();
                crate::publish_verified_pair(
                    &independent.join("staged"),
                    &independent.join("Demo.exe"),
                    &independent.join("staged-receipt"),
                    &independent.join("Demo.build.json"),
                    false,
                    "independent",
                )
                .unwrap();
            }
            write(path, &serde_json::to_vec_pretty(map)?)
        })
        .unwrap();
        for (_, destination) in pairs {
            assert!(destination.is_file());
            assert!(!destination.with_extension("appwrap-publish.lock").exists());
        }
    }

    #[test]
    fn final_journal_failure_restores_both_outputs_and_receipts() {
        for (change_output, fail_recovery_write, no_space) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (false, true, true),
        ] {
            let root = tempfile::tempdir().unwrap();
            let journal = root.path().join("publication.json");
            let mut pairs = Vec::new();
            let mut previous = Vec::new();
            for (index, name) in ["Setup.exe", "Setup.json", "Demo.paf.exe", "Demo.paf.json"]
                .into_iter()
                .enumerate()
            {
                let destination = root.path().join(name);
                let candidate = root.path().join(format!("candidate-{index}"));
                // Include both replaced members and a newly created member.
                if index != 3 {
                    fs::write(&destination, format!("previous-{index}")).unwrap();
                    previous.push(output_identity(&destination).unwrap());
                }
                fs::write(&candidate, format!("current-{index}")).unwrap();
                pairs.push((candidate, destination));
            }
            let error = publish_with_journal(&pairs, &previous, &journal, |path, map| {
                if map.phase == "complete" {
                    for (index, (_, destination)) in pairs.iter().enumerate() {
                        assert_eq!(
                            fs::read(destination).unwrap(),
                            format!("current-{index}").into_bytes()
                        );
                    }
                    if change_output {
                        fs::write(&pairs[2].1, b"foreign change").unwrap();
                    }
                    if no_space {
                        // Same OS error category as a real ENOSPC, without filling the host disk.
                        let code = if cfg!(windows) { 112 } else { 28 };
                        let error = std::io::Error::from_raw_os_error(code);
                        assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
                        return Err(io(path, error));
                    }
                    return Err(invalid("Injected completion journal write failure"));
                }
                if fail_recovery_write && map.phase == "rolledBack" {
                    return Err(invalid("Injected recovery journal write failure"));
                }
                write(path, &serde_json::to_vec_pretty(map)?)
            })
            .unwrap_err()
            .to_string();
            if no_space {
                assert!(error.contains("Publication stopped: I/O error"));
            } else {
                assert!(error.contains("Injected completion journal write failure"));
            }
            let map: RecoveryMap = serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap();
            let summary = summarize_publication_journal(&fs::read(&journal).unwrap()).unwrap();
            assert_eq!(summary.recorded_phase, map.phase);
            assert_eq!(summary.member_count, 4);
            assert_eq!(summary.previous_identity_count, 3);
            assert!(!pairs[3].1.exists());
            for (index, expected) in previous.iter().enumerate() {
                if change_output && index == 2 {
                    assert_eq!(fs::read(&expected.path).unwrap(), b"foreign change");
                    assert!(matches_content(&map.members[index].backup, expected));
                    assert_eq!(map.phase, "recoveryRequired");
                    assert!(error.contains("recovery phase recoveryRequired"));
                    assert!(expected
                        .path
                        .with_extension("appwrap-publish.lock")
                        .exists());
                } else {
                    assert_eq!(&output_identity(&expected.path).unwrap(), expected);
                }
            }
            if fail_recovery_write {
                assert_eq!(map.phase, "prepared");
                assert!(error.contains("may be stale"));
            } else if !change_output {
                assert_eq!(map.phase, "rolledBack");
                assert!(error.contains("recovery phase rolledBack"));
            }
        }
    }

    #[test]
    fn metadata_interpolation_is_never_compiler_code() {
        assert!(checked_literal_ini("[Details]\nName=Example\n").is_ok());
        for text in [
            "[Details]\nName=${NSISDIR}",
            "[Details]\nName=\"\n!system cmd",
            "!include evil.nsh",
        ] {
            assert!(checked_literal_ini(text).is_err());
        }
    }
}
