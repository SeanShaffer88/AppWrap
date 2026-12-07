use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::Command;

use appwrap_core::{Error, Result};

#[derive(Debug, Clone)]
pub struct SigningToolOptions {
    pub signtool: PathBuf,
    pub certificate: PathBuf,
    pub password: String,
    pub timestamp_url: Option<String>,
    pub description: Option<String>,
}

/// Sign an installer with Microsoft Signtool. This is an explicit offline build
/// step; the compiler never downloads a certificate or contacts a timestamp
/// authority unless `timestamp_url` is supplied.
#[cfg(windows)]
pub fn sign_authenticode(installer: &Path, options: SigningToolOptions) -> Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;

    if !installer.is_file() {
        return Err(Error::Validation("installer does not exist".into()));
    }
    if !options.certificate.is_file() {
        return Err(Error::Validation(
            "signing certificate does not exist".into(),
        ));
    }
    let mut command = Command::new(&options.signtool);
    command
        .arg("sign")
        .arg("/fd")
        .arg("SHA256")
        .arg("/td")
        .arg("SHA256")
        .arg("/f")
        .arg(&options.certificate)
        .arg("/p")
        .arg(&options.password);
    if let Some(url) = &options.timestamp_url {
        validate_timestamp_url(url)?;
        command.arg("/tr").arg(url).arg("/td").arg("SHA256");
    }
    if let Some(description) = &options.description {
        command.arg("/d").arg(description);
    }
    command
        .arg(installer)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x0800_0000);
    let output = command.output().map_err(|source| Error::Io {
        path: options.signtool.clone(),
        source,
    })?;
    if !output.status.success() {
        return Err(Error::message(format!(
            "Signtool failed with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

#[cfg(windows)]
pub fn verify_authenticode(installer: &Path, signtool: &Path) -> Result<bool> {
    let output = Command::new(signtool)
        .arg("verify")
        .arg("/pa")
        .arg(installer)
        .output()
        .map_err(|source| Error::Io {
            path: signtool.to_path_buf(),
            source,
        })?;
    Ok(output.status.success())
}

#[cfg(not(windows))]
pub fn sign_authenticode(_installer: &Path, _options: SigningToolOptions) -> Result<()> {
    Err(Error::message(
        "Authenticode signing is available only on Windows",
    ))
}

#[cfg(not(windows))]
pub fn verify_authenticode(_installer: &Path, _signtool: &Path) -> Result<bool> {
    Err(Error::message(
        "Authenticode verification is available only on Windows",
    ))
}

#[cfg(windows)]
fn validate_timestamp_url(url: &str) -> Result<()> {
    let parsed =
        url::Url::parse(url).map_err(|_| Error::Validation("invalid timestamp URL".into()))?;
    if parsed.scheme() != "https" || parsed.host_str().is_none() || !parsed.username().is_empty() {
        return Err(Error::Validation(
            "timestamp URL must be HTTPS without credentials".into(),
        ));
    }
    Ok(())
}
