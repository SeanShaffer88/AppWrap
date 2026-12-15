//! Compiler-only process ownership. Suspended creation prevents child escape
//! before job assignment; cancellation never targets unrelated processes.
use super::*;
use std::ffi::c_void;
use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
use std::ptr::{null, null_mut};
type Handle = *mut c_void;
#[repr(C)]
struct Startup {
    size: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    columns: u32,
    rows: u32,
    fill: u32,
    flags: u32,
    show: u16,
    reserved_size: u16,
    reserved_bytes: *mut u8,
    input: Handle,
    output: Handle,
    error: Handle,
}
#[repr(C)]
struct Process {
    process: Handle,
    thread: Handle,
    pid: u32,
    tid: u32,
}
#[repr(C)]
struct BasicLimit {
    process_time: i64,
    job_time: i64,
    flags: u32,
    min_working: usize,
    max_working: usize,
    active: u32,
    affinity: usize,
    priority: u32,
    scheduling: u32,
}
#[repr(C)]
struct ExtendedLimit {
    basic: BasicLimit,
    io: [u64; 6],
    process_memory: usize,
    job_memory: usize,
    peak_process: usize,
    peak_job: usize,
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> Handle;
    fn SetInformationJobObject(job: Handle, class: u32, info: *const c_void, size: u32) -> i32;
    fn QueryInformationJobObject(
        job: Handle,
        class: u32,
        info: *mut c_void,
        size: u32,
        returned: *mut u32,
    ) -> i32;
    fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
    fn TerminateJobObject(job: Handle, code: u32) -> i32;
    fn TerminateProcess(process: Handle, code: u32) -> i32;
    fn ResumeThread(thread: Handle) -> u32;
    fn CreateProcessW(
        application: *const u16,
        command: *mut u16,
        process_attributes: *const c_void,
        thread_attributes: *const c_void,
        inherit: i32,
        flags: u32,
        environment: *const c_void,
        cwd: *const u16,
        startup: *const Startup,
        process: *mut Process,
    ) -> i32;
    fn SetHandleInformation(handle: Handle, mask: u32, flags: u32) -> i32;
    fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
    fn GetExitCodeProcess(process: Handle, code: *mut u32) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
}
struct Owned(Handle);
impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}
fn wide(value: &std::ffi::OsStr) -> Result<Vec<u16>> {
    let mut value = value.encode_wide().collect::<Vec<_>>();
    if value.contains(&0) {
        return Err(invalid("NUL in compiler process input"));
    }
    value.push(0);
    Ok(value)
}
fn quoted(value: &str) -> String {
    let mut result = String::from("\"");
    let mut slashes = 0;
    for character in value.chars() {
        if character == '\\' {
            slashes += 1;
        } else {
            if character == '"' {
                result.push_str(&"\\".repeat(slashes * 2 + 1));
            } else {
                result.push_str(&"\\".repeat(slashes));
            }
            result.push(character);
            slashes = 0;
        }
    }
    result.push_str(&"\\".repeat(slashes * 2));
    result.push('"');
    result
}
pub(super) fn run(
    executable: &Path,
    args: &[String],
    cwd: &Path,
    log: &Path,
    timeout: u64,
) -> Result<()> {
    checked(executable, false)?;
    checked(cwd, true)?;
    let output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(log)
        .map_err(|error| io(log, error))?;
    let job = Owned(unsafe { CreateJobObjectW(null(), null()) });
    if job.0.is_null() {
        return Err(io(executable, std::io::Error::last_os_error()));
    }
    let mut limits: ExtendedLimit = unsafe { std::mem::zeroed() };
    limits.basic.flags = 0x2000;
    if unsafe {
        SetInformationJobObject(
            job.0,
            9,
            &limits as *const _ as *const c_void,
            std::mem::size_of::<ExtendedLimit>() as u32,
        )
    } == 0
    {
        return Err(io(executable, std::io::Error::last_os_error()));
    }
    if unsafe { SetHandleInformation(output.as_raw_handle(), 1, 1) } == 0 {
        return Err(io(log, std::io::Error::last_os_error()));
    }
    let application = wide(executable.as_os_str())?;
    let directory = wide(cwd.as_os_str())?;
    let command = std::iter::once(executable.to_string_lossy().into_owned())
        .chain(args.iter().cloned())
        .map(|value| quoted(&value))
        .collect::<Vec<_>>()
        .join(" ");
    let mut command = wide(std::ffi::OsStr::new(&command))?;
    if command.len() > 32760 {
        return Err(invalid(
            "Compiler command exceeds Windows command-line limit",
        ));
    }
    let mut environment = std::env::vars_os()
        .filter(|(key, _)| {
            !key.to_string_lossy().eq_ignore_ascii_case("NSISDIR")
                && !key.to_string_lossy().eq_ignore_ascii_case("NSIS_CONFIG")
        })
        .collect::<Vec<_>>();
    environment.sort_by_key(|(key, _)| key.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (key, value) in environment {
        block.extend(key.encode_wide());
        block.push('=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    let mut startup: Startup = unsafe { std::mem::zeroed() };
    startup.size = std::mem::size_of::<Startup>() as u32;
    startup.flags = 0x100;
    startup.output = output.as_raw_handle();
    startup.error = output.as_raw_handle();
    let mut information: Process = unsafe { std::mem::zeroed() };
    let created = unsafe {
        CreateProcessW(
            application.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            1,
            0x08000404,
            block.as_ptr() as *const c_void,
            directory.as_ptr(),
            &startup,
            &mut information,
        )
    };
    unsafe {
        SetHandleInformation(output.as_raw_handle(), 1, 0);
    }
    if created == 0 {
        return Err(io(executable, std::io::Error::last_os_error()));
    }
    let process = Owned(information.process);
    let thread = Owned(information.thread);
    if unsafe { AssignProcessToJobObject(job.0, process.0) } == 0 {
        // Exact process created above has NEVER resumed; no user work is killed.
        unsafe {
            TerminateProcess(process.0, 125);
            WaitForSingleObject(process.0, 5000);
        }
        return Err(invalid(
            "Cannot assign suspended compiler to its private process job.",
        ));
    }
    if unsafe { ResumeThread(thread.0) } == u32::MAX {
        return Err(invalid("Cannot resume compiler; private job closed."));
    }
    let started = Instant::now();
    loop {
        let wait = unsafe { WaitForSingleObject(process.0, 25) };
        if wait == u32::MAX {
            return Err(io(executable, std::io::Error::last_os_error()));
        }
        let mut accounting = [0u64; 6];
        if unsafe {
            QueryInformationJobObject(
                job.0,
                1,
                accounting.as_mut_ptr() as *mut c_void,
                48,
                null_mut(),
            )
        } == 0
        {
            return Err(invalid(
                "Cannot establish compiler process-tree completion.",
            ));
        }
        let active = (accounting[5] & 0xffff_ffff) as u32;
        if wait == 0 && active == 0 {
            let mut code = 0;
            if unsafe { GetExitCodeProcess(process.0, &mut code) } == 0 || code != 0 {
                return Err(invalid(format!(
                    "Compiler failed (exit {code}); {}",
                    log.display()
                )));
            }
            output.sync_all().map_err(|error| io(log, error))?;
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(timeout)
            || output.metadata().map_err(|error| io(log, error))?.len() > 16 * 1024 * 1024
        {
            let stopped = unsafe { TerminateJobObject(job.0, 124) };
            let waited = unsafe { WaitForSingleObject(process.0, 5000) };
            return Err(invalid(format!("Compiler timeout/log limit; private-job termination requested={stopped}, root wait={waited}. Sources/logs retained: {}",log.display())));
        }
    }
}
