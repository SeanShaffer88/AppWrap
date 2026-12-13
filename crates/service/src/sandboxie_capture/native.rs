//! Original native adapter derived from the reviewed historical AppWrap API
//! declarations for Sandboxie-Plus 1.19.1 / core 5.74.1. No certificate APIs.
use appwrap_core::integrity::sha256_range;
use serde::{Deserialize, Serialize};
use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
type Handle = *mut c_void;
pub const COHORT: [(&str, &str); 6] = [
    (
        "Start.exe",
        "1711F06241B00E3C4450897A0D07198BBB564A7B3A5C99BD9F38E98426DAC413",
    ),
    (
        "SbieIni.exe",
        "4DD9F05FB9F9DE0789678759AD9B77E42A7539B31C8894463B27F287FDD31F29",
    ),
    (
        "SbieSvc.exe",
        "6BA437F8D45E1C0A0C54FEA39942431B4FEAC4B725AAE07DC6E527E3E57EF34D",
    ),
    (
        "SbieDll.dll",
        "7C0272E146DCD4162B40CD551CCABDE45EEB6F0031E8CDBB523C551900039FEF",
    ),
    (
        "SbieDrv.sys",
        "4BCA736871ACFDBA6B4AD54A0CCE2A99B953A87E43270644E5992D564685CCA0",
    ),
    (
        "32/SbieDll.dll",
        "A938B81BE83A13C4A239A19E5BAC2CB4137DAC3540BCB132920C5A045E631E9D",
    ),
];
pub fn wide(text: &str) -> Result<Vec<u16>, String> {
    if text.contains('\0') {
        return Err("NUL in native input".into());
    }
    Ok(text.encode_utf16().chain(Some(0)).collect())
}
pub fn same(left: &str, right: &str) -> bool {
    left.trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .eq_ignore_ascii_case(&right.trim_end_matches(['\\', '/']).replace('/', "\\"))
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Roots {
    pub file: String,
    pub key: String,
    pub ipc: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub pid: u32,
    pub created: u64,
    pub image: String,
}
type QueryBox =
    unsafe extern "C" fn(*const u16, Handle, Handle, Handle, *mut u32, *mut u32, *mut u32) -> i32;
type QueryPath =
    unsafe extern "C" fn(Handle, Handle, Handle, Handle, *mut u32, *mut u32, *mut u32) -> i32;
type QueryProcess =
    unsafe extern "C" fn(Handle, u32, *mut u16, *mut u16, *mut u16, *mut u32, *mut u64) -> i32;
type EnumProcess = unsafe extern "C" fn(*const u16, u8, u32, *mut u32, *mut u32) -> i32;
type QueryConf = unsafe extern "C" fn(*const u16, *const u16, u32, *mut u16, u32) -> i32;
struct Module(Handle);
impl Drop for Module {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}
pub struct OwnedHandle(pub Handle);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}
struct ServiceIdentity {
    handle: Option<OwnedHandle>,
    pid: u32,
    created: u64,
    image: String,
}
pub struct Api {
    _module: Module,
    _files: Vec<File>,
    _directories: Vec<File>,
    service: ServiceIdentity,
    box_path: QueryBox,
    process_path: QueryPath,
    process: QueryProcess,
    enumerate: EnumProcess,
    conf: QueryConf,
    pub sid: String,
    pub core_version: String,
    pub core_abi: u32,
}
pub fn error(context: &str) -> String {
    format!("{context}: {}", std::io::Error::last_os_error())
}
pub fn pin_directories(path: &Path) -> Result<Vec<File>, String> {
    super::super::sandboxie::inspect_directory(path)?;
    let mut pins = Vec::new();
    let mut parent = PathBuf::new();
    for part in path.components() {
        parent.push(part.as_os_str());
        if parent.as_os_str().len() <= 2 {
            continue;
        }
        let file = OpenOptions::new()
            .read(true)
            .share_mode(3)
            .custom_flags(0x02200000)
            .open(&parent)
            .map_err(|_| error("Pin local directory"))?;
        verify_handle(&file, &parent, true)?;
        pins.push(file);
    }
    Ok(pins)
}
pub fn open_file(path: &Path) -> Result<File, String> {
    let _parents = pin_directories(path.parent().ok_or("File parent missing")?)?;
    let file = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x00200000)
        .open(path)
        .map_err(|_| error("Open regular local file"))?;
    verify_handle(&file, path, false)?;
    Ok(file)
}
fn verify_handle(file: &File, path: &Path, directory: bool) -> Result<(), String> {
    let mut info = [0u32; 13];
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(error("Read file identity"));
    }
    if info[0] & 0x400 != 0 || (info[0] & 0x10 != 0) != directory || (!directory && info[10] != 1) {
        return Err("Reparse, hard-link or kind mismatch".into());
    }
    let mut name = vec![0u16; 32768];
    let count = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            name.as_mut_ptr(),
            name.len() as u32,
            0,
        )
    } as usize;
    if count == 0 || count >= name.len() {
        return Err(error("Resolve opened local identity"));
    }
    let final_name = String::from_utf16(&name[..count]).map_err(|_| "Malformed final path")?;
    if !same(
        final_name.strip_prefix("\\\\?\\").unwrap_or(&final_name),
        &path.to_string_lossy(),
    ) {
        return Err("Opened path differs from authored canonical local path".into());
    }
    Ok(())
}
pub fn hash_file(path: &Path) -> Result<(File, String, u64), String> {
    let mut file = open_file(path)?;
    let size = file.metadata().map_err(|_| error("File size"))?.len();
    if size > 512 * 1024 * 1024 {
        return Err("File exceeds 512 MiB".into());
    }
    let hash = hex::encode(sha256_range(&mut file, 0, size).map_err(|error| error.to_string())?);
    file.seek(SeekFrom::Start(0))
        .map_err(|_| error("Rewind file"))?;
    Ok((file, hash, size))
}
impl Api {
    pub fn open(root: &Path) -> Result<Self, String> {
        if !cfg!(target_arch = "x86_64") {
            return Err("Native capture requires Windows x64".into());
        }
        let directories = pin_directories(root)?;
        let mut files = Vec::new();
        for (name, hash) in COHORT {
            let (mut file, actual, size) = hash_file(&root.join(name))?;
            if !actual.eq_ignore_ascii_case(hash) || size < 256 {
                return Err(format!("Installed Sandboxie cohort mismatch: {name}"));
            }
            let mut dos = [0u8; 64];
            file.read_exact(&mut dos)
                .map_err(|_| "Tool header unreadable")?;
            if &dos[..2] != b"MZ" {
                return Err("Invalid tool PE".into());
            }
            let offset = u32::from_le_bytes(dos[60..64].try_into().unwrap()) as u64;
            if offset < 64 || offset + 6 > size {
                return Err("Invalid tool PE bounds".into());
            }
            file.seek(SeekFrom::Start(offset))
                .map_err(|_| "Tool seek failed")?;
            let mut pe = [0u8; 6];
            file.read_exact(&mut pe)
                .map_err(|_| "PE header unreadable")?;
            let machine = if name.starts_with("32/") {
                0x14c
            } else {
                0x8664
            };
            if &pe[..4] != b"PE\0\0" || u16::from_le_bytes([pe[4], pe[5]]) != machine {
                return Err("Tool architecture mismatch".into());
            }
            files.push(file);
        }
        let service = verify_services(root)?;
        let path = wide(&root.join("SbieDll.dll").to_string_lossy())?;
        let module = Module(unsafe { LoadLibraryExW(path.as_ptr(), null_mut(), 0x900) });
        if module.0.is_null() {
            return Err(error("Load identity-pinned Sandboxie API"));
        }
        unsafe fn export<T: Copy>(module: Handle, name: &[u8]) -> Result<T, String> {
            let address = unsafe { GetProcAddress(module, name.as_ptr()) };
            if address.is_null() || std::mem::size_of::<T>() != std::mem::size_of::<Handle>() {
                return Err("Required Sandboxie API export unavailable".into());
            }
            Ok(unsafe { std::mem::transmute_copy(&address) })
        }
        type Version = unsafe extern "C" fn(*mut u16, *mut u32) -> i32;
        let version: Version = unsafe { export(module.0, b"SbieApi_GetVersionEx\0")? };
        let mut core = [0u16; 16];
        let mut abi = 0;
        if unsafe { version(core.as_mut_ptr(), &mut abi) } != 0
            || text(&core)? != "5.74.1"
            || abi != 0x57230
        {
            return Err("Running Sandboxie core/ABI differs from 5.74.1/0x57230".into());
        }
        let result = Self {
            box_path: unsafe { export(module.0, b"SbieApi_QueryBoxPath\0")? },
            process_path: unsafe { export(module.0, b"SbieApi_QueryProcessPath\0")? },
            process: unsafe { export(module.0, b"SbieApi_QueryProcessEx2\0")? },
            enumerate: unsafe { export(module.0, b"SbieApi_EnumProcessEx\0")? },
            conf: unsafe { export(module.0, b"SbieApi_QueryConf\0")? },
            _module: module,
            _files: files,
            _directories: directories,
            service,
            sid: current_sid()?,
            core_version: text(&core)?,
            core_abi: abi,
        };
        Ok(result)
    }
    pub fn roots(&self, name: &str) -> Result<Roots, String> {
        self.service.check()?;
        let name = wide(name)?;
        read_roots(|f, k, i, fl, kl, il| unsafe {
            (self.box_path)(name.as_ptr(), f, k, i, fl, kl, il)
        })
    }
    pub fn effective(&self, box_name: &str, key: &str) -> Result<Vec<String>, String> {
        let name = wide(box_name)?;
        let key = wide(key)?;
        let mut values = Vec::new();
        for index in 0..1024 {
            let mut value = vec![0u16; 4096];
            let status = unsafe {
                (self.conf)(name.as_ptr(), key.as_ptr(), index, value.as_mut_ptr(), 8192)
            };
            if status as u32 == 0xc000008b {
                return Ok(values);
            }
            if status != 0 {
                return Err(format!("QueryConf failed {status:08x}"));
            }
            let end = value
                .iter()
                .position(|unit| *unit == 0)
                .ok_or("QueryConf output truncated")?;
            if end >= 4095 {
                return Err("Effective setting too long".into());
            }
            values.push(String::from_utf16(&value[..end]).map_err(|_| "Invalid setting UTF-16")?);
        }
        Err("Effective setting count exceeded".into())
    }
    pub fn members(&self, name: &str, roots: &Roots, earliest: u64) -> Result<Vec<Member>, String> {
        let name_w = wide(name)?;
        let mut pids = [0u32; 512];
        let mut count = 512u32;
        let status = unsafe {
            (self.enumerate)(name_w.as_ptr(), 1, u32::MAX, pids.as_mut_ptr(), &mut count)
        };
        if status != 0 || count >= 512 {
            return Err(format!(
                "Incomplete native member inventory {status:08x}/{count}"
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut result = Vec::new();
        for pid in &pids[..count as usize] {
            if *pid == 0 || !seen.insert(*pid) {
                return Err("Invalid native PID inventory".into());
            }
            let mut box_name = [0u16; 40];
            let mut image = [0u16; 1024];
            let mut sid = [0u16; 96];
            let mut session = 0;
            let mut created = 0;
            let status = unsafe {
                (self.process)(
                    *pid as usize as Handle,
                    1024,
                    box_name.as_mut_ptr(),
                    image.as_mut_ptr(),
                    sid.as_mut_ptr(),
                    &mut session,
                    &mut created,
                )
            };
            if status != 0
                || text(&box_name)? != name
                || text(&sid)? != self.sid
                || created == 0
                || created < earliest
            {
                return Err("Native boxed identity/creation/SID mismatch".into());
            }
            let actual = read_roots(|f, k, i, fl, kl, il| unsafe {
                (self.process_path)(*pid as usize as Handle, f, k, i, fl, kl, il)
            })?;
            if !same(&actual.file, &roots.file)
                || !same(&actual.key, &roots.key)
                || !same(&actual.ipc, &roots.ipc)
            {
                return Err("Box member roots differ from issued lease".into());
            }
            let process = OwnedHandle(unsafe { OpenProcess(0x1000, 0, *pid) });
            if process.0.is_null() {
                return Err(error("Pin boxed process"));
            }
            let mut start = [0u32; 2];
            let mut exit = [0u32; 2];
            let mut kernel = [0u32; 2];
            let mut user = [0u32; 2];
            if unsafe {
                GetProcessTimes(
                    process.0,
                    start.as_mut_ptr(),
                    exit.as_mut_ptr(),
                    kernel.as_mut_ptr(),
                    user.as_mut_ptr(),
                )
            } == 0
                || (u64::from(start[0]) | (u64::from(start[1]) << 32)) != created
            {
                return Err("Box PID creation changed".into());
            }
            let mut path = vec![0u16; 32768];
            let mut size = path.len() as u32;
            if unsafe { QueryFullProcessImageNameW(process.0, 0, path.as_mut_ptr(), &mut size) }
                == 0
            {
                return Err(error("Observe owned image"));
            }
            result.push(Member {
                pid: *pid,
                created,
                image: String::from_utf16(&path[..size as usize])
                    .map_err(|_| "Image path UTF-16")?,
            });
        }
        Ok(result)
    }
}
fn text(buffer: &[u16]) -> Result<String, String> {
    let end = buffer
        .iter()
        .position(|unit| *unit == 0)
        .ok_or("Unterminated native text")?;
    String::from_utf16(&buffer[..end]).map_err(|_| "Malformed native UTF-16".into())
}
fn read_roots(
    mut query: impl FnMut(Handle, Handle, Handle, *mut u32, *mut u32, *mut u32) -> i32,
) -> Result<Roots, String> {
    let (mut fl, mut kl, mut il) = (0u32, 0u32, 0u32);
    let status = query(
        null_mut(),
        null_mut(),
        null_mut(),
        &mut fl,
        &mut kl,
        &mut il,
    );
    if status != 0 && !matches!(status as u32, 0xc0000023 | 0x80000005) {
        return Err(format!("Native root sizing failed {status:08x}"));
    }
    if [fl, kl, il]
        .iter()
        .any(|size| *size < 2 || *size > 65530 || size % 2 != 0)
    {
        return Err("Native root length invalid".into());
    }
    let (mut f, mut k, mut i) = (
        vec![0u16; fl as usize / 2 + 1],
        vec![0u16; kl as usize / 2 + 1],
        vec![0u16; il as usize / 2 + 1],
    );
    let caps = [fl + 2, kl + 2, il + 2];
    fl = caps[0];
    kl = caps[1];
    il = caps[2];
    let status = query(
        f.as_mut_ptr().cast(),
        k.as_mut_ptr().cast(),
        i.as_mut_ptr().cast(),
        &mut fl,
        &mut kl,
        &mut il,
    );
    if status != 0 || fl > caps[0] || kl > caps[1] || il > caps[2] {
        return Err(format!("Native root read failed {status:08x}"));
    }
    Ok(Roots {
        file: text(&f)?,
        key: text(&k)?,
        ipc: text(&i)?,
    })
}
pub fn dos_path(native: &str) -> Result<String, String> {
    if let Some(path) = native.strip_prefix("\\??\\") {
        return Ok(path.into());
    }
    if native.as_bytes().get(1) == Some(&b':') {
        return Ok(native.into());
    }
    for drive in b'A'..=b'Z' {
        let name = wide(&format!("{}:", drive as char))?;
        let mut buffer = vec![0u16; 32768];
        if unsafe { QueryDosDeviceW(name.as_ptr(), buffer.as_mut_ptr(), 32768) } == 0 {
            continue;
        }
        let device = text(&buffer)?;
        if native.len() > device.len()
            && native[..device.len()].eq_ignore_ascii_case(&device)
            && native.as_bytes()[device.len()] == b'\\'
        {
            return Ok(format!("{}:{}", drive as char, &native[device.len()..]));
        }
    }
    Err("Native file root is not a local DOS path".into())
}
pub fn now() -> u64 {
    let mut time = [0u32; 2];
    unsafe {
        GetSystemTimeAsFileTime(time.as_mut_ptr());
    }
    u64::from(time[0]) | (u64::from(time[1]) << 32)
}
fn current_sid() -> Result<String, String> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), 8, &mut token) } == 0 {
        return Err(error("Open current-user token"));
    }
    let token = OwnedHandle(token);
    let mut needed = 0;
    unsafe {
        GetTokenInformation(token.0, 1, null_mut(), 0, &mut needed);
    }
    if needed == 0 || needed > 65536 {
        return Err("Invalid token user length".into());
    }
    let mut data = vec![0u8; needed as usize];
    if unsafe { GetTokenInformation(token.0, 1, data.as_mut_ptr().cast(), needed, &mut needed) }
        == 0
    {
        return Err(error("Read token user"));
    }
    let sid = unsafe { std::ptr::read_unaligned(data.as_ptr() as *const Handle) };
    let mut output = null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut output) } == 0 {
        return Err(error("Format token SID"));
    }
    let mut count = 0;
    unsafe {
        while count < 256 && *output.add(count) != 0 {
            count += 1;
        }
    }
    let result = if count < 256 {
        String::from_utf16(unsafe { std::slice::from_raw_parts(output, count) })
            .map_err(|_| "SID UTF-16".into())
    } else {
        Err("SID too long".into())
    };
    unsafe {
        LocalFree(output.cast());
    }
    result
}
impl ServiceIdentity {
    fn check(&self) -> Result<(), String> {
        if service_pid()? != self.pid {
            return Err("SCM SbieSvc PID changed during the issued operation".into());
        }
        let Some(handle) = &self.handle else {
            let (created, image) = system_process_identity(self.pid)?;
            if created != self.created || !same(&image, &self.image) {
                return Err("Protected SbieSvc OS identity changed".into());
            }
            return Ok(());
        };
        let mut code = 0;
        if unsafe { GetExitCodeProcess(handle.0, &mut code) } == 0 || code != 259 {
            return Err("Pinned SbieSvc process is no longer active".into());
        }
        let mut start = [0u32; 2];
        let mut exit = [0u32; 2];
        let mut kernel = [0u32; 2];
        let mut user = [0u32; 2];
        if unsafe {
            GetProcessTimes(
                handle.0,
                start.as_mut_ptr(),
                exit.as_mut_ptr(),
                kernel.as_mut_ptr(),
                user.as_mut_ptr(),
            )
        } == 0
            || (u64::from(start[0]) | (u64::from(start[1]) << 32)) != self.created
        {
            return Err(format!(
                "Pinned SbieSvc identity changed (PID {})",
                self.pid
            ));
        }
        Ok(())
    }
}
fn service_pid() -> Result<u32, String> {
    let manager = unsafe { OpenSCManagerW(null(), null(), 1) };
    if manager.is_null() {
        return Err(error("Read SCM service PID"));
    }
    let name = wide("SbieSvc")?;
    let service = unsafe { OpenServiceW(manager, name.as_ptr(), 4) };
    if service.is_null() {
        unsafe {
            CloseServiceHandle(manager);
        }
        return Err(error("Read SbieSvc PID"));
    }
    let mut status = [0u32; 9];
    let mut needed = 0;
    let ok =
        unsafe { QueryServiceStatusEx(service, 0, status.as_mut_ptr().cast(), 36, &mut needed) };
    unsafe {
        CloseServiceHandle(service);
        CloseServiceHandle(manager);
    }
    if ok == 0 || status[1] != 4 || status[7] == 0 {
        return Err("SCM does not report a live SbieSvc PID".into());
    }
    Ok(status[7])
}
fn system_process_creation(pid: u32) -> Result<u64, String> {
    if !cfg!(target_arch = "x86_64") {
        return Err("OS process prefix parser is qualified only for x64".into());
    }
    // SystemProcessInformation's published x64 prefix: CreateTime at32 and
    // UniqueProcessId at80. Only the exact SCM PID is retained; other rows never
    // enter evidence/logs. Reject unknown layouts, bounds and duplicate matches.
    let mut needed = 0u32;
    let first = unsafe { NtQuerySystemInformation(5, null_mut(), 0, &mut needed) };
    if first as u32 != 0xc0000004 || needed == 0 || needed > 64 * 1024 * 1024 {
        return Err("OS process metadata sizing unsupported".into());
    }
    for _ in 0..8 {
        let capacity = (needed as usize)
            .checked_add(65536)
            .filter(|size| *size <= 64 * 1024 * 1024)
            .ok_or("OS process inventory budget exceeded")?;
        let mut storage = vec![0u64; (capacity + 7) / 8];
        let mut returned = 0;
        let status = unsafe {
            NtQuerySystemInformation(
                5,
                storage.as_mut_ptr().cast(),
                capacity as u32,
                &mut returned,
            )
        };
        if status as u32 == 0xc0000004 {
            needed = returned;
            continue;
        }
        if status != 0 || returned as usize > capacity || returned < 96 {
            return Err(format!("OS process metadata unavailable {status:08x}"));
        }
        let bytes =
            unsafe { std::slice::from_raw_parts(storage.as_ptr().cast::<u8>(), returned as usize) };
        let mut offset = 0usize;
        let mut found = None;
        let mut rows = 0;
        loop {
            rows += 1;
            if rows > 100000 || offset.checked_add(96).is_none_or(|end| end > bytes.len()) {
                return Err("OS process metadata layout invalid".into());
            }
            let next = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
            let process = u64::from_le_bytes(bytes[offset + 80..offset + 88].try_into().unwrap());
            if process == pid as u64 {
                let created =
                    u64::from_le_bytes(bytes[offset + 32..offset + 40].try_into().unwrap());
                if created == 0 || found.replace(created).is_some() {
                    return Err("OS process creation identity ambiguous".into());
                }
            }
            if next == 0 {
                break;
            }
            if next < 96 || next % 8 != 0 {
                return Err("OS process metadata offset invalid".into());
            }
            offset = offset
                .checked_add(next)
                .ok_or("OS process metadata offset overflow")?;
        }
        return found.ok_or("Exact SCM PID absent from OS process inventory".into());
    }
    Err("OS process inventory changed beyond retry bound".into())
}
fn system_process_identity(pid: u32) -> Result<(u64, String), String> {
    #[repr(C)]
    struct UnicodeString {
        length: u16,
        maximum: u16,
        buffer: *mut u16,
    }
    #[repr(C)]
    struct ProcessIdInformation {
        pid: Handle,
        image: UnicodeString,
    }
    let before = system_process_creation(pid)?;
    let mut buffer = vec![0u16; 32768];
    let mut info = ProcessIdInformation {
        pid: pid as usize as Handle,
        image: UnicodeString {
            length: 0,
            maximum: 65534,
            buffer: buffer.as_mut_ptr(),
        },
    };
    let mut returned = 0;
    let status = unsafe {
        NtQuerySystemInformation(
            88,
            (&mut info as *mut ProcessIdInformation).cast(),
            std::mem::size_of::<ProcessIdInformation>() as u32,
            &mut returned,
        )
    };
    if status != 0
        || info.image.buffer != buffer.as_mut_ptr()
        || info.image.length == 0
        || info.image.length % 2 != 0
        || info.image.length > info.image.maximum
        || info.image.maximum > 65534
    {
        return Err(format!(
            "Exact protected process image query failed {status:08x}"
        ));
    }
    let native = String::from_utf16(&buffer[..info.image.length as usize / 2])
        .map_err(|_| "OS process image encoding invalid")?;
    let image = dos_path(&native)?;
    let after = system_process_creation(pid)?;
    if before != after {
        return Err("Protected SCM PID was replaced between identity observations".into());
    }
    Ok((before, image))
}
fn verify_services(root: &Path) -> Result<ServiceIdentity, String> {
    let manager = unsafe { OpenSCManagerW(null(), null(), 1) };
    if manager.is_null() {
        return Err(error("Inspect SCM"));
    }
    struct Service(Handle);
    impl Drop for Service {
        fn drop(&mut self) {
            unsafe {
                CloseServiceHandle(self.0);
            }
        }
    }
    let manager = Service(manager);
    let mut identity = None;
    for (name, expected) in [
        ("SbieSvc", root.join("SbieSvc.exe")),
        ("SbieDrv", root.join("SbieDrv.sys")),
    ] {
        let name_w = wide(name)?;
        let service = Service(unsafe { OpenServiceW(manager.0, name_w.as_ptr(), 5) });
        if service.0.is_null() {
            return Err(error("Inspect installed Sandboxie service"));
        }
        let mut status = [0u32; 9];
        let mut needed = 0;
        if unsafe {
            QueryServiceStatusEx(service.0, 0, status.as_mut_ptr().cast(), 36, &mut needed)
        } == 0
            || status[1] != 4
        {
            return Err(format!("{name} is not confirmed running"));
        }
        let mut length = 0;
        unsafe {
            QueryServiceConfigW(service.0, null_mut(), 0, &mut length);
        }
        if length == 0 || length > 65536 {
            return Err("Service config size invalid".into());
        }
        let mut buffer = vec![
            0usize;
            (length as usize + std::mem::size_of::<usize>() - 1)
                / std::mem::size_of::<usize>()
        ];
        if unsafe {
            QueryServiceConfigW(service.0, buffer.as_mut_ptr().cast(), length, &mut length)
        } == 0
        {
            return Err(error("Read service image configuration"));
        }
        #[repr(C)]
        struct Config {
            kind: u32,
            start: u32,
            error: u32,
            path: *const u16,
            group: *const u16,
            tag: u32,
            dependencies: *const u16,
            account: *const u16,
            display: *const u16,
        }
        let config = unsafe { &*(buffer.as_ptr().cast::<Config>()) };
        let base = buffer.as_ptr() as usize;
        let limit = base + buffer.len() * std::mem::size_of::<usize>();
        let address = config.path as usize;
        if address < base || address >= limit {
            return Err("Service path pointer outside result".into());
        }
        let capacity = (limit - address) / 2;
        let path = text(unsafe { std::slice::from_raw_parts(config.path, capacity) })?;
        let path = path.trim().trim_matches('"');
        let path = path.strip_prefix("\\??\\").unwrap_or(path);
        if !same(path, &expected.to_string_lossy()) {
            return Err(format!(
                "{name} image is not the pinned installed cohort path"
            ));
        }
        if name == "SbieSvc" {
            let handle = OwnedHandle(unsafe { OpenProcess(0x1000, 0, status[7]) });
            if handle.0.is_null() {
                if std::io::Error::last_os_error().raw_os_error() != Some(5) {
                    return Err(error("Query actual SbieSvc process"));
                }
                // Protected service DACLs may deny even QUERY_LIMITED_INFORMATION.
                // Bind exact SCM PID/path/creation from OS metadata; no elevation,
                // name-only acceptance, WMI string fallback or weaker file pin.
                let (created, image) = system_process_identity(status[7])?;
                if !same(&image, &expected.to_string_lossy()) {
                    return Err("Protected SbieSvc system image differs from pinned cohort".into());
                }
                let pin = ServiceIdentity {
                    handle: None,
                    pid: status[7],
                    created,
                    image,
                };
                pin.check()?;
                identity = Some(pin);
                continue;
            }
            let mut image = vec![0u16; 32768];
            let mut count = image.len() as u32;
            if unsafe { QueryFullProcessImageNameW(handle.0, 0, image.as_mut_ptr(), &mut count) }
                == 0
                || !same(
                    &String::from_utf16(&image[..count as usize])
                        .map_err(|_| "Service image encoding")?,
                    &expected.to_string_lossy(),
                )
            {
                return Err("Actual SbieSvc image differs from the pinned cohort".into());
            }
            let mut start = [0u32; 2];
            let mut exit = [0u32; 2];
            let mut kernel = [0u32; 2];
            let mut user = [0u32; 2];
            if unsafe {
                GetProcessTimes(
                    handle.0,
                    start.as_mut_ptr(),
                    exit.as_mut_ptr(),
                    kernel.as_mut_ptr(),
                    user.as_mut_ptr(),
                )
            } == 0
            {
                return Err(error("Service creation identity"));
            }
            let pin = ServiceIdentity {
                handle: Some(handle),
                pid: status[7],
                created: u64::from(start[0]) | (u64::from(start[1]) << 32),
                image: expected.to_string_lossy().into_owned(),
            };
            pin.check()?;
            identity = Some(pin);
        }
    }
    identity.ok_or("SbieSvc process identity unavailable".into())
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(path: *const u16, reserved: Handle, flags: u32) -> Handle;
    fn FreeLibrary(module: Handle) -> i32;
    fn GetProcAddress(module: Handle, name: *const u8) -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetFileInformationByHandle(file: Handle, info: *mut u32) -> i32;
    fn GetFinalPathNameByHandleW(file: Handle, path: *mut u16, length: u32, flags: u32) -> u32;
    fn QueryDosDeviceW(device: *const u16, target: *mut u16, length: u32) -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn GetProcessTimes(
        process: Handle,
        start: *mut u32,
        exit: *mut u32,
        kernel: *mut u32,
        user: *mut u32,
    ) -> i32;
    fn QueryFullProcessImageNameW(
        process: Handle,
        flags: u32,
        path: *mut u16,
        length: *mut u32,
    ) -> i32;
    fn GetSystemTimeAsFileTime(time: *mut u32);
    fn GetCurrentProcess() -> Handle;
    fn LocalFree(memory: Handle) -> Handle;
    fn GetExitCodeProcess(handle: Handle, code: *mut u32) -> i32;
}
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, buffer: Handle, length: u32, returned: *mut u32)
        -> i32;
}
#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    fn GetTokenInformation(
        token: Handle,
        class: u32,
        buffer: Handle,
        length: u32,
        needed: *mut u32,
    ) -> i32;
    fn ConvertSidToStringSidW(sid: Handle, text: *mut *mut u16) -> i32;
    fn OpenSCManagerW(machine: *const u16, database: *const u16, access: u32) -> Handle;
    fn OpenServiceW(manager: Handle, name: *const u16, access: u32) -> Handle;
    fn QueryServiceStatusEx(
        service: Handle,
        level: u32,
        buffer: *mut u8,
        length: u32,
        needed: *mut u32,
    ) -> i32;
    fn QueryServiceConfigW(service: Handle, buffer: Handle, length: u32, needed: *mut u32) -> i32;
    fn CloseServiceHandle(handle: Handle) -> i32;
}
