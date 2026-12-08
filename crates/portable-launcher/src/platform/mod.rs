#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::*;

#[cfg(all(not(windows), test))]
pub fn process_identity(pid: u32) -> Option<(u64, bool)> {
    (pid == std::process::id()).then_some((1, true))
}
