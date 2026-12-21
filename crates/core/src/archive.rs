use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Nonce,
};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::IoContext;
use crate::integrity::{sha256, IntegrityBlock, IntegrityChain};
use crate::manifest::{CompressionAlgorithm, PackageManifest};
use crate::{Error, Result};

pub const ARCHIVE_MAGIC: &[u8; 8] = b"AWRAPKG1";
pub const ARCHIVE_VERSION: u16 = 1;
pub const OVERLAY_MAGIC: &[u8; 16] = b"AWRAP-OVERLAY-01";
pub const OVERLAY_DOMAIN: &[u8] = b"appwrap-overlay-signature-v1\0";
pub const OVERLAY_TRAILER_LEN: u64 = 16 + 8 + 32 + 32 + 64 + 32 + 32;
pub const PAYLOAD_PREFIX: &str = "payload/";
pub const ASSET_PREFIX: &str = ".appwrap/assets/";

pub type ProgressCallback<'a> = dyn Fn(u64, u64) + Send + Sync + 'a;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Codec {
    None = 0,
    Zstd = 1,
    Lz4 = 2,
}

impl Codec {
    pub fn from_algorithm(algorithm: CompressionAlgorithm) -> Self {
        match algorithm {
            CompressionAlgorithm::None => Self::None,
            CompressionAlgorithm::Zstd => Self::Zstd,
            CompressionAlgorithm::Lz4 => Self::Lz4,
        }
    }

    fn from_byte(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::None),
            1 => Ok(Self::Zstd),
            2 => Ok(Self::Lz4),
            _ => Err(Error::Format(format!("unknown compression codec {value}"))),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ArchiveEntry {
    pub path: String,
    pub chunk_index: u32,
    pub chunk_count: u32,
    pub original_size: u32,
    pub stored_size: u32,
    pub codec: Codec,
    pub encrypted: bool,
    pub offset: u64,
    pub hash: [u8; 32],
    pub full_size: u64,
    pub file_hash: [u8; 32],
}

#[derive(Debug, Clone)]
pub struct ArchiveMetadata {
    pub manifest: PackageManifest,
    pub entries: Vec<ArchiveEntry>,
    pub payload_len: u64,
    pub chain_root: [u8; 32],
}

#[derive(Debug)]
pub struct ArchiveReader {
    file: File,
    pub metadata: ArchiveMetadata,
    pub payload_offset: u64,
    pub path: PathBuf,
}

impl ArchiveReader {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_at(path, 0, None)
    }

    pub fn open_overlay(path: impl AsRef<Path>, overlay: &OverlayInfo) -> Result<Self> {
        Self::open_at(path, overlay.archive_offset, Some(overlay.archive_len)).and_then(|reader| {
            if sha256(&serde_json::to_vec(&reader.metadata.manifest)?) != overlay.manifest_hash {
                return Err(Error::Integrity("overlay manifest hash mismatch".into()));
            }
            Ok(reader)
        })
    }

    fn open_at(path: impl AsRef<Path>, base_offset: u64, archive_len: Option<u64>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut file = File::open(&path).context(&path)?;
        file.seek(SeekFrom::Start(base_offset)).context(&path)?;
        let mut header = [0u8; 8 + 2 + 2 + 4 + 4 + 8 + 32];
        file.read_exact(&mut header).context(&path)?;
        if &header[..8] != ARCHIVE_MAGIC {
            return Err(Error::Format("invalid AWRAP archive magic".into()));
        }
        let version = u16::from_le_bytes(header[8..10].try_into().unwrap());
        if version != ARCHIVE_VERSION {
            return Err(Error::Format(format!(
                "unsupported AWRAP archive version {version}"
            )));
        }
        let manifest_len = u32::from_le_bytes(header[12..16].try_into().unwrap()) as usize;
        let entry_count = u32::from_le_bytes(header[16..20].try_into().unwrap()) as usize;
        let payload_len = u64::from_le_bytes(header[20..28].try_into().unwrap());
        let chain_root = header[28..60].try_into().unwrap();
        if manifest_len == 0 || manifest_len > 16 * 1024 * 1024 || entry_count > 2_000_000 {
            return Err(Error::Format("archive header exceeds safe limits".into()));
        }
        let mut manifest_bytes = vec![0u8; manifest_len];
        file.read_exact(&mut manifest_bytes).context(&path)?;
        let manifest: PackageManifest = serde_json::from_slice(&manifest_bytes)?;
        manifest.validate()?;
        let mut entries = Vec::with_capacity(entry_count);
        for _ in 0..entry_count {
            let path_len = read_u16(&mut file)? as usize;
            if path_len == 0 || path_len > 2048 {
                return Err(Error::Format("invalid archive entry path length".into()));
            }
            let mut path_bytes = vec![0u8; path_len];
            file.read_exact(&mut path_bytes).context(&path)?;
            let entry_path = String::from_utf8(path_bytes)
                .map_err(|_| Error::Format("archive path is not UTF-8".into()))?;
            validate_archive_path(&entry_path)?;
            let chunk_index = read_u32(&mut file)?;
            let chunk_count = read_u32(&mut file)?;
            let original_size = read_u32(&mut file)?;
            let stored_size = read_u32(&mut file)?;
            let codec = Codec::from_byte(read_u8(&mut file)?)?;
            let encrypted = match read_u8(&mut file)? {
                0 => false,
                1 => true,
                _ => return Err(Error::Format("invalid encryption flag".into())),
            };
            let offset = read_u64(&mut file)?;
            let hash = read_array(&mut file)?;
            let full_size = read_u64(&mut file)?;
            let file_hash = read_array(&mut file)?;
            if chunk_count == 0
                || chunk_index >= chunk_count
                || offset
                    .checked_add(stored_size as u64)
                    .map(|end| end > payload_len)
                    .unwrap_or(true)
            {
                return Err(Error::Format(
                    "archive chunk table contains an invalid range".into(),
                ));
            }
            entries.push(ArchiveEntry {
                path: entry_path,
                chunk_index,
                chunk_count,
                original_size,
                stored_size,
                codec,
                encrypted,
                offset,
                hash,
                full_size,
                file_hash,
            });
        }
        let cursor = file.stream_position().context(&path)?;
        let payload_offset = cursor;
        let expected_len = payload_offset
            .checked_add(payload_len)
            .ok_or_else(|| Error::Format("archive length overflow".into()))?;
        let actual_len = file.metadata().context(&path)?.len();
        if archive_len.is_some() && expected_len != base_offset + archive_len.unwrap() {
            return Err(Error::Format("overlay archive length mismatch".into()));
        }
        if archive_len.is_none() && actual_len != expected_len {
            return Err(Error::Format("archive payload length mismatch".into()));
        }
        Ok(Self {
            file,
            metadata: ArchiveMetadata {
                manifest,
                entries,
                payload_len,
                chain_root,
            },
            payload_offset,
            path,
        })
    }

