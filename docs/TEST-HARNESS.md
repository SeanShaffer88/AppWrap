# Runtime package observation

Package testing is a separate explicit action. Builds never launch packaged applications. Choose isolated execution with an existing Sandboxie-Plus installation, or separately acknowledge direct host observation. Redirecting environment variables and using disposable folders does not create an isolation boundary. Requested isolation is refused when required tools/configuration are unavailable; it never falls back to the host.

## What is observed

The harness copies the package into a unique scratch tree (50,000 entries, 40 directory levels, 20 GiB). It creates redirected profile and temporary directories, resolves the root launcher, and takes before/after SHA-256 file snapshots of exactly the package copy, redirected profile and temporary roots. An optional registry provider snapshots the requested host registry roots, normally HKCU\Software and HKLM\Software.

These observations cannot see every host write or establish confinement. Both host and isolated runs record that limitation in `coverageIssues`; otherwise clean limited observations are **Incomplete**. `boundary` identifies HostObservation or Isolated, and `observationBackend` identifies host or sandboxie. Blocking network file access is not a claim of general network isolation.

For direct host observation, an owned suspended Windows process joins a non-breakaway job before resuming. Final snapshots wait for tracked job descendants, including children whose root process already exited. The default timeout is60 seconds. Timeout/cancellation stops only owned processes. Service/broker work outside that job is outside the tracking claim; incomplete tracking must remain explicit. Native ABI/job behavior has not been qualified by source inspection.

For isolated execution, a unique `AW_<GUID>` box is configured only through the supported SbieIni tool. Every set/reload/readback is bounded and checked before launch. `Start /box:<owned> /listpids` checks complete boxed membership before final observation; timeout/cancellation terminates only that owned box. Effective global Sandboxie templates and arbitrary other host locations remain outside filesystem coverage. No direct global-INI append is used.

Registry denied reads, enumeration/read errors and depth exhaustion become coverage issues. Capture is bounded to12 levels,50,000 keys,500,000 values, conservative32 MiB retained data and256 detailed issues plus a summary. Budget exhaustion stops capture with explicit loss of coverage. Unsupported boxed-hive decoding is reported as unobserved; the provider does not silently load a hive into HKLM or present an empty snapshot as success.

## Verdict and cleanup

Detected profile/registry leakage, timeouts and process failures remain **Fail**. Otherwise incomplete coverage/lifetime or unexpected required cleanup failure/uncertainty produces **Incomplete**. **Pass** requires the advertised observation and required operation to be complete; it cannot mean zero escaped writes when other host paths were not observed. An intentional supported keep-scratch policy is distinct from failed cleanup.

The report contains `boundary`, `coverageIssues`, `lifetimeComplete` and `cleanup` alongside file/registry changes. Cleanup has a status, retained paths and warnings. Configuration is removed only for the recorded owned box; uncertain active/configuration state is retained for review. File cleanup never claims removal without evidence. Existing Fail remains Fail with its cleanup evidence.

Failure/cancellation preserves the original primary exception. `OperationCleanup.GetOutcome(error)` exposes secondary cleanup evidence, including native stop/query failures. The selected report path receives an attempted durable Incomplete partial report even when observation never produced a full result. If writing that partial report fails, its persistence error is attached without replacing cancellation/failure.

## Verification status

The November28 remediation has undergone source review. Native process jobs, real Sandboxie configuration/lifetime, registry coverage/resource bounds, adverse cleanup, partial-report persistence, GUI/CLI rendering and actual packaged applications remain unexecuted until the controller opens comprehensive final verification. Authored regression source is not a passing test result. Older suite results apply to their original source snapshots.
