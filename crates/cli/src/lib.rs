#![cfg(windows)]

//! Dependency-free command-line parser and dispatcher for AppWrap.
//!
//! The CLI and Tauri GUI call the same compiler and runtime libraries. Output is
//! deterministic JSON when `--json` is supplied and human-readable otherwise.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

mod mcp;

use appwrap_compiler::{compile, keygen, sign_authenticode, SigningToolOptions};
use appwrap_core::archive::read_overlay;
use appwrap_core::crypto::parse_public_key;
use appwrap_core::delta::{apply_delta, create_delta};
use appwrap_core::logging::{redact_diagnostic, RunLog};
use appwrap_core::manifest::{InstallScope, ManifestFormat, PackageManifest};
use appwrap_core::recommend::{load_feedback, recommend};
use appwrap_core::telemetry::TelemetryStore;
use appwrap_core::{Error, EvaluationContext, Result, Version};
use appwrap_runtime::installer::{
    apply_update, check_update, install, list_rollback_versions, load_installer, rollback_to,
    run_finish_action, uninstall,
};
use appwrap_runtime::model::{EventSink, InstallEvent, InstallRequest, NullSink};
use serde::Serialize;

const HELP: &str = r#"AppWrap — offline Windows installer compiler

Usage:
  appwrap --cli <command> [options]

Commands:
  keygen <private-key> [--overwrite]
  validate <package.toml|package.json> [--json]
  analyze <package.toml|package.json> --root <folder> --output <Setup.exe>
          [--runtime <AppWrap.exe>] [--signing-key <private-key>] [--key-id <id>]
          [--hardware-id <id>] [--overwrite] [--json]
  scan <folder> [--json]
  environment [--json]
  compile <package.toml|package.json> --root <folder> --output <Setup.exe>
          --signing-key <private-key> [--runtime <AppWrap.exe>] [--key-id <id>]
          [--hardware-id <id>] [--hardware-secret-env <variable>] [--overwrite]
  inspect <installer.exe> [--json]
  verify <installer.exe> [--trusted-key <hex>] [--json]
  preview <installer.exe> [--dir <folder>] [--scope user|machine] [--component <id>] [--json]
  sandbox <installer.exe> [--dir <folder>] [--scope user|machine] [--component <id>] [--json]
          (alias of preview; simulated install, host is never changed)
  install <installer.exe> [--silent|--quiet|--silent-update] [--dir <folder>]
          [--scope user|machine] [--component <id>] [--shortcut <name>=on|off]
          [--resume] [--simulate|--dry-run] [--launch|--no-launch] [--verbose]
          [--log <file>] [--trusted-key <hex>] [--allow-untrusted]
          [--accept-license]
          [--dry-run] (alias: --simulate)
          [--approve-action <id>] [--approve-plugin <id>] [-- <app arguments>]
  uninstall --app-id <id> [--scope user|machine] [--silent] [--dry-run]
  check-update <installer.exe> [--json]
  update <installer.exe> [--silent] [--dry-run]
  self-update <installer.exe> [--silent] [--dry-run]
  rollback list <installer.exe> [--json]
  rollback to <installer.exe> <version> [--dry-run]
  migrate <installer.exe> [--json] [--trusted-key <hex>] [--allow-untrusted]
          Read-only: verifies the package and probes the machine for a
          verified same-app CrimsonInstall installation; prints whether
          an install through this package would adopt it in place.
          Changes nothing.
  import <project.iss> [--from inno] [--root <folder>] [--output <manifest.toml>]
          [--report <report.json>] [--json]
          Read-only Migration Assistant for an existing installer project.
          Converts identity, destination, file, shortcut, component and task
          settings into an AppWrap manifest. Never executes project code.
          Exit codes: 0 ready, 6 manual work required, 7 blocked.
  delta create <base> <target> <patch.awdelta>
  delta apply <base> <patch.awdelta> <output>
  sign <installer.exe> --signtool <signtool.exe> --certificate <cert.pfx>
       [--password-env <variable>] [--timestamp-url <https-url>]
  recommend <package.toml|package.json> [--json]
  plugins <installer.exe> [--json]
  receipt verify <receipt.json> [--json]
  receipt save <output.exe> <receipt.json> [--json]
  template list [--json]
  template export <package.toml|package.json> <template.json> [--name <name>] [--template-version <version>]
  template import <template.json> <output.toml|output.json> [--overwrite]
  open-output <installer.exe>
  log path [--json]
  log tail [--lines <count>] [--json]
  telemetry <status|enable|disable|clear> [--directory <folder>]
  finish <installer.exe> <index> [--allow-untrusted] [-- <arguments>]

Global:
  --json          Structured output and structured errors
  --verbose       Verbose local logging
  --log <file>    Append redacted timestamped JSONL to this file
  --version       Print version
  --help          Print this help
"#;

#[derive(Debug, Default)]
struct Parsed {
    command: String,
    positionals: Vec<String>,
    options: BTreeMap<String, String>,
    repeated: BTreeMap<String, Vec<String>>,
    flags: BTreeSet<String>,
    passthrough: Vec<String>,
}

pub fn help() -> &'static str {
    HELP
}

pub fn run(arguments: &[String]) -> i32 {
    if arguments.iter().any(|argument| argument == "--mcp") {
        return mcp::run();
    }
    match run_inner(arguments) {
        Ok(code) => code,
        Err(error) if error.is_elevation_required() => {
            // Headless clients receive an actionable structured error. Never
            // launch an elevation prompt or a hidden second process in a loop.
            if std::env::var_os("APPWRAP_HEADLESS").is_some() {
                report_error(arguments, &error, 5);
                return 5;
            }
            #[cfg(windows)]
            {
                let args = arguments.to_vec();
                match appwrap_runtime::platform::relaunch_elevated(&args) {
                    Ok(()) => 0,
                    Err(elevation_error) => {
                        report_error(arguments, &elevation_error, 5);
                        5
                    }
                }
            }
            #[cfg(not(windows))]
            {
                report_error(arguments, &error, 5);
                5
            }
        }
        Err(error) => {
            report_error(arguments, &error, 1);
            1
        }
    }
}