    pub fn entries(&self) -> &[ArchiveEntry] {
        &self.metadata.entries
    }

    pub fn manifest(&self) -> &PackageManifest {
        &self.metadata.manifest
    }

    pub fn grouped_entries(&self) -> BTreeMap<String, Vec<ArchiveEntry>> {
        let mut grouped: BTreeMap<String, Vec<ArchiveEntry>> = BTreeMap::new();
        for entry in &self.metadata.entries {
            grouped
                .entry(entry.path.clone())
                .or_default()
                .push(entry.clone());
        }
        for entries in grouped.values_mut() {
            entries.sort_by_key(|entry| entry.chunk_index);
        }
        grouped
    }

    pub fn read_entry(
        &mut self,
        entry: &ArchiveEntry,
        cipher: Option<&ArchiveCipher>,
    ) -> Result<Vec<u8>> {
        read_entry_with(&mut self.file, self.payload_offset, entry, cipher)
    }

    fn read_entry_parallel(
        &self,
        entry: &ArchiveEntry,
        cipher: Option<&ArchiveCipher>,
    ) -> Result<Vec<u8>> {
        let mut file = File::open(&self.path).context(&self.path)?;
        read_entry_with(&mut file, self.payload_offset, entry, cipher)
    }

    pub fn read_file(&mut self, path: &str, cipher: Option<&ArchiveCipher>) -> Result<Vec<u8>> {
        self.read_file_with_limit(path, cipher, 512 * 1024 * 1024)
    }

    /// Bounded variant of [`Self::read_file`] for call sites that only need a
    /// smaller ceiling (for example, UI asset reads are capped at 32 MiB).
    pub fn read_file_with_limit(
        &mut self,
        path: &str,
        cipher: Option<&ArchiveCipher>,
        max_bytes: u64,
    ) -> Result<Vec<u8>> {
        let entries = self.grouped_entries();
        let chunks = entries
            .get(path)
            .ok_or_else(|| Error::message(format!("archive file not found: {path}")))?;
        let full_size = chunks[0].full_size as usize;
        if full_size as u64 > max_bytes {
            return Err(Error::Format(format!(
                "file exceeds the {max_bytes}-byte read limit"
            )));
        }
        let mut output = Vec::with_capacity(full_size);
        for chunk in chunks {
            output.extend_from_slice(&self.read_entry(chunk, cipher)?);
        }
        if sha256(&output) != chunks[0].file_hash {
            return Err(Error::Integrity(format!("file hash mismatch for '{path}'")));
        }
        Ok(output)
    }

    /// Copy one verified file into a caller-owned writer without allocating
    /// the entire file or opening any destination. The caller must first
    /// authenticate the package and must discard the output on any error.
    pub fn copy_file_verified(
        &mut self,
        path: &str,
        cipher: Option<&ArchiveCipher>,
        expected_size: u64,
        expected_hash: [u8; 32],
        output: &mut impl Write,
    ) -> Result<()> {
        const MAX_PLAIN_CHUNK: u32 = 16 * 1024 * 1024;
        const MAX_STORED_CHUNK: u32 = 17 * 1024 * 1024;
        const MAX_CHUNKS: usize = 16_384;
        let mut chunks = Vec::new();
        for entry in self
            .metadata
            .entries
            .iter()
            .filter(|entry| entry.path == path)
        {
            if chunks.len() == MAX_CHUNKS {
                return Err(Error::Format("verified stream has too many chunks".into()));
            }
            chunks.push(entry);
        }
        chunks.sort_unstable_by_key(|entry| entry.chunk_index);
        let count = chunks.len();
        let mut size = 0u64;
        for (index, entry) in chunks.iter().enumerate() {
            if entry.chunk_index as usize != index
                || entry.chunk_count as usize != count
                || entry.full_size != expected_size
                || entry.file_hash != expected_hash
                || entry.original_size > MAX_PLAIN_CHUNK
                || entry.stored_size > MAX_STORED_CHUNK
                || (entry.original_size == 0 && (count != 1 || expected_size != 0))
                || entry
                    .offset
                    .checked_add(u64::from(entry.stored_size))
                    .is_none_or(|end| end > self.metadata.payload_len)
                || self.payload_offset.checked_add(entry.offset).is_none()
            {
                return Err(Error::Integrity(format!(
                    "invalid verified stream layout for '{path}'"
                )));
            }
            size = size
                .checked_add(u64::from(entry.original_size))
                .ok_or_else(|| Error::Integrity("verified stream size overflow".into()))?;
        }
        if chunks.is_empty() || size != expected_size {
            return Err(Error::Integrity(format!(
                "verified stream size mismatch for '{path}'"
            )));
        }
        let mut hasher = Sha256::new();
        for entry in chunks {
            let plain = read_entry_bounded(&mut self.file, self.payload_offset, entry, cipher)?;
            hasher.update(&plain);
            output
                .write_all(&plain)
                .context("write verified archive stream")?;
        }
        if <[u8; 32]>::from(hasher.finalize()) != expected_hash {
            return Err(Error::Integrity(format!(
                "verified stream hash mismatch for '{path}'"
            )));
        }
        Ok(())
    }

    pub fn verify_file(&self, path: &str, cipher: Option<&ArchiveCipher>) -> Result<()> {
        let entries = self.grouped_entries();
        let chunks = entries
            .get(path)
            .ok_or_else(|| Error::message(format!("archive file not found: {path}")))?;
        let mut hasher = Sha256::new();
        for chunk in chunks {
            hasher.update(self.read_entry_parallel(chunk, cipher)?);
        }
        if hasher.finalize().as_slice() != chunks[0].file_hash {
            return Err(Error::Integrity(format!("file hash mismatch for '{path}'")));
        }
        Ok(())
    }

    pub fn verify(
        &self,
        cipher: Option<&ArchiveCipher>,
        progress: Option<&ProgressCallback<'_>>,
    ) -> Result<()> {
        let total = self
            .metadata
            .entries
            .iter()
            .map(|entry| entry.original_size as u64)
            .sum::<u64>();
        let completed = AtomicU64::new(0);
        let results: Vec<Result<()>> = self
            .metadata
            .entries
            .par_iter()
            .map(|entry| {
                let result = self.verify_entry(entry, cipher);
                let done = completed.fetch_add(entry.original_size as u64, Ordering::Relaxed)
                    + entry.original_size as u64;
                if let Some(callback) = progress {
                    callback(done, total);
                }
                result
            })
            .collect();
        results.into_iter().collect::<Result<Vec<_>>>()?;
        Ok(())
    }

