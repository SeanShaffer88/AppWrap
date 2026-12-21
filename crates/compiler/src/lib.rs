//! Offline compiler for signed, self-contained AppWrap installers.
//!
//! The compiler never executes payload files. It validates every source path,
//! hashes every input, writes an atomic AWRAP archive, and appends that archive
//! to a reviewed runtime template.

mod build_control;
pub mod portable;
pub use build_control::{BuildControl, CancelBuild};
mod signing;

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use appwrap_core::archive::{
    append_overlay, asset_archive_path, payload_archive_path, read_overlay, validate_archive_path,
    ArchiveCipher, ArchiveReader, ArchiveWriter,
};
use appwrap_core::crypto::{hardware_key, parse_signing_key};
use appwrap_core::error::IoContext;
use appwrap_core::integrity::sha256_file;
use appwrap_core::manifest::ManifestFormat;
use appwrap_core::{Error, PackageManifest, Result};
use serde::Serialize;

pub use signing::{sign_authenticode, verify_authenticode, SigningToolOptions};

#[derive(Debug, Clone)]
pub struct CompileOptions {
    pub manifest_path: PathBuf,
    pub source_root: PathBuf,
    pub output: PathBuf,
    pub runtime_template: PathBuf,
    pub signing_key: PathBuf,
    pub key_id: String,
    pub hardware_id: Option<String>,
    pub hardware_secret: Option<String>,
    pub overwrite: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompileResult {
    pub output: PathBuf,
    pub sha256: String,
    pub bytes: u64,
    pub manifest_sha256: String,
    pub archive_sha256: String,
    pub public_key: String,
    pub key_id: String,
    pub build_record: PathBuf,
    pub elapsed_ms: u64,
    pub inputs: Vec<BuildInputRecord>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BuildInputRecord {
    source: String,
    destination: String,
    size: u64,
    sha256: String,
}

#[derive(Debug, Clone, Serialize)]
struct BuildRecord {
    schema_version: u32,
    created_at: u64,
    app_id: String,
    name: String,
    version: String,
    output: PathBuf,
    output_sha256: String,
    archive_sha256: String,
    manifest_sha256: String,
    public_key: String,
    key_id: String,
    compression: String,
    encrypted: bool,
    file_count: usize,
    payload_bytes: u64,
    inputs: Vec<BuildInputRecord>,
}

pub fn compile(options: CompileOptions) -> Result<CompileResult> {
    let manifest_text =
        fs::read_to_string(&options.manifest_path).context(&options.manifest_path)?;
    let format = ManifestFormat::from_path(&options.manifest_path);
    compile_text(options, &manifest_text, format)
}

/// Compiles an in-memory manifest without creating a temporary source file.
pub fn compile_text(
    options: CompileOptions,
    manifest_text: &str,
    format: ManifestFormat,
) -> Result<CompileResult> {
    compile_text_with_progress(options, manifest_text, format, |_| {})
}

/// Compiles an installer while reporting coarse, truthful progress phases.
/// The callback never receives paths, credentials, or payload contents.
pub fn compile_text_with_progress(
    options: CompileOptions,
    manifest_text: &str,
    format: ManifestFormat,
    progress: impl Fn(&'static str),
) -> Result<CompileResult> {
    compile_text_controlled(
        options,
        manifest_text,
        format,
        &BuildControl::default(),
        progress,
    )
}

/// Compile with cooperative cancellation until verified output publication begins.
pub fn compile_text_controlled(
    options: CompileOptions,
    manifest_text: &str,
    format: ManifestFormat,
    control: &BuildControl,
    progress: impl Fn(&'static str),
) -> Result<CompileResult> {
    prepare_setup(options, manifest_text, format, control, progress, true)
}

/// Maximum size of a caller-validated fallback ICO for the generated Setup wizard.
pub const MAX_SETUP_WIZARD_ICON_BYTES: usize = 1024 * 1024;
const GENERATED_SETUP_WIZARD_ICON: &str = "__appwrap_generated__/setup-wizard.ico";

/// Build-only results from the same validated executable resource inspection.
/// The compiler verifies the observed source identity against captured payload
/// bytes; it does not write this metadata into the saved project.
#[derive(Debug, Clone, Copy)]
pub struct GeneratedWizardIcon<'a> {
    pub ico_bytes: &'a [u8],
    pub source_relative: &'a Path,
    pub source_bytes: u64,
    pub source_sha256: &'a str,
}

/// Compile Setup with optional, caller-validated ICO bytes as wizard branding.
/// An explicit manifest `branding.icon` takes precedence. Pass `None` to use
/// ordinary default branding. The compiler bounds the buffer and checks the
/// ICO directory header; the caller validates the actual icon image payloads.
/// The icon is embedded in the output archive only: the manifest text
/// is not rewritten, no icon is staged in input directories, and the PE icon is unchanged.
pub fn compile_text_controlled_with_wizard_icon(
    options: CompileOptions,
    manifest_text: &str,
    format: ManifestFormat,
    control: &BuildControl,
    progress: impl Fn(&'static str),
    generated_icon: Option<GeneratedWizardIcon<'_>>,
) -> Result<CompileResult> {
    prepare_setup_with_wizard_icon(
        options,
        manifest_text,
        format,
        control,
        progress,
        true,
        generated_icon,
    )
}

fn prepare_setup(
    options: CompileOptions,
    manifest_text: &str,
    format: ManifestFormat,
    control: &BuildControl,
    progress: impl Fn(&'static str),
    final_output: bool,
) -> Result<CompileResult> {
    prepare_setup_with_wizard_icon(
        options,
        manifest_text,
        format,
        control,
        progress,
        final_output,
        None,
    )
}

fn prepare_setup_with_wizard_icon(
    options: CompileOptions,
    manifest_text: &str,
    format: ManifestFormat,
    control: &BuildControl,
    progress: impl Fn(&'static str),
    final_output: bool,
    generated_icon: Option<GeneratedWizardIcon<'_>>,
) -> Result<CompileResult> {
    let started = std::time::Instant::now();
    control.checkpoint()?;
    progress("validating");
    if manifest_text.len() > 4 * 1024 * 1024 {
        return Err(Error::Validation("package manifest exceeds 4 MiB".into()));
    }
    let mut manifest = PackageManifest::parse(manifest_text, format)?;
    let mut wizard_icon = generated_icon
        .filter(|_| manifest.branding.icon.is_none())
        .map(|candidate| prepare_wizard_icon(&manifest, candidate))
        .transpose()?;
    let source_root = canonical_directory(&options.source_root)?;
    validate_options(&options, &manifest, &source_root)?;
    let runtime_template = canonical_file(&options.runtime_template)?;
    let signing_key = parse_signing_key(&options.signing_key)?;
    let output_parent = options
        .output
        .parent()
        .ok_or_else(|| Error::Validation("output path has no parent".into()))?;
    fs::create_dir_all(output_parent).context(output_parent)?;
    if options.output.exists() && !options.overwrite {
        return Err(Error::Validation(
            "output already exists; pass overwrite only after reviewing it".into(),
        ));
    }

    let cipher = match &manifest.security.hardware_binding {
        Some(binding) => {
            let hardware_id = options.hardware_id.as_deref().ok_or_else(|| {
                Error::Validation(
                    "hardware-bound packages require --hardware-id at compile time".into(),
                )
            })?;
            Some(hardware_key(
                binding,
                hardware_id,
                options.hardware_secret.as_deref(),
            )?)
        }
        None => None,
    };

    let work_id = format!(
        "{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let archive_path = output_parent.join(format!(".appwrap-{work_id}.awpkg"));
    let payload_path = output_parent.join(format!(".appwrap-{work_id}.payload"));
    let temporary_output = output_parent.join(format!(".appwrap-{work_id}.exe"));
    let temporary_record = output_parent.join(format!(".appwrap-{work_id}.build.tmp"));
    // Remove this build's staging files when it returns. An abrupt exit
    // leaves them for inspection; a path prefix or PID is not permission
    // for a later process to remove them.
    let _work_files = WorkFiles(vec![
        archive_path.clone(),
        payload_path.clone(),
        temporary_output.clone(),
        temporary_record.clone(),
    ]);
    let verify_cipher: Option<ArchiveCipher> = cipher.clone();
    let mut writer = ArchiveWriter::new(
        &payload_path,
        manifest.compression.algorithm,
        manifest.compression.chunk_size,
        manifest.compression.level,
        cipher,
    )?;

    let mut used_paths = BTreeSet::new();
    let mut input_records = Vec::with_capacity(manifest.files.len());
    progress("reading-inputs");
    for (index, file) in manifest.files.iter_mut().enumerate() {
        control.checkpoint()?;
        let source = safe_source(&source_root, &file.source)?;
        let archive_path = payload_archive_path(&file.destination)?;
        if !used_paths.insert(archive_path.clone()) {
            return Err(Error::Validation(format!(
                "duplicate archive destination '{archive_path}'"
            )));
        }
        let metadata = fs::metadata(&source).context(&source)?;
        if let Some(expected) = &file.sha256 {
            let actual = sha256_file(&source)?;
            let expected_bytes = hex::decode(expected).map_err(|_| {
                Error::Validation(format!("invalid SHA-256 for '{}'", file.source.display()))
            })?;
            if actual != expected_bytes.as_slice() || expected_bytes.len() != 32 {
                return Err(Error::Integrity(format!(
                    "source hash mismatch for '{}'",
                    file.source.display()
                )));
            }
        }
        if let Some(expected) = file.size {
            if expected != metadata.len() {
                return Err(Error::Integrity(format!(
                    "source size mismatch for '{}'",
                    file.source.display()
                )));
            }
        }
        writer.add_file(&source, &archive_path)?;
        let entry = writer
            .entries()
            .iter()
            .rev()
            .find(|entry| entry.path == archive_path)
            .ok_or_else(|| Error::message("compiler did not record the payload file"))?;
        let file_hash = entry.file_hash;
        if let Some(icon) = wizard_icon.as_mut() {
            let source_path = file.source.to_string_lossy().replace('\\', "/");
            if source_path.eq_ignore_ascii_case(&icon.source_relative) {
                if entry.full_size != icon.source_bytes || file_hash != icon.source_sha256 {
                    return Err(Error::Integrity(
                        "The executable changed after icon inspection. Inspect it again before building."
                            .into(),
                    ));
                }
                icon.source_captured = true;
            }
        }
        file.size = Some(metadata.len());
        file.sha256 = Some(hex::encode(file_hash));
        input_records.push(BuildInputRecord {
            source: source.to_string_lossy().into_owned(),
            destination: file.destination.clone(),
            size: metadata.len(),
            sha256: hex::encode(file_hash),
        });
        let _ = index;
    }

    progress("compressing-archive");
    for asset in manifest.all_relative_assets() {
        control.checkpoint()?;
        let source = safe_source(&source_root, &asset)?;
        let archive_path = asset_archive_path(&asset)?;
        if !used_paths.insert(archive_path.clone()) {
            continue;
        }
        writer.add_file(&source, &archive_path)?;
    }

    control.checkpoint()?;
    if let Some(icon) = wizard_icon {
        if !icon.source_captured {
            return Err(Error::Validation(
                "The detected icon does not belong to an executable in the Setup payload.".into(),
            ));
        }
        if !used_paths.insert(icon.archive_path.clone()) {
            return Err(Error::Validation(
                "Reserved Setup wizard icon path is already in use.".into(),
            ));
        }
        writer.add_bytes(icon.bytes, &icon.archive_path)?;
        manifest.branding.icon = Some(icon.relative_path);
    }
    let built = writer.finish(&manifest, &archive_path)?;
    control.checkpoint()?;
    progress("signing");
    let (overlay, _) = append_overlay(
        &runtime_template,
        &archive_path,
        &temporary_output,
        &signing_key,
        &options.key_id,
    )?;
    control.checkpoint()?;
    progress("verifying-output");
    // Prove the finished installer is sound before it can replace a previous
    // one: the signature verifies under the key used here, the embedded
    // archive is the one just written, and every chunk hash checks out.
    verify_built_installer(
        &temporary_output,
        &signing_key.verifying_key().to_bytes(),
        &built.archive_hash,
        verify_cipher.as_ref(),
    )?;
    let output_hash = sha256_file(&temporary_output)?;
    let output_bytes = fs::metadata(&temporary_output)
        .context(&temporary_output)?
        .len();
    let build_record_path = options.output.with_extension("build.json");
    let record = BuildRecord {
        schema_version: 1,
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        app_id: manifest.package.id.clone(),
        name: manifest.package.name.clone(),
        version: manifest.package.version.to_string(),
        output: options.output.clone(),
        output_sha256: hex::encode(output_hash),
        archive_sha256: hex::encode(built.archive_hash),
        manifest_sha256: hex::encode(overlay.manifest_hash),
        public_key: hex::encode(overlay.public_key.to_bytes()),
        key_id: overlay.key_id.clone(),
        compression: manifest.compression.algorithm.label().into(),
        encrypted: manifest.security.hardware_binding.is_some(),
        file_count: manifest.files.len(),
        payload_bytes: manifest.files.iter().filter_map(|file| file.size).sum(),
        inputs: input_records.clone(),
    };
    let record_json = serde_json::to_vec_pretty(&record)?;
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary_record)
            .context(&temporary_record)?;
        file.write_all(&record_json).context(&temporary_record)?;
        file.sync_all().context(&temporary_record)?;
    }
    progress("writing-receipt");
    if final_output {
        control.enter_publication()?;
    } else {
        // Both writes this result only inside its private stage, not to a
        // destination chosen by the user. The outer pair owns the cutoff.
        control.checkpoint()?;
    }
    publish_verified_pair(
        &temporary_output,
        &options.output,
        &temporary_record,
        &build_record_path,
        options.overwrite,
        &work_id,
    )?;
    let _ = fs::remove_file(&archive_path);
    progress("complete");
    Ok(CompileResult {
        output: options.output,
        sha256: hex::encode(output_hash),
        bytes: output_bytes,
        manifest_sha256: hex::encode(overlay.manifest_hash),
        archive_sha256: hex::encode(built.archive_hash),
        public_key: hex::encode(overlay.public_key.to_bytes()),
        key_id: overlay.key_id,
        build_record: build_record_path,
        elapsed_ms: started.elapsed().as_millis() as u64,
        inputs: input_records,
    })
}

pub fn keygen(output: impl AsRef<Path>, overwrite: bool) -> Result<String> {
    let output = output.as_ref();
    if output.exists() && !overwrite {
        return Err(Error::Validation(
            "signing key already exists; refusing to replace it".into(),
        ));
    }
    let key = appwrap_core::crypto::generate_signing_key();
    let signing_key = ed25519_dalek::SigningKey::from_bytes(&key);
    appwrap_core::crypto::save_signing_key(output, &signing_key)?;
    Ok(hex::encode(signing_key.verifying_key().to_bytes()))
}

struct WizardIcon<'a> {
    bytes: &'a [u8],
    relative_path: PathBuf,
    archive_path: String,
    source_relative: String,
    source_bytes: u64,
    source_sha256: [u8; 32],
    source_captured: bool,
}

fn prepare_wizard_icon<'a>(
    manifest: &PackageManifest,
    candidate: GeneratedWizardIcon<'a>,
) -> Result<WizardIcon<'a>> {
    let bytes = candidate.ico_bytes;
    let source_relative = candidate
        .source_relative
        .to_str()
        .ok_or_else(|| {
            Error::Validation("The detected icon source path is not valid Unicode.".into())
        })?
        .replace('\\', "/");
    validate_archive_path(&source_relative)?;
    if !candidate
        .source_relative
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
        || candidate.source_bytes == 0
    {
        return Err(Error::Validation(
            "The detected icon needs an executable source.".into(),
        ));
    }
    if candidate.source_sha256.len() != 64 {
        return Err(Error::Validation(
            "The detected icon source hash is invalid.".into(),
        ));
    }
    let source_sha256: [u8; 32] = hex::decode(candidate.source_sha256)
        .ok()
        .and_then(|hash| hash.try_into().ok())
        .ok_or_else(|| Error::Validation("The detected icon source hash is invalid.".into()))?;
    if !(6..=MAX_SETUP_WIZARD_ICON_BYTES).contains(&bytes.len()) || bytes[..4] != [0, 0, 1, 0] {
        return Err(Error::Validation(
            "Setup wizard icon must be an ICO up to 1 MiB.".into(),
        ));
    }
    let image_count = usize::from(u16::from_le_bytes([bytes[4], bytes[5]]));
    if image_count == 0 || 6 + image_count * 16 >= bytes.len() {
        return Err(Error::Validation(
            "Setup wizard icon needs a complete ICO directory.".into(),
        ));
    }
    let relative_path = PathBuf::from(GENERATED_SETUP_WIZARD_ICON);
    let archive_path = asset_archive_path(&relative_path)?;
    let normalized = archive_path.to_ascii_lowercase();
    let segment_prefix = |base: &str, candidate: &str| {
        candidate
            .strip_prefix(base)
            .is_some_and(|tail| tail.starts_with('/'))
    };
    for asset in manifest.all_relative_assets() {
        let asset = asset_archive_path(&asset)?.to_ascii_lowercase();
        if asset == normalized
            || segment_prefix(&asset, &normalized)
            || segment_prefix(&normalized, &asset)
        {
            return Err(Error::Validation("Reserved Setup wizard icon path is already in use. Use explicit branding or choose a different asset path.".into()));
        }
    }
    Ok(WizardIcon {
        bytes,
        relative_path,
        archive_path,
        source_relative,
        source_bytes: candidate.source_bytes,
        source_sha256,
        source_captured: false,
    })
}

fn validate_options(
    options: &CompileOptions,
    manifest: &PackageManifest,
    source_root: &Path,
) -> Result<()> {
    if options.key_id.is_empty()
        || options.key_id.len() > 32
        || options
            .key_id
            .bytes()
            .any(|byte| byte == 0 || byte.is_ascii_control())
    {
        return Err(Error::Validation(
            "key id must contain 1–32 printable non-NUL bytes".into(),
        ));
    }
    if options
        .output
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| !value.eq_ignore_ascii_case("exe"))
        .unwrap_or(true)
    {
        return Err(Error::Validation(
            "installer output must use an .exe extension".into(),
        ));
    }
    let receipt = options.output.with_extension("build.json");
    for protected in [
        &options.manifest_path,
        &options.runtime_template,
        &options.signing_key,
    ] {
        if same_path(&receipt, protected) || same_path(&options.output, protected) {
            return Err(Error::Validation(
                "installer or build receipt must not replace the manifest, runtime template or signing key"
                    .into(),
            ));
        }
    }
    for source in manifest
        .files
        .iter()
        .map(|file| file.source.clone())
        .chain(manifest.all_relative_assets())
    {
        let input = safe_source(source_root, &source)?;
        if same_path(&options.signing_key, &input) {
            return Err(Error::Validation(
                "a signing key must not be included as a payload file or manifest asset".into(),
            ));
        }
        if same_path(&options.output, &input) {
            return Err(Error::Validation(
                "output must not replace a payload file or manifest asset".into(),
            ));
        }
        if same_path(&receipt, &input) {
            return Err(Error::Validation(
                "installer or build receipt must not replace a payload file or manifest asset"
                    .into(),
            ));
        }
    }
    Ok(())
}

fn canonical_directory(path: &Path) -> Result<PathBuf> {
    let metadata = fs::metadata(path).context(path)?;
    if !metadata.is_dir() {
        return Err(Error::Validation(format!(
            "source root is not a directory: {}",
            path.display()
        )));
    }
    fs::canonicalize(path).context(path)
}

fn canonical_file(path: &Path) -> Result<PathBuf> {
    let metadata = fs::metadata(path).context(path)?;
    if !metadata.is_file() || metadata.len() < 2 {
        return Err(Error::Validation(format!(
            "runtime template is not a non-empty file: {}",
            path.display()
        )));
    }
    fs::canonicalize(path).context(path)
}

fn safe_source(root: &Path, relative: &Path) -> Result<PathBuf> {
    if relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(Error::Validation(format!(
            "source path must be relative: {}",
            relative.display()
        )));
    }
    let joined = root.join(relative);
    let canonical = fs::canonicalize(&joined).context(&joined)?;
    if !canonical.starts_with(root) || !canonical.is_file() {
        return Err(Error::Validation(format!(
            "source escapes the package root or is not a file: {}",
            relative.display()
        )));
    }
    Ok(canonical)
}

