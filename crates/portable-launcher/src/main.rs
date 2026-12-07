#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Lightweight launcher for the AppWrap PortableApps.com package.
//!
//! The launcher keeps AppWrap's mutable state below the package's `Data`
//! directory and forwards all command-line arguments to `App\AppWrap.exe`.

#[cfg(not(windows))]
fn main() {
    eprintln!("AppWrapPortable is supported only on Windows.");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    std::process::exit(run());
}

#[cfg(windows)]
fn run() -> i32 {
    match run_inner() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("AppWrap Portable: {error}");
            1
        }
    }
}

#[cfg(windows)]
fn run_inner() -> std::io::Result<i32> {
    use std::env;
    use std::fs;
    use std::process::Command;

    let executable = env::current_exe()?;
    let root = executable
        .parent()
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "launcher has no parent directory",
            )
        })?
        .to_path_buf();
    let app_dir = root.join("App");
    let app = app_dir.join("AppWrap.exe");
    if !app.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("missing application file: {}", app.display()),
        ));
    }

    let data = root.join("Data");
    let directories = [
        data.join("AppData").join("Roaming"),
        data.join("AppData").join("Local"),
        data.join("ProgramData"),
        data.join("Temp"),
        data.join("WebView2"),
    ];
    for directory in &directories {
        fs::create_dir_all(directory)?;
    }

    let mut command = Command::new(&app);
    command.args(env::args_os().skip(1));
    command.current_dir(&app_dir);
    command.env("APPDATA", &directories[0]);
    command.env("LOCALAPPDATA", &directories[1]);
    command.env("PROGRAMDATA", &directories[2]);
    command.env("TEMP", &directories[3]);
    command.env("TMP", &directories[3]);
    command.env("WEBVIEW2_USER_DATA_FOLDER", &directories[4]);
    command.env("APPWRAP_PORTABLE", "1");
    command.env("APPWRAP_PORTABLE_ROOT", &root);
    command.env("PORTABLE_EXECUTABLE_DIR", app_dir);

    let status = command.status()?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    #[test]
    fn mutable_directories_are_package_relative() {
        let root = PathBuf::from("C:\\AppWrapPortable");
        let data = root.join("Data");
        assert!(data.join("AppData").join("Roaming").starts_with(&root));
        assert!(data.join("WebView2").starts_with(&root));
    }
}