fn report_error(arguments: &[String], error: &Error, exit_code: i32) {
    let message = redact_diagnostic(&error.to_string());
    if arguments.iter().any(|argument| argument == "--json") {
        let value = serde_json::json!({
            "error": {
                "code": error.code(),
                "message": message,
                "exitCode": exit_code,
            }
        });
        eprintln!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_else(|_| message.clone())
        );
    } else {
        eprintln!("error: {message}");
    }
}

fn run_inner(arguments: &[String]) -> Result<i32> {
    let parsed = parse(arguments)?;
    if parsed.flags.contains("version") {
        println!("AppWrap {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    if parsed.command.is_empty() || parsed.flags.contains("help") {
        print!("{}", help());
        return Ok(0);
    }
    let logger = Logger::new(
        parsed.options.get("log").map(PathBuf::from),
        parsed.flags.contains("verbose"),
    )?;
    let _ = logger.write(
        "info",
        &format!(
            "AppWrap {} CLI started: {} {}",
            env!("CARGO_PKG_VERSION"),
            parsed.command,
            parsed.positionals.join(" ")
        ),
    );
    let result = dispatch(&parsed, &logger);
    match &result {
        Ok(code) => {
            let _ = logger.write(
                "info",
                &format!("CLI completed: {} (exit {code})", parsed.command),
            );
        }
        Err(error) => {
            let _ = logger.write("error", &error.to_string());
        }
    }
    result
}

fn dispatch(parsed: &Parsed, logger: &Logger) -> Result<i32> {
    match parsed.command.as_str() {
        "keygen" => {
            let path = positional(parsed, 0)?;
            let public_key = keygen(Path::new(path), parsed.flags.contains("overwrite"))?;
            print_output(
                parsed,
                &serde_json::json!({ "private_key": path, "public_key": public_key }),
                &format!("Public key: {public_key}\nPrivate key: {path}\n"),
            );
        }
        "validate" => {
            let path = positional(parsed, 0)?;
            let manifest = load_manifest(path)?;
            print_output(
                parsed,
                &serde_json::json!({ "valid": true, "id": manifest.package.id, "version": manifest.package.version, "files": manifest.files.len(), "components": manifest.components.len() }),
                "Package manifest is valid.\n",
            );
        }
        "analyze" => {
            let path = positional(parsed, 0)?;
            let manifest_text = fs::read_to_string(path).map_err(|source| Error::Io {
                path: PathBuf::from(path),
                source,
            })?;
            let request = appwrap_service::StudioAnalysisRequest {
                manifest_text,
                format: format_label(ManifestFormat::from_path(path)).into(),
                source_root: required(parsed, "root")?.into(),
                output: required(parsed, "output")?.into(),
                runtime_template: parsed.options.get("runtime").cloned().unwrap_or_default(),
                signing_key: parsed
                    .options
                    .get("signing-key")
                    .cloned()
                    .unwrap_or_default(),
                hardware_id: parsed.options.get("hardware-id").cloned(),
                overwrite: parsed.flags.contains("overwrite"),
            };
            let result = appwrap_service::analyze_package(request)?;
            print_output(parsed, &result, &format_analysis(&result));
        }
        "scan" => {
            let result = appwrap_service::scan_source_folder(positional(parsed, 0)?.into())?;
            print_output(
                parsed,
                &result,
                &format!(
                    "Scanned {}: {} files, {} bytes.\n",
                    result["root"].as_str().unwrap_or_default(),
                    result["files"].as_array().map(Vec::len).unwrap_or(0),
                    result["totalBytes"].as_u64().unwrap_or(0)
                ),
            );
        }
        "environment" => {
            let result = appwrap_service::studio_environment();
            print_output(parsed, &result, &format_environment(&result));
        }
        "compile" => {
            let result = compile(appwrap_compiler::CompileOptions {
                manifest_path: PathBuf::from(positional(parsed, 0)?),
                source_root: PathBuf::from(required(parsed, "root")?),
                output: PathBuf::from(required(parsed, "output")?),
                runtime_template: parsed
                    .options
                    .get("runtime")
                    .map(PathBuf::from)
                    .or_else(|| std::env::current_exe().ok())
                    .ok_or_else(|| {
                        Error::message(
                            "--runtime is required when the executable path is unavailable",
                        )
                    })?,
                signing_key: PathBuf::from(required(parsed, "signing-key")?),
                key_id: parsed
                    .options
                    .get("key-id")
                    .cloned()
                    .unwrap_or_else(|| "release".into()),
                hardware_id: parsed.options.get("hardware-id").cloned(),
                hardware_secret: parsed
                    .options
                    .get("hardware-secret-env")
                    .and_then(|name| std::env::var(name).ok()),
                overwrite: parsed.flags.contains("overwrite"),
            })?;
            print_output(
                parsed,
                &result,
                &format!(
                    "Built {} ({} bytes, SHA-256 {})\n",
                    result.output.display(),
                    result.bytes,
                    result.sha256
                ),
            );
        }
        "inspect" | "verify" => {
            let path = positional(parsed, 0)?;
            let keys = trusted_keys(parsed)?;
            let loaded = load_installer(path, &keys)?;
            let overlay = read_overlay(path)?;
            let trusted = overlay.verify_signature(&keys)?;
            if parsed.command == "verify"
                && loaded.manifest.security.require_payload_signature
                && !trusted
            {
                return Err(Error::Validation(
                    "payload signer is not in the trusted key set".into(),
                ));
            }
            let output = serde_json::json!({
                "id": loaded.manifest.package.id,
                "name": loaded.manifest.package.name,
                "version": loaded.manifest.package.version,
                "publisher": loaded.manifest.package.publisher,
                "trusted": trusted,
                "key_id": loaded.key_id,
                "public_key": loaded.public_key,
                "files": loaded.manifest.files.len(),
                "components": loaded.manifest.components.len(),
                "encrypted": loaded.manifest.security.hardware_binding.is_some(),
            });
            print_output(
                parsed,
                &output,
                &format!(
                    "{} {} — signer {} ({})\n",
                    loaded.manifest.package.name,
                    loaded.manifest.package.version,
                    loaded.key_id,
                    if trusted { "trusted" } else { "not pinned" }
                ),
            );
        }
        "preview" | "sandbox" => {
            let path = positional(parsed, 0)?;
            let scope = parse_scope(parsed.options.get("scope").map(String::as_str))?;
            let mut request = install_request(parsed, path)?;
            request.scope = Some(scope);
            request.simulate = true;
            request.silent = false;
            request.quiet = false;
            if let Some(directory) = parsed.options.get("dir") {
                request.install_root = Some(PathBuf::from(directory));
            }
            let summary = install(request, &NullSink)?;
            print_output(parsed, &summary, &format_preview(&summary));
        }
        "install" => {
            let path = positional(parsed, 0)?;
            let request = install_request(parsed, path)?;
            let _ = logger.write(
                "info",
                &format!("Installing {} in {:?} mode", path, request.scope),
            );
            let summary = install(request, logger)?;
            print_output(
                parsed,
                &summary,
                &format!(
                    "Installed {} {} to {}\n",
                    summary.name,
                    summary.version,
                    summary.install_root.display()
                ),
            );
        }
        "uninstall" => {
            let app_id = required(parsed, "app-id")?;
            let scope = parse_scope(parsed.options.get("scope").map(String::as_str))?;
            let dry_run = parsed.flags.contains("dry-run");
            let summary = uninstall(
                app_id,
                scope,
                parsed.flags.contains("silent"),
                dry_run,
                logger,
            )?;
            print_output(
                parsed,
                &summary,
                &if summary.is_dry_run {
                    format!(
                        "[dry-run] Would uninstall {} {} from {} — no changes were made\n",
                        summary.app_id,
                        summary.version,
                        summary.install_root.display()
                    )
                } else {
                    format!(
                        "Uninstalled {} {} from {}\n",
                        summary.app_id,
                        summary.version,
                        summary.install_root.display()
                    )
                },
            );
        }
        "check-update" => {
            let keys = trusted_keys(parsed)?;
            let loaded = load_installer(positional(parsed, 0)?, &keys)?;
            let result = check_update(&loaded, &keys, logger)?;
            print_output(parsed, &result, &format_update_check(&result));
        }
        "update" | "self-update" => {
            let keys = trusted_keys(parsed)?;
            let loaded = load_installer(positional(parsed, 0)?, &keys)?;
            let dry_run = parsed.flags.contains("dry-run");
            let result = apply_update(&loaded, &keys, dry_run, logger)?;
            print_output(
                parsed,
                &result,
                &format!("Updated to {} {}\n", result.name, result.version),
            );
        }
        "rollback" => {
            let action = positional(parsed, 0)?;
            let loaded = load_installer(positional(parsed, 1)?, &trusted_keys(parsed)?)?;
            let scope = loaded.manifest.install.default_scope;
            match action {
                "list" => {
                    let versions = list_rollback_versions(
                        &loaded.manifest.package.id,
                        scope,
                        &loaded.manifest.package.version,
                    )?;
                    print_output(
                        parsed,
                        &versions,
                        &format!(
                            "Available rollback versions: {}\n",
                            versions
                                .iter()
                                .map(ToString::to_string)
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    );
                }
                "to" => {
                    let version = Version::parse(positional(parsed, 2)?)?;
                    rollback_to(
                        &loaded.manifest.package.id,
                        scope,
                        &loaded.manifest.package.version,
                        &version,
                        parsed.flags.contains("dry-run"),
                        logger,
                    )?;
                    print_output(
                        parsed,
                        &serde_json::json!({ "rolled_back": version }),
                        &format!("Rolled back to {version}\n"),
                    );
                }
                _ => return Err(Error::message("rollback requires 'list' or 'to'")),
            }
        }
        "migrate" => {
            // Read-only preview: verifies the package (it is loaded like any
            // other install) and probes the machine for a verified same-app
            // CrimsonInstall installation. Changes nothing on disk or in
            // the registry; a live install through this same package adopts
            // automatically when the verification passes.
            let installer_path = positional(parsed, 0)?;
            let loaded = load_installer(installer_path, &trusted_keys(parsed)?)?;
            let declaration = loaded
                .manifest
                .migration
                .crimson_install
                .clone()
                .ok_or_else(|| {
                    Error::Validation(
                        "this package does not declare [migration.crimson_install]".into(),
                    )
                })?;
            let executor =
                appwrap_runtime::sink::from_mode(appwrap_runtime::sink::ExecutionMode::Live);
            match appwrap_runtime::migration::probe_crimson_install(executor.as_ref(), &declaration)
            {
                appwrap_runtime::migration::CrimsonInstallProbe::NotFound => {
                    print_output(
                        parsed,
                        &serde_json::json!({ "outcome": "not_found", "adoptable": false }),
                        &format!(
                            "No CrimsonInstall installation of '{}' was found; a fresh install would proceed.\n",
                            declaration.program_name
                        ),
                    );
                }
                appwrap_runtime::migration::CrimsonInstallProbe::Present(candidate) => {
                    let preview = candidate.preview();
                    print_output(
                        parsed,
                        &serde_json::json!({
                            "outcome": "adoptable",
                            "adoptable": true,
                            "preview": preview,
                        }),
                        &format!(
                            "Verified CrimsonInstall installation of {} found at {}; it would be adopted in place (data, scope, and shortcuts kept).\n",
                            declaration.program_name,
                            candidate.install_dir.display()
                        ),
                    );
                }
                appwrap_runtime::migration::CrimsonInstallProbe::Rejected { reasons } => {
                    print_output(
                        parsed,
                        &serde_json::json!({
                            "outcome": "rejected",
                            "adoptable": false,
                            "reasons": reasons,
                        }),
                        &format!(
                            "A CrimsonInstall installation of '{}' was found but failed verification; it would NOT be adopted or overwritten:\n- {}\n",
                            declaration.program_name,
                            reasons.join("\n- ")
                        ),
                    );
                }
            }
        }
        "delta" => {
            let action = positional(parsed, 0)?;
            match action {
                "create" => {
                    let stats = create_delta(
                        positional(parsed, 1)?,
                        positional(parsed, 2)?,
                        positional(parsed, 3)?,
                    )?;
                    print_output(
                        parsed,
                        &stats,
                        &format!(
                            "Delta: {} copied bytes, {} literal bytes, {} operations\n",
                            stats.copy_bytes, stats.literal_bytes, stats.operations
                        ),
                    );
                }
                "apply" => {
                    let stats = apply_delta(
                        positional(parsed, 1)?,
                        positional(parsed, 2)?,
                        positional(parsed, 3)?,
                    )?;
                    print_output(
                        parsed,
                        &stats,
                        &format!("Applied delta: {} bytes\n", stats.target_bytes),
                    );
                }
                _ => return Err(Error::message("delta requires 'create' or 'apply'")),
            }
        }
        "sign" => {
            let password_variable = parsed
                .options
                .get("password-env")
                .map(String::as_str)
                .unwrap_or("APPWRAP_SIGNING_PASSWORD");
            let password = std::env::var(password_variable).map_err(|_| {
                Error::message(format!(
                    "signing password environment variable '{password_variable}' is not set"
                ))
            })?;
            sign_authenticode(
                Path::new(positional(parsed, 0)?),
                SigningToolOptions {
                    signtool: PathBuf::from(required(parsed, "signtool")?),
                    certificate: PathBuf::from(required(parsed, "certificate")?),
                    password,
                    timestamp_url: parsed.options.get("timestamp-url").cloned(),
                    description: parsed.options.get("description").cloned(),
                },
            )?;
            print_output(
                parsed,
                &serde_json::json!({ "signed": true }),
                "Authenticode signature applied.\n",
            );
        }
        "recommend" => {
            let manifest = load_manifest(positional(parsed, 0)?)?;
            let feedback_path = appwrap_core::paths::app_data_dir()?.join("recommendations.json");
            let feedback = load_feedback(&feedback_path);
            let recommendations = recommend(&manifest, &EvaluationContext::default(), &feedback)?;
            print_output(
                parsed,
                &recommendations,
                &format_recommendations(&recommendations),
            );
        }
        "plugins" => {
            let loaded = load_installer(positional(parsed, 0)?, &trusted_keys(parsed)?)?;
            print_output(
                parsed,
                &loaded.manifest.plugins,
                &format_plugins(&loaded.manifest),
            );
        }
        "receipt" => {
            let action = positional(parsed, 0)?;
            match action {
                "verify" => {
                    let result =
                        appwrap_service::verify_build_receipt(positional(parsed, 1)?.into())?;
                    print_output(
                        parsed,
                        &result,
                        &format!(
                            "Receipt {}: {}.\n",
                            result["path"].as_str().unwrap_or_default(),
                            if result["valid"].as_bool().unwrap_or(false) {
                                "verified"
                            } else {
                                "mismatch"
                            }
                        ),
                    );
                }
                "save" => {
                    let output = positional(parsed, 1)?;
                    let receipt_path = positional(parsed, 2)?;
                    let receipt = fs::read_to_string(receipt_path).map_err(|source| Error::Io {
                        path: PathBuf::from(receipt_path),
                        source,
                    })?;
                    let saved = appwrap_service::save_build_receipt(output.into(), receipt)?;
                    print_output(
                        parsed,
                        &serde_json::json!({ "path": saved }),
                        &format!("Receipt saved to {saved}.\n"),
                    );
                }
                _ => return Err(Error::message("receipt requires verify or save")),
            }
        }
        "template" => {
            let action = positional(parsed, 0)?;
            match action {
                "list" => {
                    let templates = appwrap_service::list_templates()?;
                    print_output(parsed, &templates, &format_templates(&templates));
                }
                "export" => export_template(parsed)?,
                "import" => import_template(parsed)?,
                _ => return Err(Error::message("template requires list, export, or import")),
            }
        }
        "open-output" => {
            let output = PathBuf::from(positional(parsed, 0)?);
            let folder = output
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let canonical = fs::canonicalize(folder).map_err(|source| Error::Io {
                path: folder.to_path_buf(),
                source,
            })?;
            appwrap_runtime::platform::open_path(canonical)?;
            print_output(
                parsed,
                &serde_json::json!({ "opened": folder }),
                &format!("Opened {}.\n", folder.display()),
            );
        }
        "log" => {
            let action = positional(parsed, 0)?;
            let log = RunLog::default();
            match action {
                "path" => print_output(
                    parsed,
                    &serde_json::json!({ "path": log.path() }),
                    &format!("{}\n", log.path().display()),
                ),
                "tail" => {
                    let lines = parsed
                        .options
                        .get("lines")
                        .map(|value| value.parse::<usize>())
                        .transpose()
                        .map_err(|_| Error::message("--lines must be a number"))?
                        .unwrap_or(100)
                        .clamp(1, 1000);
                    let entries = log.tail(1024 * 1024, lines).map_err(|source| Error::Io {
                        path: log.path().to_path_buf(),
                        source,
                    })?;
                    print_output(
                        parsed,
                        &serde_json::json!({ "path": log.path(), "lines": entries }),
                        &format!("{}\n", entries.join("\n")),
                    );
                }
                _ => return Err(Error::message("log requires path or tail")),
            }
        }
        "telemetry" => {
            let action = positional(parsed, 0)?;
            let directory = match parsed.options.get("directory").cloned() {
                Some(directory) => directory,
                None => appwrap_core::paths::app_data_dir()?
                    .join("Telemetry")
                    .to_string_lossy()
                    .into_owned(),
            };
            let options = appwrap_core::manifest::TelemetryOptions {
                opt_in: matches!(action, "enable"),
                ..Default::default()
            };
            let store = TelemetryStore::new(&directory, &options)?;
            match action {
                "enable" | "disable" => {
                    fs::create_dir_all(&directory)?;
                    fs::write(
                        Path::new(&directory).join("preferences.json"),
                        serde_json::to_vec(
                            &serde_json::json!({ "enabled": options.opt_in, "local_only": true }),
                        )?,
                    )?;
                    print_output(
                        parsed,
                        &serde_json::json!({ "enabled": options.opt_in, "local_only": true }),
                        &format!(
                            "Local telemetry {}.\n",
                            if options.opt_in {
                                "enabled"
                            } else {
                                "disabled"
                            }
                        ),
                    );
                }
                "clear" => {
                    store.clear()?;
                    print_output(
                        parsed,
                        &serde_json::json!({ "cleared": true }),
                        "Local telemetry cleared.\n",
                    );
                }
                "status" => print_output(
                    parsed,
                    &serde_json::json!({ "path": store.path(), "enabled": store.enabled(), "local_only": true }),
                    &format!("Local telemetry: {}\n", store.path().display()),
                ),
                _ => {
                    return Err(Error::message(
                        "telemetry requires status, enable, disable, or clear",
                    ))
                }
            }
        }
        "finish" => {
            let loaded = load_installer(positional(parsed, 0)?, &trusted_keys(parsed)?)?;
            let index = positional(parsed, 1)?
                .parse::<usize>()
                .map_err(|_| Error::message("finish action index must be a number"))?;
            run_finish_action(
                &loaded,
                Path::new(""),
                index,
                &parsed.passthrough,
                logger,
                parsed.flags.contains("allow-untrusted"),
                parsed.flags.contains("dry-run"),
            )?;
            print_output(
                parsed,
                &serde_json::json!({ "completed": true }),
                "Finish action completed.\n",
            );
        }
        "import" => {
            // Migration Assistant (read-only): convert an existing installer
            // project into an AppWrap manifest. Nothing in the project is
            // executed; compatibility blockers are reported, never dropped.
            let path = positional(parsed, 0)?;
            let from = parsed
                .options
                .get("from")
                .cloned()
                .unwrap_or_else(|| "inno".to_string());
            if from != "inno" {
                return Err(Error::message(format!(
                    "importer '{from}' is not implemented yet; supported importers: inno"
                )));
            }
            let report = appwrap_importer::import_inno_project(&appwrap_importer::ImportOptions {
                source: PathBuf::from(path),
                root: parsed.options.get("root").map(PathBuf::from),
            })
            .map_err(Error::message)?;
            if let Some(output) = parsed.options.get("output") {
                match &report.manifest {
                    Some(manifest) => {
                        fs::write(output, manifest).map_err(|source| Error::Io {
                            path: PathBuf::from(output),
                            source,
                        })?;
                    }
                    None => {
                        return Err(Error::message(
                            "no manifest was produced (the import is blocked); fix the blockers in the report and re-run",
                        ));
                    }
                }
            }
            if let Some(report_path) = parsed.options.get("report") {
                let text = serde_json::to_string_pretty(&report)?;
                fs::write(report_path, text).map_err(|source| Error::Io {
                    path: PathBuf::from(report_path),
                    source,
                })?;
            }
            let exit_code = report.outcome.exit_code();
            if parsed.flags.contains("json") {
                let value = serde_json::to_value(&report)?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string())
                );
            } else {
                println!("{}", format_import_report(&report));
            }
            return Ok(exit_code);
        }
        _ => {
            return Err(Error::message(format!(
                "unknown command '{}'; run --help",
                parsed.command
            )))
        }
    }
    Ok(0)
}

