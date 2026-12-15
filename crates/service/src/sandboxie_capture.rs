//! Positively issued Sandboxie leases; never adopt names or observe host state.
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
mod native;
mod registry;
use native::{Api, Roots};
const MAX_FILES: usize = 20000;
const MAX_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const BLOCKED_FILES: [&str; 3] = [
    "InternetAccessDevices",
    r"\Device\NamedPipe\UIA_PIPE_*",
    r"\Device\NamedPipe\WBServer*",
];
const BLOCKED_IPC: [&str; 8] = [
    r"\RPC Control\webcache_*",
    r"*\BaseNamedObjects\windows_webcache_counters_*",
    r"\RPC Control\OSPPCTransportEndpoint-*",
    r"\RPC Control\SPPCTransportEndpoint-*",
    r"*\BaseNamedObjects*\UIA_CONNECT_EVENT_*",
    r"*\BaseNamedObjects*\UIA_PIPEREADY_EVENT_*",
    r"*\BaseNamedObjects*\WB_WAIT",
    r"\RPC Control\LiveIdSvc",
];
const CACHE_CLSID: &str = "{0358B920-0AC7-461F-98F4-58E32CD89148}";
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SandboxieCaptureRequest {
    pub installation_directory: String,
    pub payload: String,
    #[serde(default)]
    pub arguments: Vec<String>,
    pub observation_root: String,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u64,
    #[serde(default)]
    pub box_name: Option<String>,
    pub expected_start_sha256: Option<String>,
    #[serde(default)]
    pub expected_payload_sha256: Option<String>,
    #[serde(default)]
    pub file_scopes: Vec<String>,
    #[serde(default)]
    pub registry_scopes: Vec<String>,
}
fn default_timeout() -> u64 {
    300
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturedFile {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
    pub pal_rule: String,
    pub logical_host_path: String,
    pub deletion_state: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxieCaptureResult {
    pub box_name: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub files: Vec<CapturedFile>,
    pub registry_artifacts: Vec<String>,
    pub launcher_ini: String,
    pub cleanup_succeeded: bool,
    pub complete: bool,
    pub diagnostics: Vec<String>,
    pub roots: Option<Roots>,
    pub registry: Vec<registry::Value>,
    pub evidence_directory: String,
    pub portable_data_directory: String,
    pub payload_sha256: String,
    pub observed_processes: Vec<native::Member>,
    pub rules_require_review: bool,
}
fn journal(
    path: &Path,
    phase: &str,
    result: &SandboxieCaptureResult,
    file_root: &Path,
) -> Result<(), String> {
    let data=serde_json::to_vec_pretty(&serde_json::json!({"schemaVersion":1,"phase":phase,"boxName":result.box_name,"roots":result.roots,"fileRoot":file_root,"payloadSha256":result.payload_sha256,"diagnostics":result.diagnostics,"installedDriverIdentityOnly":true,"rulesRequireReview":true})).map_err(|error|error.to_string())?;
    appwrap_core::journal::atomic_write_bytes(path, &data).map_err(|error| error.to_string())
}

pub fn capture(request: &SandboxieCaptureRequest) -> Result<SandboxieCaptureResult, String> {
    let mut normalized = request.clone();
    normalized.file_scopes = normalized
        .file_scopes
        .iter()
        .map(|scope| scope.replace('/', "\\"))
        .collect();
    let request = &normalized;
    if request.box_name.is_some() {
        return Err(
            "Only provider-issued fresh box names are accepted; existing boxes cannot be adopted."
                .into(),
        );
    }
    if !request
        .expected_payload_sha256
        .as_ref()
        .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err(
            "Explicit reviewed payload SHA-256 is required before native API loading.".into(),
        );
    }
    if !(1..=900).contains(&request.timeout_seconds)
        || request.arguments.len() > 128
        || request
            .arguments
            .iter()
            .any(|arg| arg.contains('\0') || arg.encode_utf16().count() > 8000)
    {
        return Err("Finite supported capture argument/time bounds are required.".into());
    }
    validate_scopes(request)?;
    let installation = Path::new(&request.installation_directory);
    let api = Api::open(installation)?;
    if request
        .expected_start_sha256
        .as_ref()
        .is_some_and(|hash| !hash.eq_ignore_ascii_case(native::COHORT[0].1))
    {
        return Err("Start.exe consent differs from the fixed reviewed cohort.".into());
    }
    let payload = Path::new(&request.payload);
    let cwd = payload.parent().ok_or("Payload parent missing")?;
    let _payload_dirs = native::pin_directories(cwd)?;
    let (_payload_pin, payload_hash, _) = native::hash_file(payload)?;
    if !request
        .expected_payload_sha256
        .as_ref()
        .is_some_and(|hash| hash.len() == 64 && hash.eq_ignore_ascii_case(&payload_hash))
    {
        return Err("Exact explicit payload SHA-256 required before execution.".into());
    }
    let evidence = Path::new(&request.observation_root);
    let _evidence_dirs = native::pin_directories(evidence)?;
    if fs::read_dir(evidence)
        .map_err(|error| error.to_string())?
        .next()
        .is_some()
    {
        return Err("Choose a new empty local evidence directory.".into());
    }
    let name = random_box()?;
    registry::fresh_root_absent(&name)?;
    let file_root = evidence.join("SandboxFiles");
    fs::create_dir(&file_root).map_err(|error| error.to_string())?;
    let _file_root_pin = native::pin_directories(&file_root)?;
    let data = evidence.join("portable-data");
    fs::create_dir(&data).map_err(|error| error.to_string())?;
    fs::create_dir(data.join("settings")).map_err(|error| error.to_string())?;
    let start = installation.join("Start.exe");
    let ini = installation.join("SbieIni.exe");
    let mut controls = Controls {
        directory: installation,
        evidence,
        sequence: 0,
    };
    if lines(&controls.run(&ini, &["query".into(), "*".into()], 30)?)
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(&name))
    {
        return Err("Fresh random box name already exists; no adoption.".into());
    }
    let mut result = SandboxieCaptureResult {
        box_name: name.clone(),
        exit_code: None,
        timed_out: false,
        files: Vec::new(),
        registry_artifacts: Vec::new(),
        launcher_ini: String::new(),
        cleanup_succeeded: false,
        complete: false,
        diagnostics: Vec::new(),
        roots: None,
        registry: Vec::new(),
        evidence_directory: evidence.to_string_lossy().into_owned(),
        portable_data_directory: data.to_string_lossy().into_owned(),
        payload_sha256: payload_hash,
        observed_processes: Vec::new(),
        rules_require_review: true,
    };
    let record = evidence.join("capture-journal.json");
    let earliest = native::now();
    let policy = settings(&name, &file_root);
    let mut configured = false;
    let mut verified = false;
    journal(&record, "beforeConfiguration", &result, &file_root)?;
    let run = (|| -> Result<(), String> {
        // This is the FIRST configuration write, not dictionary order.
        configured = true;
        controls.run(
            &ini,
            &[
                "set".into(),
                name.clone(),
                "ConfigLevel".into(),
                "10".into(),
            ],
            30,
        )?;
        for (key, value) in &policy {
            if key == "ConfigLevel" {
                continue;
            }
            let mut args = vec!["set".into(), name.clone(), key.clone()];
            if !value.is_empty() {
                args.push(value.clone());
            }
            controls.run(&ini, &args, 30)?;
        }
        for path in BLOCKED_FILES.iter().skip(1) {
            controls.run(
                &ini,
                &[
                    "append".into(),
                    name.clone(),
                    "ClosedFilePath".into(),
                    (*path).into(),
                ],
                30,
            )?;
        }
        for path in BLOCKED_IPC.iter().skip(1) {
            controls.run(
                &ini,
                &[
                    "append".into(),
                    name.clone(),
                    "ClosedIpcPath".into(),
                    (*path).into(),
                ],
                30,
            )?;
        }
        controls.run(&start, &["/reload".into()], 30)?;
        if let Some(edge) = known_edge_denial(&api.effective(&name, "NormalFilePath")?)? {
            controls.run(
                &ini,
                &["append".into(), name.clone(), "ClosedFilePath".into(), edge],
                30,
            )?;
            controls.run(&start, &["/reload".into()], 30)?;
        }
        verify_policy(&api, &name, &policy)?;
        let roots = api.roots(&name)?;
        verify_roots(&roots, &name, &file_root)?;
        if !api.members(&name, &roots, earliest)?.is_empty() {
            return Err("Fresh issued box already has members.".into());
        }
        verified = true;
        result.roots = Some(roots.clone());
        journal(&record, "prepared", &result, &file_root)?;
        let before_files = snapshot(&file_root)?;
        let mut hive = registry::open_owned(&roots, &name)?;
        // The ONLY missing-hive-as-empty path: fresh issued lease, absent before
        // configuration, verified roots, zero members, and no launch attempted yet.
        let before_registry = if hive.is_some() {
            registry::capture(
                &api,
                &roots,
                &name,
                &file_root,
                evidence,
                hive.as_ref(),
                "before",
            )?
        } else {
            registry::Snapshot::default()
        };
        let args = std::iter::once(format!("/box:{name}"))
            .chain(std::iter::once("/wait".into()))
            .chain(std::iter::once(request.payload.clone()))
            .chain(request.arguments.iter().cloned())
            .collect::<Vec<_>>();
        if args
            .iter()
            .map(|arg| arg.encode_utf16().count() * 2 + 3)
            .sum::<usize>()
            + installation.as_os_str().encode_wide().count()
            + cwd.as_os_str().encode_wide().count()
            > 15000
        {
            return Err("Start reconstruction exceeds the bounded supported length.".into());
        }
        verify_policy(&api, &name, &policy)?;
        verify_roots(&api.roots(&name)?, &name, &file_root)?;
        journal(&record, "launching", &result, &file_root)?;
        let mut child = spawn(&start, &args, cwd, &evidence.join("payload-launch.log"))?;
        let deadline = Instant::now() + Duration::from_secs(request.timeout_seconds);
        let mut quiet = 0;
        let mut observed = false;
        let mut budget_tick = Instant::now();
        loop {
            let members = api.members(&name, &roots, earliest)?;
            for member in &members {
                if native::same(&member.image, &request.payload)
                    || logical_file(Path::new(&member.image), &file_root)
                        .is_some_and(|path| native::same(&path, &request.payload))
                {
                    observed = true;
                }
                if !result
                    .observed_processes
                    .iter()
                    .any(|prior| prior.pid == member.pid && prior.created == member.created)
                {
                    if result.observed_processes.len() >= 1024 {
                        return Err("Observed process limit exceeded.".into());
                    }
                    result.observed_processes.push(member.clone());
                }
            }
            if hive.is_none() {
                hive = registry::open_owned(&roots, &name)?;
            }
            let status = child.try_wait().map_err(|error| error.to_string())?;
            if let Some(status) = status {
                result.exit_code = status.code();
            }
            if status.is_some() && members.is_empty() {
                quiet += 1;
            } else {
                quiet = 0;
            }
            if quiet >= 3 {
                break;
            }
            if Instant::now() >= deadline {
                result.timed_out = true;
                return Err(
                    "Capture timeout; only verified lease members may be terminated.".into(),
                );
            }
            if fs::metadata(evidence.join("payload-launch.log"))
                .map_err(|error| error.to_string())?
                .len()
                > 16 * 1024 * 1024
            {
                return Err(
                    "Payload wrapper log exceeded 16 MiB; issued-box stop required.".into(),
                );
            }
            if budget_tick.elapsed() > Duration::from_secs(1) {
                inventory(&file_root)?;
                budget_tick = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !observed {
            return Err("Target lifetime not positively observed in native box membership; capture incomplete.".into());
        }
        verify_roots(&api.roots(&name)?, &name, &file_root)?;
        verify_policy(&api, &name, &policy)?;
        if !api.members(&name, &roots, earliest)?.is_empty() {
            return Err("Box not quiescent at checkpoint.".into());
        }
        journal(&record, "capturing", &result, &file_root)?;
        let after = snapshot(&file_root)?;
        for (path, (bytes, hash)) in &after {
            if before_files.get(path) != Some(&(*bytes, hash.clone())) {
                result.files.push(CapturedFile {
                    path: path.to_string_lossy().into_owned(),
                    bytes: *bytes,
                    sha256: hash.clone(),
                    pal_rule: String::new(),
                    logical_host_path: logical_file(path, &file_root).unwrap_or_default(),
                    deletion_state: "present".into(),
                });
            }
        }
        for (path, (bytes, hash)) in before_files
            .iter()
            .filter(|(path, _)| !after.contains_key(*path))
        {
            result.files.push(CapturedFile {
                path: path.to_string_lossy().into_owned(),
                bytes: *bytes,
                sha256: hash.clone(),
                pal_rule: String::new(),
                logical_host_path: logical_file(path, &file_root).unwrap_or_default(),
                deletion_state: "absentSincePreviousCheckpoint".into(),
            });
        }
        let after_registry = registry::capture(
            &api,
            &roots,
            &name,
            &file_root,
            evidence,
            hive.as_ref(),
            "after",
        )?;
        result.registry = after_registry
            .values
            .iter()
            .filter(|value| !before_registry.values.contains(value))
            .cloned()
            .collect();
        for value in before_registry.values.iter().filter(|old| {
            !after_registry.values.iter().any(|now| {
                now.logical_key.eq_ignore_ascii_case(&old.logical_key)
                    && now.name.eq_ignore_ascii_case(&old.name)
            })
        }) {
            let mut missing = value.clone();
            missing.deletion_state = "absentSincePreviousCheckpoint".into();
            result.registry.push(missing);
        }
        write_new_json(&evidence.join("registry-before.json"), &before_registry)?;
        write_new_json(&evidence.join("registry-after.json"), &after_registry)?;
        let hive_path = file_root.join("RegHive");
        if hive_path.exists() {
            result
                .registry_artifacts
                .push(hive_path.to_string_lossy().into_owned());
        }
        generate_rules(&mut result, request, &after_registry, &data)?;
        if result.exit_code != Some(0) {
            return Err(format!(
                "Payload wrapper exit {:?}; capture incomplete",
                result.exit_code
            ));
        }
        if !api.members(&name, &roots, earliest)?.is_empty() {
            return Err("Box became active during checkpoint.".into());
        }
        journal(&record, "checkpointComplete", &result, &file_root)?;
        Ok(())
    })();
    if let Err(error) = run {
        result.diagnostics.push(error);
    }
    if configured {
        let cleanup = (|| -> Result<(), String> {
            let roots = api.roots(&name)?;
            verify_roots(&roots, &name, &file_root)?;
            if !verified {
                return Err(
                    "Partial setup never established a full lease; configuration retained.".into(),
                );
            }
            if !api.members(&name, &roots, earliest)?.is_empty() {
                controls.run(&start, &[format!("/box:{name}"), "/terminate".into()], 15)?;
                if !api.members(&name, &roots, earliest)?.is_empty() {
                    return Err("Issued box remains active; configuration retained.".into());
                }
            }
            verify_roots(&api.roots(&name)?, &name, &file_root)?;
            if !api.members(&name, &roots, earliest)?.is_empty() {
                return Err("Box restarted before removal; retained.".into());
            }
            controls.run(&ini, &["set".into(), name.clone(), "*".into()], 30)?;
            controls.run(&start, &["/reload".into()], 30)?;
            if lines(&controls.run(&ini, &["query".into(), "*".into()], 30)?)
                .iter()
                .any(|box_name| box_name.eq_ignore_ascii_case(&name))
            {
                return Err("Config removal not confirmed by readback.".into());
            }
            Ok(())
        })();
        match cleanup {
            Ok(()) => result.cleanup_succeeded = true,
            Err(error) => result
                .diagnostics
                .push(format!("Recovery retained: {error}")),
        }
    }
    result.complete = result.cleanup_succeeded
        && !result.timed_out
        && result.exit_code == Some(0)
        && result.diagnostics.is_empty();
    journal(
        &record,
        if result.complete {
            "completeEvidenceRetained"
        } else {
            "incompleteRecoveryRetained"
        },
        &result,
        &file_root,
    )?;
    write_new_json(&evidence.join("capture-result.json"), &result)?;
    Ok(result)
}

struct Controls<'a> {
    directory: &'a Path,
    evidence: &'a Path,
    sequence: u32,
}
impl Controls<'_> {
    fn run(&mut self, exe: &Path, args: &[String], seconds: u64) -> Result<String, String> {
        self.sequence += 1;
        let log = self
            .evidence
            .join(format!("control-{:03}.log", self.sequence));
        let mut child = spawn(exe, args, self.directory, &log)?;
        let deadline = Instant::now() + Duration::from_secs(seconds);
        loop {
            if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                if !status.success() {
                    return Err(format!("Control exited {status}; {}", log.display()));
                }
                break;
            }
            if Instant::now() >= deadline
                || fs::metadata(&log).map_err(|error| error.to_string())?.len() > 2 * 1024 * 1024
            {
                let pid = child.id();
                let _ = child.kill();
                let until = Instant::now() + Duration::from_secs(2);
                while Instant::now() < until {
                    if child
                        .try_wait()
                        .map_err(|error| error.to_string())?
                        .is_some()
                    {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                return Err(format!("Owned control wrapper PID {pid} exceeded time/output bounds; config/evidence retained."));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut bytes = Vec::new();
        File::open(&log)
            .map_err(|error| error.to_string())?
            .take(2 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > 2 * 1024 * 1024 {
            return Err("Control log exceeds 2 MiB".into());
        }
        if bytes.starts_with(&[0xff, 0xfe]) {
            if !bytes.len().is_multiple_of(2) {
                return Err("Malformed control UTF-16".into());
            }
            String::from_utf16(
                &bytes[2..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .map_err(|_| "Malformed control UTF-16".into())
        } else {
            Ok(String::from_utf8_lossy(
                &bytes
                    .iter()
                    .copied()
                    .filter(|byte| *byte != 0)
                    .collect::<Vec<_>>(),
            )
            .into_owned())
        }
    }
}
fn spawn(exe: &Path, args: &[String], cwd: &Path, log: &Path) -> Result<Child, String> {
    let output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(log)
        .map_err(|error| error.to_string())?;
    let errors = output.try_clone().map_err(|error| error.to_string())?;
    Command::new(exe)
        .args(args)
        .current_dir(cwd)
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(errors)
        .spawn()
        .map_err(|error| error.to_string())
}
fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}
fn settings(name: &str, root: &Path) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    for (key, value) in [
        ("ConfigLevel", "10"),
        ("Enabled", "y"),
        ("AutoDelete", "n"),
        ("AutoRecover", "n"),
        ("RecoverFolder", ""),
        ("BlockNetworkFiles", "y"),
        ("ClosedFilePath", "InternetAccessDevices"),
        ("ClosedIpcPath", BLOCKED_IPC[0]),
        ("ClosedClsid", CACHE_CLSID),
        ("NetworkAccess", "*,Block"),
        ("DropAdminRights", "y"),
        ("AutoExec", ""),
        ("UseFileDeleteV2", "n"),
        ("UseRegDeleteV2", "n"),
        ("UseVolumeSerialNumbers", "n"),
        ("CopyLimitKb", "8388608"),
        ("NotifyDirectAccessDenied", "n"),
        ("AllowNetworkAccess", "n"),
        ("NoSecurityIsolation", "n"),
        ("NoSysCallHooks", "n"),
        ("NoSysCallCheck", "n"),
        ("AllowRawDiskAccess", "n"),
        ("UseRuleSpecificity", "n"),
    ] {
        values.insert(key.into(), value.into());
    }
    values.insert("FileRootPath".into(), root.to_string_lossy().into_owned());
    values.insert(
        "KeyRootPath".into(),
        format!("\\Registry\\User\\AppWrap_{name}"),
    );
    values.insert("IpcRootPath".into(), format!("\\Sandbox\\AppWrap\\{name}"));
    values
}
fn verify_roots(roots: &Roots, name: &str, root: &Path) -> Result<(), String> {
    if !native::same(&native::dos_path(&roots.file)?, &root.to_string_lossy())
        || !native::same(&roots.key, &format!("\\Registry\\User\\AppWrap_{name}"))
        || !native::same(&roots.ipc, &format!("\\Sandbox\\AppWrap\\{name}"))
    {
        return Err("Native box roots differ from the issued lease".into());
    }
    Ok(())
}
fn known_edge_denial(values: &[String]) -> Result<Option<String>, String> {
    let path = format!(
        r"{}\Microsoft\Edge\User Data\Default\Secure Preferences",
        known_folder(0x1c)?
    );
    let allowed = format!("msedge.exe,{path}");
    let mut present = false;
    for value in values.iter().filter(|value| !value.is_empty()) {
        if !value.eq_ignore_ascii_case(&allowed) {
            return Err("Unqualified inherited NormalFilePath rule".into());
        }
        present = true;
    }
    Ok(present.then_some(path))
}
fn verify_policy(api: &Api, name: &str, policy: &BTreeMap<String, String>) -> Result<(), String> {
    for (key, expected) in policy {
        let values = api.effective(name, key)?;
        let actual = values
            .iter()
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>();
        if expected.is_empty() {
            if !actual.is_empty() {
                return Err(format!("Forbidden effective setting {key}"));
            }
        } else if matches!(
            key.as_str(),
            "ClosedFilePath" | "ClosedIpcPath" | "ClosedClsid"
        ) {
            if !actual
                .iter()
                .any(|value| value.eq_ignore_ascii_case(expected))
            {
                return Err("Network deny token missing".into());
            }
        } else if key == "UseRuleSpecificity" {
            if !actual
                .first()
                .is_some_and(|value| value.eq_ignore_ascii_case("n"))
            {
                return Err("Effective specificity policy differs".into());
            }
        } else if actual.len() != 1
            || !(native::same(actual[0], expected)
                || (key == "FileRootPath"
                    && native::dos_path(actual[0])
                        .is_ok_and(|value| native::same(&value, expected))))
        {
            return Err(format!("Effective setting mismatch: {key}"));
        }
    }
    let file_denies = api.effective(name, "ClosedFilePath")?;
    let ipc_denies = api.effective(name, "ClosedIpcPath")?;
    let clsid_denies = api.effective(name, "ClosedClsid")?;
    for (required, actual) in [
        (BLOCKED_FILES.as_slice(), &file_denies),
        (BLOCKED_IPC.as_slice(), &ipc_denies),
    ] {
        for value in required {
            if !actual.iter().any(|entry| entry.eq_ignore_ascii_case(value)) {
                return Err("Issued access deny missing from effective policy".into());
            }
        }
    }
    for (key, allowed, denied) in [
        ("OpenFilePath", &BLOCKED_FILES[1..2], &file_denies),
        ("OpenPipePath", &BLOCKED_FILES[2..3], &file_denies),
        ("OpenIpcPath", BLOCKED_IPC.as_slice(), &ipc_denies),
        (
            "OpenClsid",
            std::slice::from_ref(&CACHE_CLSID),
            &clsid_denies,
        ),
    ] {
        for value in api
            .effective(name, key)?
            .iter()
            .filter(|value| !value.is_empty())
        {
            if !allowed
                .iter()
                .any(|entry| value.eq_ignore_ascii_case(entry))
                || !denied.iter().any(|entry| value.eq_ignore_ascii_case(entry))
            {
                return Err(format!("Unqualified inherited access rule: {key}"));
            }
        }
    }
    if let Some(edge) = known_edge_denial(&api.effective(name, "NormalFilePath")?)? {
        if !file_denies.iter().any(|value| {
            native::same(value, &edge)
                || native::dos_path(value).is_ok_and(|path| native::same(&path, &edge))
        }) {
            return Err("Inherited Edge preference rule lacks exact effective deny".into());
        }
    }
    if api
        .effective(name, "BreakoutDocumentProcess")?
        .iter()
        .any(|value| !value.is_empty() && !value.eq_ignore_ascii_case("explorer.exe,y"))
    {
        return Err("Unqualified inherited breakout document process".into());
    }
    for key in [
        "OpenKeyPath",
        "OpenWinClass",
        "OpenConfPath",
        "OpenCredentials",
        "BreakoutProcess",
        "BreakoutFolder",
        "BreakoutDocument",
        "ForceProcess",
        "ForceFolder",
        "StartProgram",
        "StartService",
        "RunCommand",
        "RunStartCommand",
        "RunRecoverCommand",
        "RunDeleteCommand",
        "ReadFilePath",
        "ReadKeyPath",
        "NormalKeyPath",
        "InternetAccess",
        "UnrestrictedSCM",
        "OpenProtectedStorage",
    ] {
        if api
            .effective(name, key)?
            .iter()
            .any(|value| !value.is_empty())
        {
            return Err(format!("Inherited host access requires separate qualification: {key}; no weakening attempted."));
        }
    }
    for key in ["UseSecurityMode", "RestrictDevices", "UsePrivacyMode"] {
        if api
            .effective(name, key)?
            .iter()
            .any(|value| !value.is_empty() && !value.eq_ignore_ascii_case("n"))
        {
            return Err(format!(
                "Stronger inherited mode is unsupported, preserved: {key}"
            ));
        }
    }
    let network = api.effective("TemplateNetworkPaths", "ClosedFilePath")?;
    for required in [
        "\\Device\\afd*",
        "\\Device\\ip",
        "\\Device\\ip6",
        "\\Device\\udp",
        "\\Device\\udp6",
        "\\Device\\tcp",
        "\\Device\\tcp6",
        "\\Device\\http\\*",
        "\\Device\\rawip",
        "\\Device\\rawip6",
        "\\Device\\nsi",
    ] {
        if !network
            .iter()
            .any(|value| value.eq_ignore_ascii_case(required))
        {
            return Err("Network deny template differs from the fixed cohort".into());
        }
    }
    Ok(())
}
fn random_box() -> Result<String, String> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(
            provider: *mut std::ffi::c_void,
            data: *mut u8,
            size: u32,
            flags: u32,
        ) -> i32;
    }
    let mut bytes = [0u8; 15];
    if unsafe { BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), 15, 2) } != 0 {
        return Err("OS nonce unavailable".into());
    }
    Ok(format!("AW_{}", &hex::encode_upper(bytes)[..29]))
}
fn write_new_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    if bytes.len() > 128 * 1024 * 1024 {
        return Err("Evidence exceeds 128 MiB".into());
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    file.write_all(&bytes).map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    if fs::read(path).map_err(|error| error.to_string())? != bytes {
        return Err("Evidence readback differs".into());
    }
    Ok(())
}
fn inventory(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut pending = vec![(root.to_path_buf(), 0)];
    let mut files = Vec::new();
    let mut bytes = 0u64;
    let mut entries = 0;
    while let Some((directory, depth)) = pending.pop() {
        if depth > 64 {
            return Err("Capture depth exceeded".into());
        }
        let _pin = native::pin_directories(&directory)?;
        for entry in fs::read_dir(&directory).map_err(|error| error.to_string())? {
            entries += 1;
            if entries > MAX_FILES * 2 {
                return Err("Capture entry budget exceeded".into());
            }
            let path = entry.map_err(|error| error.to_string())?.path();
            let metadata = fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err("Box reparse entry refused".into());
            }
            if metadata.is_dir() {
                pending.push((path, depth + 1));
            } else if metadata.is_file() {
                if path.parent() == Some(root)
                    && path.file_name().is_some_and(|name| {
                        name.to_string_lossy()
                            .to_ascii_lowercase()
                            .starts_with("reghive")
                    })
                {
                    continue;
                }
                bytes = bytes
                    .checked_add(metadata.len())
                    .ok_or("Capture length overflow")?;
                if files.len() >= MAX_FILES
                    || metadata.len() > 512 * 1024 * 1024
                    || bytes > MAX_BYTES
                {
                    return Err("Capture file/byte budget exceeded".into());
                }
                files.push(path);
            } else {
                return Err("Unknown box entry".into());
            }
        }
    }
    Ok(files)
}
fn snapshot(root: &Path) -> Result<BTreeMap<PathBuf, (u64, String)>, String> {
    let mut result = BTreeMap::new();
    for path in inventory(root)? {
        let (_, hash, bytes) = native::hash_file(&path)?;
        result.insert(path, (bytes, hash));
    }
    Ok(result)
}
pub(super) fn within_key(key: &str, scope: &str) -> bool {
    key.eq_ignore_ascii_case(scope)
        || (key
            .get(..scope.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scope))
            && key.as_bytes().get(scope.len()) == Some(&b'\\'))
}
fn logical_file(path: &Path, root: &Path) -> Option<String> {
    let relative = path
        .strip_prefix(root)
        .ok()?
        .to_string_lossy()
        .replace('/', "\\");
    let parts = relative.split('\\').collect::<Vec<_>>();
    if parts.len() < 3 {
        return None;
    }
    if parts[0].eq_ignore_ascii_case("drive")
        && parts[1].len() == 1
        && parts[1].as_bytes()[0].is_ascii_alphabetic()
    {
        return Some(format!(
            "{}:\\{}",
            parts[1].to_ascii_uppercase(),
            parts[2..].join("\\")
        ));
    }
    if parts[0].eq_ignore_ascii_case("user") {
        let csidl = if parts[1].eq_ignore_ascii_case("current") {
            0x28
        } else if parts[1].eq_ignore_ascii_case("all") {
            0x23
        } else {
            return None;
        };
        return known_folder(csidl)
            .ok()
            .map(|base| format!("{base}\\{}", parts[2..].join("\\")));
    }
    None
}
fn known_folder(csidl: i32) -> Result<String, String> {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetFolderPathW(
            window: *mut std::ffi::c_void,
            folder: i32,
            token: *mut std::ffi::c_void,
            flags: u32,
            path: *mut u16,
        ) -> i32;
    }
    let mut path = [0u16; 260];
    if unsafe {
        SHGetFolderPathW(
            std::ptr::null_mut(),
            csidl,
            std::ptr::null_mut(),
            0,
            path.as_mut_ptr(),
        )
    } != 0
    {
        return Err("OS known folder unavailable".into());
    }
    let length = path
        .iter()
        .position(|unit| *unit == 0)
        .ok_or("OS known folder truncated")?;
    String::from_utf16(&path[..length]).map_err(|_| "OS known folder encoding".into())
}
fn validate_scopes(request: &SandboxieCaptureRequest) -> Result<(), String> {
    if request.file_scopes.len() > 64 || request.registry_scopes.len() > 64 {
        return Err("At most 64 scopes each".into());
    }
    let mut unique = BTreeSet::new();
    let state_roots = [
        known_folder(0x1a)?,
        known_folder(0x1c)?,
        known_folder(0x23)?,
    ];
    let reserved = |part: &str| {
        [
            "microsoft",
            "windows",
            "packages",
            "temp",
            "appwrap",
            "sandboxie",
            "classes",
            "policies",
            "registeredapplications",
            "clients",
            "environment",
            "software",
            "documents",
            "desktop",
            "downloads",
            "public",
            "programs",
            "start menu",
        ]
        .iter()
        .any(|name| part.eq_ignore_ascii_case(name))
    };
    let safe_component = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && !part.ends_with(['.', ' '])
            && !part.chars().any(|ch| {
                ch.is_control()
                    || matches!(
                        ch,
                        ':' | '*' | '?' | '<' | '>' | '|' | '"' | '%' | '[' | ']'
                    )
            })
    };
    for path in &request.file_scopes {
        if path.len() < 4
            || path.as_bytes().get(1) != Some(&b':')
            || !path.as_bytes()[0].is_ascii_alphabetic()
            || path.ends_with(['\\', '/'])
            || path.contains(['\r', '\n', '%', '"', '*', '?'])
            || path
                .split(['\\', '/'])
                .any(|part| part == ".." || part == ".")
        {
            return Err("File scopes must be literal app-state subdirectories".into());
        }
        let relative = state_roots.iter().find_map(|root| {
            path.get(..root.len()).filter(|prefix| native::same(prefix,root))
                .and_then(|_| path.get(root.len()..)).and_then(|suffix| suffix.strip_prefix('\\'))
        }).ok_or("File scope must be an app-private subdirectory of AppData, LocalAppData or ProgramData")?;
        if relative
            .split('\\')
            .any(|part| !safe_component(part) || reserved(part))
        {
            return Err(
                "Shared/system/control file scope refused; select a private application folder"
                    .into(),
            );
        }
        if !unique.insert(path.to_ascii_lowercase()) {
            return Err("Duplicate file scope".into());
        }
    }
    for key in &request.registry_scopes {
        if !key.starts_with("HKCU\\Software\\")
            || key.split('\\').count() < 3
            || key.contains(['\r', '\n', '[', ']', '%', '"', '/'])
            || key.ends_with('\\')
        {
            return Err("Declare exact HKCU Software app-key scopes".into());
        }
        let parts = key.split('\\').skip(2).collect::<Vec<_>>();
        if parts
            .iter()
            .any(|part| !safe_component(part) || reserved(part))
        {
            return Err("Shared/system/control registry scope refused".into());
        }
    }
    for (index, left) in request.registry_scopes.iter().enumerate() {
        if request
            .registry_scopes
            .iter()
            .skip(index + 1)
            .any(|right| within_key(left, right) || within_key(right, left))
        {
            return Err("Duplicate/overlapping registry scopes refused".into());
        }
    }
    for (index, left) in request.file_scopes.iter().enumerate() {
        for right in request.file_scopes.iter().skip(index + 1) {
            if within_key(left, right) || within_key(right, left) {
                return Err("Overlapping file scopes refused".into());
            }
        }
    }
    Ok(())
}
fn generate_rules(
    result: &mut SandboxieCaptureResult,
    request: &SandboxieCaptureRequest,
    registry: &registry::Snapshot,
    data: &Path,
) -> Result<(), String> {
    let name = Path::new(&request.payload)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Payload filename is not Unicode")?;
    if name.contains(['\r', '\n', '%', '[', ']']) {
        return Err("Payload name cannot be represented in PAL".into());
    }
    let mut ini = format!("[Launch]\r\nProgramExecutable={name}\r\nWaitForProgram=true\r\n\r\n");
    if !request.file_scopes.is_empty() {
        ini.push_str("[DirectoriesMove]\r\n");
    }
    for (index, scope) in request.file_scopes.iter().enumerate() {
        let storage = format!("CaptureDirectory{}", index + 1);
        let destination = data.join(&storage);
        fs::create_dir(&destination).map_err(|error| error.to_string())?;
        let portable_scope = portable_scope(scope)?;
        let mut count = 0;
        for file in result.files.iter_mut().filter(|file| {
            file.deletion_state == "present" && within_key(&file.logical_host_path, scope)
        }) {
            let relative = file
                .logical_host_path
                .get(scope.len()..)
                .unwrap_or("")
                .trim_start_matches('\\');
            if relative.is_empty() || relative.split('\\').any(|part| part == ".." || part == ".") {
                return Err("Observed mapping escaped exact app scope".into());
            }
            let target = destination.join(relative);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            let (mut input, hash, bytes) = native::hash_file(Path::new(&file.path))?;
            if hash != file.sha256 || bytes != file.bytes {
                return Err("Observation changed before portable copy".into());
            }
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
                .map_err(|error| error.to_string())?;
            std::io::copy(&mut input, &mut output).map_err(|error| error.to_string())?;
            output.sync_all().map_err(|error| error.to_string())?;
            drop(output);
            if native::hash_file(&target)?.1 != file.sha256 {
                return Err("Portable copy readback differs".into());
            }
            file.pal_rule = format!("{storage}={portable_scope}");
            count += 1;
        }
        if count == 0 {
            result
                .diagnostics
                .push(format!("Declared app folder not observed: {scope}"));
        } else {
            ini.push_str(&format!("{storage}={portable_scope}\r\n"));
        }
    }
    if !request.registry_scopes.is_empty() {
        ini.push_str("\r\n[Activate]\r\nRegistry=true\r\n\r\n[RegistryKeys]\r\n");
    }
    for (index, scope) in request.registry_scopes.iter().enumerate() {
        if !registry.keys.iter().any(|key| within_key(key, scope)) {
            result
                .diagnostics
                .push(format!("Declared registry scope not observed: {scope}"));
            continue;
        }
        let name = format!("CaptureRegistry{}", index + 1);
        registry::write_reg(
            &data.join("settings").join(format!("{name}.reg")),
            scope,
            registry,
        )?;
        ini.push_str(&format!("{name}={scope}\r\n"));
    }
    let unmapped = result
        .files
        .iter()
        .filter(|file| {
            !file.logical_host_path.is_empty()
                && !request
                    .file_scopes
                    .iter()
                    .any(|scope| within_key(&file.logical_host_path, scope))
        })
        .count();
    if unmapped > 0 {
        result.diagnostics.push(format!(
            "{unmapped} observed changes outside declared ownership; no rules inferred."
        ));
    }
    if result
        .files
        .iter()
        .any(|file| file.deletion_state != "present")
        || result
            .registry
            .iter()
            .any(|value| value.deletion_state != "present")
    {
        result.diagnostics.push("Deletion observations require separate reviewed semantics; no deletion rules inferred.".into());
    }
    if request.file_scopes.is_empty() && request.registry_scopes.is_empty() {
        result
            .diagnostics
            .push("No app-owned scopes declared; evidence only.".into());
    }
    result.launcher_ini = ini.clone();
    let path = data
        .parent()
        .ok_or("Evidence parent missing")?
        .join("Launcher.ini");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    file.write_all(ini.as_bytes())
        .map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    Ok(())
}
fn portable_scope(path: &str) -> Result<String, String> {
    for (csidl, token) in [
        (0x1a, "%APPDATA%"),
        (0x1c, "%LOCALAPPDATA%"),
        (0x23, "%ALLUSERSPROFILE%"),
        (0x28, "%USERPROFILE%"),
    ] {
        let base = known_folder(csidl)?;
        if within_key(path, &base) && path.len() > base.len() {
            return Ok(format!("{token}{}", &path[base.len()..]));
        }
    }
    Err("Declared folder cannot be expressed with a qualified PAL known-folder token; no absolute-machine path rule generated.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request() -> SandboxieCaptureRequest {
        SandboxieCaptureRequest {
            installation_directory: String::new(),
            payload: String::new(),
            arguments: Vec::new(),
            observation_root: String::new(),
            timeout_seconds: 10,
            box_name: None,
            expected_start_sha256: None,
            expected_payload_sha256: None,
            file_scopes: Vec::new(),
            registry_scopes: Vec::new(),
        }
    }
    #[test]
    fn existing_box_names_never_mint_leases() {
        let mut req = request();
        req.box_name = Some("DefaultBox".into());
        assert!(capture(&req).unwrap_err().contains("provider-issued"));
    }
    #[test]
    fn imported_request_without_payload_hash_refuses_before_loading() {
        assert!(capture(&request())
            .unwrap_err()
            .contains("before native API loading"));
    }
    #[test]
    fn scope_boundaries_do_not_include_neighboring_apps() {
        assert!(within_key(
            "HKCU\\Software\\Demo\\Child",
            "HKCU\\Software\\Demo"
        ));
        assert!(!within_key(
            "HKCU\\Software\\DemoOther",
            "HKCU\\Software\\Demo"
        ));
    }
    #[test]
    fn scope_rules_are_contained_and_machine_registry_is_not_inferred() {
        let mut req = request();
        req.registry_scopes = vec!["HKLM\\Software\\Demo".into()];
        assert!(validate_scopes(&req).is_err());
        req.registry_scopes = vec!["HKCU\\Software\\Demo".into()];
        req.file_scopes = vec![
            "C:\\Users\\Owner\\Demo".into(),
            "C:\\Users\\Owner\\Demo\\Child".into(),
        ];
        assert!(validate_scopes(&req).is_err());
    }
    #[test]
    fn program_relative_mapping_does_not_add_an_extra_app_directory() {
        assert_eq!(
            logical_file(
                Path::new("C:\\Owned\\drive\\C\\Demo\\state.txt"),
                Path::new("C:\\Owned")
            )
            .unwrap(),
            "C:\\Demo\\state.txt"
        );
    }
}
