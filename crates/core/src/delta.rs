use serde::Serialize;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use crate::error::IoContext;
use crate::integrity::sha256;
use crate::{Error, Result};

const DELTA_MAGIC: &[u8; 8] = b"AWDELTA1";
const BLOCK_SIZE: usize = 4096;

#[derive(Debug, Clone, Copy)]
enum Operation {
    Copy { offset: u64, length: u32 },
    Literal { length: u32 },
}

#[derive(Debug, Clone, Serialize)]
pub struct DeltaStats {
    pub base_bytes: u64,
    pub target_bytes: u64,
    pub copy_bytes: u64,
    pub literal_bytes: u64,
    pub operations: u64,
}

/// Creates a deterministic, local binary delta. Matching 4 KiB blocks are copied
/// from the reviewed base; all other bytes are stored literally and authenticated.
pub fn create_delta(
    base: impl AsRef<Path>,
    target: impl AsRef<Path>,
    output: impl AsRef<Path>,
) -> Result<DeltaStats> {
    let base = base.as_ref();
    let target = target.as_ref();
    let output = output.as_ref();
    let base_bytes = std::fs::read(base).context(base)?;
    let target_bytes = std::fs::read(target).context(target)?;
    let base_hash = sha256(&base_bytes);
    let target_hash = sha256(&target_bytes);
    let mut blocks: BTreeMap<[u8; 32], Vec<u64>> = BTreeMap::new();
    for (index, chunk) in base_bytes.chunks(BLOCK_SIZE).enumerate() {
        blocks
            .entry(sha256(chunk))
            .or_default()
            .push(index as u64 * BLOCK_SIZE as u64);
    }
    let mut operations = Vec::new();
    let mut copy_bytes = 0u64;
    let mut literal_bytes = 0u64;
    for (index, chunk) in target_bytes.chunks(BLOCK_SIZE).enumerate() {
        let offset = blocks
            .get(&sha256(chunk))
            .and_then(|offsets| offsets.first())
            .copied();
        if let Some(offset) = offset {
            operations.push(Operation::Copy {
                offset,
                length: chunk.len() as u32,
            });
            copy_bytes += chunk.len() as u64;
        } else {
            operations.push(Operation::Literal {
                length: chunk.len() as u32,
            });
            literal_bytes += chunk.len() as u64;
        }
        let _ = index;
    }
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).context(parent)?;
    }
    let mut file = File::create(output).context(output)?;
    file.write_all(DELTA_MAGIC).context(output)?;
    file.write_all(&1u16.to_le_bytes()).context(output)?;
    file.write_all(&base_hash).context(output)?;
    file.write_all(&target_hash).context(output)?;
    file.write_all(&(operations.len() as u64).to_le_bytes())
        .context(output)?;
    let mut target_cursor = 0usize;
    for operation in &operations {
        match *operation {
            Operation::Copy { offset, length } => {
                file.write_all(&[1]).context(output)?;
                file.write_all(&offset.to_le_bytes()).context(output)?;
                file.write_all(&length.to_le_bytes()).context(output)?;
            }
            Operation::Literal { length } => {
                file.write_all(&[2]).context(output)?;
                file.write_all(&length.to_le_bytes()).context(output)?;
                file.write_all(&target_bytes[target_cursor..target_cursor + length as usize])
                    .context(output)?;
            }
        }
        target_cursor += match *operation {
            Operation::Copy { length, .. } | Operation::Literal { length } => length as usize,
        };
    }
    file.flush().context(output)?;
    Ok(DeltaStats {
        base_bytes: base_bytes.len() as u64,
        target_bytes: target_bytes.len() as u64,
        copy_bytes,
        literal_bytes,
        operations: operations.len() as u64,
    })
}

