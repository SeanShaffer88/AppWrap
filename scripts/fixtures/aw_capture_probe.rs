//! Original, dependency-free Windows qualification payload (MIT).
//! Build as AWProbe<12 ASCII hex digits>.exe. No arguments are accepted.
//! The only persistent writes are APPDATA/<stem>/state.txt and
//! HKCU/Software/<stem>/Runs (REG_DWORD). Existing state must match exactly.

#[cfg(windows)]
mod probe {
    use std::{env, fs, io::Write, os::windows::fs::MetadataExt, path::Path};

    const MISSING: i32 = 2;
    const MAX_RUNS: u32 = 1_000_000;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegCreateKeyExW(
            h: isize,
            key: *const u16,
            reserved: u32,
            class: *mut u16,
            options: u32,
            access: u32,
            security: *const u8,
            result: *mut isize,
            disposition: *mut u32,
        ) -> i32;
        fn RegQueryInfoKeyW(
            h: isize,
            class: *mut u16,
            class_len: *mut u32,
            reserved: *mut u32,
            subkeys: *mut u32,
            max_subkey: *mut u32,
            max_class: *mut u32,
            values: *mut u32,
            max_name: *mut u32,
            max_data: *mut u32,
            security: *mut u32,
            time: *mut u64,
        ) -> i32;
        fn RegQueryValueExW(
            h: isize,
            name: *const u16,
            reserved: *mut u32,
            kind: *mut u32,
            data: *mut u8,
            bytes: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            h: isize,
            name: *const u16,
            reserved: u32,
            kind: u32,
            data: *const u8,
            bytes: u32,
        ) -> i32;
        fn RegCloseKey(h: isize) -> i32;
    }
    struct Key(isize);
    impl Drop for Key {
        fn drop(&mut self) {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }
    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }
    fn status(value: i32) -> Result<(), String> {
        if value == 0 {
            Ok(())
        } else {
            Err(format!("registry status {value}"))
        }
    }
    fn no_links(path: &Path) -> Result<(), String> {
        let parts: Vec<_> = path.ancestors().collect();
        for part in parts.into_iter().rev() {
            match fs::symlink_metadata(part) {
                Ok(m) if m.file_attributes() & 0x400 != 0 || m.file_type().is_symlink() => {
                    return Err("fixture path contains a reparse point".into())
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    }
    pub fn run() -> Result<(), String> {
        if env::args_os().count() != 1 {
            return Err("fixture accepts no arguments".into());
        }
        let exe = env::current_exe().map_err(|e| e.to_string())?;
        let stem = exe
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("invalid fixture name")?;
        if stem.len() != 19
            || !stem.starts_with("AWProbe")
            || !stem.as_bytes()[7..].iter().all(u8::is_ascii_hexdigit)
        {
            return Err("fixture must be named AWProbe<12 hex>.exe".into());
        }
        let appdata = std::path::PathBuf::from(env::var_os("APPDATA").ok_or("APPDATA missing")?);
        if !appdata.is_absolute() || appdata.to_string_lossy().starts_with("\\\\") {
            return Err("APPDATA must be a local absolute directory".into());
        }
        no_links(&appdata)?;
        if !appdata.is_dir() {
            return Err("APPDATA is not a directory".into());
        }
        let folder = appdata.join(stem);
        let file = folder.join("state.txt");
        no_links(&file)?;
        if folder.exists() {
            if !folder.is_dir() {
                return Err("fixture state is not a directory".into());
            }
            for item in fs::read_dir(&folder).map_err(|e| e.to_string())? {
                if item.map_err(|e| e.to_string())?.file_name() != "state.txt" {
                    return Err("unexpected preexisting fixture file".into());
                }
            }
        }
        let previous_file = match fs::symlink_metadata(&file) {
            Ok(m) if m.is_file() && m.len() <= 32 => {
                Some(fs::read(&file).map_err(|e| e.to_string())?)
            }
            Ok(_) => return Err("unexpected preexisting state.txt".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };
        let file_runs = match &previous_file {
            None => None,
            Some(bytes) => {
                let text = std::str::from_utf8(bytes).map_err(|_| "invalid fixture counter")?;
                let n = text
                    .strip_prefix("Runs=")
                    .and_then(|s| s.strip_suffix('\n'))
                    .ok_or("invalid fixture counter")?
                    .parse::<u32>()
                    .map_err(|_| "invalid fixture counter")?;
                if n == 0 || n > MAX_RUNS || text != format!("Runs={n}\n") {
                    return Err("unexpected fixture counter".into());
                }
                Some(n)
            }
        };
        let path = wide(&format!("Software\\{stem}"));
        let name = wide("Runs");
        let mut raw = 0;
        let mut disposition = 0;
        status(unsafe {
            RegCreateKeyExW(
                0x80000001u32 as i32 as isize,
                path.as_ptr(),
                0,
                std::ptr::null_mut(),
                0,
                3,
                std::ptr::null(),
                &mut raw,
                &mut disposition,
            )
        })?;
        let key = Key(raw);
        let mut subkeys = 0;
        let mut values = 0;
        status(unsafe {
            RegQueryInfoKeyW(
                key.0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut subkeys,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut values,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        })?;
        if subkeys != 0 || values > 1 {
            return Err("unexpected preexisting fixture registry state".into());
        }
        let mut kind = 0;
        let mut runs = 0u32;
        let mut bytes = 4;
        let queried = unsafe {
            RegQueryValueExW(
                key.0,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut kind,
                (&mut runs as *mut u32).cast(),
                &mut bytes,
            )
        };
        let registry_runs = if queried == MISSING && values == 0 {
            None
        } else {
            status(queried)?;
            if values != 1 || kind != 4 || bytes != 4 || runs == 0 || runs > MAX_RUNS {
                return Err("unexpected fixture registry counter".into());
            }
            Some(runs)
        };
        if file_runs != registry_runs {
            return Err("fixture file and registry counters differ".into());
        }
        let next = file_runs
            .unwrap_or(0)
            .checked_add(1)
            .filter(|n| *n <= MAX_RUNS)
            .ok_or("fixture counter limit")?;
        if !folder.exists() {
            fs::create_dir(&folder).map_err(|e| e.to_string())?;
        }
        let mut options = fs::OpenOptions::new();
        options.write(true);
        if previous_file.is_some() {
            options.truncate(true);
        } else {
            options.create_new(true);
        }
        let mut output = options.open(&file).map_err(|e| e.to_string())?;
        output
            .write_all(format!("Runs={next}\n").as_bytes())
            .map_err(|e| e.to_string())?;
        output.sync_all().map_err(|e| e.to_string())?;
        status(unsafe {
            RegSetValueExW(key.0, name.as_ptr(), 0, 4, next.to_le_bytes().as_ptr(), 4)
        })?;
        let expected = format!("Runs={next}\n");
        if fs::read(&file).map_err(|e| e.to_string())? != expected.as_bytes() {
            return Err("fixture file readback differs".into());
        }
        let mut confirmed = 0u32;
        bytes = 4;
        kind = 0;
        status(unsafe {
            RegQueryValueExW(
                key.0,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut kind,
                (&mut confirmed as *mut u32).cast(),
                &mut bytes,
            )
        })?;
        if kind != 4 || bytes != 4 || confirmed != next {
            return Err("fixture registry readback differs".into());
        }
        // Bounded observation window for exact native boxed-process identity.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        Ok(())
    }
}

fn main() {
    #[cfg(windows)]
    if let Err(error) = probe::run() {
        eprintln!("AWProbe: {error}");
        std::process::exit(2);
    }
    #[cfg(not(windows))]
    {
        eprintln!("AWProbe requires Windows");
        std::process::exit(2);
    }
}
