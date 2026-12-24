use appwrap_core::prerequisite_recipe::{registration::TargetReview, RecipeReview};

pub fn review(recipe: &RecipeReview) -> TargetReview {
    #[cfg(windows)]
    return recipe.assess_registrations(Some(windows::observe(recipe)));
    #[cfg(not(windows))]
    recipe.assess_registrations(None)
}

#[cfg(windows)]
mod windows {
    use appwrap_core::{
        prerequisite_recipe::{
            registration::{RegistrationInput, RegistrationScope},
            RecipeReview, RuntimeProduct,
        },
        Architecture,
    };
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::{
            ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_PATH_NOT_FOUND,
            ERROR_SUCCESS,
        },
        System::Registry::*,
    };

    const MAX_VERSION_ENTRIES: u32 = 128;
    const EVERGREEN: &str =
        r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";

    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            // Owned successful RegOpenKeyExW handle, not a predefined hive.
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }

    fn open(hive: HKEY, path: &str, view: u32) -> Result<Option<Key>, ()> {
        let path: Vec<_> = path.encode_utf16().chain([0]).collect();
        let mut handle = null_mut();
        // Restricted to query access, predefined local hives, and fixed paths.
        match unsafe { RegOpenKeyExW(hive, path.as_ptr(), 0, KEY_QUERY_VALUE | view, &mut handle) }
        {
            ERROR_SUCCESS => Ok(Some(Key(handle))),
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
            _ => Err(()),
        }
    }

    pub(super) fn observe(recipe: &RecipeReview) -> Vec<RegistrationInput> {
        use RegistrationScope::*;
        let arch = recipe.architecture();
        match recipe.product() {
            RuntimeProduct::WebView2Evergreen => [
                (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY, Machine32BitView),
                (HKEY_CURRENT_USER, 0, CurrentUser),
            ]
            .into_iter()
            .map(|(hive, view, scope)| {
                let mut input = RegistrationInput {
                    scope,
                    architecture: None,
                    versions: vec![],
                    complete: true,
                };
                match open(hive, EVERGREEN, view) {
                    Ok(Some(key)) => match read_pv(&key) {
                        Ok(version) => input.versions.extend(version),
                        Err(()) => input.complete = false,
                    },
                    Ok(None) => (),
                    Err(()) => input.complete = false,
                }
                input
            })
            .collect(),
            product => {
                let arch_key = match arch {
                    Architecture::X86 => "x86",
                    Architecture::X64 => "x64",
                    Architecture::Arm64 => "arm64",
                    Architecture::Any => return vec![],
                };
                let product_key = if product == RuntimeProduct::DotNetDesktop {
                    "Microsoft.WindowsDesktop.App"
                } else {
                    "Microsoft.NETCore.App"
                };
                let path = format!(
                    r"SOFTWARE\dotnet\Setup\InstalledVersions\{arch_key}\sharedfx\{product_key}"
                );
                [
                    (KEY_WOW64_32KEY, Machine32BitView),
                    (KEY_WOW64_64KEY, Machine64BitView),
                ]
                .into_iter()
                .map(|(view, scope)| {
                    let mut input = RegistrationInput {
                        scope,
                        architecture: Some(arch),
                        versions: vec![],
                        complete: true,
                    };
                    match open(HKEY_LOCAL_MACHINE, &path, view) {
                        Ok(Some(key)) => enum_dotnet(&key, &mut input),
                        Ok(None) => (),
                        Err(()) => input.complete = false,
                    }
                    input
                })
                .collect()
            }
        }
    }

    fn enum_dotnet(key: &Key, input: &mut RegistrationInput) {
        for index in 0..=MAX_VERSION_ENTRIES {
            let mut name = [0u16; 64];
            let mut name_len = name.len() as u32;
            let mut value_type = 0;
            let mut value = [0u8; 4];
            let mut value_len = value.len() as u32;
            // Both in/out lengths name the fixed buffers supplied in this call.
            let status = unsafe {
                RegEnumValueW(
                    key.0,
                    index,
                    name.as_mut_ptr(),
                    &mut name_len,
                    null(),
                    &mut value_type,
                    value.as_mut_ptr(),
                    &mut value_len,
                )
            };
            match status {
                ERROR_NO_MORE_ITEMS => return,
                ERROR_SUCCESS if index == MAX_VERSION_ENTRIES => break,
                ERROR_SUCCESS
                    if value_type == REG_DWORD
                        && value_len == 4
                        && u32::from_le_bytes(value) == 1 =>
                {
                    if let Some(version) = name
                        .get(..name_len as usize)
                        .and_then(|slice| String::from_utf16(slice).ok())
                    {
                        input.versions.push(version);
                    } else {
                        input.complete = false;
                    }
                }
                ERROR_SUCCESS | ERROR_MORE_DATA => input.complete = false,
                _ => break,
            }
        }
        input.complete = false;
    }

    fn read_pv(key: &Key) -> Result<Option<String>, ()> {
        let pv = [b'p' as u16, b'v' as u16, 0];
        let mut buffer = [0u16; 64];
        let mut bytes = size_of_val(&buffer) as u32;
        // REG_SZ only, not expandable strings; no allocation from registry lengths.
        match unsafe {
            RegGetValueW(
                key.0,
                null(),
                pv.as_ptr(),
                RRF_RT_REG_SZ | RRF_NOEXPAND,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        } {
            ERROR_FILE_NOT_FOUND => Ok(None),
            ERROR_SUCCESS if bytes >= 2 && bytes.is_multiple_of(2) => {
                let value = buffer.get(..(bytes / 2) as usize).ok_or(())?;
                let value = value.strip_suffix(&[0]).ok_or(())?;
                String::from_utf16(value).map(Some).map_err(|_| ())
            }
            _ => Err(()),
        }
    }
}
