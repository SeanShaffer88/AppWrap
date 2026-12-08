//! Offline compiler for signed, self-contained AppWrap installers.
//!
//! The compiler never executes payload files. It validates every source path,
//! hashes every input, writes an atomic AWRAP archive, and appends that archive
//! to a reviewed runtime template.

mod signing;

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use appwrap_core::archive::{
    append_overlay, asset_archive_path, payload_archive_path, ArchiveWriter,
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
    let started = std::time::Instant::now();
    progress("validating");
    validate_options(&options)?;
    if manifest_text.len() > 4 * 1024 * 1024 {
        return Err(Error::Validation("package manifest exceeds 4 MiB".into()));
    }
    let mut manifest = PackageManifest::parse(manifest_text, format)?;
    let source_root = canonical_directory(&options.source_root)?;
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
        let file_hash = writer
            .entries()
            .iter()
            .rev()
            .find(|entry| entry.path == archive_path)
            .map(|entry| entry.file_hash)
            .ok_or_else(|| Error::message("compiler did not record the payload file"))?;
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
        let source = safe_source(&source_root, &asset)?;
        let archive_path = asset_archive_path(&asset)?;
        if !used_paths.insert(archive_path.clone()) {
            continue;
        }
        writer.add_file(&source, &archive_path)?;
    }

    let built = writer.finish(&manifest, &archive_path)?;
    progress("signing");
    let (overlay, _) = append_overlay(
        &runtime_template,
        &archive_path,
        &temporary_output,
        &signing_key,
        &options.key_id,
    )?;
    let output_hash = sha256_file(&temporary_output)?;
    let output_bytes = fs::metadata(&temporary_output)
        .context(&temporary_output)?
        .len();
    publish_atomic(&temporary_output, &options.output, options.overwrite)?;
    progress("writing-receipt");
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
    fs::write(&build_record_path, record_json).context(&build_record_path)?;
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

fn validate_options(options: &CompileOptions) -> Result<()> {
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
    if same_path(&options.output, &options.runtime_template)
        || same_path(&options.output, &options.manifest_path)
    {
        return Err(Error::Validation(
            "output must not replace the runtime template or manifest".into(),
        ));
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

fn same_path(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

fn publish_atomic(source: &Path, destination: &Path, overwrite: bool) -> Result<()> {
    if !overwrite || !destination.exists() {
        fs::rename(source, destination).context(destination)?;
        return Ok(());
    }
    let backup = destination.with_file_name(format!(
        ".{}.appwrap-backup-{}",
        destination
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("output"),
        std::process::id()
    ));
    fs::rename(destination, &backup).context(destination)?;
    if let Err(error) = fs::rename(source, destination) {
        let restore = fs::rename(&backup, destination);
        if let Err(restore_error) = restore {
            return Err(Error::message(format!(
                "publish failed ({error}); restoring the previous output also failed ({restore_error}); backup retained at {}",
                backup.display()
            )));
        }
        return Err(error.into());
    }
    if let Err(error) = fs::remove_file(&backup) {
        return Err(Error::message(format!(
            "installer published, but the previous output backup remains at {}: {error}",
            backup.display()
        )));
    }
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

    #[test]
    fn refuses_parent_traversal() {
        let temp = tempfile::tempdir().unwrap();
        assert!(safe_source(temp.path(), Path::new("../secret")).is_err());
    }
}