    fn verify_entry(&self, entry: &ArchiveEntry, cipher: Option<&ArchiveCipher>) -> Result<()> {
        let data = self.read_entry_parallel(entry, cipher)?;
        if sha256(&data) != entry.hash {
            return Err(Error::Integrity(format!(
                "chunk hash mismatch for '{}'",
                entry.path
            )));
        }
        Ok(())
    }

    pub fn extract<F>(
        &self,
        destination: impl AsRef<Path>,
        cipher: Option<&ArchiveCipher>,
        should_extract: F,
        progress: Option<&ProgressCallback<'_>>,
    ) -> Result<Vec<PathBuf>>
    where
        F: Fn(&str) -> bool + Send + Sync,
    {
        let destination = destination.as_ref();
        std::fs::create_dir_all(destination).context(destination)?;
        let groups = self
            .grouped_entries()
            .into_iter()
            .filter(|(path, _)| should_extract(path))
            .collect::<Vec<_>>();
        let total = groups
            .iter()
            .flat_map(|(_, entries)| entries)
            .map(|entry| entry.original_size as u64)
            .sum::<u64>();
        let completed = AtomicU64::new(0);
        let results: Vec<Result<PathBuf>> = groups
            .par_iter()
            .map(|(archive_path, entries)| {
                let result = self.extract_group(
                    destination,
                    archive_path,
                    entries,
                    cipher,
                    &completed,
                    total,
                    progress,
                );
                if let Some(callback) = progress {
                    let done = completed.load(Ordering::Relaxed);
                    callback(done, total);
                }
                result
            })
            .collect();
        let mut extracted = Vec::with_capacity(results.len());
        for result in results {
            extracted.push(result?);
        }
        extracted.sort();
        Ok(extracted)
    }

    #[allow(clippy::too_many_arguments)]
    fn extract_group(
        &self,
        destination: &Path,
        archive_path: &str,
        entries: &[ArchiveEntry],
        cipher: Option<&ArchiveCipher>,
        completed: &AtomicU64,
        total: u64,
        progress: Option<&ProgressCallback<'_>>,
    ) -> Result<PathBuf> {
        let output = safe_join(destination, archive_path)?;
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent).context(parent)?;
        }
        let temporary = output.with_file_name(format!(
            ".{}.part",
            output
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("payload")
        ));
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&temporary)
            .context(&temporary)?;
        file.set_len(entries[0].full_size).context(&temporary)?;
        let mut ordered = entries.to_vec();
        ordered.sort_by_key(|entry| entry.chunk_index);
        let mut next_offset = 0u64;
        for entry in &ordered {
            let data = self.read_entry_parallel(entry, cipher)?;
            let offset = next_offset;
            next_offset = next_offset
                .checked_add(data.len() as u64)
                .ok_or_else(|| Error::Integrity("chunk offset overflow".into()))?;
            if offset
                .checked_add(data.len() as u64)
                .map(|end| end > entries[0].full_size)
                .unwrap_or(true)
            {
                return Err(Error::Integrity(format!(
                    "chunk exceeds file size for '{archive_path}'"
                )));
            }
            file.seek(SeekFrom::Start(offset)).context(&temporary)?;
            file.write_all(&data).context(&temporary)?;
            let done =
                completed.fetch_add(data.len() as u64, Ordering::Relaxed) + data.len() as u64;
            if let Some(callback) = progress {
                callback(done, total);
            }
        }
        file.flush().context(&temporary)?;
        file.seek(SeekFrom::Start(0)).context(&temporary)?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 128 * 1024];
        loop {
            let read = file.read(&mut buffer).context(&temporary)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        if hasher.finalize().as_slice() != entries[0].file_hash {
            return Err(Error::Integrity(format!(
                "extracted file hash mismatch for '{archive_path}'"
            )));
        }
        drop(file);
        if output.exists() {
            std::fs::remove_file(&output).context(&output)?;
        }
        std::fs::rename(&temporary, &output).context(&output)?;
        Ok(output)
    }
}

fn read_entry_with(
    file: &mut File,
    payload_offset: u64,
    entry: &ArchiveEntry,
    cipher: Option<&ArchiveCipher>,
) -> Result<Vec<u8>> {
    file.seek(SeekFrom::Start(payload_offset + entry.offset))
        .context("seek archive chunk")?;
    let mut stored = vec![0u8; entry.stored_size as usize];
    file.read_exact(&mut stored).context("read archive chunk")?;
    let compressed = if entry.encrypted {
        let cipher = cipher.ok_or_else(|| {
            Error::Crypto("hardware-bound payload requires this device's key".into())
        })?;
        cipher.decrypt(&stored, entry)?
    } else {
        stored
    };
    let plain = match entry.codec {
        Codec::None => compressed,
        Codec::Zstd => zstd::stream::decode_all(compressed.as_slice())
            .map_err(|error| Error::Format(format!("zstd decode failed: {error}")))?,
        Codec::Lz4 => lz4_flex::block::decompress(&compressed, entry.original_size as usize)
            .map_err(|error| Error::Format(format!("lz4 decode failed: {error}")))?,
    };
    if plain.len() != entry.original_size as usize || sha256(&plain) != entry.hash {
        return Err(Error::Integrity(format!(
            "chunk hash mismatch for '{}' #{}",
            entry.path, entry.chunk_index
        )));
    }
    Ok(plain)
}

