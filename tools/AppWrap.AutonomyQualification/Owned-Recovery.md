# Explicit owned recovery qualification

Development-only source; not built or run. The ordinary unit suite never invokes this runner. It has no vendor application mode, host installer route, arbitrary registry path, production fault flag, or global process termination.

After the complete source gate, the test executable accepts exactly these explicit four-argument operations:

```
AppWrap.Tests --prepare-owned-portabilization <configuration.json> <reviewed-SHA256> --trusted-owned
AppWrap.Tests --run-owned-portabilization <prepared.json> <reviewed-SHA256> --trusted-owned
```

Preparation uses the public PAL compiler and current exact runtime producers. It copies a complete reviewed original GUID-bound fixture PAF package and pinned PAL backend to a NEW local `aw-owned-<32hexOwner>` root of at most110 characters. It preserves the original captured template/custom source. Only its new private clones replace launcher/profile configuration. It compiles eleven variants: normal plus four durable pauses for each of string/DWORD rules, and one normal parent-cleanup variant. The31 scenarios reuse these byte-identical variants. Preparation grants no execution authority; review the resulting `prepared.json` SHA and full captured inventory before the separate run operation.

The camelCase schema1 configuration has these exact fields (all identities are actual reviewed inputs, never illustrative hashes):

- `owner`, `fixtureRunId`: distinct32hex run identities; `appName`: `AWAutonomy<fixtureRunId>`; `mainExecutable`: `App/Payload/bin/<appName>.exe`.
- `preparedRoot`: NEW short local root above; `nativeInstallationDirectory`: the actual installed supported Sandboxie directory.
- `package`, `palBackend`: `{root,files:[{path,sha256,bytes}]}` complete bounded no-reparse inventories. The package must contain the original prepared native fixture, real appinfo/installer/launcher metadata and captured artwork. Input roots must be separate from the new output. No network preparation or engine substitution occurs.
- `assemblyPins`: exact loaded AppWrap.Tests, AppWrap.Build, AppWrap.Core and AppWrap.Generators SHA256 values, keyed by assembly name. These pin the only reflection adapter targets.
- `systemTools`: exactly `reg.exe` and `cmd.exe`, each `{path,sha256}`, at the selected Windows SystemDirectory paths. `nativeTools`: complete `{path,sha256}` entries reported by provider readiness, including the exact SbieDll in `nativeInstallationDirectory`. All are rehashed before execution.
- `valueProducerSource`, `parentProducerSource`, `compositionSource`: `{path,sha256}` for the exact current producer source files. The currently frozen value-producer v1 source SHA is recorded in the external source packet; future changes require renewed source/config review.

All JSON decoding rejects unknown members and caps depth/bytes. The full preparation output membership, inputs, generated source, normal/instrumented launchers and source hashes are bound in `prepared.json`. Each explicit run claims that preparation once. Source/config hashes require independent review; neither JSON nor a producer comment imports production trust.

The31 closed scenarios are20 interruptions (five typed original states across Prepared/Applied/PortableSaved/Restored), nine refusal cases, and two parent-ownership cases. Original states cover string/DWORD present/absent and string over a DWORD original. Refusals cover wrong machine/user/package, live owner, reused PID creation, corrupt digest, conflicting current state, missing original key, and unsupported REG_BINARY original. Refusal assertions require a normal nonzero exit and unchanged exact target/neighbor, retained journal and current backup where a journal exists. Missing/unsupported original states must refuse before mutation. Empty preexisting registry/directory parents survive two launches; newly created empty parents must be removed. No whole-key shared automation is added.

Fault instrumentation is confined to private captured Custom.nsh clones. It requires the exact generated UTF8 SHA, v1 producer identity, exact rule and one unique marker for each of the four durable phases. A bounded active-test pause writes a unique marker after the producer's successful durable write. The observer reads only the known owned box root. It verifies pinned loaded native-adapter signatures, exact issued lease object/owner/all roots, native PID creation, held OS creation time, complete PAL image path and artifact SHA twice before terminating only that held process handle. A wrong-creation negative must refuse with zero termination calls. No executable-name kill or global termination occurs. Successful recovery then executes the normal uninstrumented launcher and proves typed current-frame data plus exact original restoration/neighbor preservation.

The original Probe optional adjacent `owned-value-mode.ini` is generated only in these private clones. Its run identity and small closed values select a fixed app-specific SharedSetting and optional fixed parent leaf; it cannot name a registry/file destination. It exits normally after500ms for bounded repeated launches. Every write still follows the existing positive injected Sandboxie/creation/run guard. Default installer/archive/native/negative fixtures contain no such file and retain their previous behavior.

Every system registry/directory setup/query runs inside the issuing provider's exact owned box. Host checks only inspect the exact unique fixture namespace; a collision/uncertain query refuses without cleanup. Only TEMP/TMP are overridden. Captures require quiescence and no registry/file coverage issue. Private results retain observed exits, identities, checkpoints, exact frame bytes and cleanup outcomes before the box is released. Cancellation first awaits the owned run's stop and preserves the primary error if cleanup also fails. An unknown/failed observation never becomes PASS. These are declared original-fixture recovery cases, not a guarantee for arbitrary apps, all writes, malicious concurrent administrators or every Windows configuration.
