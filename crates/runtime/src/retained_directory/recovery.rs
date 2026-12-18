use super::*;

pub(super) fn publish_staged_without_replacement(
    source: &File,
    destination_root: &HeldEntry,
    name: &str,
) -> std::io::Result<()> {
    use std::mem::{offset_of, size_of};
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{FileRenameInfo, FILE_RENAME_INFO};

    #[repr(C)]
    struct RenameBuffer {
        flags: u32,
        root: HANDLE,
        length: u32,
        name: [u16; 1024],
    }
    const _: () = {
        assert!(offset_of!(RenameBuffer, root) == offset_of!(FILE_RENAME_INFO, RootDirectory));
        assert!(offset_of!(RenameBuffer, length) == offset_of!(FILE_RENAME_INFO, FileNameLength));
        assert!(offset_of!(RenameBuffer, name) == offset_of!(FILE_RENAME_INFO, FileName));
    };
    validate_leaf(&BTreeMap::new(), name).map_err(std::io::Error::other)?;
    destination_root.recheck().map_err(std::io::Error::other)?;
    let destination = destination_root.path.join(name);
    let mut rename = RenameBuffer {
        flags: 0,
        root: std::ptr::null_mut(),
        length: 0,
        name: [0; 1024],
    };
    for (index, unit) in destination.as_os_str().encode_wide().enumerate() {
        if index + 1 >= rename.name.len() {
            return Err(std::io::Error::other(
                "destination exceeds the supported path limit",
            ));
        }
        rename.name[index] = unit;
        rename.length += 2;
    }
    // The buffer is aligned and contains both the header and bounded leaf.
    // ReplaceIfExists is false; no source path is reopened.
    let ok = unsafe {
        SetFileInformationByHandle(
            source.as_raw_handle(),
            FileRenameInfo,
            std::ptr::from_ref(&rename).cast(),
            (offset_of!(RenameBuffer, name) + rename.length as usize + 2)
                .max(size_of::<FILE_RENAME_INFO>()) as u32,
        )
    };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

const V2: u32 = 2;
const STAGED_PAYLOAD: &str = "retained-reinstall-v2.payload";
const STAGED_RECEIPT: &str = "retained-reinstall-v2.receipt";
const MARKER_LIMIT: u64 = 64 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: u32,
    created_at: u64,
    archive_sha256: [u8; 32],
    carrier_sha256: [u8; 32],
    retained_sha256: [u8; 32],
    state: Identity,
    payload: Identity,
    receipt: Identity,
}

fn read_record(file: &mut File, path: &Path) -> Result<Record> {
    file.seek(SeekFrom::Start(0)).context(path)?;
    let mut data = Vec::new();
    (&mut *file)
        .take(MARKER_LIMIT + 1)
        .read_to_end(&mut data)
        .context(path)?;
    if data.len() as u64 > MARKER_LIMIT {
        return Err(refuse("the recovery record is too large"));
    }
    let clear = appwrap_core::crypto::open_retained_record(&data)
        .map_err(|_| refuse("this pending marker cannot be resumed"))?;
    let record: Record = serde_json::from_slice(&clear)
        .map_err(|_| refuse("this pending marker cannot be resumed"))?;
    if record.schema != V2 {
        return Err(refuse("the recovery record version is unsupported"));
    }
    Ok(record)
}

pub(crate) fn recorded_time(path: &Path) -> Result<u64> {
    let held = HeldLocation::open_for_publish(path, false)?;
    let entry = held.0.last().ok_or_else(|| refuse("missing marker file"))?;
    Ok(read_record(&mut entry.file.try_clone().context(path)?, path)?.created_at)
}

pub(crate) struct Plan<'a> {
    pub root: &'a Path,
    pub state: &'a Path,
    pub marker: PathBuf,
    pub actual_receipt: &'a Path,
    pub original_observation: serde_json::Value,
    pub retention: &'a crate::uninstall_ownership::Retention,
    pub name: &'a str,
    pub signed: SignedFile,
    pub archive_sha256: [u8; 32],
    pub carrier_sha256: [u8; 32],
    pub receipt_bytes: &'a [u8],
    pub created_at: u64,
    pub resume: bool,
}

impl StateFile {
    fn reopen(path: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .access_mode(
                FILE_WRITE_DATA | FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE | DELETE,
            )
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .context(path)?;
        let identity = HeldEntry::inspect(&file, EntryKind::CreatedFile, path)?;
        Ok(Self(HeldPayload {
            path: path.to_owned(),
            file,
            identity: Some(identity),
        }))
    }