/// Called only after the caller bounds compressed and plain chunk sizes.
fn read_entry_bounded(
    file: &mut File,
    payload_offset: u64,
    entry: &ArchiveEntry,
    cipher: Option<&ArchiveCipher>,
) -> Result<Vec<u8>> {
    file.seek(SeekFrom::Start(payload_offset + entry.offset))
        .context("seek verified archive chunk")?;
    let mut stored = vec![0u8; entry.stored_size as usize];
    file.read_exact(&mut stored)
        .context("read verified archive chunk")?;
    let compressed = if entry.encrypted {
        cipher
            .ok_or_else(|| {
                Error::Crypto("hardware-bound payload requires this device's key".into())
            })?
            .decrypt(&stored, entry)?
    } else {
        stored
    };
    let bounded_size = entry.original_size as usize;
    let plain = match entry.codec {
        Codec::None => compressed,
        Codec::Lz4 => lz4_flex::block::decompress(&compressed, bounded_size)
            .map_err(|error| Error::Format(format!("lz4 decode failed: {error}")))?,
        Codec::Zstd => {
            let mut decoder = zstd::stream::read::Decoder::new(compressed.as_slice())
                .context("open verified zstd chunk")?;
            decoder
                .window_log_max(24)
                .context("limit verified zstd window")?;
            let mut plain = Vec::with_capacity(bounded_size);
            decoder
                .take(bounded_size as u64 + 1)
                .read_to_end(&mut plain)
                .context("decode bounded verified zstd chunk")?;
            plain
        }
    };
    if plain.len() != bounded_size || sha256(&plain) != entry.hash {
        return Err(Error::Integrity(format!(
            "verified chunk hash mismatch for '{}' #{}",
            entry.path, entry.chunk_index
        )));
    }
    Ok(plain)
}

#[derive(Debug, Clone)]
pub struct ArchiveCipher {
    key: [u8; 32],
}

impl ArchiveCipher {
    pub fn new(key: [u8; 32]) -> Self {
        Self { key }
    }

    fn encrypt(&self, plain: &[u8], entry: &ArchiveEntry) -> Result<Vec<u8>> {
        let mut nonce_bytes = [0u8; 12];
        rand::RngCore::fill_bytes(&mut OsRng, &mut nonce_bytes);
        let aad = entry_aad(entry);
        let cipher = ChaCha20Poly1305::new((&self.key).into());
        let ciphertext = cipher
            .encrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: plain,
                    aad: &aad,
                },
            )
            .map_err(|_| Error::Crypto("payload encryption failed".into()))?;
        let mut output = Vec::with_capacity(12 + ciphertext.len());
        output.extend_from_slice(&nonce_bytes);
        output.extend_from_slice(&ciphertext);
        Ok(output)
    }

    fn decrypt(&self, stored: &[u8], entry: &ArchiveEntry) -> Result<Vec<u8>> {
        if stored.len() < 12 {
            return Err(Error::Crypto("encrypted chunk is truncated".into()));
        }
        let nonce = Nonce::from_slice(&stored[..12]);
        let aad = entry_aad(entry);
        let cipher = ChaCha20Poly1305::new((&self.key).into());
        cipher
            .decrypt(
                nonce,
                Payload {
                    msg: &stored[12..],
                    aad: &aad,
                },
            )
            .map_err(|_| Error::Crypto("payload authentication failed".into()))
    }
}

fn entry_aad(entry: &ArchiveEntry) -> Vec<u8> {
    let mut aad = Vec::with_capacity(96);
    aad.extend_from_slice(b"appwrap-chunk-v1\0");
    aad.extend_from_slice(entry.path.as_bytes());
    aad.extend_from_slice(&entry.chunk_index.to_le_bytes());
    aad.extend_from_slice(&entry.hash);
    aad
}

pub struct ArchiveWriter {
    payload: File,
    payload_path: PathBuf,
    entries: Vec<ArchiveEntry>,
    chain: IntegrityChain,
    chunk_size: u32,
    codec: Codec,
    level: i32,
    cipher: Option<ArchiveCipher>,
}

#[derive(Debug, Clone)]
pub struct ArchiveBuildResult {
    pub path: PathBuf,
    pub archive_hash: [u8; 32],
    pub manifest_hash: [u8; 32],
    pub chain_blocks: Vec<IntegrityBlock>,
}

impl ArchiveWriter {
    pub fn new(
        payload_path: impl AsRef<Path>,
        algorithm: CompressionAlgorithm,
        chunk_size: u32,
        level: i32,
        cipher: Option<ArchiveCipher>,
    ) -> Result<Self> {
        let payload_path = payload_path.as_ref().to_path_buf();
        if let Some(parent) = payload_path.parent() {
            std::fs::create_dir_all(parent).context(parent)?;
        }
        let payload = OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&payload_path)
            .context(&payload_path)?;
        Ok(Self {
            payload,
            payload_path,
            entries: Vec::new(),
            chain: IntegrityChain::default(),
            chunk_size,
            codec: Codec::from_algorithm(algorithm),
            level,
            cipher,
        })
    }

    pub fn entries(&self) -> &[ArchiveEntry] {
        &self.entries
    }

    pub fn add_file(&mut self, source: impl AsRef<Path>, archive_path: &str) -> Result<()> {
        let source = source.as_ref();
        self.validate_new_file(archive_path)?;
        let metadata = std::fs::metadata(source).context(source)?;
        if !metadata.is_file() {
            return Err(Error::Validation(format!(
                "archive source is not a file: {}",
                source.display()
            )));
        }
        let input = File::open(source).context(source)?;
        self.add_reader(input, metadata.len(), archive_path, source.display())
    }

    /// Adds one caller-owned memory buffer without staging a source file.
    /// Uses the same chunking, encoding and integrity path as files.
    pub fn add_bytes(&mut self, bytes: &[u8], archive_path: &str) -> Result<()> {
        self.validate_new_file(archive_path)?;
        self.add_reader(bytes, bytes.len() as u64, archive_path, archive_path)
    }

    fn validate_new_file(&self, archive_path: &str) -> Result<()> {
        validate_archive_path(archive_path)?;
        if self.entries.iter().any(|entry| entry.path == archive_path) {
            return Err(Error::Validation(format!(
                "duplicate archive path '{archive_path}'"
            )));
        }
        Ok(())
    }

    fn add_reader(
        &mut self,
        mut input: impl Read,
        full_size: u64,
        archive_path: &str,
        source_label: impl std::fmt::Display,
    ) -> Result<()> {
        if self.chunk_size == 0 || self.chunk_size > 64 * 1024 * 1024 {
            return Err(Error::Validation(
                "chunk size must be between 1 and 64 MiB".into(),
            ));
        }
        let chunk_count = full_size.div_ceil(self.chunk_size as u64).max(1) as u32;
        let mut file_hasher = Sha256::new();
        for chunk_index in 0..chunk_count {
            let offset_in_file = chunk_index as u64 * self.chunk_size as u64;
            let plain_len = (full_size - offset_in_file).min(self.chunk_size as u64) as usize;
            let mut plain = vec![0u8; plain_len];
            let read = read_up_to(&mut input, &mut plain)?;
            if read != plain_len {
                return Err(Error::Integrity(format!(
                    "archive source changed while reading '{source_label}'"
                )));
            }
            file_hasher.update(&plain);
            let hash = sha256(&plain);
            self.chain.push(&plain);
            let compressed = compress(&plain, self.codec, self.level)?;
            let mut entry = ArchiveEntry {
                path: archive_path.to_owned(),
                chunk_index,
                chunk_count,
                original_size: plain.len() as u32,
                stored_size: 0,
                codec: self.codec,
                encrypted: self.cipher.is_some(),
                offset: self.payload.stream_position().context(&self.payload_path)?,
                hash,
                full_size,
                file_hash: [0u8; 32],
            };
            let stored = if let Some(cipher) = &self.cipher {
                cipher.encrypt(&compressed, &entry)?
            } else {
                compressed
            };
            entry.stored_size = stored.len() as u32;
            self.payload
                .write_all(&stored)
                .context(&self.payload_path)?;
            self.entries.push(entry);
        }
        let file_hash: [u8; 32] = file_hasher.finalize().into();
        for entry in self.entries.iter_mut().rev().take(chunk_count as usize) {
            entry.file_hash = file_hash;
        }
        Ok(())
    }

    pub fn finish(
        mut self,
        manifest: &PackageManifest,
        output: impl AsRef<Path>,
    ) -> Result<ArchiveBuildResult> {
        manifest.validate()?;
        self.payload.flush().context(&self.payload_path)?;
        let payload_len = self.payload.metadata().context(&self.payload_path)?.len();
        let manifest_bytes = serde_json::to_vec(manifest)?;
        let manifest_hash = sha256(&manifest_bytes);
        let output = output.as_ref().to_path_buf();
        if output == self.payload_path {
            return Err(Error::Validation(
                "archive output must be distinct from the payload scratch file".into(),
            ));
        }
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent).context(parent)?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&output)
            .context(&output)?;
        file.write_all(ARCHIVE_MAGIC).context(&output)?;
        file.write_all(&ARCHIVE_VERSION.to_le_bytes())
            .context(&output)?;
        file.write_all(&0u16.to_le_bytes()).context(&output)?;
        file.write_all(&(manifest_bytes.len() as u32).to_le_bytes())
            .context(&output)?;
        file.write_all(&(self.entries.len() as u32).to_le_bytes())
            .context(&output)?;
        file.write_all(&payload_len.to_le_bytes())
            .context(&output)?;
        file.write_all(&self.chain.root()).context(&output)?;
        file.write_all(&manifest_bytes).context(&output)?;
        for entry in &self.entries {
            write_entry(&mut file, entry)?;
        }
        self.payload
            .seek(SeekFrom::Start(0))
            .context(&self.payload_path)?;
        std::io::copy(&mut self.payload, &mut file).context(&output)?;
        file.flush().context(&output)?;
        let archive_hash = crate::integrity::sha256_file(&output)?;
        let _ = std::fs::remove_file(&self.payload_path);
        Ok(ArchiveBuildResult {
            path: output,
            archive_hash,
            manifest_hash,
            chain_blocks: self.chain.blocks().to_vec(),
        })
    }
}

