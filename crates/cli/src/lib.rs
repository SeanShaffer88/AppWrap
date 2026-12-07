#![cfg(windows)]

//! Dependency-free command-line parser and dispatcher for AppWrap.
//!
//! The CLI and Tauri GUI call the same compiler and runtime libraries. Output is
//! deterministic JSON when `--json` is supplied and human-readable otherwise.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use appwrap_compiler::{compile, keygen, sign_authenticode, SigningToolOptions};
use appwrap_core::archive::read_overlay;
use appwrap_core::crypto::parse_public_key;
use appwrap_core::delta::{apply_delta, create_delta};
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
  compile <package.toml|package.json> --root <folder> --output <Setup.exe>
          --runtime <AppWrap.exe> --signing-key <private-key> --key-id <id>
          [--hardware-id <id>] [--overwrite]
  inspect <installer.exe> [--json]
  verify <installer.exe> [--trusted-key <hex>] [--json]
  preview <installer.exe> [--dir <folder>] [--scope user|machine] [--component <id>] [--json]
  install <installer.exe> [--silent|--quiet|--silent-update] [--dir <folder>]
          [--scope user|machine] [--component <id>] [--shortcut <name>=on|off]
          [--resume] [--simulate] [--launch|--no-launch] [--verbose]
          [--log <file>] [--trusted-key <hex>] [--allow-untrusted]
          [--approve-action <id>] [--approve-plugin <id>] [-- <app arguments>]
  uninstall --app-id <id> [--scope user|machine] [--silent]
  check-update <installer.exe> [--json]
  update <installer.exe> [--silent]
  self-update <installer.exe> [--silent]
  rollback list <installer.exe> [--json]
  rollback to <installer.exe> <version>
  delta create <base> <target> <patch.awdelta>
  delta apply <base> <patch.awdelta> <output>
  sign <installer.exe> --signtool <signtool.exe> --certificate <cert.pfx>
       [--password-env <variable>] [--timestamp-url <https-url>]
  recommend <package.toml|package.json> [--json]
  plugins <installer.exe> [--json]
  telemetry <status|enable|disable|clear> [--directory <folder>]
  finish <installer.exe> <index> [-- <arguments>]

Global:
  --json          Structured output where supported
  --verbose       Verbose local logging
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

pub fn run(arguments: &[String]) -> i32 {
    match run_inner(arguments) {
        Ok(()) => 0,
        Err(Error::ElevationRequired) => {
            #[cfg(windows)]
            {
                let args = arguments.to_vec();
                match appwrap_runtime::platform::relaunch_elevated(&args) {
                    Ok(()) => return 0,
                    Err(error) => {
                        eprintln!("error: {error}");
                        return 5;
                    }
                }
            }
            #[cfg(not(windows))]
            {
                eprintln!("error: administrator elevation is required");
                5
            }
        }
        Err(error) => {
            eprintln!("error: {error}");
            1
        }
    }
}

fn run_inner(arguments: &[String]) -> Result<()> {
    let parsed = parse(arguments)?;
    if parsed.flags.contains("version") {
        println!("AppWrap {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if parsed.command.is_empty() || parsed.flags.contains("help") {
        print!("{HELP}");
        return Ok(());
    }
    let logger = Logger::new(
        parsed.options.get("log").map(PathBuf::from),
        parsed.flags.contains("verbose"),
    )?;
    let result = dispatch(&parsed, &logger);
    if let Err(error) = &result {
        logger.write("error", &error.to_string())?;
    }
    result
}

fn dispatch(parsed: &Parsed, logger: &Logger) -> Result<()> {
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
        "compile" => {
            let result = compile(appwrap_compiler::CompileOptions {
                manifest_path: PathBuf::from(positional(parsed, 0)?),
                source_root: PathBuf::from(required(parsed, "root")?),
                output: PathBuf::from(required(parsed, "output")?),
                runtime_template: PathBuf::from(required(parsed, "runtime")?),
                signing_key: PathBuf::from(required(parsed, "signing-key")?),
                key_id: required(parsed, "key-id")?.into(),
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
            logger.write(
                "info",
                &format!("Installing {} in {:?} mode", path, request.scope),
            )?;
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
            let summary = uninstall(app_id, scope, parsed.flags.contains("silent"), logger)?;
            print_output(
                parsed,
                &summary,
                &format!(
                    "Uninstalled {} {} from {}\n",
                    summary.app_id,
                    summary.version,
                    summary.install_root.display()
                ),
            );
        }
        "check-update" => {
            let loaded = load_installer(positional(parsed, 0)?, &trusted_keys(parsed)?)?;
            let result = check_update(&loaded, logger)?;
            print_output(parsed, &result, &format_update_check(&result));
        }
        "update" | "self-update" => {
            let loaded = load_installer(positional(parsed, 0)?, &trusted_keys(parsed)?)?;
            let result = apply_update(&loaded, logger)?;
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
        "telemetry" => {
            let action = positional(parsed, 0)?;
            let directory = match parsed.options.get("directory").cloned() {
                Some(directory) => directory,
                None => appwrap_core::paths::app_data_dir()?
                    .join("Telemetry")
                    .to_string_lossy()
                    .into_owned(),
            };
            let mut options = appwrap_core::manifest::TelemetryOptions::default();
            options.opt_in = matches!(action, "enable");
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
            run_finish_action(&loaded, Path::new(""), index, &parsed.passthrough, logger)?;
            print_output(
                parsed,
                &serde_json::json!({ "completed": true }),
                "Finish action completed.\n",
            );
        }
        _ => {
            return Err(Error::message(format!(
                "unknown command '{}'; run --help",
                parsed.command
            )))
        }
    }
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
        simulate: parsed.flags.contains("simulate"),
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
                "launch",
                "no-launch",
                "allow-untrusted",
            ]
            .contains(&name)
            {
                if inline.is_some() {
                    return Err(Error::message(format!("--{name} does not take a value")));
                }
                parsed.flags.insert(name.into());
            } else {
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
    writer: std::sync::Mutex<Option<fs::File>>,
    verbose: bool,
}

impl Logger {
    fn new(path: Option<PathBuf>, verbose: bool) -> Result<Self> {
        let path = path.or_else(|| {
            appwrap_core::paths::local_app_data()
                .ok()
                .map(|path| path.join("AppWrap").join("Logs").join("appwrap-cli.jsonl"))
        });
        let writer = match path {
            Some(path) => {
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(|source| Error::Io {
                        path: parent.to_path_buf(),
                        source,
                    })?;
                }
                Some(
                    fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&path)
                        .map_err(|source| Error::Io { path, source })?,
                )
            }
            None => None,
        };
        Ok(Self {
            writer: std::sync::Mutex::new(writer),
            verbose,
        })
    }

    fn write(&self, level: &str, message: &str) -> Result<()> {
        let mut guard = match self.writer.lock() {
            Ok(guard) => guard,
            Err(_) => return Ok(()),
        };
        if let Some(writer) = guard.as_mut() {
            let event = serde_json::json!({
                "timestamp": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
                "level": level,
                "message": message,
                "verbose": self.verbose,
            });
            serde_json::to_writer(&mut *writer, &event).map_err(Error::from)?;
            writer.write_all(b"\n").map_err(|source| Error::Io {
                path: PathBuf::from("log"),
                source,
            })?;
        }
        Ok(())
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
            InstallEvent::Complete { summary } => {
                let _ = self.write(
                    "info",
                    &format!("installed {} {}", summary.name, summary.version),
                );
            }
            InstallEvent::Failed { message } => {
                let _ = self.write("error", &message);
            }
        }
    }
}
