use chacha20poly1305::{
    aead::{Aead, KeyInit},
    ChaCha20Poly1305, Nonce,
};
use ed25519_dalek::{SigningKey, VerifyingKey};
use hmac::Hmac;
use pbkdf2::pbkdf2;
use rand::rngs::OsRng;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;

use crate::archive::ArchiveCipher;
use crate::error::IoContext;
use crate::manifest::HardwareBinding;
use crate::{Error, Result};

const KEY_DOMAIN: &[u8] = b"appwrap-hardware-key-v1\0";

pub fn generate_signing_key() -> [u8; 32] {
    let mut bytes = [0u8; 32];
    rand::RngCore::fill_bytes(&mut OsRng, &mut bytes);
    bytes
}

/// Magic prefix marking a signing key whose hex payload is protected with
/// Windows DPAPI (current-user scope, no UI). Plain keys written by older
/// versions (32 raw bytes or 64 hex characters) remain readable.
#[cfg(windows)]
const DPAPI_MAGIC: &[u8] = b"APPWRAP-DPAPI1\n";

#[cfg(windows)]
mod dpapi {
    use super::{Error, Result};
    use std::ffi::c_void;
    use std::ptr;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *const c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *const c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h: *mut c_void) -> *mut c_void;
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    pub fn protect(data: &[u8]) -> Result<Vec<u8>> {
        protect_with(data, None)
    }

    pub fn protect_with(data: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>> {
        let entropy = entropy.map(|bytes| DataBlob {
            cb_data: bytes.len() as u32,
            pb_data: bytes.as_ptr() as *mut u8,
        });
        let input = DataBlob {
            cb_data: data.len() as u32,
            pb_data: data.as_ptr() as *mut u8,
        };
        let mut output = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &input,
                ptr::null(),
                entropy.as_ref().map_or(ptr::null(), std::ptr::from_ref),
                ptr::null_mut(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(Error::Crypto(
                "Windows DPAPI failed to protect current-user data".into(),
            ));
        }
        let bytes = unsafe {
            let slice = std::slice::from_raw_parts(output.pb_data, output.cb_data as usize);
            let bytes = slice.to_vec();
            LocalFree(output.pb_data as *mut c_void);
            bytes
        };
        Ok(bytes)
    }

    pub fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
        unprotect_with(data, None)
    }

    pub fn unprotect_with(data: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>> {
        let entropy = entropy.map(|bytes| DataBlob {
            cb_data: bytes.len() as u32,
            pb_data: bytes.as_ptr() as *mut u8,
        });
        let input = DataBlob {
            cb_data: data.len() as u32,
            pb_data: data.as_ptr() as *mut u8,
        };
        let mut output = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                entropy.as_ref().map_or(ptr::null(), std::ptr::from_ref),
                ptr::null_mut(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(Error::Crypto(
                "Windows DPAPI could not unprotect current-user data (wrong user or machine?)"
                    .into(),
            ));
        }
        let bytes = unsafe {
            let slice = std::slice::from_raw_parts(output.pb_data, output.cb_data as usize);
            let bytes = slice.to_vec();
            LocalFree(output.pb_data as *mut c_void);
            bytes
        };
        Ok(bytes)
    }
}

/// Seal a local recovery record with Windows current-user DPAPI. This
/// detects ordinary editing, not a malicious program running as that user.
#[cfg(windows)]
pub fn seal_retained_record(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.is_empty() || bytes.len() > 64 * 1024 {
        return Err(Error::Crypto(
            "Invalid retained recovery record length".into(),
        ));
    }
    dpapi::protect_with(bytes, Some(b"appwrap-retained-recovery-v2"))
}

#[cfg(windows)]
pub fn open_retained_record(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.is_empty() || bytes.len() > 64 * 1024 {
        return Err(Error::Crypto(
            "Invalid retained recovery record length".into(),
        ));
    }
    dpapi::unprotect_with(bytes, Some(b"appwrap-retained-recovery-v2"))
}