/// Temporary build files, deleted when the build returns.
struct WorkFiles(Vec<PathBuf>);

impl Drop for WorkFiles {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

fn verify_built_installer(
    installer: &Path,
    public_key: &[u8; 32],
    archive_hash: &[u8; 32],
    cipher: Option<&ArchiveCipher>,
) -> Result<()> {
    let overlay = read_overlay(installer)?;
    if !overlay.verify_signature(&[*public_key])? {
        return Err(Error::Integrity(
            "the built installer is not signed by the selected key".into(),
        ));
    }
    if &overlay.archive_hash != archive_hash {
        return Err(Error::Integrity(
            "the built installer does not embed the archive that was just written".into(),
        ));
    }
    ArchiveReader::open_overlay(installer, &overlay)?.verify(cipher, None)
}

fn same_path(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

// Serializes publication between current AppWrap processes using this destination.
// Leave this file in place on a hard interruption or an incomplete restore.
struct PublicationLock {
    path: PathBuf,
    keep: bool,
}

impl PublicationLock {
    fn acquire(path: PathBuf) -> Result<Self> {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(handle) => drop(handle),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(Error::Validation(format!(
                    "this output has another or unfinished build; choose a new output or review '{}'",
                    path.display()
                )));
            }
            Err(error) => return Err(error).context(&path),
        }
        Ok(Self { path, keep: false })
    }
}