fn format_label(format: ManifestFormat) -> &'static str {
    match format {
        ManifestFormat::Toml => "toml",
        ManifestFormat::Json => "json",
    }
}

fn format_analysis(value: &serde_json::Value) -> String {
    format!(
        "Review: {} blocking issue(s), {} warning(s), {} input file(s).\n",
        value["errorCount"].as_u64().unwrap_or(0),
        value["warningCount"].as_u64().unwrap_or(0),
        value["files"].as_array().map(Vec::len).unwrap_or(0)
    )
}

fn format_import_report(report: &appwrap_importer::ImportReport) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let outcome = match report.outcome {
        appwrap_importer::ImportOutcome::Ready => "READY FOR A WINDOWS TEST",
        appwrap_importer::ImportOutcome::ManualWork => "MANUAL WORK REQUIRED",
        appwrap_importer::ImportOutcome::Blocked => "BLOCKED",
    };
    let _ = writeln!(out, "AppWrap import report — {}", report.source);
    let _ = writeln!(out, "Outcome: {outcome}");
    if let Some(identity) = &report.identity {
        let _ = writeln!(
            out,
            "Identity: {} {} · {} (package.id '{}')",
            identity.name, identity.version, identity.publisher, identity.id
        );
    }
    let converted = &report.converted;
    let _ = writeln!(
        out,
        "Converted: {} file(s) · {} shortcut(s) · {} component(s) · {} registry entr(ies) · {} environment var(s) · {} finish action(s)",
        converted.files,
        converted.shortcuts,
        converted.components,
        converted.registry,
        converted.environment,
        converted.finish_actions
    );
    if report.manifest_valid {
        let _ = writeln!(out, "Manifest: valid");
    } else {
        let _ = writeln!(out, "Manifest: NOT valid (see findings)");
    }
    let _ = writeln!(
        out,
        "Findings ({} info, {} manual, {} blocked):",
        report.counts.info, report.counts.manual, report.counts.blocked
    );
    for finding in &report.findings {
        let severity = match finding.severity {
            appwrap_importer::Severity::Info => "info",
            appwrap_importer::Severity::Manual => "MANUAL",
            appwrap_importer::Severity::Blocked => "BLOCKED",
        };
        let where_ = finding
            .location
            .as_ref()
            .map(|location| {
                format!(
                    " at {}:{} [{}]",
                    location.file, location.line, location.section
                )
            })
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "  [{severity}] {}{where_} — {}",
            finding.code, finding.message
        );
    }
    match report.outcome {
        appwrap_importer::ImportOutcome::Ready => {
            let _ = writeln!(out, "Next: review the manifest, run `appwrap validate`, then test on a disposable Windows VM (see docs/MIGRATION-ASSISTANT.md).");
        }
        appwrap_importer::ImportOutcome::ManualWork => {
            let _ = writeln!(out, "Next: resolve the MANUAL items, then re-run `appwrap import`. This is not a compatibility pass until nothing is MANUAL or BLOCKED.");
        }
        appwrap_importer::ImportOutcome::Blocked => {
            let _ = writeln!(out, "Next: resolve the BLOCKED items (usually: port install-time logic or drop the unsupported feature). The emitted manifest is a starting point only and must not ship.");
        }
    }
    out
}

