//! Offline compiler for signed, self-contained AppWrap installers.
//!
//! The compiler never executes payload files. It validates every source path,
//! hashes every input, writes an atomic AWRAP archive, and appends that archive
//! to a reviewed runtime template.

pub mod portable;
mod signing;

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use appwrap_core::archive::{
    append_overlay, asset_archive_path, payload_archive_path, read_overlay, ArchiveCipher,
    ArchiveReader, ArchiveWriter,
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
    if manifest_text.len() > 4 * 1024 * 1024 {
        return Err(Error::Validation("package manifest exceeds 4 MiB".into()));
    }
    let mut manifest = PackageManifest::parse(manifest_text, format)?;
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
    // Removed on every exit path, so a failed or rejected build leaves only
    // the previous installer behind. A crash leaves them for Studio's
    // interrupted-build recovery, which matches the `.appwrap-<pid>-` prefix.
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
    // Keep both prior members until both new members are published. A receipt
    // rename failure rolls the installer back instead of leaving a mismatched pair.
    let record_json = serde_json::to_vec_pretty(&record)?;
    fs::write(&temporary_record, record_json).context(&temporary_record)?;
    progress("writing-receipt");
    publish_pair(
        &temporary_output,
        &options.output,
        &temporary_record,
        &build_record_path,
        options.overwrite,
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
    if same_path(&options.output, &options.runtime_template)
        || same_path(&options.output, &options.manifest_path)
    {
        return Err(Error::Validation(
            "output must not replace the runtime template or manifest".into(),
        ));
    }
    let receipt = options.output.with_extension("build.json");
    for protected in [
        &options.manifest_path,
        &options.runtime_template,
        &options.signing_key,
    ] {
        if same_path(&receipt, protected) {
            return Err(Error::Validation(
                "build receipt must not replace the manifest, runtime template or signing key"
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
        if same_path(&options.output, &input) {
            return Err(Error::Validation(
                "output must not replace a payload file or manifest asset".into(),
            ));
        }
        if same_path(&receipt, &input) {
            return Err(Error::Validation(
                "build receipt must not replace a payload file or manifest asset".into(),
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

fn publish_pair(
    source: &Path,
    destination: &Path,
    receipt: &Path,
    receipt_destination: &Path,
    overwrite: bool,
) -> Result<()> {
    publish_pair_with(
        source,
        destination,
        receipt,
        receipt_destination,
        overwrite,
        &mut |from, to| fs::rename(from, to),
    )
}

fn publish_pair_with(
    source: &Path,
    destination: &Path,
    receipt: &Path,
    receipt_destination: &Path,
    overwrite: bool,
    rename: &mut impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<()> {
    let members = [(source, destination), (receipt, receipt_destination)];
    let backups: Vec<PathBuf> = members
        .iter()
        .map(|(_, target)| {
            target.with_file_name(format!(
                ".{}.appwrap-backup-{}",
                target
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("output"),
                std::process::id()
            ))
        })
        .collect();
    let hashes = [sha256_file(source)?, sha256_file(receipt)?];
    let mut existed = [false; 2];
    for (index, (_, target)) in members.iter().enumerate() {
        match fs::symlink_metadata(target) {
            Ok(metadata) if metadata.file_type().is_file() => {
                if !overwrite {
                    return Err(Error::Validation(
                        "output or receipt already exists; review replacement first".into(),
                    ));
                }
                existed[index] = true;
            }
            Ok(_) => {
                return Err(Error::Validation(
                    "output and receipt must be regular files".into(),
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        if backups[index].try_exists().context(&backups[index])? {
            return Err(Error::Validation(format!(
                "retained publication backup requires review: {}",
                backups[index].display()
            )));
        }
    }
    let mut backed_up = [false; 2];
    let mut published = [false; 2];
    let attempt: std::io::Result<()> = (|| {
        for (index, (_, target)) in members.iter().enumerate() {
            if existed[index] {
                rename(target, &backups[index])?;
                backed_up[index] = true;
            }
        }
        for (index, (temporary, target)) in members.iter().enumerate() {
            if target.try_exists()? {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "publication target appeared",
                ));
            }
            rename(temporary, target)?;
            published[index] = true;
        }
        Ok(())
    })();
    if let Err(error) = attempt {
        let mut retained = Vec::new();
        for index in (0..members.len()).rev() {
            let target = members[index].1;
            if published[index] {
                let unchanged = fs::symlink_metadata(target)
                    .map(|m| m.file_type().is_file())
                    .unwrap_or(false)
                    && sha256_file(target)
                        .map(|hash| hash == hashes[index])
                        .unwrap_or(false);
                if !unchanged || fs::remove_file(target).is_err() {
                    retained.push(format!(
                        "changed or unavailable new member: {}",
                        target.display()
                    ));
                    continue;
                }
            }
            if backed_up[index] {
                match target.try_exists() {
                    Ok(false) => {
                        if let Err(restore) = rename(&backups[index], target) {
                            retained.push(format!("{} ({restore})", backups[index].display()));
                        }
                    }
                    _ => retained.push(format!(
                        "{} (destination occupied or unknown)",
                        backups[index].display()
                    )),
                }
            }
        }
        return Err(Error::message(format!(
            "installer/receipt publication failed: {error}. {}",
            if retained.is_empty() {
                "Previous output/receipt pair restored.".into()
            } else {
                format!(
                    "Recovery paths retained; review before rebuilding: {}",
                    retained.join("; ")
                )
            }
        )));
    }
    let mut retained = Vec::new();
    for (index, backup) in backups.iter().enumerate() {
        if backed_up[index] && fs::remove_file(backup).is_err() {
            retained.push(backup.display().to_string());
        }
    }
    if !retained.is_empty() {
        return Err(Error::message(format!(
            "New installer and receipt published together, but prior backups require review: {}",
            retained.join("; ")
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
    #[test]
    fn receipt_publication_failure_restores_both_prior_members() {
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("Setup.exe");
        let receipt = root.path().join("Setup.build.json");
        let new_output = root.path().join("new.exe");
        let new_receipt = root.path().join("new.json");
        std::fs::write(&output, b"old installer").unwrap();
        std::fs::write(&receipt, b"old receipt").unwrap();
        std::fs::write(&new_output, b"new installer").unwrap();
        std::fs::write(&new_receipt, b"new receipt").unwrap();
        let error = super::publish_pair_with(
            &new_output,
            &output,
            &new_receipt,
            &receipt,
            true,
            &mut |from, to| {
                if from == new_receipt {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "owned receipt rename fixture",
                    ));
                }
                std::fs::rename(from, to)
            },
        )
        .unwrap_err();
        assert!(error
            .to_string()
            .contains("Previous output/receipt pair restored"));
        assert_eq!(std::fs::read(&output).unwrap(), b"old installer");
        assert_eq!(std::fs::read(&receipt).unwrap(), b"old receipt");
    }

    #[test]
    fn receipt_failure_without_predecessor_removes_only_new_output() {
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("Setup.exe");
        let receipt = root.path().join("Setup.build.json");
        let new_output = root.path().join("new.exe");
        let new_receipt = root.path().join("new.json");
        std::fs::write(&new_output, b"new installer").unwrap();
        std::fs::write(&new_receipt, b"new receipt").unwrap();
        assert!(super::publish_pair_with(
            &new_output,
            &output,
            &new_receipt,
            &receipt,
            false,
            &mut |from, to| {
                if from == new_receipt {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "owned receipt rename fixture",
                    ));
                }
                std::fs::rename(from, to)
            }
        )
        .is_err());
        assert!(!output.exists());
        assert!(!receipt.exists());
    }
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
        CompileOptions {
            manifest_path,
            source_root: source,
            output: temp.join("out").join("Demo-Setup.exe"),
            runtime_template: temp.join("runtime.exe"),
            signing_key: key_path,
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