impl Drop for PublicationLock {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_file(&self.path);
        }
    }
}

struct PublicationLocks(Vec<PublicationLock>);

impl PublicationLocks {
    fn acquire<'a>(destinations: impl IntoIterator<Item = &'a Path>) -> Result<Self> {
        let mut paths = BTreeSet::new();
        for destination in destinations {
            let name = destination
                .file_name()
                .ok_or_else(|| Error::Validation("output filename missing".into()))?;
            let visible = name.to_string_lossy();
            if visible.ends_with(['.', ' '])
                || visible.contains(':')
                || visible
                    .to_ascii_lowercase()
                    .ends_with(".appwrap-publish.lock")
            {
                return Err(Error::Validation(
                    "invalid publication destination filename".into(),
                ));
            }
            let parent = destination
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            // Retain the legacy lock name so an earlier interrupted Setup
            // publication still blocks the installer in either build lane.
            let directory = fs::canonicalize(parent).context(parent)?;
            paths.insert(directory.join(name).with_extension("appwrap-publish.lock"));
        }
        let mut locks = Self(Vec::with_capacity(paths.len()));
        for path in paths {
            locks.0.push(PublicationLock::acquire(path)?);
        }
        Ok(locks)
    }

    fn retain(&mut self) {
        for lock in &mut self.0 {
            lock.keep = true;
        }
    }
}

