//! Verify a release installer's overlay and every archived payload chunk.

use std::error::Error;
use std::path::PathBuf;

use appwrap_core::archive::{read_overlay, ArchiveReader};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let installer = PathBuf::from(args.next().ok_or("missing installer path")?);
    let expected_key = args.next();
    if args.next().is_some() {
        return Err("unexpected extra arguments".into());
    }
    let overlay = read_overlay(&installer)?;
    if let Some(expected) = expected_key {
        let expected = expected
            .into_string()
            .map_err(|_| "public key is not UTF-8")?;
        if !expected.eq_ignore_ascii_case(&hex::encode(overlay.public_key.to_bytes())) {
            return Err("installer public key does not match the expected release key".into());
        }
    }
    let trusted = overlay.verify_signature(&[overlay.public_key.to_bytes()])?;
    let reader = ArchiveReader::open_overlay(&installer, &overlay)?;
    reader.verify(None, None)?;
    let files = reader
        .grouped_entries()
        .iter()
        .map(|(path, entries)| {
            (
                path.clone(),
                serde_json::json!({
                    "chunks": entries.len(),
                    "bytes": entries[0].full_size,
                    "sha256": hex::encode(entries[0].file_hash),
                }),
            )
        })
        .collect::<serde_json::Map<String, serde_json::Value>>();
    let inspection = serde_json::json!({
        "installer": installer,
        "trusted": trusted,
        "key_id": overlay.key_id,
        "public_key": hex::encode(overlay.public_key.to_bytes()),
        "archive_offset": overlay.archive_offset,
        "archive_len": overlay.archive_len,
        "runtime_hash": hex::encode(overlay.runtime_hash),
        "archive_hash": hex::encode(overlay.archive_hash),
        "manifest_hash": hex::encode(overlay.manifest_hash),
        "chunk_entry_count": reader.entries().len(),
        "file_count": files.len(),
        "files": files,
    });
    println!("{}", serde_json::to_string_pretty(&inspection)?);
    Ok(())
}