fn compress(plain: &[u8], codec: Codec, level: i32) -> Result<Vec<u8>> {
    match codec {
        Codec::None => Ok(plain.to_vec()),
        Codec::Zstd => zstd::stream::encode_all(plain, level)
            .map_err(|error| Error::Format(format!("zstd encode failed: {error}"))),
        Codec::Lz4 => Ok(lz4_flex::block::compress(plain)),
    }
}

fn read_up_to(input: &mut impl Read, output: &mut [u8]) -> Result<usize> {
    let mut read = 0;
    while read < output.len() {
        let count = input
            .read(&mut output[read..])
            .context("read archive source")?;
        if count == 0 {
            break;
        }
        read += count;
    }
    Ok(read)
}

fn write_entry(file: &mut File, entry: &ArchiveEntry) -> Result<()> {
    let path = entry.path.as_bytes();
    file.write_all(&(path.len() as u16).to_le_bytes())
        .context("write path length")?;
    file.write_all(path).context("write path")?;
    file.write_all(&entry.chunk_index.to_le_bytes())
        .context("write chunk index")?;
    file.write_all(&entry.chunk_count.to_le_bytes())
        .context("write chunk count")?;
    file.write_all(&entry.original_size.to_le_bytes())
        .context("write original size")?;
    file.write_all(&entry.stored_size.to_le_bytes())
        .context("write stored size")?;
    file.write_all(&[entry.codec as u8])
        .context("write codec")?;
    file.write_all(&[u8::from(entry.encrypted)])
        .context("write encryption flag")?;
    file.write_all(&entry.offset.to_le_bytes())
        .context("write offset")?;
    file.write_all(&entry.hash).context("write chunk hash")?;
    file.write_all(&entry.full_size.to_le_bytes())
        .context("write full size")?;
    file.write_all(&entry.file_hash)
        .context("write file hash")?;
    Ok(())
}

fn read_u16(file: &mut File) -> Result<u16> {
    let mut bytes = [0u8; 2];
    file.read_exact(&mut bytes).context("read u16")?;
    Ok(u16::from_le_bytes(bytes))
}