    fn identity(&self) -> Result<Identity> {
        let actual = HeldEntry::inspect(&self.0.file, EntryKind::CreatedFile, &self.0.path)?;
        if self.0.identity != Some(actual) {
            return Err(refuse("a recovery file changed identity"));
        }
        Ok(actual)
    }

    fn verify(&mut self, expected: SignedFile, identity: Identity) -> Result<()> {
        if self.identity()? != identity {
            return Err(refuse("a recovery file is not the recorded file"));
        }
        let held = &mut self.0;
        held.file.seek(SeekFrom::Start(0)).context(&held.path)?;
        let mut input = (&mut held.file).take(expected.size + 1);
        let mut buffer = [0u8; 64 * 1024];
        let mut hasher = Sha256::new();
        let mut bytes = 0u64;
        loop {
            let n = input.read(&mut buffer).context(&held.path)?;
            if n == 0 {
                break;
            }
            bytes += n as u64;
            hasher.update(&buffer[..n]);
        }
        if bytes != expected.size || <[u8; 32]>::from(hasher.finalize()) != expected.sha256 {
            return Err(refuse("a recovery file does not match the verified bytes"));
        }
        Ok(())
    }

    fn publish_into(&mut self, parent: &HeldEntry, name: &str) -> Result<()> {
        if self.identity()?.volume != parent.identity.volume {
            return Err(refuse(
                "the stage is not on the same volume as its destination",
            ));
        }
        let destination = parent.path.join(name);
        publish_staged_without_replacement(&self.0.file, parent, name).context(&destination)?;
        self.0.path = destination;
        self.identity()?;
        Ok(())
    }
}

fn present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err).context(path),
    }
}

struct Located {
    file: StateFile,
    published: bool,
}

fn locate(
    staged: &Path,
    published: &Path,
    signed: SignedFile,
    identity: Identity,
) -> Result<Located> {
    let (path, published) = match (present(staged)?, present(published)?) {
        (true, false) => (staged, false),
        (false, true) => (published, true),
        _ => return Err(refuse("a recovery destination is missing or ambiguous")),
    };
    let mut file = StateFile::reopen(path)?;
    file.verify(signed, identity)?;
    Ok(Located { file, published })
}