fn regular_destination(path: &Path) -> Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).context(path),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Do not replace links, junctions or other reparse entries.
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(Error::Validation(format!(
                "choose a normal output file instead of '{}'",
                path.display()
            )));
        }
    }
    if !metadata.file_type().is_file() {
        return Err(Error::Validation(format!(
            "choose a normal output file instead of '{}'",
            path.display()
        )));
    }
    Ok(true)
}

fn publish_verified_pair(
    staged_installer: &Path,
    installer: &Path,
    staged_record: &Path,
    record: &Path,
    overwrite: bool,
    work_id: &str,
) -> Result<()> {
    let mut locks = PublicationLocks::acquire([installer, record])?;
    let has_installer = regular_destination(installer)?;
    let has_record = regular_destination(record)?;
    if !overwrite && (has_installer || has_record) {
        return Err(Error::Validation(
            "an installer or build record already exists; review both before permitting replacement".into(),
        ));
    }

    let candidate_record_hash = sha256_file(staged_record)?;
    let backup = record.with_file_name(format!(".appwrap-{work_id}.previous-build.json"));
    if has_record {
        // Keep the old receipt beside the new files. The old installer is
        // left in place until the final same-folder replace.
        let mut old = File::open(record).context(record)?;
        let mut saved = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&backup)
            .context(&backup)?;
        let copied = std::io::copy(&mut old, &mut saved).and_then(|_| saved.sync_all());
        drop(saved);
        if let Err(error) = copied {
            let _ = fs::remove_file(&backup);
            return Err(error).context(&backup);
        }
    }

    #[cfg(test)]
    tests::stop_at_publication_boundary("after-backup");

    let receipt_result = move_output(staged_record, record, has_record);
    if let Err(error) = receipt_result {
        if has_record {
            let _ = fs::remove_file(&backup);
        }
        return Err(error).context(record);
    }
    #[cfg(test)]
    tests::stop_at_publication_boundary("after-record");

    if let Err(error) = move_output(staged_installer, installer, has_installer) {
        // If a different program changed the new receipt, never overwrite or
        // delete its unknown bytes. Retain the earlier copy and block retry.
        let restored = sha256_file(record).ok() == Some(candidate_record_hash)
            && if has_record {
                fs::rename(&backup, record).is_ok()
            } else {
                fs::remove_file(record).is_ok()
            };
        if !restored {
            locks.retain();
            let prior = if has_record {
                format!(" Earlier build record retained at '{}'.", backup.display())
            } else {
                String::new()
            };
            return Err(Error::message(format!(
                "Installer could not be published ({error}). The build record could not be restored.{prior} Review '{}' before retrying.",
                installer.with_extension("appwrap-publish.lock").display()
            )));
        }
        return Err(error).context(installer);
    }
    #[cfg(test)]
    tests::stop_at_publication_boundary("after-installer");

    if has_record {
        // An otherwise verified build is still usable if backup cleanup fails.
        let _ = fs::remove_file(&backup);
    }
    Ok(())
}

