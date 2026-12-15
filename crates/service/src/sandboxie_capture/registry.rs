//! Read only the positively issued box hive. Never open logical host keys.
use super::native::{wide, Api, Roots};
use serde::{Deserialize, Serialize};
use std::{
    ffi::c_void,
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    ptr::null_mut,
};
type Key = *mut c_void;
const READ: u32 = 0x20019;
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Value {
    pub logical_key: String,
    pub name: String,
    pub kind: u32,
    pub data: Vec<u8>,
    pub view: String,
    pub deletion_state: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub values: Vec<Value>,
    pub keys: Vec<String>,
}
pub struct Hive(Key);
impl Drop for Hive {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
pub fn open_owned(roots: &Roots, box_name: &str) -> Result<Option<Hive>, String> {
    let expected = format!("\\Registry\\User\\AppWrap_{box_name}");
    if !super::native::same(&roots.key, &expected) {
        return Err("Hive root differs from the exact issued box".into());
    }
    let name = wide(&format!("AppWrap_{box_name}"))?;
    let mut key = null_mut();
    let result = unsafe {
        RegOpenKeyExW(
            0x80000003u32 as i32 as isize as Key,
            name.as_ptr(),
            8,
            READ,
            &mut key,
        )
    };
    if matches!(result, 2 | 3) {
        return Ok(None);
    }
    if result != 0 {
        return Err(format!("Owned hive open failed {result}"));
    }
    let hive = Hive(key);
    reject_link(hive.0)?;
    Ok(Some(hive))
}
pub fn fresh_root_absent(box_name: &str) -> Result<(), String> {
    let roots = Roots {
        file: String::new(),
        key: format!("\\Registry\\User\\AppWrap_{box_name}"),
        ipc: String::new(),
    };
    if open_owned(&roots, box_name)?.is_some() {
        return Err("Native owned hive name already exists; no adoption".into());
    }
    Ok(())
}
fn reject_link(key: Key) -> Result<(), String> {
    let name = wide("SymbolicLinkValue")?;
    let mut kind = 0;
    let mut size = 0;
    let status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            null_mut(),
            &mut kind,
            null_mut(),
            &mut size,
        )
    };
    if kind == 6 {
        return Err("Registry link was not followed".into());
    }
    if !matches!(status, 0 | 2 | 234) {
        return Err(format!("Registry link inspection failed {status}"));
    }
    Ok(())
}
pub fn capture(
    api: &Api,
    roots: &Roots,
    box_name: &str,
    file_root: &Path,
    evidence: &Path,
    pinned: Option<&Hive>,
    label: &str,
) -> Result<Snapshot, String> {
    let mut owned = None;
    let private;
    if pinned.is_none() {
        owned = open_owned(roots, box_name)?;
    }
    let hive = if let Some(hive) = pinned.or(owned.as_ref()) {
        hive
    } else {
        let source = file_root.join("RegHive");
        let (mut input, _, _) = super::native::hash_file(&source)?;
        let copy = evidence.join(format!("{label}.hive"));
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&copy)
            .map_err(|error| error.to_string())?;
        std::io::copy(&mut input, &mut output).map_err(|error| error.to_string())?;
        output.sync_all().map_err(|error| error.to_string())?;
        drop(output);
        let path = wide(&copy.to_string_lossy())?;
        let mut hive = null_mut();
        let result = unsafe { RegLoadAppKeyW(path.as_ptr(), &mut hive, READ, 1, 0) };
        if result != 0 {
            return Err(format!(
                "Owned private hive copy could not be opened ({result}); no host fallback"
            ));
        }
        private = Hive(hive);
        &private
    };
    let mut result = Snapshot::default();
    let mut bytes = 0u64;
    let root = CaptureRoot {
        hive,
        sid: &api.sid,
        path: &roots.key,
    };
    walk(hive.0, &root, "", 0, &mut result, &mut bytes)?;
    Ok(result)
}

// Bind every recursive read and alias check to the same live hive.
struct CaptureRoot<'a> {
    hive: &'a Hive,
    sid: &'a str,
    path: &'a str,
}

