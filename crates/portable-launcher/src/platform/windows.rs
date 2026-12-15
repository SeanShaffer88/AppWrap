//! Windows process/session primitives used by the portable launcher.
//!
//! A kill-on-close job owns the application and every child it starts. The app
//! is created suspended, assigned to the job, and only then resumed, closing the
//! race where a WebView2 child could escape cleanup. If the launcher crashes,
//! Windows closes the job handle and terminates the remaining process tree.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows_sys::Win32::System::Console::GetStdHandle;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, CreateProcessW, GetExitCodeProcess, GetProcessTimes, OpenProcess, ReleaseMutex,
    ResumeThread, TerminateProcess, WaitForSingleObject, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOW,
};

const CREATE_SUSPENDED: u32 = 0x0000_0004;
const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
const STD_INPUT_HANDLE: u32 = u32::MAX - 9; // (DWORD)-10
const STD_OUTPUT_HANDLE: u32 = u32::MAX - 10; // (DWORD)-11
const STD_ERROR_HANDLE: u32 = u32::MAX - 11; // (DWORD)-12
const SYNCHRONIZE: u32 = 0x0010_0000;
const WAIT_TIMEOUT: u32 = 258;

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(std::iter::once(0)).collect()
}

fn wide_name(value: &str) -> Vec<u16> {
    wide(OsStr::new(value))
}

fn last_error(context: &str) -> io::Error {
    let source = io::Error::last_os_error();
    io::Error::new(source.kind(), format!("{context}: {source}"))
}

pub struct SpawnOptions {
    pub application: PathBuf,
    pub arguments: Vec<std::ffi::OsString>,
    pub current_directory: PathBuf,
    pub environment: BTreeMap<String, std::ffi::OsString>,
}

pub struct ProcessJob {
    handle: HANDLE,
}

impl ProcessJob {
    pub fn new() -> io::Result<Self> {
        unsafe {
            let handle = CreateJobObjectW(ptr::null(), ptr::null());
            if handle.is_null() {
                return Err(last_error("cannot create portable process job"));
            }
            let job = Self { handle };
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let result = SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            );
            if result == 0 {
                return Err(last_error("cannot configure portable process cleanup"));
            }
            Ok(job)
        }
    }

    pub fn spawn(&self, options: &SpawnOptions) -> io::Result<PortableChild> {
        let application = wide(options.application.as_os_str());
        let current_directory = wide(options.current_directory.as_os_str());
        let mut command_line = command_line(&options.application, &options.arguments)?;
        let mut environment = environment_block(&options.environment)?;
        let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        unsafe {
            startup.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
            startup.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
            startup.hStdError = GetStdHandle(STD_ERROR_HANDLE);
        }
        let valid_handles = [startup.hStdInput, startup.hStdOutput, startup.hStdError]
            .iter()
            .all(|handle| !handle.is_null() && *handle != -1isize as HANDLE);
        if valid_handles {
            startup.dwFlags = STARTF_USESTDHANDLES;
        }
        let mut information: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let created = unsafe {
            CreateProcessW(
                application.as_ptr(),
                command_line.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                i32::from(valid_handles),
                CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
                environment.as_mut_ptr().cast(),
                current_directory.as_ptr(),
                &startup,
                &mut information,
            )
        };
        if created == 0 {
            return Err(last_error("cannot start portable AppWrap process"));
        }
        if unsafe { AssignProcessToJobObject(self.handle, information.hProcess) } == 0 {
            unsafe {
                TerminateProcess(information.hProcess, 1);
                CloseHandle(information.hThread);
                CloseHandle(information.hProcess);
            }
            return Err(last_error(
                "cannot isolate the portable process tree for cleanup",
            ));
        }
        if unsafe { ResumeThread(information.hThread) } == u32::MAX {
            unsafe {
                TerminateJobObject(self.handle, 1);
                CloseHandle(information.hThread);
                CloseHandle(information.hProcess);
            }
            return Err(last_error("cannot resume portable AppWrap process"));
        }
        unsafe {
            CloseHandle(information.hThread);
        }
        Ok(PortableChild {
            handle: information.hProcess,
        })
    }

    pub fn terminate_descendants(&self) -> io::Result<()> {
        unsafe {
            if TerminateJobObject(self.handle, 0) == 0 {
                return Err(last_error("cannot stop remaining portable child processes"));
            }
        }
        Ok(())
    }
}

impl Drop for ProcessJob {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle);
        }
    }
}

pub struct PortableChild {
    handle: HANDLE,
}

