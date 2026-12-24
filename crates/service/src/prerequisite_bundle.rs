//! Explicit, read-only prerequisite bundle evidence. Never executes a file.
use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
use std::path::Path;
use std::ptr::null_mut;

use appwrap_core::{
    integrity::sha256_range,
    prerequisite_recipe::{decode_recipe, Publisher},
    Error, Result,
};
use serde::Serialize;
use windows_sys::Win32::{
    Foundation::{
        CERT_E_EXPIRED, CERT_E_REVOKED, CERT_E_UNTRUSTEDROOT, INVALID_HANDLE_VALUE,
        TRUST_E_BAD_DIGEST, TRUST_E_NOSIGNATURE, TRUST_E_SUBJECT_NOT_TRUSTED,
    },
    Security::{
        Cryptography::{szOID_ORGANIZATION_NAME, CertGetNameStringW, CERT_NAME_ATTR_TYPE},
        WinTrust::*,
    },
};

use crate::source_metadata::{open_ordinary, read_prerequisite_recipe, retain_root};

// Prevent inspecting unbounded or empty files. The signed file is never
// copied to an untrusted path, mapped for execution, or handed to an installer.
const MAX_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ByteEvidence {
    Match,
    Mismatch,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SignatureEvidence {
    NotChecked,
    TrustedByCachedWindowsPolicy,
    NoSignatureFound,
    Rejected,
    Indeterminate,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PublisherEvidence {
    NotChecked,
    SubjectOrganizationMatches,
    SubjectOrganizationMismatch,
    Indeterminate,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleEvidence {
    pub bytes: ByteEvidence,
    pub signature: SignatureEvidence,
    pub publisher: PublisherEvidence,
    expected_publisher: Publisher,
    windows_status: Option<String>,
    product_identity_verified: bool,
    offline_installability_verified: bool,
    launch_authorized: bool,
}

impl BundleEvidence {
    pub fn summary(&self) -> String {
        format!(
            "File bytes: {}.\nSignature: {}.\nPublisher: {}.\nProduct identity and offline operation were not verified. Nothing was run.\n",
            match self.bytes { ByteEvidence::Match => "match", ByteEvidence::Mismatch => "do not match" },
            match self.signature {
                SignatureEvidence::NotChecked => "not checked",
                SignatureEvidence::TrustedByCachedWindowsPolicy => "trusted by cached Windows policy",
                SignatureEvidence::NoSignatureFound => "no signature found",
                SignatureEvidence::Rejected => "rejected by Windows",
                SignatureEvidence::Indeterminate => "indeterminate with cached Windows trust data",
            },
            match self.publisher {
                PublisherEvidence::NotChecked => "not checked",
                PublisherEvidence::SubjectOrganizationMatches => "trusted certificate subject organization matches",
                PublisherEvidence::SubjectOrganizationMismatch => "trusted certificate subject organization differs",
                PublisherEvidence::Indeterminate => "trusted certificate subject organization could not be determined",
            }
        )
    }
}

pub fn inspect(recipe_path: &Path) -> Result<BundleEvidence> {
    let (_recipe_held, recipe_bytes) = read_prerequisite_recipe(recipe_path)?;
    let (_, bundle) = decode_recipe(&recipe_bytes)?;
    let invalid = || {
        Error::Validation(
            "Choose an ordinary local offline bundle next to the recipe or under its folder."
                .into(),
        )
    };
    let bundle = bundle
        .ok_or_else(|| Error::Validation("This recipe declares no offline bundle.".into()))?;
    let path = recipe_path
        .parent()
        .ok_or_else(invalid)?
        .join(&bundle.relative_file);
    let parent = path
        .parent()
        .filter(|_| path.as_os_str().encode_wide().take(260).count() < 260)
        .ok_or_else(invalid)?;
    let _bundle_held =
        retain_root(parent, parent.to_str().ok_or_else(invalid)?).map_err(|_| invalid())?;
    let mut file = open_ordinary(&path, false).map_err(|_| invalid())?;
    let normalize_io = |_| Error::Validation("Could not read the complete bundle.".into());
    let len = file.metadata().map_err(normalize_io)?.len();
    if !(1..=MAX_BYTES).contains(&len) {
        return Err(Error::Validation(
            "The offline bundle must be nonempty and no larger than 512 MiB.".into(),
        ));
    }
    let digest = sha256_range(&mut file, 0, len)
        .map_err(|_| Error::Validation("Could not hash the complete bundle.".into()))?;
    if file.metadata().map_err(normalize_io)?.len() != len {
        return Err(Error::Validation(
            "Bundle size changed during inspection.".into(),
        ));
    }
    let mut result = BundleEvidence {
        bytes: ByteEvidence::Mismatch,
        signature: SignatureEvidence::NotChecked,
        publisher: PublisherEvidence::NotChecked,
        expected_publisher: bundle.publisher,
        windows_status: None,
        product_identity_verified: false,
        offline_installability_verified: false,
        launch_authorized: false,
    };
    // A mismatch stops before Windows even inspects the signature.
    if hex::encode(digest) == bundle.sha256 {
        result.bytes = ByteEvidence::Match;
        file.seek(SeekFrom::Start(0)).map_err(normalize_io)?;
        verify_signature(&file, &path, &mut result);
    }
    Ok(result)
}

fn verify_signature(file: &File, path: &Path, result: &mut BundleEvidence) {
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut input = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: path.as_ptr(),
        hFile: file.as_raw_handle(),
        pgKnownSubject: null_mut(),
    };
    let mut signature = WINTRUST_SIGNATURE_SETTINGS {
        cbStruct: size_of::<WINTRUST_SIGNATURE_SETTINGS>() as u32,
        dwIndex: 0,
        dwFlags: WSS_VERIFY_SPECIFIC,
        cSecondarySigs: 0,
        dwVerifiedSigIndex: u32::MAX,
        pCryptoPolicy: null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        pPolicyCallbackData: null_mut(),
        pSIPClientData: null_mut(),
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut input },
        dwStateAction: WTD_STATEACTION_VERIFY,
        hWVTStateData: null_mut(),
        pwszURLReference: null_mut(),
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL
            | WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT
            | WTD_DISABLE_MD2_MD4,
        dwUIContext: 0,
        pSignatureSettings: &mut signature,
    };
    // SAFETY: all structs and the NUL-terminated path outlive both calls.
    // We retain the guarded file and its parent chain until provider state closes.
    let status = unsafe {
        WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    };
    result.windows_status = Some(format!("0x{:08X}", status as u32));
    result.signature = match status {
        // Some file providers leave the output index unchanged. Trust the
        // successful Windows check of the requested primary signature, but
        // do not misattribute a different index if the provider reports one.
        0 if matches!(signature.dwVerifiedSigIndex, 0 | u32::MAX) => {
            SignatureEvidence::TrustedByCachedWindowsPolicy
        }
        TRUST_E_NOSIGNATURE => SignatureEvidence::NoSignatureFound,
        TRUST_E_BAD_DIGEST
        | CERT_E_EXPIRED
        | CERT_E_REVOKED
        | CERT_E_UNTRUSTEDROOT
        | TRUST_E_SUBJECT_NOT_TRUSTED => SignatureEvidence::Rejected,
        _ => SignatureEvidence::Indeterminate,
    };
    if result.signature == SignatureEvidence::TrustedByCachedWindowsPolicy {
        // Query the actual trusted signer, not a timestamp countersigner,
        // filename, or certificate extracted from an unverified second signature.
        result.publisher =
            unsafe { signature_publisher(data.hWVTStateData, result.expected_publisher) };
    }
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: the matching VERIFY request above initialized this provider state.
    unsafe {
        WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    };
}

unsafe fn signature_publisher(
    state: windows_sys::Win32::Foundation::HANDLE,
    expected: Publisher,
) -> PublisherEvidence {
    if state.is_null() {
        return PublisherEvidence::Indeterminate;
    }
    let data = WTHelperProvDataFromStateData(state);
    if data.is_null() {
        return PublisherEvidence::Indeterminate;
    }
    let signer = WTHelperGetProvSignerFromChain(data, 0, 0, 0);
    if signer.is_null() {
        return PublisherEvidence::Indeterminate;
    }
    let Some(leaf) = WTHelperGetProvCertFromChain(signer, 0).as_ref() else {
        return PublisherEvidence::Indeterminate;
    };
    if leaf.pCert.is_null() {
        return PublisherEvidence::Indeterminate;
    }
    let mut name = [0u16; 128];
    let attr = szOID_ORGANIZATION_NAME.cast();
    let count = CertGetNameStringW(leaf.pCert, CERT_NAME_ATTR_TYPE, 0, attr, null_mut(), 0);
    if !(2..=name.len() as u32).contains(&count) {
        return PublisherEvidence::Indeterminate;
    }
    let copied = CertGetNameStringW(
        leaf.pCert,
        CERT_NAME_ATTR_TYPE,
        0,
        attr,
        name.as_mut_ptr(),
        count,
    );
    if copied != count || name[(count - 1) as usize] != 0 {
        return PublisherEvidence::Indeterminate;
    }
    let organization = &name[..(count - 1) as usize];
    let expected = match expected {
        Publisher::MicrosoftCorporation => "Microsoft Corporation",
    };
    if organization.iter().copied().eq(expected.encode_utf16()) {
        PublisherEvidence::SubjectOrganizationMatches
    } else {
        PublisherEvidence::SubjectOrganizationMismatch
    }
}