/// Forward-only protocol. After losing handles, an interrupted attempt never
/// deletes a payload or overwrites anything to make the record agree with disk.
pub(crate) fn apply(
    plan: Plan<'_>,
    reader: &mut appwrap_core::archive::ArchiveReader,
    finish: impl FnOnce(&str) -> Result<()>,
) -> Result<()> {
    apply_with(
        plan,
        |file| {
            // This closure is needed only on a fresh, already authenticated install.
            let (name, signed) = file.1;
            reader.copy_file_verified(
                &format!("{}app/{name}", appwrap_core::archive::PAYLOAD_PREFIX),
                None,
                signed.size,
                signed.sha256,
                file.0,
            )
        },
        |_| Ok(()),
        finish,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Point {
    Prepared,
    Payload,
    Receipt,
    Registered,
}

pub(super) fn apply_with(
    plan: Plan<'_>,
    write_payload: impl FnOnce((&mut File, (&str, SignedFile))) -> Result<()>,
    mut interrupt: impl FnMut(Point) -> Result<()>,
    finish: impl FnOnce(&str) -> Result<()>,
) -> Result<()> {
    let expected: RetainedObservation = serde_json::from_value(plan.original_observation)?;
    let approved = approved_observation(&expected, plan.retention)?;
    validate_batch(&approved, &[(plan.name, plan.signed)])?;
    let retained_sha256 = appwrap_core::integrity::sha256(&serde_json::to_vec(&expected)?);
    let held_state = HeldLocation::open_for_publish(plan.state, true)?;
    let state = held_state
        .0
        .last()
        .ok_or_else(|| refuse("missing state folder"))?;
    if plan.marker.parent() != Some(plan.state)
        || plan.actual_receipt.parent() != Some(plan.state)
        || plan.state.starts_with(plan.root)
        || plan.root.starts_with(plan.state)
        || expected.root.volume != state.identity.volume
        || plan.receipt_bytes.len() as u64 > MARKER_LIMIT
    {
        return Err(refuse(
            "the recovery stage is outside the supported location",
        ));
    }
    let receipt_name = plan
        .actual_receipt
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| refuse("the receipt name is unexpected"))?;
    validate_leaf(&BTreeMap::new(), receipt_name)?;
    let proof = RetainedDirectoryProof::hold_entries_with(
        plan.root,
        plan.root,
        &approved,
        HeldEntry::open_for_publish,
    )?;
    let install_root = proof
        .ancestors
        .last()
        .ok_or_else(|| refuse("missing install folder"))?;
    let mut visible = BTreeSet::new();
    let staged_payload = plan.state.join(STAGED_PAYLOAD);
    let staged_receipt = plan.state.join(STAGED_RECEIPT);
    let destination = plan.root.join(plan.name);
    let receipt_signed = SignedFile {
        size: plan.receipt_bytes.len() as u64,
        sha256: appwrap_core::integrity::sha256(plan.receipt_bytes),
    };

    let (marker, record, mut payload, mut receipt) = if plan.resume {
        let mut marker = StateFile::reopen(&plan.marker)?;
        let record = read_record(&mut marker.0.file, &marker.0.path)?;
        if record.archive_sha256 != plan.archive_sha256
            || record.carrier_sha256 != plan.carrier_sha256
            || record.retained_sha256 != retained_sha256
            || record.state != state.identity
            || record.created_at != plan.created_at
            || record.payload == record.receipt
            || record.payload == marker.identity()?
            || record.receipt == marker.identity()?
        {
            return Err(refuse(
                "the recovery record does not match the verified installation",
            ));
        }
        let payload = locate(&staged_payload, &destination, plan.signed, record.payload)?;
        let receipt = locate(
            &staged_receipt,
            plan.actual_receipt,
            receipt_signed,
            record.receipt,
        )?;
        if receipt.published && !payload.published {
            return Err(refuse("the receipt appeared before the payload"));
        }
        if payload.published {
            visible.insert(plan.name);
        }
        (marker, record, payload, receipt)
    } else {
        if proof.observe(&approved)? != expected
            || present(&staged_payload)?
            || present(&staged_receipt)?
            || present(plan.actual_receipt)?
        {
            return Err(refuse(
                "a previous recovery stage or an unexpected retained folder exists",
            ));
        }
        let mut marker = StateFile::create(plan.marker)?;
        let mut payload = StateFile::create(staged_payload)?;
        let mut receipt = StateFile::create(staged_receipt)?;
        write_payload((&mut payload.0.file, (plan.name, plan.signed)))?;
        payload.0.file.sync_all().context(&payload.0.path)?;
        receipt.write(plan.receipt_bytes)?;
        let record = Record {
            schema: V2,
            created_at: plan.created_at,
            archive_sha256: plan.archive_sha256,
            carrier_sha256: plan.carrier_sha256,
            retained_sha256,
            state: state.identity,
            payload: payload.identity()?,
            receipt: receipt.identity()?,
        };
        payload.verify(plan.signed, record.payload)?;
        receipt.verify(receipt_signed, record.receipt)?;
        marker.write(&appwrap_core::crypto::seal_retained_record(
            &serde_json::to_vec(&record)?,
        )?)?;
        interrupt(Point::Prepared)?;
        (
            marker,
            record,
            Located {
                file: payload,
                published: false,
            },
            Located {
                file: receipt,
                published: false,
            },
        )
    };

    if proof.observe_with_created(&approved, &visible)? != expected {
        return Err(refuse("the kept folder or entries changed since removal"));
    }
    held_state.recheck()?;
    if !payload.published {
        payload.file.publish_into(install_root, plan.name)?;
        visible.insert(plan.name);
        interrupt(Point::Payload)?;
    }
    proof.recheck_with_created(&approved, &visible)?;
    held_state.recheck()?;
    if !receipt.published {
        receipt.file.publish_into(state, receipt_name)?;
        interrupt(Point::Receipt)?;
    }
    proof.recheck_with_created(&approved, &visible)?;
    payload.file.verify(plan.signed, record.payload)?;
    receipt.file.verify(receipt_signed, record.receipt)?;
    let operation = hex::encode(appwrap_core::integrity::sha256(&serde_json::to_vec(
        &record,
    )?));
    finish(&operation)?;
    interrupt(Point::Registered)?;
    marker.remove()
}