pub fn apply_delta(
    base: impl AsRef<Path>,
    delta: impl AsRef<Path>,
    output: impl AsRef<Path>,
) -> Result<DeltaStats> {
    let base = base.as_ref();
    let delta = delta.as_ref();
    let output = output.as_ref();
    let base_bytes = std::fs::read(base).context(base)?;
    let delta_bytes = std::fs::read(delta).context(delta)?;
    if delta_bytes.len() < 8 + 2 + 32 + 32 + 8 || &delta_bytes[..8] != DELTA_MAGIC {
        return Err(Error::Format("invalid delta header".into()));
    }
    let version = u16::from_le_bytes(delta_bytes[8..10].try_into().unwrap());
    if version != 1 {
        return Err(Error::Format(format!(
            "unsupported delta version {version}"
        )));
    }
    let base_hash: [u8; 32] = delta_bytes[10..42].try_into().unwrap();
    let target_hash: [u8; 32] = delta_bytes[42..74].try_into().unwrap();
    if sha256(&base_bytes) != base_hash {
        return Err(Error::Integrity("delta base hash mismatch".into()));
    }
    let operation_count = u64::from_le_bytes(delta_bytes[74..82].try_into().unwrap());
    if operation_count > 10_000_000 {
        return Err(Error::Format(
            "delta operation count exceeds safe limits".into(),
        ));
    }
    let mut cursor = 82usize;
    let mut output_bytes = Vec::new();
    let mut copy_bytes = 0u64;
    let mut literal_bytes = 0u64;
    for _ in 0..operation_count {
        let kind = *delta_bytes
            .get(cursor)
            .ok_or_else(|| Error::Format("truncated delta operation".into()))?;
        cursor += 1;
        match kind {
            1 => {
                if cursor + 12 > delta_bytes.len() {
                    return Err(Error::Format("truncated copy operation".into()));
                }
                let offset =
                    u64::from_le_bytes(delta_bytes[cursor..cursor + 8].try_into().unwrap());
                let length =
                    u32::from_le_bytes(delta_bytes[cursor + 8..cursor + 12].try_into().unwrap())
                        as usize;
                cursor += 12;
                let end = offset
                    .checked_add(length as u64)
                    .ok_or_else(|| Error::Format("copy range overflow".into()))?
                    as usize;
                if end > base_bytes.len() || output_bytes.len().checked_add(length).is_none() {
                    return Err(Error::Integrity(
                        "copy operation is outside the base file".into(),
                    ));
                }
                output_bytes.extend_from_slice(&base_bytes[offset as usize..end]);
                copy_bytes += length as u64;
            }
            2 => {
                if cursor + 4 > delta_bytes.len() {
                    return Err(Error::Format("truncated literal operation".into()));
                }
                let length = u32::from_le_bytes(delta_bytes[cursor..cursor + 4].try_into().unwrap())
                    as usize;
                cursor += 4;
                if cursor + length > delta_bytes.len() {
                    return Err(Error::Format("truncated literal data".into()));
                }
                output_bytes.extend_from_slice(&delta_bytes[cursor..cursor + length]);
                cursor += length;
                literal_bytes += length as u64;
            }
            _ => {
                return Err(Error::Format(format!(
                    "unknown delta operation {kind} at offset {cursor}"
                )))
            }
        }
    }
    if cursor != delta_bytes.len() {
        return Err(Error::Format("delta has trailing data".into()));
    }
    if sha256(&output_bytes) != target_hash {
        return Err(Error::Integrity("delta target hash mismatch".into()));
    }
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).context(parent)?;
    }
    let mut file = File::create(output).context(output)?;
    file.write_all(&output_bytes).context(output)?;
    file.flush().context(output)?;
    Ok(DeltaStats {
        base_bytes: base_bytes.len() as u64,
        target_bytes: output_bytes.len() as u64,
        copy_bytes,
        literal_bytes,
        operations: operation_count,
    })
}

pub fn read_exact_from(file: &mut File, length: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![0u8; length];
    file.read_exact(&mut bytes).context("read delta")?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_round_trip_and_tamper_detection() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("base.bin");
        let target = temp.path().join("target.bin");
        let patch = temp.path().join("update.awdelta");
        let output = temp.path().join("output.bin");
        let mut old = b"version one payload".repeat(10_000).to_vec();
        old.extend_from_slice(b"old tail");
        let mut new = old.clone();
        new[100..119].copy_from_slice(b"version two payload");
        new.extend_from_slice(b"new tail");
        std::fs::write(&base, &old).unwrap();
        std::fs::write(&target, &new).unwrap();
        create_delta(&base, &target, &patch).unwrap();
        apply_delta(&base, &patch, &output).unwrap();
        assert_eq!(std::fs::read(&output).unwrap(), new);
        std::fs::write(&base, b"wrong").unwrap();
        assert!(apply_delta(&base, &patch, &output).is_err());
    }
}
