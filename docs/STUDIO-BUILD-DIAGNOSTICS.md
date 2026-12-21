# Studio build error contract

The desktop Tauri commands `compile_package` and `build_portable` reject
completed invocations with a schema-versioned diagnostic. Their success
payloads are unchanged. Startup/transport and malformed invocation errors can
still be strings from Tauri. The `compile_portable` compatibility alias,
CLI, MCP, and the separate readiness and analysis commands are unchanged.

| Field | Meaning |
|---|---|
| `schemaVersion` | Integer `1`. |
| `severity` | `error`, or `info` for a reported cancellation. |
| `code` | Stable category from `appwrap_core::Error::code()`, or `worker_failed` when a blocking task cannot be joined. |
| `component` | `windows_installer`, `portable_apps`, or `combined`. A combined error does not imply which half failed. |
| `message` | Concise display text. |
| `suggestion` | A next step for the operator. |
| `setting` | Optional known field, currently `format`, `runtimeTemplate`, or `output`. Missing does not imply a specific setting. |
| `details` | Optional local technical text. Best-effort redaction, control stripping, and a 768-byte UTF-8 limit. Parse errors report locations without echoing configuration text. |

Render these values as text, not HTML. A supported failure writes one
timestamped entry to the existing local `run.log` when possible. A log
failure does not hide the original diagnostic or trigger a retry. Messages
may contain local paths and should be reviewed before sharing. AppWrap may
refer to a retained external-tool log, but this adapter does not read, copy,
or open it. Do not infer recovery, cancellation coverage, or build stages
from the diagnostic category alone.