pub fn parse_signing_key(path: impl AsRef<Path>) -> Result<SigningKey> {
    let path = path.as_ref();
    let bytes = fs::read(path).context(path)?;
    #[cfg(windows)]
    let bytes = if bytes.starts_with(DPAPI_MAGIC) {
        dpapi::unprotect(&bytes[DPAPI_MAGIC.len()..])?
    } else {
        bytes
    };
    #[cfg(not(windows))]
    if bytes.starts_with(b"APPWRAP-DPAPI1\n") {
        return Err(Error::Crypto(
            "signing key is protected with Windows DPAPI and cannot be opened on this platform"
                .into(),
        ));
    }
    let bytes = if bytes.len() == 32 {
        bytes
    } else {
        let text = String::from_utf8(bytes).map_err(|_| {
            Error::Crypto("signing key must be 32 raw bytes or 64 hex characters".into())
        })?;
        hex::decode(text.trim()).map_err(|_| {
            Error::Crypto("signing key must be 32 raw bytes or 64 hex characters".into())
        })?
    };
    let key: [u8; 32] = bytes
        .try_into()
        .map_err(|_| Error::Crypto("signing key must contain exactly 32 bytes".into()))?;
    Ok(SigningKey::from_bytes(&key))
}

pub fn save_signing_key(path: impl AsRef<Path>, key: &SigningKey) -> Result<()> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).context(parent)?;
    }
    let hex_key = hex::encode(key.to_bytes());
    #[cfg(windows)]
    {
        let mut protected = DPAPI_MAGIC.to_vec();
        protected.extend_from_slice(&dpapi::protect(hex_key.as_bytes())?);
        fs::write(path, &protected).context(path)?;
        restrict_key_acl(path)?;
    }
    #[cfg(not(windows))]
    {
        fs::write(path, hex_key).context(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).context(path)?;
        }
    }
    Ok(())
}

/// Restricts a Windows signing-key file to the current user (and inherited
/// entries removed) with `icacls.exe` resolved explicitly from the system
/// directory instead of `PATH`. Signing keys written before this protection
/// existed are not re-ACLed automatically; regenerate them with `keygen`.
#[cfg(windows)]
fn restrict_key_acl(path: &Path) -> Result<()> {
    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let icacls = system_root.join("System32").join("icacls.exe");
    if !icacls.is_file() {
        return Err(Error::message(
            "icacls.exe was not found in the system directory; refusing to leave the signing key readable by others",
        ));
    }
    let username = std::env::var("USERNAME").unwrap_or_else(|_| String::from(""));
    if username.trim().is_empty() {
        return Err(Error::message(
            "USERNAME is not set; refusing to leave the signing key without an owner-only ACL",
        ));
    }
    let account = match std::env::var("USERDOMAIN") {
        Ok(domain) if !domain.trim().is_empty() => format!("{domain}\\{username}:(F)"),
        _ => format!("{username}:(F)"),
    };
    let status = std::process::Command::new(&icacls)
        .arg(path)
        .args(["/inheritance:r", "/grant:r"])
        .arg(&account)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|source| Error::Io {
            path: icacls,
            source,
        })?;
    if !status.success() {
        return Err(Error::message(format!(
            "icacls failed to restrict the signing key ACL ({status})"
        )));
    }
    Ok(())
}

pub fn parse_public_key(value: &str) -> Result<VerifyingKey> {
    let bytes = hex::decode(value.trim())
        .map_err(|_| Error::Crypto("public key must be hexadecimal".into()))?;
    let bytes: [u8; 32] = bytes
        .try_into()
        .map_err(|_| Error::Crypto("Ed25519 public key must contain 32 bytes".into()))?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| Error::Crypto("invalid Ed25519 public key".into()))
}