fn format_environment(value: &serde_json::Value) -> String {
    format!(
        "AppWrap {} · {} · {} · Windows {}\nWebView2: {} · network required: {}\n",
        value["appVersion"].as_str().unwrap_or_default(),
        value["architecture"].as_str().unwrap_or_default(),
        value["rustVersion"].as_str().unwrap_or_default(),
        value["osVersion"].as_str().unwrap_or_default(),
        value["webview2Available"].as_bool().unwrap_or(false),
        value["networkRequired"].as_bool().unwrap_or(false)
    )
}

fn format_templates(value: &serde_json::Value) -> String {
    let mut output = String::from("Built-in templates:\n");
    if let Some(templates) = value["templates"].as_array() {
        for template in templates {
            output.push_str(&format!(
                "  {} v{} — {}\n",
                template["id"].as_str().unwrap_or_default(),
                template["version"].as_str().unwrap_or_default(),
                template["description"].as_str().unwrap_or_default()
            ));
        }
    }
    output
}

fn export_template(parsed: &Parsed) -> Result<()> {
    let manifest_path = positional(parsed, 1)?;
    let output_path = PathBuf::from(positional(parsed, 2)?);
    if output_path.exists() && !parsed.flags.contains("overwrite") {
        return Err(Error::message(format!(
            "output already exists: {}",
            output_path.display()
        )));
    }
    let text = fs::read_to_string(manifest_path).map_err(|source| Error::Io {
        path: PathBuf::from(manifest_path),
        source,
    })?;
    let manifest = PackageManifest::parse(&text, ManifestFormat::from_path(manifest_path))?;
    let name = parsed
        .options
        .get("name")
        .cloned()
        .unwrap_or_else(|| format!("{} template", manifest.package.name));
    let version = parsed
        .options
        .get("template-version")
        .cloned()
        .unwrap_or_else(|| manifest.package.version.to_string());
    let template = appwrap_service::export_template(
        &text,
        format_label(ManifestFormat::from_path(manifest_path)),
        &name,
        &version,
    )?;
    appwrap_service::atomic_write_text(&output_path, &template)?;
    print_output(
        parsed,
        &serde_json::json!({ "path": output_path, "name": name, "version": version }),
        &format!("Template exported to {}.\n", output_path.display()),
    );
    Ok(())
}