impl PortableChild {
    pub fn wait(&mut self) -> io::Result<u32> {
        unsafe {
            let result = WaitForSingleObject(self.handle, u32::MAX);
            if result != 0 {
                return Err(last_error("cannot wait for portable AppWrap process"));
            }
            let mut code = 1u32;
            if GetExitCodeProcess(self.handle, &mut code) == 0 {
                return Err(last_error("cannot read portable AppWrap exit code"));
            }
            Ok(code)
        }
    }
}

impl Drop for PortableChild {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle);
        }
    }
}

pub struct SessionMutex {
    handle: HANDLE,
}

impl SessionMutex {
    pub fn acquire(name: &str) -> io::Result<Self> {
        let name = wide_name(&format!("Local\\{name}"));
        unsafe {
            let handle = CreateMutexW(ptr::null(), 0, name.as_ptr());
            if handle.is_null() {
                return Err(last_error("cannot create portable session mutex"));
            }
            let result = WaitForSingleObject(handle, 10_000);
            if result != 0 && result != 0x80 {
                CloseHandle(handle);
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "another portable launcher is updating session state",
                ));
            }
            Ok(Self { handle })
        }
    }
}

impl Drop for SessionMutex {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.handle);
            CloseHandle(self.handle);
        }
    }
}

fn filetime_value(value: FILETIME) -> u64 {
    ((value.dwHighDateTime as u64) << 32) | value.dwLowDateTime as u64
}

pub fn process_identity(pid: u32) -> Option<(u64, bool)> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut creation: FILETIME = std::mem::zeroed();
        let mut exit: FILETIME = std::mem::zeroed();
        let mut kernel: FILETIME = std::mem::zeroed();
        let mut user: FILETIME = std::mem::zeroed();
        if GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) == 0 {
            CloseHandle(handle);
            return None;
        }
        let running = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
        CloseHandle(handle);
        Some((filetime_value(creation), running))
    }
}

fn command_line(application: &Path, arguments: &[std::ffi::OsString]) -> io::Result<Vec<u16>> {
    let mut output = Vec::new();
    push_argument(&mut output, application.as_os_str())?;
    for argument in arguments {
        output.push(b' ' as u16);
        push_argument(&mut output, argument.as_os_str())?;
    }
    output.push(0);
    Ok(output)
}

fn push_argument(output: &mut Vec<u16>, argument: &OsStr) -> io::Result<()> {
    let characters = argument.encode_wide().collect::<Vec<_>>();
    if characters.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "portable arguments cannot contain NUL",
        ));
    }
    let quoted = characters
        .iter()
        .any(|value| matches!(*value, 0x20 | 0x09 | 0x22))
        || characters.is_empty();
    if quoted {
        output.push(b'"' as u16);
    }
    let mut backslashes = 0usize;
    for character in characters {
        if character == b'\\' as u16 {
            backslashes += 1;
            continue;
        }
        if character == b'"' as u16 {
            output.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2 + 1));
            output.push(b'"' as u16);
        } else {
            output.extend(std::iter::repeat_n(b'\\' as u16, backslashes));
            output.push(character);
        }
        backslashes = 0;
    }
    output.extend(std::iter::repeat_n(
        b'\\' as u16,
        backslashes * if quoted { 2 } else { 1 },
    ));
    if quoted {
        output.push(b'"' as u16);
    }
    Ok(())
}

fn environment_block(overrides: &BTreeMap<String, std::ffi::OsString>) -> io::Result<Vec<u16>> {
    let mut values = BTreeMap::<String, (std::ffi::OsString, std::ffi::OsString)>::new();
    for (name, value) in std::env::vars_os() {
        let name = name.to_string_lossy().to_uppercase();
        values.insert(name.clone(), (name.into(), value));
    }
    for (name, value) in overrides {
        values.insert(name.to_uppercase(), (name.as_str().into(), value.clone()));
    }
    let mut block = Vec::new();
    for (name, value) in values.into_values() {
        block.extend(name.encode_wide());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_process_identity_is_live() {
        let (created, running) = process_identity(std::process::id()).unwrap();
        assert!(created > 0);
        assert!(running);
    }

    #[test]
    fn windows_argument_quoting_preserves_spaces_quotes_and_trailing_slashes() {
        let mut line = Vec::new();
        push_argument(&mut line, OsStr::new("C:\\Program Files\\AppWrap\\")).unwrap();
        assert_eq!(
            String::from_utf16(&line).unwrap(),
            "\"C:\\Program Files\\AppWrap\\\\\""
        );
        line.clear();
        push_argument(&mut line, OsStr::new("say \"hello\"")).unwrap();
        assert_eq!(String::from_utf16(&line).unwrap(), "\"say \\\"hello\\\"\"");
    }
}
