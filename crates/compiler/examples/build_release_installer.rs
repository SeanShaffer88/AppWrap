//! Build a release installer from explicit reviewed inputs.
//!
//! This example is intentionally small: release automation supplies the manifest,
//! source root, runtime template, signing key, output path, and key id.

use std::error::Error;
use std::path::PathBuf;

use appwrap_compiler::{compile, keygen, CompileOptions, CompileResult};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let manifest = PathBuf::from(args.next().ok_or("missing manifest path")?);
    let source = PathBuf::from(args.next().ok_or("missing source root")?);
    let output = PathBuf::from(args.next().ok_or("missing output path")?);
    let runtime = PathBuf::from(args.next().ok_or("missing runtime template")?);
    let key = PathBuf::from(args.next().ok_or("missing signing key")?);
    let key_id = args.next().ok_or("missing key id")?;
    if args.next().is_some() {
        return Err("unexpected extra arguments".into());
    }

    if !key.is_file() {
        keygen(&key, false)?;
    }

    let result: CompileResult = compile(CompileOptions {
        manifest_path: manifest,
        source_root: source,
        output,
        runtime_template: runtime,
        signing_key: key,
        key_id: key_id.into_string().map_err(|_| "key id is not UTF-8")?,
        hardware_id: None,
        hardware_secret: None,
        overwrite: true,
    })?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
