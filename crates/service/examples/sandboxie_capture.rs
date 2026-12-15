//! Explicit qualification entry point; reads a bounded request and never
//! substitutes host execution when the native provider refuses a request.
use appwrap_service::sandboxie_capture::{capture, SandboxieCaptureRequest};
use std::{fs::File, io::Read, path::PathBuf};
fn main() {
    let result = run();
    if let Err(error) = result {
        eprintln!("Sandboxie capture refused/incomplete: {error}");
        std::process::exit(2);
    }
}
fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let path = PathBuf::from(
        args.next()
            .ok_or("Usage: sandboxie_capture <reviewed-request.json>")?,
    );
    if args.next().is_some() {
        return Err("Exactly one reviewed request path required".into());
    }
    let mut bytes = Vec::new();
    File::open(&path)
        .map_err(|error| error.to_string())?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > 1024 * 1024 {
        return Err("Capture request exceeds 1 MiB".into());
    }
    let request: SandboxieCaptureRequest =
        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    let result = capture(&request)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&result).map_err(|error| error.to_string())?
    );
    if !result.complete {
        return Err(format!(
            "Evidence retained at {}; review diagnostics before retry",
            result.evidence_directory
        ));
    }
    Ok(())
}