fn import_template(parsed: &Parsed) -> Result<()> {
    let template_path = positional(parsed, 1)?;
    let output_path = PathBuf::from(positional(parsed, 2)?);
    if output_path.exists() && !parsed.flags.contains("overwrite") {
        return Err(Error::message(format!(
            "output already exists: {}",
            output_path.display()
        )));
    }
    let template = fs::read_to_string(template_path).map_err(|source| Error::Io {
        path: PathBuf::from(template_path),
        source,
    })?;
    let (format, manifest) = appwrap_service::import_template(&template)?;
    if format_label(ManifestFormat::from_path(&output_path)) != format {
        return Err(Error::message(
            "output extension must match the template manifest format",
        ));
    }
    appwrap_service::atomic_write_text(&output_path, &manifest)?;
    print_output(
        parsed,
        &serde_json::json!({ "path": output_path, "format": format }),
        &format!("Template imported to {}.\n", output_path.display()),
    );
    Ok(())
}

fn install_request(parsed: &Parsed, installer: &str) -> Result<InstallRequest> {
    let silent = parsed.flags.contains("silent") || parsed.flags.contains("silent-update");
    let quiet = parsed.flags.contains("quiet");
    let mut components = None;
    let values = parsed.options_all("component");
    if !values.is_empty() {
        components = Some(values.into_iter().map(str::to_owned).collect());
    }
    let mut shortcuts = BTreeMap::new();
    for value in parsed.options_all("shortcut") {
        let (name, state) = value
            .split_once('=')
            .ok_or_else(|| Error::message("shortcut must use name=on|off"))?;
        shortcuts.insert(
            name.to_owned(),
            match state {
                "on" | "true" | "1" => true,
                "off" | "false" | "0" => false,
                _ => return Err(Error::message("shortcut state must be on or off")),
            },
        );
    }
    Ok(InstallRequest {
        installer: PathBuf::from(installer),
        install_root: parsed.options.get("dir").map(PathBuf::from),
        scope: parsed
            .options
            .get("scope")
            .map(|value| parse_scope(Some(value)))
            .transpose()?,
        components,
        shortcuts,
        silent,
        quiet,
        update: parsed.flags.contains("silent-update"),
        simulate: parsed.flags.contains("simulate") || parsed.flags.contains("dry-run"),
        resume: parsed.flags.contains("resume"),
        launch: !parsed.flags.contains("no-launch"),
        no_launch: parsed.flags.contains("no-launch"),
        verbose: parsed.flags.contains("verbose"),
        approved_actions: parsed
            .options_all("approve-action")
            .into_iter()
            .map(str::to_owned)
            .collect(),
        approved_plugins: parsed
            .options_all("approve-plugin")
            .into_iter()
            .map(str::to_owned)
            .collect(),
        trusted_keys: trusted_keys(parsed)?,
        allow_untrusted: parsed.flags.contains("allow-untrusted"),
        license_accepted: parsed.flags.contains("accept-license"),
        hardware_secret: parsed
            .options
            .get("hardware-secret-env")
            .and_then(|name| std::env::var(name).ok()),
        passthrough_arguments: parsed.passthrough.clone(),
    })
}

