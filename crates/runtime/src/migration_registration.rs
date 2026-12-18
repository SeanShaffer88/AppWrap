//! In-memory rollback proof for the exact default per-user legacy entry.
//! Never use a saved audit file to authorize registry recovery.
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use appwrap_core::error::IoContext;
use appwrap_core::manifest::InstallScope;
use appwrap_core::{Error, Result};
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WOW64_64KEY, KEY_WRITE, REG_CREATED_NEW_KEY};
use winreg::{RegKey, RegValue};

use crate::install_journal::reject_linked_path;
use crate::migration::CrimsonInstallCandidate;
use crate::platform;

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const MAX_BYTES: usize = 64 * 1024;
type Values = BTreeMap<String, RegValue>;

fn reg(error: std::io::Error) -> Error {
    Error::message(format!("Legacy registry proof failed: {error}"))
}

fn conflict(message: &str) -> Error {
    Error::Validation(message.into())
}

fn read_values(key: &RegKey) -> Result<Values> {
    if key.enum_keys().next().transpose().map_err(reg)?.is_some() {
        return Err(conflict(
            "The uninstall entry has subkeys; no exact rollback is available.",
        ));
    }
    let mut values = BTreeMap::new();
    let mut total = 0usize;
    for item in key.enum_values() {
        let (name, raw) = item.map_err(reg)?;
        total = total
            .saturating_add(name.len())
            .saturating_add(raw.bytes.len());
        if values.len() >= 64 || total > MAX_BYTES {
            return Err(conflict(
                "The uninstall entry exceeds the rollback size limit.",
            ));
        }
        values.insert(name, raw);
    }
    Ok(values)
}

fn uninstall_base() -> Result<RegKey> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(UNINSTALL, KEY_READ | KEY_WOW64_64KEY)
        .map_err(reg)
}

fn read_entry(name: &str) -> Result<Option<Values>> {
    match uninstall_base()?.open_subkey_with_flags(name, KEY_READ | KEY_WOW64_64KEY) {
        Ok(key) => read_values(&key).map(Some),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(reg(error)),
    }
}

fn read_shortcut(path: &Path) -> Result<Option<Vec<u8>>> {
    reject_linked_path(path)?;
    match fs::File::open(path) {
        Ok(file) => {
            if !file.metadata().context(path)?.is_file() {
                return Err(conflict("The legacy shortcut is not a regular file."));
            }
            let mut bytes = Vec::new();
            file.take(MAX_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .context(path)?;
            if bytes.len() > MAX_BYTES {
                return Err(conflict(
                    "The legacy shortcut exceeds the rollback size limit.",
                ));
            }
            Ok(Some(bytes))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context(path),
    }
}

pub(crate) struct LegacyRegistration {
    name: String,
    values: Values,
    app_id: String,
    shortcut: PathBuf,
    shortcut_bytes: Option<Vec<u8>>,
}

impl LegacyRegistration {
    pub(crate) fn capture(candidate: &CrimsonInstallCandidate, app_id: &str) -> Result<Self> {
        let name = &candidate.program_name;
        if candidate.scope() != InstallScope::PerUser
            || !candidate
                .uninstall_key
                .eq_ignore_ascii_case(&format!(r"{UNINSTALL}\{name}"))
            || name.is_empty()
            || name.contains(['\\', '/', '\0'])
            || name.eq_ignore_ascii_case(app_id)
            || read_entry(app_id)?.is_some()
        {
            return Err(conflict("The legacy and AppWrap uninstall entries overlap or cannot be backed up independently."));
        }
        let values = read_entry(name)?
            .filter(|values| !values.is_empty())
            .ok_or_else(|| conflict("The verified CrimsonInstall uninstall entry disappeared."))?;
        let shortcut = platform::start_menu_directory(InstallScope::PerUser)?
            .join(name)
            .join(format!("Uninstall {name}.lnk"));
        let shortcut_bytes = read_shortcut(&shortcut)?;
        Ok(Self {
            name: name.clone(),
            values,
            app_id: app_id.into(),
            shortcut,
            shortcut_bytes,
        })
    }

    pub(crate) fn unchanged(&self) -> Result<()> {
        if read_entry(&self.name)?.as_ref() != Some(&self.values)
            || read_shortcut(&self.shortcut)? != self.shortcut_bytes
        {
            return Err(conflict(
                "The legacy uninstall entry or shortcut changed during setup.",
            ));
        }
        Ok(())
    }

    pub(crate) fn installed_entry(&self) -> Result<Values> {
        read_entry(&self.app_id)?
            .ok_or_else(|| conflict("The new AppWrap registration was not found."))
    }

    pub(crate) fn restore(&self) -> Result<()> {
        let root = RegKey::predef(HKEY_CURRENT_USER);
        let current = read_entry(&self.name)?;
        if let Some(current) = current {
            if current != self.values {
                return Err(conflict(
                    "A different legacy uninstall entry is now present; it was left untouched.",
                ));
            }
        } else {
            let (key, disposition) = root
                .create_subkey_with_flags(
                    format!(r"{UNINSTALL}\{}", self.name),
                    KEY_READ | KEY_WRITE | KEY_WOW64_64KEY,
                )
                .map_err(reg)?;
            if disposition != REG_CREATED_NEW_KEY {
                return Err(conflict(
                    "The legacy uninstall entry changed during recovery.",
                ));
            }
            for (name, value) in &self.values {
                key.set_raw_value(name, value).map_err(reg)?;
            }
            if read_values(&key)? != self.values {
                return Err(conflict(
                    "The restored legacy registration differs from the original.",
                ));
            }
        }
        match (read_shortcut(&self.shortcut)?, &self.shortcut_bytes) {
            (None, Some(bytes)) => {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&self.shortcut)
                    .context(&self.shortcut)?;
                file.write_all(bytes).context(&self.shortcut)?;
                drop(file);
                if read_shortcut(&self.shortcut)?.as_ref() != Some(bytes) {
                    return Err(conflict(
                        "The restored legacy shortcut differs from the original.",
                    ));
                }
            }
            (current, expected) if current.as_ref() != expected.as_ref() => {
                return Err(conflict(
                    "The legacy shortcut changed; it was left untouched.",
                ));
            }
            _ => {}
        }
        Ok(())
    }

    pub(crate) fn remove_installed_entry(&self, installed: Option<&Values>) -> Result<()> {
        let Some(current) = read_entry(&self.app_id)? else {
            return Ok(());
        };
        if installed != Some(&current) {
            return Err(conflict(
                "The AppWrap uninstall entry could not be verified; it was left untouched.",
            ));
        }
        RegKey::predef(HKEY_CURRENT_USER)
            .delete_subkey_with_flags(format!(r"{UNINSTALL}\{}", self.app_id), KEY_WOW64_64KEY)
            .map_err(reg)?;
        if read_entry(&self.app_id)?.is_some() {
            return Err(conflict(
                "The AppWrap uninstall entry remains after recovery.",
            ));
        }
        Ok(())
    }
}