fn move_output(from: &Path, to: &Path, replace: bool) -> std::io::Result<()> {
    if replace {
        return fs::rename(from, to);
    }
    move_without_replacement(from, to)
}

#[cfg(windows)]
fn move_without_replacement(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    let source = fs::canonicalize(from)?;
    let parent = to
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let destination = fs::canonicalize(parent)?.join(to.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "output has no file name")
    })?);
    let from: Vec<u16> = source.as_os_str().encode_wide().chain([0]).collect();
    let to: Vec<u16> = destination.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: both buffers hold nul-terminated UTF-16 file names and are
    // alive for the duration of the synchronous call. No replace flag.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
fn move_without_replacement(from: &Path, to: &Path) -> std::io::Result<()> {
    // Same-filesystem files only. An unsupported filesystem must fail
    // rather than turn a no-overwrite request into a replacing move.
    fs::hard_link(from, to)?;
    // The build's work-file guard can retry cleanup without changing output.
    let _ = fs::remove_file(from);
    Ok(())
}

#[allow(dead_code)]
fn _file_open_check(path: &Path) -> Result<()> {
    let mut file = OpenOptions::new()
        .read(true)
        .open(path)
        .map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })?;
    file.seek(SeekFrom::Start(0))?;
    file.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use appwrap_core::archive::ArchiveReader;
    use std::collections::BTreeMap;

    #[test]
    fn compiles_a_signed_offline_installer() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("App.exe"), b"demo payload").unwrap();
        fs::write(source.join("extras.txt"), b"extras dem").unwrap();
        fs::write(temp.path().join("runtime.exe"), b"MZ-runtime-template").unwrap();
        let manifest = include_str!("../../../tests/minimal.toml").replace("App.exe", "App.exe");
        let manifest_path = temp.path().join("package.toml");
        fs::write(&manifest_path, manifest).unwrap();
        let key_path = temp.path().join("signing.key");
        let public_key = keygen(&key_path, false).unwrap();
        let output = temp.path().join("Demo-Setup.exe");
        let result = compile(CompileOptions {
            manifest_path,
            source_root: source,
            output: output.clone(),
            runtime_template: temp.path().join("runtime.exe"),
            signing_key: key_path,
            key_id: "test".into(),
            hardware_id: None,
            hardware_secret: None,
            overwrite: false,
        })
        .unwrap();
        assert_eq!(result.public_key, public_key);
        assert!(output.exists());
        let overlay = appwrap_core::archive::read_overlay(&output).unwrap();
        let mut reader = ArchiveReader::open_overlay(&output, &overlay).unwrap();
        assert_eq!(
            reader.read_file("payload/app/App.exe", None).unwrap(),
            b"demo payload"
        );
    }

    fn synthetic_setup_wizard_icon(red: u8) -> Vec<u8> {
        let mut ico = vec![0, 0, 1, 0, 1, 0, 1, 1, 0, 0, 1, 0, 32, 0];
        ico.extend_from_slice(&48u32.to_le_bytes()); // BITMAPINFOHEADER + XOR/AND rows
        ico.extend_from_slice(&22u32.to_le_bytes());
        let mut dib = [0u8; 40];
        for (offset, bytes) in [
            (0, 40u32.to_le_bytes()),
            (4, 1u32.to_le_bytes()),
            (8, 2u32.to_le_bytes()), // icon DIB height includes the mask
            (20, 4u32.to_le_bytes()),
        ] {
            dib[offset..offset + 4].copy_from_slice(&bytes);
        }
        dib[12] = 1;
        dib[14] = 32;
        ico.extend_from_slice(&dib);
        ico.extend_from_slice(&[0, 0, red, 255, 0, 0, 0, 0]);
        ico
    }

    fn build_setup_icon_probe(
        options: CompileOptions,
        toml: &str,
        fallback: Option<&[u8]>,
    ) -> Result<CompileResult> {
        let source = options.source_root.join("App.exe");
        let source_bytes = fs::metadata(&source).unwrap().len();
        let source_sha256 = hex::encode(sha256_file(&source).unwrap());
        compile_text_controlled_with_wizard_icon(
            options,
            toml,
            ManifestFormat::Toml,
            &BuildControl::default(),
            |_| {},
            fallback.map(|ico_bytes| GeneratedWizardIcon {
                ico_bytes,
                source_relative: Path::new("App.exe"),
                source_bytes,
                source_sha256: &source_sha256,
            }),
        )
    }

    #[test]
    fn setup_wizard_icon_memory_is_in_the_verified_overlay_and_not_written_to_sources() {
        let temp = tempfile::tempdir().unwrap();
        let options = fixture(temp.path());
        let original_manifest = fs::read_to_string(&options.manifest_path).unwrap();
        let runtime = fs::read(&options.runtime_template).unwrap();
        let public = parse_signing_key(&options.signing_key)
            .unwrap()
            .verifying_key();
        let icon = synthetic_setup_wizard_icon(185);
        let result =
            build_setup_icon_probe(options.clone(), &original_manifest, Some(&icon)).unwrap();
        let overlay = read_overlay(&result.output).unwrap();
        assert!(overlay.verify_signature(&[*public.as_bytes()]).unwrap());
        assert_eq!(
            fs::read(&result.output).unwrap()[..overlay.archive_offset as usize],
            runtime
        );
        let mut archive = ArchiveReader::open_overlay(&result.output, &overlay).unwrap();
        let expected_icon_path = Path::new(GENERATED_SETUP_WIZARD_ICON);
        assert_eq!(
            archive.manifest().branding.icon.as_deref(),
            Some(expected_icon_path)
        );
        let asset = asset_archive_path(expected_icon_path).unwrap();
        assert_eq!(
            archive
                .read_file_with_limit(&asset, None, MAX_SETUP_WIZARD_ICON_BYTES as u64)
                .unwrap(),
            icon,
        );
        assert_eq!(
            archive.read_file("payload/app/App.exe", None).unwrap(),
            b"demo payload"
        );
        assert_eq!(
            fs::read_to_string(options.manifest_path).unwrap(),
            original_manifest
        );
        assert_eq!(
            fs::read(options.source_root.join("App.exe")).unwrap(),
            b"demo payload"
        );
        assert_eq!(
            fs::read(options.source_root.join("extras.txt")).unwrap(),
            b"extras dem"
        );
        assert_eq!(fs::read_dir(&options.source_root).unwrap().count(), 2);
        assert!(!options.source_root.join(expected_icon_path).exists());
    }

    #[test]
    fn setup_wizard_icon_manual_wins_and_none_keeps_default_branding() {
        let temp = tempfile::tempdir().unwrap();
        let options = fixture(temp.path());
        let original = fs::read_to_string(&options.manifest_path).unwrap();
        let default = build_setup_icon_probe(options.clone(), &original, None).unwrap();
        let overlay = read_overlay(&default.output).unwrap();
        let mut archive = ArchiveReader::open_overlay(&default.output, &overlay).unwrap();
        assert!(archive.manifest().branding.icon.is_none());
        let generated_path = asset_archive_path(Path::new(GENERATED_SETUP_WIZARD_ICON)).unwrap();
        assert!(archive.read_file(&generated_path, None).is_err());
        drop(archive);
        let manual = synthetic_setup_wizard_icon(44);
        fs::write(options.source_root.join("manual.ico"), &manual).unwrap();
        let with_manual = format!("{original}\n[branding]\nicon = 'manual.ico'\n");
        // A fallback that would fail validation is not read when manual art is set.
        let result =
            build_setup_icon_probe(options.clone(), &with_manual, Some(b"invalid")).unwrap();
        let overlay = read_overlay(&result.output).unwrap();
        let mut archive = ArchiveReader::open_overlay(&result.output, &overlay).unwrap();
        assert_eq!(
            archive.manifest().branding.icon.as_deref(),
            Some(Path::new("manual.ico"))
        );
        assert_eq!(
            archive
                .read_file(&asset_archive_path(Path::new("manual.ico")).unwrap(), None)
                .unwrap(),
            manual
        );
        assert!(archive.read_file(&generated_path, None).is_err());
        assert_eq!(
            fs::read(options.source_root.join("manual.ico")).unwrap(),
            manual
        );
    }

    #[test]
    fn setup_wizard_icon_collision_or_out_of_bounds_does_not_create_outputs() {
        let temp = tempfile::tempdir().unwrap();
        let options = fixture(temp.path());
        let original = fs::read_to_string(&options.manifest_path).unwrap();
        let occupied_relative = GENERATED_SETUP_WIZARD_ICON.to_ascii_uppercase();
        let occupied = options.source_root.join(&occupied_relative);
        fs::create_dir_all(occupied.parent().unwrap()).unwrap();
        let authored = synthetic_setup_wizard_icon(44);
        fs::write(&occupied, &authored).unwrap();
        let with_collision = format!("{original}\n[branding]\nlogo = '{occupied_relative}'\n");
        let automatic = synthetic_setup_wizard_icon(185);
        let collision =
            build_setup_icon_probe(options.clone(), &with_collision, Some(&automatic)).unwrap_err();
        assert!(collision
            .to_string()
            .contains("Reserved Setup wizard icon path"));
        let oversized = vec![0; MAX_SETUP_WIZARD_ICON_BYTES + 1];
        assert!(build_setup_icon_probe(options.clone(), &original, Some(&oversized)).is_err());
        assert!(!options.output.parent().unwrap().exists());
        assert_eq!(fs::read(&occupied).unwrap(), authored);
    }

    #[test]
    fn setup_wizard_icon_requires_exact_archived_executable_and_preserves_previous_output() {
        let temp = tempfile::tempdir().unwrap();
        let options = fixture(temp.path());
        let original = fs::read_to_string(&options.manifest_path).unwrap();
        let previous = build_setup_icon_probe(options.clone(), &original, None).unwrap();
        let previous_bytes = fs::read(&previous.output).unwrap();
        let previous_record = fs::read(&previous.build_record).unwrap();
        let executable = options.source_root.join("App.exe");
        let original_hash = hex::encode(sha256_file(&executable).unwrap());
        let old_size = fs::metadata(&executable).unwrap().len();
        // Simulate a benign app replacement of the same length after detection.
        fs::write(&executable, b"next payload").unwrap();
        assert_eq!(fs::metadata(&executable).unwrap().len(), old_size);
        let icon = synthetic_setup_wizard_icon(185);
        let attempt = |source_relative: &Path| {
            compile_text_controlled_with_wizard_icon(
                options.clone(),
                &original,
                ManifestFormat::Toml,
                &BuildControl::default(),
                |_| {},
                Some(GeneratedWizardIcon {
                    ico_bytes: &icon,
                    source_relative,
                    source_bytes: old_size,
                    source_sha256: &original_hash,
                }),
            )
        };
        assert!(matches!(
            attempt(Path::new("App.exe")),
            Err(Error::Integrity(_))
        ));
        assert!(matches!(
            attempt(Path::new("NotInPayload.exe")),
            Err(Error::Validation(_))
        ));
        assert_eq!(fs::read(&previous.output).unwrap(), previous_bytes);
        assert_eq!(fs::read(&previous.build_record).unwrap(), previous_record);
        assert_eq!(fs::read(&executable).unwrap(), b"next payload");
    }

    fn fixture(temp: &Path) -> CompileOptions {
        let source = temp.join("source");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("App.exe"), b"demo payload").unwrap();
        fs::write(source.join("extras.txt"), b"extras dem").unwrap();
        fs::write(temp.join("runtime.exe"), b"MZ-runtime-template").unwrap();
        let manifest_path = temp.join("package.toml");
        fs::write(&manifest_path, include_str!("../../../tests/minimal.toml")).unwrap();
        let key_path = temp.join("signing.key");
        keygen(&key_path, false).unwrap();
        fixture_options(temp)
    }

    fn fixture_options(temp: &Path) -> CompileOptions {
        CompileOptions {
            manifest_path: temp.join("package.toml"),
            source_root: temp.join("source"),
            output: temp.join("out").join("Demo-Setup.exe"),
            runtime_template: temp.join("runtime.exe"),
            signing_key: temp.join("signing.key"),
            key_id: "test".into(),
            hardware_id: None,
            hardware_secret: None,
            overwrite: true,
        }
    }

    fn work_files(folder: &Path) -> Vec<String> {
        fs::read_dir(folder)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with('.'))
            .collect()
    }

    #[test]
    fn rebuild_publishes_installer_and_record_and_leaves_no_work_files() {
        let temp = tempfile::tempdir().unwrap();
        let options = fixture(temp.path());
        let output = options.output.clone();
        compile(options.clone()).unwrap();
        let phases = std::cell::RefCell::new(Vec::new());
        let manifest = fs::read_to_string(&options.manifest_path).unwrap();
        let result =
            compile_text_with_progress(options.clone(), &manifest, ManifestFormat::Toml, |phase| {
                phases.borrow_mut().push(phase)
            })
            .unwrap();
        let phases = phases.into_inner();
        let verify = phases.iter().position(|phase| *phase == "verifying-output");
        let publish = phases.iter().position(|phase| *phase == "writing-receipt");
        assert!(verify.is_some() && verify < publish, "{phases:?}");
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(&result.build_record).unwrap()).unwrap();
        assert_eq!(record["output_sha256"], result.sha256);
        assert_eq!(hex::encode(sha256_file(&output).unwrap()), result.sha256);
        assert!(work_files(output.parent().unwrap()).is_empty());
    }

    #[test]
    fn cancellation_before_final_publication_preserves_installer_receipt_and_inputs() {
        let temp = tempfile::tempdir().unwrap();
        let options = fixture(temp.path());
        let prior = compile(options.clone()).unwrap();
        let install = fs::read(&prior.output).unwrap();
        let record = fs::read(&prior.build_record).unwrap();
        let manifest = fs::read_to_string(&options.manifest_path).unwrap();
        let payload = options.source_root.join("App.exe");
        fs::write(&payload, b"new payload!").unwrap();
        for stop in ["reading-inputs", "writing-receipt"] {
            let control = BuildControl::default();
            let result = compile_text_controlled(
                options.clone(),
                &manifest,
                ManifestFormat::Toml,
                &control,
                |phase| {
                    if phase == stop {
                        assert_eq!(control.request_cancel(), CancelBuild::Requested);
                    }
                },
            );
            assert!(matches!(result, Err(Error::Cancelled)));
            assert_eq!(fs::read(&prior.output).unwrap(), install);
            assert_eq!(fs::read(&prior.build_record).unwrap(), record);
            assert_eq!(fs::read(&payload).unwrap(), b"new payload!");
            assert!(work_files(prior.output.parent().unwrap()).is_empty());
        }
    }

    #[test]
    fn failed_rebuild_keeps_the_previous_installer_and_record() {
        let temp = tempfile::tempdir().unwrap();
        let options = fixture(temp.path());
        let output = options.output.clone();
        let first = compile(options.clone()).unwrap();
        let installer = fs::read(&output).unwrap();
        let record = fs::read(&first.build_record).unwrap();
        // The second build fails partway: a payload file vanished.
        fs::remove_file(options.source_root.join("extras.txt")).unwrap();
        assert!(compile(options.clone()).is_err());
        assert_eq!(fs::read(&output).unwrap(), installer);
        assert_eq!(fs::read(&first.build_record).unwrap(), record);
        assert!(work_files(output.parent().unwrap()).is_empty());
    }

    #[test]
    fn unsuitable_record_destination_keeps_the_verified_installer() {
        let temp = tempfile::tempdir().unwrap();
        let options = fixture(temp.path());
        let first = compile(options.clone()).unwrap();
        let installer = fs::read(&first.output).unwrap();
        let original_record = fs::read(&first.build_record).unwrap();
        let moved_record = first.build_record.with_extension("held");
        fs::rename(&first.build_record, &moved_record).unwrap();
        fs::create_dir(&first.build_record).unwrap();
        fs::write(
            first.build_record.join("keep"),
            b"unrelated directory contents",
        )
        .unwrap();
        fs::write(options.source_root.join("App.exe"), b"next payload").unwrap();

        assert!(compile(options).is_err());
        assert_eq!(fs::read(&first.output).unwrap(), installer);
        assert_eq!(fs::read(moved_record).unwrap(), original_record);
        assert_eq!(
            fs::read(first.build_record.join("keep")).unwrap(),
            b"unrelated directory contents"
        );
        assert!(work_files(first.output.parent().unwrap()).is_empty());
        assert!(!first.output.with_extension("appwrap-publish.lock").exists());
    }

    #[test]
    fn no_replace_move_preserves_the_existing_destination() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("candidate");
        let destination = temp.path().join("original");
        fs::write(&source, b"candidate").unwrap();
        fs::write(&destination, b"original").unwrap();
        assert!(move_without_replacement(&source, &destination).is_err());
        assert_eq!(fs::read(&source).unwrap(), b"candidate");
        assert_eq!(fs::read(&destination).unwrap(), b"original");
    }

    #[test]
    fn previous_or_active_publish_blocks_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let options = fixture(temp.path());
        let first = compile(options.clone()).unwrap();
        let installer = fs::read(&first.output).unwrap();
        let record = fs::read(&first.build_record).unwrap();
        let lock = first.output.with_extension("appwrap-publish.lock");
        fs::write(&lock, b"previous marker").unwrap();
        let error = compile(options).unwrap_err();

        assert!(error.to_string().contains("another or unfinished build"));
        assert_eq!(fs::read(&first.output).unwrap(), installer);
        assert_eq!(fs::read(&first.build_record).unwrap(), record);
        assert_eq!(fs::read(lock).unwrap(), b"previous marker");
    }

    // Only the test binary can request a stop. Normal builds have no
    // stop hook, and unrelated tests cannot set this thread-local value.
    thread_local! {
        static PUBLICATION_STOP: std::cell::Cell<Option<&'static str>> =
            const { std::cell::Cell::new(None) };
    }

    pub(super) fn stop_at_publication_boundary(boundary: &str) {
        PUBLICATION_STOP.with(|stop| {
            if stop.get() == Some(boundary) {
                // No Rust unwinding or Drop handlers run.
                std::process::exit(73);
            }
        });
    }

    #[test]
    fn publication_interruption_worker() {
        let Ok(stop) = std::env::var("APPWRAP_TEST_PUBLICATION_STOP") else {
            return;
        };
        let stop = match stop.as_str() {
            "after-backup" => "after-backup",
            "after-record" => "after-record",
            "after-installer" => "after-installer",
            other => panic!("unknown test stop {other}"),
        };
        let folder = std::env::current_dir().unwrap();
        assert!(folder
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("appwrap-publication-test-"));
        assert_eq!(
            fs::read(folder.join("fixture-marker")).unwrap(),
            b"appwrap synthetic signed test fixture"
        );
        PUBLICATION_STOP.with(|point| point.set(Some(stop)));
        let result = compile(fixture_options(&folder));
        panic!("compiler did not reach stop '{stop}': {result:?}");
    }

    fn output_snapshot(folder: &Path) -> BTreeMap<String, [u8; 32]> {
        fs::read_dir(folder)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let name = entry.file_name().into_string().unwrap();
                (name, sha256_file(entry.path()).unwrap())
            })
            .collect()
    }

    fn record_output_hash(record: &[u8]) -> String {
        let record: serde_json::Value = serde_json::from_slice(record).unwrap();
        record["output_sha256"].as_str().unwrap().to_owned()
    }

    fn assert_signed_payload(image: &Path, options: &CompileOptions, expected: &[u8]) {
        let overlay = read_overlay(image).unwrap();
        let key = parse_signing_key(&options.signing_key).unwrap();
        assert!(overlay
            .verify_signature(&[key.verifying_key().to_bytes()])
            .unwrap());
        let mut archive = ArchiveReader::open_overlay(image, &overlay).unwrap();
        archive.verify(None, None).unwrap();
        assert_eq!(
            archive.read_file("payload/app/App.exe", None).unwrap(),
            expected
        );
    }

    #[test]
    fn interrupted_publication_retains_evidence_and_refuses_to_guess_on_retry() {
        for (case, live_is_old, record_is_old) in [
            ("after-backup", true, true),
            ("after-record", true, false),
            ("after-installer", false, false),
        ] {
            let temp = tempfile::Builder::new()
                .prefix("appwrap-publication-test-")
                .tempdir()
                .unwrap();
            let options = fixture(temp.path());
            let first = compile(options.clone()).unwrap();
            let output_folder = first.output.parent().unwrap();
            let prior_record = fs::read(&first.build_record).unwrap();
            fs::write(
                temp.path().join("fixture-marker"),
                b"appwrap synthetic signed test fixture",
            )
            .unwrap();
            fs::write(
                output_folder.join("owner-note.txt"),
                b"not part of the build",
            )
            .unwrap();
            fs::write(options.source_root.join("App.exe"), b"next payload").unwrap();

            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::publication_interruption_worker",
                    "--nocapture",
                ])
                .current_dir(temp.path())
                .env("APPWRAP_TEST_PUBLICATION_STOP", case)
                .spawn()
                .unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            let status = loop {
                if let Some(status) = child.try_wait().unwrap() {
                    break status;
                }
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("interruption worker timed out: {case}");
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            };
            assert_eq!(status.code(), Some(73), "{case}: {status}");
            let files = output_snapshot(output_folder);
            let backups = files
                .keys()
                .filter(|name| name.ends_with(".previous-build.json"))
                .collect::<Vec<_>>();
            assert_eq!(backups.len(), 1, "{case}");
            assert_eq!(
                fs::read(output_folder.join(backups[0])).unwrap(),
                prior_record,
                "{case}"
            );
            let work = backups[0].strip_suffix(".previous-build.json").unwrap();
            let live_hash = hex::encode(sha256_file(&first.output).unwrap());
            let live_record = fs::read(&first.build_record).unwrap();
            assert_eq!(live_hash == first.sha256, live_is_old, "{case}");
            assert_eq!(live_record == prior_record, record_is_old, "{case}");
            assert_eq!(
                record_output_hash(&live_record) == live_hash,
                live_is_old == record_is_old,
                "{case}"
            );
            assert_signed_payload(
                &first.output,
                &options,
                if live_is_old {
                    b"demo payload"
                } else {
                    b"next payload"
                },
            );

            let next_image = if live_is_old {
                output_folder.join(format!("{work}.exe"))
            } else {
                first.output.clone()
            };
            let next_record = if record_is_old {
                fs::read(output_folder.join(format!("{work}.build.tmp"))).unwrap()
            } else {
                live_record
            };
            assert_signed_payload(&next_image, &options, b"next payload");
            let next_hash = hex::encode(sha256_file(&next_image).unwrap());
            assert_eq!(record_output_hash(&next_record), next_hash, "{case}");
            assert_ne!(next_hash, first.sha256, "{case}");
            assert!(
                first
                    .output
                    .with_extension("appwrap-publish.lock")
                    .is_file(),
                "{case}"
            );

            // A fresh compiler call may stage a new signed build, but it
            // must refuse to publish over this unknown prior result. It
            // must neither change a live pair nor discard the evidence.
            let retry = compile(options).unwrap_err();
            assert!(
                retry.to_string().contains("another or unfinished build"),
                "{case}: {retry}"
            );
            assert_eq!(output_snapshot(output_folder), files, "{case}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn locked_previous_installer_restores_its_exact_receipt() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = tempfile::tempdir().unwrap();
        let options = fixture(temp.path());
        let first = compile(options.clone()).unwrap();
        let installer = fs::read(&first.output).unwrap();
        let record = fs::read(&first.build_record).unwrap();
        // Allow other readers, but disallow replacing this fixture while the
        // old installer is being read. This is a real Windows sharing error.
        let guard = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&first.output)
            .unwrap();
        fs::write(options.source_root.join("App.exe"), b"next payload").unwrap();
        let error = compile(options.clone()).unwrap_err();
        assert!(error.to_string().contains("Demo-Setup.exe"), "{error}");
        assert_eq!(fs::read(&first.output).unwrap(), installer);
        assert_eq!(fs::read(&first.build_record).unwrap(), record);
        assert!(work_files(first.output.parent().unwrap()).is_empty());
        assert!(!first.output.with_extension("appwrap-publish.lock").exists());
        drop(guard);
        let retry = compile(options).unwrap();
        assert_ne!(retry.sha256, first.sha256);
        assert_eq!(
            hex::encode(sha256_file(&retry.output).unwrap()),
            retry.sha256
        );
        let final_record: serde_json::Value =
            serde_json::from_slice(&fs::read(retry.build_record).unwrap()).unwrap();
        assert_eq!(final_record["output_sha256"], retry.sha256);
    }

    #[test]
    fn verification_rejects_an_installer_signed_by_another_key() {
        let temp = tempfile::tempdir().unwrap();
        let options = fixture(temp.path());
        let result = compile(options.clone()).unwrap();
        let other = parse_signing_key(&{
            let path = temp.path().join("other.key");
            keygen(&path, false).unwrap();
            path
        })
        .unwrap();
        let overlay = read_overlay(&result.output).unwrap();
        let error = verify_built_installer(
            &result.output,
            &other.verifying_key().to_bytes(),
            &overlay.archive_hash,
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("not signed by the selected key"));
        let correct = hex::decode(&result.public_key).unwrap();
        let mut wrong_archive = overlay.archive_hash;
        wrong_archive[0] ^= 1;
        assert!(verify_built_installer(
            &result.output,
            &correct.clone().try_into().unwrap(),
            &wrong_archive,
            None
        )
        .is_err());
        verify_built_installer(
            &result.output,
            &correct.try_into().unwrap(),
            &overlay.archive_hash,
            None,
        )
        .unwrap();
    }

    #[test]
    fn refuses_parent_traversal() {
        let temp = tempfile::tempdir().unwrap();
        assert!(safe_source(temp.path(), Path::new("../secret")).is_err());
    }
}
