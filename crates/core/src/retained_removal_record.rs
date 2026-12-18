//! Test-only verifier for a bounded, signed retained-removal attestation.
//! The issuer is pinned independently of the record. This verifies bytes,
//! not issuance by the installed program or trust in a production filesystem.

use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const DOMAIN: &[u8] = b"appwrap-completed-retained-removal-v1\0";
const MAX_BODY: usize = 8192;
const MAX_RETENTION: usize = 18;
const MAX_PILOT_AGE: u64 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EntryKind {
    Directory,
    LegacyFile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileIdentity {
    pub volume: u32,
    pub index: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedEntry {
    pub name: String,
    pub kind: EntryKind,
    pub id: FileIdentity,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub app_id: String,
    pub package_sha256: [u8; 32],
    pub scope: String,
    pub exact_default_root: String,
    pub parent: FileIdentity,
    pub root: FileIdentity,
    pub retained: Vec<RetainedEntry>,
    pub nonce: [u8; 32],
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RemovalRecord {
    schema: u8,
    completed_at: u64,
    binding: Binding,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Rejected {
    Size,
    Signature,
    Schema,
    ChangedBinding,
    NotCurrent,
}

fn signed_message(body: &[u8]) -> Vec<u8> {
    // No decoding, canonicalization or key lookup occurs before verifying
    // exactly these bytes and this explicit record purpose.
    [DOMAIN, body].concat()
}

fn verify(
    body: &[u8],
    signed: &[u8],
    pinned_issuer: &[u8; 32],
    independently_observed: &Binding,
    now: u64,
) -> Result<(), Rejected> {
    if body.is_empty() || body.len() > MAX_BODY {
        return Err(Rejected::Size);
    }
    let signature = Signature::from_slice(signed).map_err(|_| Rejected::Signature)?;
    let issuer = VerifyingKey::from_bytes(pinned_issuer).map_err(|_| Rejected::Signature)?;
    issuer
        .verify_strict(&signed_message(body), &signature)
        .map_err(|_| Rejected::Signature)?;

    let record: RemovalRecord = serde_json::from_slice(body).map_err(|_| Rejected::Schema)?;
    if record.schema != 1 || !valid_binding(&record.binding) {
        return Err(Rejected::Schema);
    }
    if &record.binding != independently_observed {
        return Err(Rejected::ChangedBinding);
    }
    if record.completed_at == 0
        || now
            .checked_sub(record.completed_at)
            .is_none_or(|age| age > MAX_PILOT_AGE)
    {
        return Err(Rejected::NotCurrent);
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum ClaimError {
    Unverified(Rejected),
    AlreadyClaimed,
    Unavailable,
}

fn marker_path(ledger: &Path, nonce: &[u8; 32]) -> PathBuf {
    ledger.join(format!("{}.used", hex::encode(nonce)))
}

// This pilot assumes the caller owns a trusted, existing ledger directory.
// A marker is only a one-way deny record. It is never evidence that removal
// or recovery completed, and an empty or torn marker still consumes the nonce.
pub fn verify_and_claim(
    ledger: &Path,
    body: &[u8],
    signed: &[u8],
    pinned_issuer: &[u8; 32],
    independently_observed: &Binding,
    now: u64,
) -> Result<(), ClaimError> {
    verify(body, signed, pinned_issuer, independently_observed, now)
        .map_err(ClaimError::Unverified)?;

    // Never open an existing marker, follow it, truncate it, or delete it.
    let mut marker = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(marker_path(ledger, &independently_observed.nonce))
        .map_err(|err| match err.kind() {
            ErrorKind::AlreadyExists => ClaimError::AlreadyClaimed,
            _ => ClaimError::Unavailable,
        })?;
    // Independent audit evidence for this exact attestation. Admission does
    // not read any marker, even if the contents appear complete.
    marker
        .write_all(&Sha256::digest(body))
        .and_then(|()| marker.sync_all())
        .map_err(|_| ClaimError::Unavailable)
}

fn valid_binding(binding: &Binding) -> bool {
    let Some((drive, absolute)) = binding.exact_default_root.split_once(":\\") else {
        return false;
    };
    if binding.scope != "per-user"
        || binding.app_id.is_empty()
        || binding.app_id.len() > 96
        || !binding
            .app_id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
        || binding.nonce == [0; 32]
        || binding.package_sha256 == [0; 32]
        || binding.exact_default_root.len() > 1024
        || drive.len() != 1
        || !drive.as_bytes()[0].is_ascii_alphabetic()
        || absolute.split('\\').count() < 2
        || !absolute.split('\\').all(|part| plain_name(part, 255))
        || absolute.rsplit('\\').next() != Some(binding.app_id.as_str())
        || binding.parent.index == 0
        || binding.root.index == 0
        || binding.parent == binding.root
        || binding.parent.volume != binding.root.volume
        || binding.retained.is_empty()
        || binding.retained.len() > MAX_RETENTION
        || !binding
            .retained
            .iter()
            .any(|entry| entry.kind == EntryKind::Directory)
    {
        return false;
    }
    let mut names = BTreeSet::new();
    let mut identities = BTreeSet::from([binding.root.index, binding.parent.index]);
    let mut previous = "";
    for entry in &binding.retained {
        if !plain_name(&entry.name, 128)
            || !entry.name.is_ascii()
            || entry.name.as_str() <= previous
            || !names.insert(entry.name.to_ascii_lowercase())
            || entry.id.index == 0
            || entry.id.volume != binding.root.volume
            || !identities.insert(entry.id.index)
        {
            return false;
        }
        previous = &entry.name;
    }
    true
}

fn plain_name(name: &str, max: usize) -> bool {
    if name.is_empty()
        || name.len() > max
        || name.ends_with([' ', '.'])
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '\\' | '/' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
        })
    {
        return false;
    }
    // Windows reserves device-name stems even if an extension is present.
    let upper = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    !matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !["COM", "LPT"].into_iter().any(|head| {
            upper.strip_prefix(head).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        })
}

#[cfg(feature = "retained-removal-pilot-tests")]
pub fn issue_test_record(binding: Binding, completed_at: u64) -> (Vec<u8>, [u8; 64], [u8; 32]) {
    use ed25519_dalek::{Signer, SigningKey};

    // Deliberately public fixture seed, NOT an installer trust source.
    let fixture = SigningKey::from_bytes(&[18; 32]);
    let body = serde_json::to_vec(&RemovalRecord {
        schema: 1,
        completed_at,
        binding,
    })
    .expect("fixture record");
    let signature = fixture.sign(&signed_message(&body)).to_bytes();
    (body, signature, fixture.verifying_key().to_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    const TIME: u64 = 2_000_000;
    const FIXTURE_SIGNER: [u8; 32] = [18; 32];
    const FOREIGN_SIGNER: [u8; 32] = [19; 32];

    fn id(index: u64) -> FileIdentity {
        FileIdentity { volume: 901, index }
    }

    fn expected() -> Binding {
        Binding {
            app_id: "fixture".into(),
            package_sha256: [2; 32],
            scope: "per-user".into(),
            exact_default_root: "C:\\Users\\Fixture\\AppData\\Local\\Programs\\fixture".into(),
            parent: id(1),
            root: id(2),
            retained: vec![
                RetainedEntry {
                    name: "data".into(),
                    kind: EntryKind::Directory,
                    id: id(3),
                },
                RetainedEntry {
                    name: "install.json".into(),
                    kind: EntryKind::LegacyFile,
                    id: id(4),
                },
            ],
            nonce: [3; 32],
        }
    }

    fn payload(binding: Binding, completed_at: u64) -> Vec<u8> {
        serde_json::to_vec(&RemovalRecord {
            schema: 1,
            completed_at,
            binding,
        })
        .unwrap()
    }

    fn sign(body: &[u8], seed: [u8; 32]) -> [u8; 64] {
        SigningKey::from_bytes(&seed)
            .sign(&signed_message(body))
            .to_bytes()
    }

    fn issuer() -> [u8; 32] {
        SigningKey::from_bytes(&FIXTURE_SIGNER)
            .verifying_key()
            .to_bytes()
    }

    #[test]
    fn verifies_exact_fresh_bound_attestation_only() {
        let local = expected();
        let body = payload(local.clone(), TIME);
        let signature = sign(&body, FIXTURE_SIGNER);
        assert_eq!(verify(&body, &signature, &issuer(), &local, TIME), Ok(()));
        assert_eq!(
            verify(&body, &signature, &issuer(), &local, TIME + MAX_PILOT_AGE),
            Ok(())
        );
        for now in [TIME - 1, TIME + MAX_PILOT_AGE + 1] {
            assert_eq!(
                verify(&body, &signature, &issuer(), &local, now),
                Err(Rejected::NotCurrent)
            );
        }
    }

    #[test]
    fn refuses_tampering_wrong_issuer_wrong_domain_and_excess_bytes() {
        let local = expected();
        let body = payload(local.clone(), TIME);
        let signature = sign(&body, FIXTURE_SIGNER);
        let mut altered = body.clone();
        altered.push(b' ');
        let outside_signature = SigningKey::from_bytes(&FIXTURE_SIGNER)
            .sign(&body)
            .to_bytes();
        for (tested, proof) in [
            (altered.as_slice(), signature.as_slice()),
            (body.as_slice(), sign(&body, FOREIGN_SIGNER).as_slice()),
            (body.as_slice(), outside_signature.as_slice()),
            (body.as_slice(), &signature[..63]),
        ] {
            assert_eq!(
                verify(tested, proof, &issuer(), &local, TIME),
                Err(Rejected::Signature)
            );
        }
        assert_eq!(
            verify(&vec![0; MAX_BODY + 1], &signature, &issuer(), &local, TIME),
            Err(Rejected::Size)
        );
    }

    #[test]
    fn refuses_a_valid_signature_for_a_different_request_folder_or_file() {
        let local = expected();
        let mut changed = local.clone();
        let mut alternate = Vec::new();
        changed.nonce[0] ^= 1;
        alternate.push(changed.clone());
        changed = local.clone();
        changed.package_sha256[0] ^= 1;
        alternate.push(changed.clone());
        changed = local.clone();
        changed.exact_default_root = "D:\\Fixture\\Programs\\fixture".into();
        alternate.push(changed.clone());
        changed = local.clone();
        changed.parent = id(8);
        alternate.push(changed.clone());
        changed = local.clone();
        changed.root = id(8);
        alternate.push(changed.clone());
        changed = local.clone();
        changed.retained[0].id = id(7);
        alternate.push(changed.clone());
        changed = local.clone();
        changed.retained.remove(1);
        alternate.push(changed);
        for binding in alternate {
            let body = payload(binding, TIME);
            assert_eq!(
                verify(&body, &sign(&body, FIXTURE_SIGNER), &issuer(), &local, TIME),
                Err(Rejected::ChangedBinding)
            );
        }
    }

    #[test]
    fn refuses_authenticated_but_ambiguous_or_unsupported_records() {
        let local = expected();
        for name in ["../data", "NUL.txt", "COM¹.bin", "data."] {
            let mut invalid = local.clone();
            invalid.retained[0].name = name.into();
            let body = payload(invalid.clone(), TIME);
            assert_eq!(
                verify(
                    &body,
                    &sign(&body, FIXTURE_SIGNER),
                    &issuer(),
                    &invalid,
                    TIME
                ),
                Err(Rejected::Schema)
            );
        }
        let mut other = local.clone();
        other.scope = "per-machine".into();
        let wrong_scope = payload(other, TIME);
        let mut duplicate = String::from_utf8(payload(local.clone(), TIME)).unwrap();
        duplicate.insert_str(1, "\"schema\":1,");
        let mut unknown = String::from_utf8(payload(local.clone(), TIME)).unwrap();
        unknown.insert_str(1, "\"new_field\":1,");
        for body in [
            wrong_scope.as_slice(),
            duplicate.as_bytes(),
            unknown.as_bytes(),
        ] {
            assert_eq!(
                verify(body, &sign(body, FIXTURE_SIGNER), &issuer(), &local, TIME),
                Err(Rejected::Schema)
            );
        }
        let expired = payload(local.clone(), 0);
        assert_eq!(
            verify(
                &expired,
                &sign(&expired, FIXTURE_SIGNER),
                &issuer(),
                &local,
                TIME
            ),
            Err(Rejected::NotCurrent)
        );
    }

    #[test]
    fn only_one_competing_claim_wins_and_reopening_keeps_the_spent_nonce() {
        let workspace = tempfile::tempdir().unwrap();
        let observed = expected();
        let body = payload(observed.clone(), TIME);
        let proof = sign(&body, FIXTURE_SIGNER);
        let key = issuer();
        let barrier = std::sync::Barrier::new(4);
        let results = std::thread::scope(|scope| {
            let runs: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        verify_and_claim(workspace.path(), &body, &proof, &key, &observed, TIME)
                    })
                })
                .collect();
            runs.into_iter()
                .map(|run| run.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|r| **r == Err(ClaimError::AlreadyClaimed))
                .count(),
            3
        );
        let path = marker_path(workspace.path(), &observed.nonce);
        assert_eq!(
            std::fs::read(&path).unwrap(),
            Sha256::digest(&body).to_vec()
        );
        // Even a freshly issued, valid attestation for the same nonce
        // cannot turn an earlier claim into a fresh one.
        let later = payload(observed.clone(), TIME + 1);
        assert_eq!(
            verify_and_claim(
                workspace.path(),
                &later,
                &sign(&later, FIXTURE_SIGNER),
                &key,
                &observed,
                TIME + 1
            ),
            Err(ClaimError::AlreadyClaimed)
        );
        assert_eq!(std::fs::read(path).unwrap(), Sha256::digest(body).to_vec());
    }

    #[test]
    fn an_interrupted_marker_is_never_reclaimed_or_modified() {
        for content in [&b""[..], &b"partial"[..]] {
            let workspace = tempfile::tempdir().unwrap();
            let observed = expected();
            let body = payload(observed.clone(), TIME);
            let proof = sign(&body, FIXTURE_SIGNER);
            let path = marker_path(workspace.path(), &observed.nonce);
            std::fs::write(&path, content).unwrap();
            assert_eq!(
                verify_and_claim(workspace.path(), &body, &proof, &issuer(), &observed, TIME),
                Err(ClaimError::AlreadyClaimed)
            );
            assert_eq!(std::fs::read(path).unwrap(), content);
        }
    }

    #[test]
    fn unverified_or_unavailable_claims_do_not_make_markers() {
        let workspace = tempfile::tempdir().unwrap();
        let observed = expected();
        let body = payload(observed.clone(), TIME);
        let proof = sign(&body, FIXTURE_SIGNER);
        assert_eq!(
            verify_and_claim(
                workspace.path(),
                &body,
                &sign(&body, FOREIGN_SIGNER),
                &issuer(),
                &observed,
                TIME
            ),
            Err(ClaimError::Unverified(Rejected::Signature))
        );
        let mut changed = observed.clone();
        changed.root.index += 10;
        assert_eq!(
            verify_and_claim(workspace.path(), &body, &proof, &issuer(), &changed, TIME),
            Err(ClaimError::Unverified(Rejected::ChangedBinding))
        );
        assert_eq!(
            verify_and_claim(
                &workspace.path().join("absent"),
                &body,
                &proof,
                &issuer(),
                &observed,
                TIME
            ),
            Err(ClaimError::Unavailable)
        );
        assert_eq!(std::fs::read_dir(workspace.path()).unwrap().count(), 0);
    }
}