pub fn hardware_key(
    binding: &HardwareBinding,
    hardware_id: &str,
    secret: Option<&str>,
) -> Result<ArchiveCipher> {
    if hardware_id.trim().is_empty() {
        return Err(Error::Crypto("hardware identifier is empty".into()));
    }
    if binding.require_secret && secret.map(|value| value.is_empty()).unwrap_or(true) {
        return Err(Error::Crypto(
            "this payload requires the hardware binding secret".into(),
        ));
    }
    let salt =
        hex::decode(&binding.salt).map_err(|_| Error::Crypto("invalid hardware salt".into()))?;
    if salt.len() != 16 {
        return Err(Error::Crypto("hardware salt must contain 16 bytes".into()));
    }
    let mut password =
        Vec::with_capacity(KEY_DOMAIN.len() + hardware_id.len() + secret.map_or(0, str::len));
    password.extend_from_slice(KEY_DOMAIN);
    password.extend_from_slice(hardware_id.as_bytes());
    password.push(0);
    if let Some(secret) = secret {
        password.extend_from_slice(secret.as_bytes());
    }
    let mut key = [0u8; 32];
    pbkdf2::<Hmac<Sha256>>(&password, &salt, binding.iterations.max(100_000), &mut key)
        .map_err(|_| Error::Crypto("hardware key derivation failed".into()))?;
    Ok(ArchiveCipher::new(key))
}

pub fn hardware_id_parts(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"appwrap-hardware-id-v1\0");
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    hex::encode(hasher.finalize())
}

pub fn encrypt_bytes(plain: &[u8], key: &[u8; 32], aad: &[u8]) -> Result<Vec<u8>> {
    let cipher = ChaCha20Poly1305::new(key.into());
    let mut nonce = [0u8; 12];
    rand::RngCore::fill_bytes(&mut OsRng, &mut nonce);
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            chacha20poly1305::aead::Payload { msg: plain, aad },
        )
        .map_err(|_| Error::Crypto("encryption failed".into()))?;
    let mut output = Vec::with_capacity(12 + ciphertext.len());
    output.extend_from_slice(&nonce);
    output.extend_from_slice(&ciphertext);
    Ok(output)
}

pub fn decrypt_bytes(stored: &[u8], key: &[u8; 32], aad: &[u8]) -> Result<Vec<u8>> {
    if stored.len() < 12 {
        return Err(Error::Crypto("ciphertext is truncated".into()));
    }
    let cipher = ChaCha20Poly1305::new(key.into());
    cipher
        .decrypt(
            Nonce::from_slice(&stored[..12]),
            chacha20poly1305::aead::Payload {
                msg: &stored[12..],
                aad,
            },
        )
        .map_err(|_| Error::Crypto("authentication failed".into()))
}

pub fn constant_time_hex_eq(left: &[u8], right_hex: &str) -> bool {
    let right = hex::decode(right_hex).unwrap_or_default();
    crate::integrity::constant_time_eq(left, &right)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::HardwareBinding;

    #[cfg(windows)]
    #[test]
    fn signing_key_is_dpapi_protected_and_roundtrips() {
        let dir = std::env::temp_dir().join(format!("appwrap-dpapi-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.key");
        let key = SigningKey::from_bytes(&[7u8; 32]);
        save_signing_key(&path, &key).unwrap();
        let raw = fs::read(&path).unwrap();
        assert!(raw.starts_with(b"APPWRAP-DPAPI1\n"));
        // The hex payload is no longer present in plain text.
        let plaintext_hex = b"0707070707070707070707070707070707070707070707070707070707070707";
        assert!(!raw
            .windows(64)
            .any(|window| window == plaintext_hex.as_slice()));
        let loaded = parse_signing_key(&path).unwrap();
        assert_eq!(loaded.to_bytes(), key.to_bytes());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hardware_key_is_bound_and_authenticated() {
        let binding = HardwareBinding {
            salt: "00112233445566778899aabbccddeeff".into(),
            require_secret: true,
            memory_kib: 65536,
            iterations: 100_000,
        };
        let key = hardware_key(&binding, "machine-a", Some("secret")).unwrap();
        let other = hardware_key(&binding, "machine-b", Some("secret")).unwrap();
        assert_ne!(format!("{key:?}"), format!("{other:?}"));
        let data = encrypt_bytes(b"payload", &[3u8; 32], b"aad").unwrap();
        assert_eq!(
            decrypt_bytes(&data, &[3u8; 32], b"aad").unwrap(),
            b"payload"
        );
        assert!(decrypt_bytes(&data, &[4u8; 32], b"aad").is_err());
    }
}