fn parse(arguments: &[String]) -> Result<Parsed> {
    let mut parsed = Parsed::default();
    let mut index = 0usize;
    while index < arguments.len() {
        let argument = &arguments[index];
        if argument == "--" {
            parsed
                .passthrough
                .extend(arguments[index + 1..].iter().cloned());
            break;
        }
        if argument == "--cli" {
            index += 1;
            continue;
        }
        if let Some(long) = argument.strip_prefix("--") {
            let (name, inline) = long
                .split_once('=')
                .map(|(name, value)| (name, Some(value.to_owned())))
                .unwrap_or((long, None));
            if [
                "json",
                "verbose",
                "help",
                "version",
                "overwrite",
                "silent",
                "quiet",
                "silent-update",
                "resume",
                "simulate",
                "dry-run",
                "launch",
                "no-launch",
                "allow-untrusted",
                "accept-license",
            ]
            .contains(&name)
            {
                if inline.is_some() {
                    return Err(Error::message(format!("--{name} does not take a value")));
                }
                parsed.flags.insert(name.into());
            } else {
                if ![
                    "log",
                    "root",
                    "output",
                    "runtime",
                    "signing-key",
                    "key-id",
                    "hardware-id",
                    "hardware-secret-env",
                    "dir",
                    "scope",
                    "component",
                    "shortcut",
                    "trusted-key",
                    "trusted-key-file",
                    "approve-action",
                    "approve-plugin",
                    "password-env",
                    "signtool",
                    "certificate",
                    "timestamp-url",
                    "from",
                    "report",
                    "description",
                    "directory",
                    "app-id",
                    "lines",
                    "name",
                    "template-version",
                ]
                .contains(&name)
                {
                    return Err(Error::message(format!("unknown option --{name}")));
                }
                let value = if let Some(value) = inline {
                    value
                } else {
                    index += 1;
                    arguments
                        .get(index)
                        .cloned()
                        .ok_or_else(|| Error::message(format!("--{name} requires a value")))?
                };
                if [
                    "component",
                    "shortcut",
                    "approve-action",
                    "approve-plugin",
                    "trusted-key",
                    "trusted-key-file",
                ]
                .contains(&name)
                {
                    parsed.repeated.entry(name.into()).or_default().push(value);
                } else {
                    parsed.options.insert(name.into(), value);
                }
            }
        } else if parsed.command.is_empty() {
            parsed.command = argument.clone();
        } else {
            parsed.positionals.push(argument.clone());
        }
        index += 1;
    }
    Ok(parsed)
}