fn walk(
    key: Key,
    root: &CaptureRoot<'_>,
    relative: &str,
    depth: usize,
    result: &mut Snapshot,
    bytes: &mut u64,
) -> Result<(), String> {
    if depth > 64 || result.keys.len() > 50000 || result.values.len() > 100000 {
        return Err("Registry inventory budget exceeded".into());
    }
    reject_link(key)?;
    let logical = logical_key(relative, root.sid);
    if let Some(logical) = &logical {
        result.keys.push(logical.clone());
    }
    for index in 0..100001u32 {
        let mut name = vec![0u16; 16384];
        let mut name_length = name.len() as u32;
        let mut kind = 0;
        let mut size = 0;
        let status = unsafe {
            RegEnumValueW(
                key,
                index,
                name.as_mut_ptr(),
                &mut name_length,
                null_mut(),
                &mut kind,
                null_mut(),
                &mut size,
            )
        };
        if status == 259 {
            break;
        }
        if !matches!(status, 0 | 234) || name_length as usize >= name.len() || size > 1024 * 1024 {
            return Err(format!(
                "Registry value metadata unavailable/truncated {status}"
            ));
        }
        let mut data = vec![0u8; size as usize];
        let mut name_length = name.len() as u32;
        let mut read_kind = 0;
        let status = unsafe {
            RegEnumValueW(
                key,
                index,
                name.as_mut_ptr(),
                &mut name_length,
                null_mut(),
                &mut read_kind,
                data.as_mut_ptr(),
                &mut size,
            )
        };
        if status != 0
            || read_kind != kind
            || size as usize > data.len()
            || name_length as usize >= name.len()
        {
            return Err("Registry value changed or failed readback".into());
        }
        data.truncate(size as usize);
        *bytes = bytes
            .checked_add(data.len() as u64 + name_length as u64 * 2)
            .ok_or("Registry byte overflow")?;
        if *bytes > 64 * 1024 * 1024 || result.values.len() >= 100000 {
            return Err("Registry capture byte/value budget exceeded".into());
        }
        if let Some(logical_key) = &logical {
            let name = String::from_utf16(&name[..name_length as usize])
                .map_err(|_| "Registry value name encoding")?;
            if kind == 6 {
                return Err("REG_LINK value capture refused".into());
            }
            result.values.push(Value {
                logical_key: logical_key.clone(),
                name,
                kind,
                data,
                view: if logical_key.to_ascii_lowercase().contains("\\wow6432node\\") {
                    "physical32"
                } else {
                    "physicalDefault"
                }
                .into(),
                deletion_state: "present".into(),
            });
        }
    }
    for index in 0..50001u32 {
        let mut name = vec![0u16; 16384];
        let mut length = name.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                key,
                index,
                name.as_mut_ptr(),
                &mut length,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if status == 259 {
            break;
        }
        if status != 0 || length as usize >= name.len() {
            return Err(format!("Registry key enumeration incomplete {status}"));
        }
        let name =
            String::from_utf16(&name[..length as usize]).map_err(|_| "Registry key encoding")?;
        let path = if relative.is_empty() {
            name.clone()
        } else {
            format!("{relative}\\{name}")
        };
        let mut child = null_mut();
        let wide_name = wide(&name)?;
        let status = unsafe { RegOpenKeyExW(key, wide_name.as_ptr(), 8, READ, &mut child) };
        if status != 0 {
            return Err(format!("Registry child open failed {status}"));
        }
        let child = Hive(child);
        if path.eq_ignore_ascii_case("user\\current\\software\\classes")
            && is_exact_classes_alias(child.0, root.hive.0, &path, root.path)?
        {
            continue;
        }
        walk(child.0, root, &path, depth + 1, result, bytes)?;
    }
    Ok(())
}
fn exact_classes_alias(relative: &str, target: &str, owned_root: &str) -> bool {
    relative.eq_ignore_ascii_case("user\\current\\software\\classes")
        && target.eq_ignore_ascii_case(&format!("{owned_root}\\user\\current_classes"))
}
fn is_exact_classes_alias(
    key: Key,
    root_key: Key,
    relative: &str,
    owned_root: &str,
) -> Result<bool, String> {
    let name = wide("SymbolicLinkValue")?;
    let mut kind = 0;
    let mut size = 0;
    let status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            null_mut(),
            &mut kind,
            null_mut(),
            &mut size,
        )
    };
    if status == 2 {
        return Ok(false);
    }
    if !matches!(status, 0 | 234) {
        return Err("Owned Classes alias metadata unreadable".into());
    }
    if kind != 6 {
        return Ok(false);
    }
    if !(2..=8192).contains(&size) || !size.is_multiple_of(2) {
        return Err("Classes alias length invalid".into());
    }
    let mut data = vec![0u16; size as usize / 2 + 1];
    let result = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            null_mut(),
            &mut kind,
            data.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if result != 0 || kind != 6 || size as usize / 2 >= data.len() || !size.is_multiple_of(2) {
        return Err("Classes alias read failed".into());
    }
    let target =
        String::from_utf16(&data[..size as usize / 2]).map_err(|_| "Classes alias encoding")?;
    if target.contains('\0') || !exact_classes_alias(relative, &target, owned_root) {
        return Err("Classes alias targets outside the exact owned physical Classes branch".into());
    }
    // Never follow the link. Require exactly one value and no children, then
    // independently open the physical sibling through no-follow ancestors.
    let mut probe = [0u16; 2];
    let mut length = probe.len() as u32;
    let child_status = unsafe {
        RegEnumKeyExW(
            key,
            0,
            probe.as_mut_ptr(),
            &mut length,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        )
    };
    length = probe.len() as u32;
    let value_status = unsafe {
        RegEnumValueW(
            key,
            1,
            probe.as_mut_ptr(),
            &mut length,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        )
    };
    if child_status != 259 || value_status != 259 {
        return Err("Classes alias has unexpected children or values".into());
    }
    let mut parent = root_key;
    let mut held = Vec::new();
    for component in ["user", "current_classes"] {
        let name = wide(component)?;
        let mut next = null_mut();
        let status = unsafe { RegOpenKeyExW(parent, name.as_ptr(), 8, READ, &mut next) };
        if status != 0 {
            return Err(format!(
                "Physical owned Classes branch unavailable {status}"
            ));
        }
        let next = Hive(next);
        reject_link(next.0)?;
        parent = next.0;
        held.push(next);
    }
    Ok(true)
}
pub fn logical_key(relative: &str, sid: &str) -> Option<String> {
    let parts = relative.split('\\').collect::<Vec<_>>();
    if parts.len() >= 2
        && parts[0].eq_ignore_ascii_case("user")
        && parts[1].eq_ignore_ascii_case("current_classes")
    {
        return Some(format!(
            "HKCU\\Software\\Classes{}",
            if parts.len() > 2 {
                format!("\\{}", parts[2..].join("\\"))
            } else {
                String::new()
            }
        ));
    }
    if parts
        .first()
        .is_some_and(|part| part.eq_ignore_ascii_case("machine"))
    {
        return Some(format!(
            "HKLM{}",
            if parts.len() > 1 {
                format!("\\{}", parts[1..].join("\\"))
            } else {
                String::new()
            }
        ));
    }
    if parts.len() >= 2
        && parts[0].eq_ignore_ascii_case("user")
        && (parts[1].eq_ignore_ascii_case("current") || parts[1].eq_ignore_ascii_case(sid))
    {
        return Some(format!(
            "HKCU{}",
            if parts.len() > 2 {
                format!("\\{}", parts[2..].join("\\"))
            } else {
                String::new()
            }
        ));
    }
    None
}
pub fn write_reg(path: &Path, scope: &str, snapshot: &Snapshot) -> Result<(), String> {
    let canonical = if let Some(tail) = scope.strip_prefix("HKCU\\") {
        format!("HKEY_CURRENT_USER\\{tail}")
    } else if let Some(tail) = scope.strip_prefix("HKLM\\") {
        format!("HKEY_LOCAL_MACHINE\\{tail}")
    } else {
        return Err("Unsupported declared registry scope".into());
    };
    let mut text = String::from("Windows Registry Editor Version 5.00\r\n");
    let keys = snapshot
        .keys
        .iter()
        .filter(|key| super::within_key(key, scope))
        .collect::<std::collections::BTreeSet<_>>();
    for key in keys {
        let expanded = if key == scope {
            canonical.clone()
        } else {
            format!("{}{}", canonical, &key[scope.len()..])
        };
        if expanded.contains(['\r', '\n', ']']) {
            return Err("Registry key cannot be serialized safely".into());
        }
        text.push_str(&format!("\r\n[{expanded}]\r\n"));
        for value in snapshot
            .values
            .iter()
            .filter(|value| value.logical_key.eq_ignore_ascii_case(key))
        {
            if value.name.contains(['\r', '\n', '\0']) {
                return Err("Registry value name cannot be serialized safely".into());
            }
            let name = if value.name.is_empty() {
                "@".into()
            } else {
                format!(
                    "\"{}\"",
                    value.name.replace('\\', "\\\\").replace('"', "\\\"")
                )
            };
            let data = if value.kind == 4 && value.data.len() == 4 {
                format!(
                    "dword:{:08x}",
                    u32::from_le_bytes(value.data[..4].try_into().unwrap())
                )
            } else {
                format!(
                    "hex({:x}):{}",
                    value.kind,
                    value
                        .data
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            };
            text.push_str(&format!("{name}={data}\r\n"));
        }
    }
    let mut bytes = vec![0xff, 0xfe];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    file.write_all(&bytes).map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    if fs::read(path).map_err(|error| error.to_string())? != bytes {
        return Err("Portable registry export readback failed".into());
    }
    Ok(())
}
#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegOpenKeyExW(
        key: Key,
        path: *const u16,
        options: u32,
        access: u32,
        result: *mut Key,
    ) -> i32;
    fn RegCloseKey(key: Key) -> i32;
    fn RegLoadAppKeyW(
        path: *const u16,
        key: *mut Key,
        access: u32,
        options: u32,
        reserved: u32,
    ) -> i32;
    fn RegQueryValueExW(
        key: Key,
        name: *const u16,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        size: *mut u32,
    ) -> i32;
    fn RegEnumValueW(
        key: Key,
        index: u32,
        name: *mut u16,
        name_length: *mut u32,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        size: *mut u32,
    ) -> i32;
    fn RegEnumKeyExW(
        key: Key,
        index: u32,
        name: *mut u16,
        length: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        class_length: *mut u32,
        written: *mut u32,
    ) -> i32;
}