fn read_u32(file: &mut File) -> Result<u32> {
    let mut bytes = [0u8; 4];
    file.read_exact(&mut bytes).context("read u32")?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_u64(file: &mut File) -> Result<u64> {
    let mut bytes = [0u8; 8];
    file.read_exact(&mut bytes).context("read u64")?;
    Ok(u64::from_le_bytes(bytes))
}

fn read_u8(file: &mut File) -> Result<u8> {
    let mut byte = [0u8; 1];
    file.read_exact(&mut byte).context("read u8")?;
    Ok(byte[0])
}

fn read_array<const N: usize>(file: &mut File) -> Result<[u8; N]> {
    let mut bytes = [0u8; N];
    file.read_exact(&mut bytes).context("read hash")?;
    Ok(bytes)
}

/// Lexically normalize a path without touching the filesystem: `.`
/// components are dropped and `..` pops the preceding component. Used when
/// the root does not exist yet (a dry-run simulation never creates the
/// staging or install directories), so `canonicalize` is unavailable.
fn lexical_normalize(path: &std::path::Path) -> PathBuf {
    use std::path::Component;
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                normalized.pop();
            }
            Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// Joins a validated archive-relative path onto `root` and proves the result
/// stays inside `root` on disk, not just lexically.
///
/// The nearest *existing* ancestor of the destination is canonicalized, so a
/// junction or symlink planted anywhere below `root` (even one whose own
/// children do not exist yet) is resolved before the containment check. A
/// destination that is itself a link or reparse point is refused outright so
/// writes cannot be redirected through it. When `root` does not exist (a
/// dry-run), nothing below it can exist either and a lexical check suffices.
pub fn safe_join(root: impl AsRef<Path>, relative: &str) -> Result<PathBuf> {
    validate_archive_path(relative)?;
    let root = root.as_ref();
    let joined = root.join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
    let escapes = || Error::Validation("destination escapes the installation root".into());
    let root_full = match root.canonicalize() {
        Ok(full) => full,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // Only a genuinely absent root is a dry-run candidate. Refuse
            // paths we cannot inspect instead of assuming they are absent.
            if !matches!(std::fs::symlink_metadata(root), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            {
                return Err(escapes());
            }
            // `relative` is validated free of traversal and the root is
            // absent, so lexical normalization is exact here.
            if !lexical_normalize(&joined).starts_with(lexical_normalize(root)) {
                return Err(escapes());
            }
            return Ok(joined);
        }
        Err(_) => return Err(escapes()),
    };
    match std::fs::symlink_metadata(&joined) {
        Ok(metadata) if is_link_or_reparse(&metadata) => {
            return Err(Error::Validation(format!(
                "destination '{relative}' is a link or reparse point"
            )));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(escapes()),
    }
    // Walk up from the destination's parent to the nearest entry that exists
    // (it may be a dangling link, which canonicalize then rejects).
    let mut ancestor = joined
        .parent()
        .ok_or_else(|| Error::Validation("invalid destination".into()))?;
    loop {
        match std::fs::symlink_metadata(ancestor) {
            Ok(_) => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                ancestor = match ancestor.parent() {
                    Some(parent) if parent.starts_with(root) => parent,
                    _ => return Err(escapes()),
                };
            }
            Err(_) => return Err(escapes()),
        }
    }
    let ancestor_full = ancestor.canonicalize().map_err(|_| escapes())?;
    if !ancestor_full.starts_with(&root_full) {
        return Err(escapes());
    }
    Ok(joined)
}

fn is_link_or_reparse(metadata: &std::fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

pub fn payload_archive_path(destination: &str) -> Result<String> {
    let normalized = destination.replace('\\', "/");
    let stripped = if let Some(rest) = normalized.strip_prefix("{app}/") {
        format!("app/{rest}")
    } else if let Some(rest) = normalized.strip_prefix("{localappdata}/") {
        format!("localappdata/{rest}")
    } else if let Some(rest) = normalized.strip_prefix("{programdata}/") {
        format!("programdata/{rest}")
    } else if let Some(rest) = normalized.strip_prefix("{programfiles}/") {
        format!("programfiles/{rest}")
    } else if !normalized.contains('/') && !normalized.starts_with('{') {
        format!("app/{normalized}")
    } else {
        return Err(Error::Validation(format!(
            "unsupported destination token in '{destination}'"
        )));
    };
    validate_archive_path(&stripped)?;
    Ok(format!("{PAYLOAD_PREFIX}{stripped}"))
}

pub fn asset_archive_path(relative: &Path) -> Result<String> {
    let normalized = relative.to_string_lossy().replace('\\', "/");
    validate_archive_path(&normalized)?;
    Ok(format!("{ASSET_PREFIX}{normalized}"))
}

pub fn validate_archive_path(value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 2048
        || value.starts_with('/')
        || value.contains('\\')
        || value.contains(':')
        || value.chars().any(char::is_control)
        || value
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(Error::Validation(format!("unsafe archive path '{value}'")));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct OverlayInfo {
    pub archive_offset: u64,
    pub archive_len: u64,
    pub runtime_hash: [u8; 32],
    pub archive_hash: [u8; 32],
    pub manifest_hash: [u8; 32],
    pub signature: Signature,
    pub public_key: VerifyingKey,
    pub key_id: String,
}

impl OverlayInfo {
    pub fn signature_message(&self) -> Vec<u8> {
        let mut message = Vec::with_capacity(OVERLAY_DOMAIN.len() + 96);
        message.extend_from_slice(OVERLAY_DOMAIN);
        message.extend_from_slice(&self.runtime_hash);
        message.extend_from_slice(&self.archive_hash);
        message.extend_from_slice(&self.manifest_hash);
        message
    }

    pub fn verify_signature(&self, trusted_keys: &[[u8; 32]]) -> Result<bool> {
        self.public_key
            .verify(&self.signature_message(), &self.signature)
            .map_err(|_| Error::Integrity("embedded payload signature is invalid".into()))?;
        if trusted_keys.is_empty() {
            return Ok(false);
        }
        Ok(trusted_keys
            .iter()
            .any(|key| key.as_slice() == self.public_key.as_bytes()))
    }
}

/// Checks only for the overlay trailer magic. This is an O(1) mode probe for
/// startup paths; it deliberately does not hash or authenticate the payload.
pub fn has_overlay(path: impl AsRef<Path>) -> Result<bool> {
    let path = path.as_ref();
    let mut file = File::open(path).context(path)?;
    let length = file.metadata().context(path)?.len();
    if length < OVERLAY_TRAILER_LEN {
        return Ok(false);
    }
    file.seek(SeekFrom::Start(length - OVERLAY_TRAILER_LEN))
        .context(path)?;
    let mut magic = [0u8; OVERLAY_MAGIC.len()];
    file.read_exact(&mut magic).context(path)?;
    Ok(magic.as_slice() == OVERLAY_MAGIC.as_slice())
}

pub fn read_overlay(path: impl AsRef<Path>) -> Result<OverlayInfo> {
    let path = path.as_ref();
    let mut file = File::open(path).context(path)?;
    let length = file.metadata().context(path)?.len();
    if length < OVERLAY_TRAILER_LEN {
        return Err(Error::Format("file has no AppWrap overlay".into()));
    }
    file.seek(SeekFrom::Start(length - OVERLAY_TRAILER_LEN))
        .context(path)?;
    let mut trailer = [0u8; OVERLAY_TRAILER_LEN as usize];
    file.read_exact(&mut trailer).context(path)?;
    if &trailer[..16] != OVERLAY_MAGIC {
        return Err(Error::Format("invalid AppWrap overlay magic".into()));
    }
    let archive_len = u64::from_le_bytes(trailer[16..24].try_into().unwrap());
    if length < OVERLAY_TRAILER_LEN + archive_len {
        return Err(Error::Format(
            "overlay archive length exceeds file size".into(),
        ));
    }
    let archive_offset = length - OVERLAY_TRAILER_LEN - archive_len;
    let archive_hash = trailer[24..56].try_into().unwrap();
    let manifest_hash = trailer[56..88].try_into().unwrap();
    let signature = Signature::from_bytes(&trailer[88..152].try_into().unwrap());
    let public_key = VerifyingKey::from_bytes(&trailer[152..184].try_into().unwrap())
        .map_err(|_| Error::Format("invalid overlay public key".into()))?;
    let key_id_bytes = &trailer[184..216];
    let key_id_len = key_id_bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(32);
    if !key_id_bytes[key_id_len..].iter().all(|byte| *byte == 0) {
        return Err(Error::Format("invalid overlay key id padding".into()));
    }
    let key_id = String::from_utf8(key_id_bytes[..key_id_len].to_vec())
        .map_err(|_| Error::Format("overlay key id is not UTF-8".into()))?;
    let mut archive_file = File::open(path).context(path)?;
    let runtime_hash = crate::integrity::sha256_range(&mut archive_file, 0, archive_offset)?;
    let info = OverlayInfo {
        archive_offset,
        runtime_hash,
        archive_len,
        archive_hash,
        manifest_hash,
        signature,
        public_key,
        key_id,
    };
    if !info.verify_signature(&[info.public_key.to_bytes()])? {
        return Err(Error::Integrity(
            "payload signature verification failed".into(),
        ));
    }
    let actual_archive_hash =
        crate::integrity::sha256_range(&mut archive_file, archive_offset, archive_len)?;
    if actual_archive_hash != archive_hash {
        return Err(Error::Integrity("overlay archive hash mismatch".into()));
    }
    Ok(info)
}

pub fn append_overlay(
    runtime_template: impl AsRef<Path>,
    archive: impl AsRef<Path>,
    output: impl AsRef<Path>,
    signing_key: &SigningKey,
    key_id: &str,
) -> Result<(OverlayInfo, ArchiveBuildResult)> {
    let runtime_template = runtime_template.as_ref();
    let archive = archive.as_ref();
    let output = output.as_ref();
    let built = ArchiveReader::open(archive)?;
    drop(built);
    let runtime_hash = crate::integrity::sha256_file(runtime_template)?;
    let archive_hash = crate::integrity::sha256_file(archive)?;
    let mut archive_file = File::open(archive).context(archive)?;
    let mut header = [0u8; 60];
    archive_file.read_exact(&mut header).context(archive)?;
    let manifest_len = u32::from_le_bytes(header[12..16].try_into().unwrap()) as usize;
    let mut manifest_bytes = vec![0u8; manifest_len];
    archive_file
        .read_exact(&mut manifest_bytes)
        .context(archive)?;
    let manifest_hash = sha256(&manifest_bytes);
    let message = signature_message(runtime_hash, archive_hash, manifest_hash);
    let signature = signing_key.sign(&message);
    let public_key = signing_key.verifying_key();
    if key_id.is_empty()
        || key_id.len() > 32
        || key_id
            .bytes()
            .any(|byte| byte == 0 || byte.is_ascii_control())
    {
        return Err(Error::Validation(
            "signing key id must contain 1–32 printable non-NUL bytes".into(),
        ));
    }
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).context(parent)?;
    }
    let mut input = File::open(runtime_template).context(runtime_template)?;
    let mut destination = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(output)
        .context(output)?;
    std::io::copy(&mut input, &mut destination).context(output)?;
    let mut archive_input = File::open(archive).context(archive)?;
    std::io::copy(&mut archive_input, &mut destination).context(output)?;
    let mut trailer = Vec::with_capacity(OVERLAY_TRAILER_LEN as usize);
    trailer.extend_from_slice(OVERLAY_MAGIC);
    trailer.extend_from_slice(&(std::fs::metadata(archive).context(archive)?.len()).to_le_bytes());
    trailer.extend_from_slice(&archive_hash);
    trailer.extend_from_slice(&manifest_hash);
    trailer.extend_from_slice(&signature.to_bytes());
    trailer.extend_from_slice(public_key.as_bytes());
    trailer.extend_from_slice(key_id.as_bytes());
    trailer.resize(OVERLAY_TRAILER_LEN as usize, 0);
    destination.write_all(&trailer).context(output)?;
    destination.flush().context(output)?;
    let result = ArchiveBuildResult {
        path: archive.to_path_buf(),
        archive_hash,
        manifest_hash,
        chain_blocks: Vec::new(),
    };
    Ok((
        OverlayInfo {
            runtime_hash,
            archive_offset: std::fs::metadata(runtime_template)
                .context(runtime_template)?
                .len(),
            archive_len: std::fs::metadata(archive).context(archive)?.len(),
            archive_hash,
            manifest_hash,
            signature,
            public_key,
            key_id: key_id.into(),
        },
        result,
    ))
}

fn signature_message(
    runtime_hash: [u8; 32],
    archive_hash: [u8; 32],
    manifest_hash: [u8; 32],
) -> Vec<u8> {
    let mut message = Vec::with_capacity(OVERLAY_DOMAIN.len() + 96);
    message.extend_from_slice(OVERLAY_DOMAIN);
    message.extend_from_slice(&runtime_hash);
    message.extend_from_slice(&archive_hash);
    message.extend_from_slice(&manifest_hash);
    message
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{Component, PackageFile, PackageInfo};
    use std::io::Write;

    fn manifest() -> PackageManifest {
        PackageManifest {
            schema_version: 1,
            package: PackageInfo {
                id: "test".into(),
                name: "Test".into(),
                version: crate::Version::parse("1.0.0").unwrap(),
                publisher: "Tests".into(),
                description: String::new(),
                authors: vec![],
                homepage: String::new(),
                copyright: String::new(),
                license: Default::default(),
                main_executable: Some("Demo.exe".into()),
            },
            install: Default::default(),
            compression: Default::default(),
            theme: Default::default(),
            branding: Default::default(),
            update: Default::default(),
            security: Default::default(),
            telemetry: Default::default(),
            components: vec![Component {
                id: "core".into(),
                name: "Core".into(),
                description: String::new(),
                default: true,
                required: true,
                condition: crate::Condition::Always(true),
                depends_on: vec![],
                features: vec![],
                size_hint: 0,
            }],
            files: vec![PackageFile {
                source: "Demo.exe".into(),
                destination: "{app}/Demo.exe".into(),
                component: Some("core".into()),
                condition: crate::Condition::Always(true),
                sha256: None,
                size: None,
                executable: true,
                overwrite: false,
            }],
            prerequisites: vec![],
            registry: vec![],
            associations: vec![],
            environment: vec![],
            services: vec![],
            firewall: vec![],
            actions: vec![],
            plugins: vec![],
            finish: vec![],
            migration: Default::default(),
        }
    }

    #[test]
    fn archive_round_trip_zstd_and_lz4() {
        for algorithm in [
            CompressionAlgorithm::Zstd,
            CompressionAlgorithm::Lz4,
            CompressionAlgorithm::None,
        ] {
            let temp = tempfile::tempdir().unwrap();
            let source = temp.path().join("source.bin");
            std::fs::File::create(&source)
                .unwrap()
                .write_all(&b"hello world".repeat(100_000))
                .unwrap();
            let payload = temp.path().join("payload.tmp");
            let mut writer = ArchiveWriter::new(&payload, algorithm, 64 * 1024, 3, None).unwrap();
            writer.add_file(&source, "Demo.exe").unwrap();
            let archive = temp.path().join("test.awpkg");
            writer.finish(&manifest(), &archive).unwrap();
            let mut reader = ArchiveReader::open(&archive).unwrap();
            let expected = std::fs::read(&source).unwrap();
            let expected_hash = sha256(&expected);
            let mut streamed = Vec::new();
            reader
                .copy_file_verified(
                    "Demo.exe",
                    None,
                    expected.len() as u64,
                    expected_hash,
                    &mut streamed,
                )
                .unwrap();
            assert_eq!(streamed, expected);

            let mut untouched = Vec::new();
            assert!(reader
                .copy_file_verified(
                    "Demo.exe",
                    None,
                    expected.len() as u64,
                    [0; 32],
                    &mut untouched
                )
                .is_err());
            let original_size = reader.metadata.entries[1].original_size;
            reader.metadata.entries[1].original_size = 16 * 1024 * 1024 + 1;
            assert!(reader
                .copy_file_verified(
                    "Demo.exe",
                    None,
                    expected.len() as u64,
                    expected_hash,
                    &mut untouched
                )
                .is_err());
            reader.metadata.entries[1].original_size = original_size;
            let original_index = reader.metadata.entries[1].chunk_index;
            reader.metadata.entries[1].chunk_index = reader.metadata.entries[0].chunk_index;
            assert!(reader
                .copy_file_verified(
                    "Demo.exe",
                    None,
                    expected.len() as u64,
                    expected_hash,
                    &mut untouched
                )
                .is_err());
            reader.metadata.entries[1].chunk_index = original_index;
            assert!(
                untouched.is_empty(),
                "invalid inventory must not write a byte"
            );
            reader.verify(None, None).unwrap();
            let output = temp.path().join("out");
            reader.extract(&output, None, |_| true, None).unwrap();
            assert_eq!(
                std::fs::read(output.join("Demo.exe")).unwrap(),
                std::fs::read(source).unwrap()
            );
        }
    }

    #[test]
    fn overlay_presence_probe_does_not_verify_payload() {
        let temp = tempfile::tempdir().unwrap();
        let plain = temp.path().join("plain.exe");
        std::fs::write(&plain, vec![0u8; OVERLAY_TRAILER_LEN as usize]).unwrap();
        assert!(!has_overlay(&plain).unwrap());

        let marked = temp.path().join("marked.exe");
        let mut bytes = vec![0u8; OVERLAY_TRAILER_LEN as usize];
        bytes[..OVERLAY_MAGIC.len()].copy_from_slice(OVERLAY_MAGIC);
        std::fs::write(&marked, bytes).unwrap();
        assert!(has_overlay(&marked).unwrap());
        assert!(read_overlay(&marked).is_err());
    }

    /// Creates a directory link at `link` pointing to `target`: a junction on
    /// Windows (no privilege needed) or a symlink elsewhere.
    fn link_dir(target: &Path, link: &Path) {
        #[cfg(windows)]
        {
            let status = std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "mklink /J failed");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[test]
    fn safe_join_rejects_link_below_root_with_missing_children() {
        // A junction inside the root whose children do not exist yet used to
        // skip the containment check entirely.
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        link_dir(&outside, &root.join("evil"));
        assert!(safe_join(&root, "evil/new/dir/payload.dll").is_err());
        assert!(safe_join(&root, "evil/payload.dll").is_err());
        assert!(!outside.join("new").exists());
    }

    #[test]
    fn safe_join_rejects_destination_that_is_a_link() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let inside = root.join("real");
        std::fs::create_dir_all(&inside).unwrap();
        // Even a link that resolves inside the root is refused as a write
        // target, since writes would follow it.
        link_dir(&inside, &root.join("alias"));
        assert!(safe_join(&root, "alias").is_err());
        assert!(safe_join(&root, "real/file.txt").is_ok());
    }

    #[test]
    fn safe_join_accepts_missing_children_below_real_dirs() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir_all(root.join("app")).unwrap();
        let joined = safe_join(&root, "app/new/deeper/file.txt").unwrap();
        assert!(joined.starts_with(&root));
    }

    #[test]
    fn safe_join_accepts_missing_root() {
        // A dry-run never creates the staging or destination directories, so
        // the containment check must not require the root to exist.
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("does").join("not").join("exist");
        let joined = safe_join(&missing, "app/Demo.exe").unwrap();
        assert!(joined.starts_with(&missing));
        assert!(safe_join(&missing, "../escape.exe").is_err());
    }

    #[test]
    fn overlay_requires_signature() {
        let temp = tempfile::tempdir().unwrap();
        let template = temp.path().join("runtime.exe");
        std::fs::write(&template, b"MZ fake runtime").unwrap();
        let payload = temp.path().join("payload.tmp");
        let mut writer =
            ArchiveWriter::new(&payload, CompressionAlgorithm::None, 64 * 1024, 0, None).unwrap();
        let source = temp.path().join("source.bin");
        std::fs::write(&source, b"data").unwrap();
        writer.add_file(&source, "Demo.exe").unwrap();
        let archive = temp.path().join("test.awpkg");
        writer.finish(&manifest(), &archive).unwrap();
        let key = SigningKey::from_bytes(&[7u8; 32]);
        let installer = temp.path().join("setup.exe");
        append_overlay(&template, &archive, &installer, &key, "test").unwrap();
        let overlay = read_overlay(&installer).unwrap();
        assert!(overlay
            .verify_signature(&[key.verifying_key().to_bytes()])
            .unwrap());
        let mut tampered = std::fs::read(&installer).unwrap();
        tampered[5] ^= 1;
        std::fs::write(&installer, tampered).unwrap();
        assert!(read_overlay(&installer).is_err());
    }
}