impl Parsed {
    fn options_all(&self, name: &str) -> Vec<&str> {
        self.repeated
            .get(name)
            .map(|values| values.iter().map(String::as_str).collect())
            .unwrap_or_default()
    }
}

fn positional(parsed: &Parsed, index: usize) -> Result<&str> {
    parsed
        .positionals
        .get(index)
        .map(String::as_str)
        .ok_or_else(|| Error::message(format!("missing positional argument {}", index + 1)))
}

fn required<'a>(parsed: &'a Parsed, name: &str) -> Result<&'a str> {
    parsed
        .options
        .get(name)
        .map(String::as_str)
        .ok_or_else(|| Error::message(format!("missing required option --{name}")))
}

fn parse_scope(value: Option<&str>) -> Result<InstallScope> {
    match value.map(str::to_ascii_lowercase).as_deref() {
        None | Some("user") => Ok(InstallScope::PerUser),
        Some("machine") => Ok(InstallScope::PerMachine),
        _ => Err(Error::message("scope must be user or machine")),
    }
}

fn trusted_keys(parsed: &Parsed) -> Result<Vec<[u8; 32]>> {
    let mut keys = Vec::new();
    for value in parsed.options_all("trusted-key") {
        keys.push(parse_public_key(value)?.to_bytes());
    }
    for value in parsed.options_all("trusted-key-file") {
        let text = fs::read_to_string(value).map_err(|source| Error::Io {
            path: PathBuf::from(value),
            source,
        })?;
        keys.push(parse_public_key(text.trim())?.to_bytes());
    }
    Ok(keys)
}

fn load_manifest(path: &str) -> Result<PackageManifest> {
    let text = fs::read_to_string(path).map_err(|source| Error::Io {
        path: PathBuf::from(path),
        source,
    })?;
    PackageManifest::parse(&text, ManifestFormat::from_path(path))
}

fn print_output<T: Serialize>(parsed: &Parsed, value: &T, human: &str) {
    if parsed.flags.contains("json") {
        match serde_json::to_string_pretty(value) {
            Ok(json) => println!("{json}"),
            Err(error) => eprintln!("error: could not serialize output: {error}"),
        }
    } else {
        print!("{human}");
    }
}

