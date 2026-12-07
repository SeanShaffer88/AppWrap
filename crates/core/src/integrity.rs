use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::error::IoContext;
use crate::{Error, Result};

pub const INTEGRITY_DOMAIN: &[u8] = b"appwrap-integrity-v1\0";

pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(sha256(data))
}

pub fn sha256_file(path: impl AsRef<Path>) -> Result<[u8; 32]> {
    let path = path.as_ref();
    let mut file = File::open(path).context(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 128 * 1024];
    loop {
        let read = file.read(&mut buffer).context(path)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().into())
}

pub fn sha256_range(file: &mut File, offset: u64, length: u64) -> Result<[u8; 32]> {
    file.seek(SeekFrom::Start(offset)).context("seek range")?;
    let mut hasher = Sha256::new();
    let mut remaining = length;
    let mut buffer = vec![0u8; 128 * 1024];
    while remaining > 0 {
        let wanted = remaining.min(buffer.len() as u64) as usize;
        let read = file.read(&mut buffer[..wanted]).context("read range")?;
        if read == 0 {
            return Err(Error::Integrity(
                "unexpected end of file while hashing".into(),
            ));
        }
        hasher.update(&buffer[..read]);
        remaining -= read as u64;
    }
    Ok(hasher.finalize().into())
}

/// A SHA-256 hash chain. Every block commits to the previous block and its own
/// content, providing offline tamper evidence without a network or ledger service.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntegrityBlock {
    pub index: u64,
    pub previous: [u8; 32],
    pub content: [u8; 32],
    pub hash: [u8; 32],
}

impl IntegrityBlock {
    pub fn compute(index: u64, previous: [u8; 32], content: &[u8]) -> Self {
        let content_hash = sha256(content);
        let mut hasher = Sha256::new();
        hasher.update(INTEGRITY_DOMAIN);
        hasher.update(index.to_le_bytes());
        hasher.update(previous);
        hasher.update(content_hash);
        let hash = hasher.finalize().into();
        Self {
            index,
            previous,
            content: content_hash,
            hash,
        }
    }
}

#[derive(Debug, Clone)]
pub struct IntegrityChain {
    previous: [u8; 32],
    blocks: Vec<IntegrityBlock>,
}

impl Default for IntegrityChain {
    fn default() -> Self {
        Self {
            previous: sha256(INTEGRITY_DOMAIN),
            blocks: Vec::new(),
        }
    }
}

impl IntegrityChain {
    pub fn push(&mut self, data: &[u8]) -> IntegrityBlock {
        let block = IntegrityBlock::compute(self.blocks.len() as u64, self.previous, data);
        self.previous = block.hash;
        self.blocks.push(block.clone());
        block
    }

    pub fn blocks(&self) -> &[IntegrityBlock] {
        &self.blocks
    }

    pub fn root(&self) -> [u8; 32] {
        self.previous
    }

    pub fn verify(blocks: &[IntegrityBlock], expected_root: [u8; 32]) -> Result<()> {
        let mut previous = sha256(INTEGRITY_DOMAIN);
        for (index, block) in blocks.iter().enumerate() {
            if block.index != index as u64 || block.previous != previous {
                return Err(Error::Integrity(format!(
                    "hash chain is invalid at block {index}"
                )));
            }
            let mut hasher = Sha256::new();
            hasher.update(INTEGRITY_DOMAIN);
            hasher.update(block.index.to_le_bytes());
            hasher.update(block.previous);
            hasher.update(block.content);
            if hasher.finalize().as_slice() != block.hash {
                return Err(Error::Integrity(format!(
                    "hash chain digest mismatch at block {index}"
                )));
            }
            previous = block.hash;
        }
        if previous != expected_root {
            return Err(Error::Integrity("hash chain root mismatch".into()));
        }
        Ok(())
    }
}

pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

pub fn write_all_at(file: &mut File, offset: u64, bytes: &[u8]) -> Result<()> {
    file.seek(SeekFrom::Start(offset)).context("seek output")?;
    file.write_all(bytes).context("write output")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_detects_reordering_and_content_changes() {
        let mut chain = IntegrityChain::default();
        chain.push(b"one");
        chain.push(b"two");
        assert!(IntegrityChain::verify(chain.blocks(), chain.root()).is_ok());
        let mut changed = chain.blocks().to_vec();
        changed[1].content[0] ^= 1;
        assert!(IntegrityChain::verify(&changed, chain.root()).is_err());
    }
}