#[cfg(test)]
mod tests {
    use super::{exact_classes_alias, logical_key};

    #[test]
    fn owned_classes_alias_is_exact_and_never_generalizes_links() {
        let root = r"\Registry\User\AppWrap_AW_0123456789ABCDEF0123456789ABC";
        let source = r"user\current\software\classes";
        let target = format!(r"{root}\user\current_classes");
        assert!(exact_classes_alias(source, &target, root));
        assert!(exact_classes_alias(
            &source.to_uppercase(),
            &target.to_uppercase(),
            root
        ));
        for wrong in [
            format!("{target}\\child"),
            format!("{target}\0"),
            r"\Registry\User\S-1-5-21-foreign\Software\Classes".into(),
            format!(r"{root}\user\current\software\classes"),
        ] {
            assert!(!exact_classes_alias(source, &wrong, root));
        }
        assert!(!exact_classes_alias(r"user\current_classes", &target, root));
        assert!(!exact_classes_alias(
            r"user\current\software\Other",
            &target,
            root
        ));
        assert_eq!(
            logical_key(r"user\current_classes\Example", "S-1-5-21-test").as_deref(),
            Some(r"HKCU\Software\Classes\Example")
        );
        assert_eq!(
            logical_key(
                r"user\current\Software\AWProbe012345abcdef",
                "S-1-5-21-test"
            )
            .as_deref(),
            Some(r"HKCU\Software\AWProbe012345abcdef")
        );
    }
}