fn format_preview(summary: &appwrap_runtime::model::InstallSummary) -> String {
    match &summary.preview {
        Some(preview) => format!(
            "Simulation: {} files, {} bytes, {} components at {}\n",
            preview.file_count, preview.total_bytes, preview.component_count, preview.root
        ),
        None => format!(
            "Simulation: {} files, {} bytes\n",
            summary.installed_files, summary.installed_bytes
        ),
    }
}

fn format_update_check(result: &appwrap_core::update::UpdateCheckResult) -> String {
    match &result.available_version {
        Some(version) => format!(
            "Update available: {version} ({})\n",
            result
                .update_path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default()
        ),
        None => "No newer local update is available.\n".into(),
    }
}

fn format_recommendations(items: &[appwrap_core::recommend::ComponentRecommendation]) -> String {
    let mut output = String::from("Local component recommendations:\n");
    for item in items {
        output.push_str(&format!(
            "  {} — {:.0}% ({})\n",
            item.component,
            item.score * 100.0,
            item.reasons.join("; ")
        ));
    }
    output
}

fn format_plugins(manifest: &PackageManifest) -> String {
    if manifest.plugins.is_empty() {
        return "No plugins are declared.\n".into();
    }
    let mut output = String::from("Declared plugins:\n");
    for plugin in &manifest.plugins {
        output.push_str(&format!(
            "  {} — {} (ABI {}, SHA-256 {})\n",
            plugin.id, plugin.name, plugin.abi_version, plugin.sha256
        ));
    }
    output
}

struct Logger {
    log: RunLog,
    verbose: bool,
}

impl Logger {
    fn new(path: Option<PathBuf>, verbose: bool) -> Result<Self> {
        let log = match path {
            Some(path) => {
                RunLog::open(path.clone()).map_err(|source| Error::Io { path, source })?
            }
            None => RunLog::default(),
        };
        Ok(Self { log, verbose })
    }

    fn write(&self, level: &str, message: &str) -> Result<()> {
        self.log.write(level, message).map_err(Error::from)
    }
}

impl EventSink for Logger {
    fn emit(&self, event: InstallEvent) {
        match event {
            InstallEvent::Log { level, message } => {
                let _ = self.write(&level, &message);
            }
            InstallEvent::Progress {
                stage,
                completed,
                total,
            } => {
                if self.verbose {
                    let _ = self.write("info", &format!("{stage}: {completed}/{total}"));
                }
            }
            InstallEvent::Health { snapshot } => {
                if self.verbose {
                    let _ = self.write(
                        "info",
                        &format!(
                            "health {:?}, {:.1} MiB/s",
                            snapshot.level, snapshot.throughput_mib_s
                        ),
                    );
                }
            }
            InstallEvent::Prerequisite {
                id,
                status,
                message,
            } => {
                let _ = self.write(&status, &format!("prerequisite {id}: {message}"));
            }
            InstallEvent::Trust {
                trusted, key_id, ..
            } => {
                let _ = self.write(
                    "info",
                    &format!("payload signer {key_id}, trusted={trusted}"),
                );
            }
            InstallEvent::StepStarted { label, .. } => {
                if self.verbose {
                    let _ = self.write("info", &format!("step: {label}"));
                }
            }
            InstallEvent::ItemSimulated {
                step,
                operation,
                target,
                bytes,
            } => {
                if self.verbose {
                    match bytes {
                        Some(bytes) => {
                            let _ = self.write(
                                "info",
                                &format!("[dry-run] {step}: {operation} {target} ({bytes} bytes)"),
                            );
                        }
                        None => {
                            let _ = self
                                .write("info", &format!("[dry-run] {step}: {operation} {target}"));
                        }
                    }
                }
            }
            InstallEvent::StepCompleted { step } => {
                if self.verbose {
                    let _ = self.write("info", &format!("step complete: {step}"));
                }
            }
            InstallEvent::Complete { summary } => {
                let _ = self.write(
                    "info",
                    &if summary.is_dry_run {
                        format!(
                            "[dry-run] simulated install of {} {} — no changes were made",
                            summary.name, summary.version
                        )
                    } else {
                        format!("installed {} {}", summary.name, summary.version)
                    },
                );
            }
            InstallEvent::Failed { message } => {
                let _ = self.write("error", &message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_accepts_repeated_components_and_passthrough() {
        let args = [
            "install",
            "sample.exe",
            "--component",
            "core",
            "--component",
            "extras",
            "--",
            "/quiet",
            "--mode",
        ];
        let parsed = parse(&args.into_iter().map(String::from).collect::<Vec<_>>()).unwrap();
        assert_eq!(parsed.repeated["component"], ["core", "extras"]);
        assert_eq!(parsed.passthrough, ["/quiet", "--mode"]);
    }

    #[test]
    fn parser_rejects_unknown_flags_and_options() {
        assert!(parse(&["validate".into(), "pkg.toml".into(), "--wat".into()]).is_err());
        assert!(parse(&["validate".into(), "pkg.toml".into(), "--root".into()]).is_err());
    }

    #[test]
    fn parser_accepts_authenticode_options() {
        let args = [
            "sign",
            "sample.exe",
            "--signtool",
            "signtool.exe",
            "--certificate",
            "cert.pfx",
            "--password-env",
            "SIGNING_PASSWORD",
        ];
        let parsed = parse(&args.into_iter().map(String::from).collect::<Vec<_>>()).unwrap();
        assert_eq!(parsed.options["signtool"], "signtool.exe");
        assert_eq!(parsed.options["certificate"], "cert.pfx");
    }

    #[test]
    fn error_categories_are_stable() {
        assert_eq!(Error::Cancelled.code(), "cancelled");
        assert!(Error::ElevationRequired.is_elevation_required());
    }
}
