//! Minimal Windows fixture for the portable launcher's descendant-cleanup test.
//!
//! The parent starts one sleeping child, records its PID, and exits. The
//! portable launcher must terminate the child through its kill-on-close job.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

fn main() {
    let mut arguments = env::args_os().skip(1);
    let mode = arguments.next().unwrap_or_default();
    match mode.to_string_lossy().as_ref() {
        "--parent" => {
            let pid_file = PathBuf::from(
                arguments
                    .next()
                    .expect("usage: portable-job-fixture --parent <pid-file>"),
            );
            let executable = env::current_exe().expect("cannot locate job fixture");
            let child = Command::new(executable)
                .arg("--child")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("cannot start job fixture child");
            fs::write(pid_file, child.id().to_string()).expect("cannot write child PID");
        }
        "--child" => {
            if let Some(temporary) = env::var_os("TEMP") {
                let _ = fs::write(PathBuf::from(temporary).join("child.tmp"), b"temporary");
            }
            thread::sleep(Duration::from_secs(60));
        }
        _ => panic!("usage: portable-job-fixture --parent <pid-file> | --child"),
    }
}
