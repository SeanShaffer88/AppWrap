# Owned native child launch

`ProcessRunner.RunAsync` retains its original six-argument public signature and
`ProcessResult(int ExitCode, string Log)`. Internal root-exit, isolated list and
isolated raw routes share the same Windows child owner. Importing the module does
not create a job, pipe, process, thread or timer. No new runtime dependency exists.

Windows 10 or later is required. The child is born suspended in a private unnamed
kill-on-close job through `PROC_THREAD_ATTRIBUTE_JOB_LIST`. The parent confirms
membership in that exact job, registers an event wait and both output drains,
closes its child-only pipe endpoints, checks cancellation and resumes exactly one
creation suspension. Unsupported job nesting or attributes fail closed. There is
no `Process.Start`, shell, elevation or breakaway fallback in this runner.

The startup handle list contains exactly stdin/read, stdout/write and stderr/write.
It excludes the job, process, primary thread, completion port, parent pipe readers
and unrelated inheritable handles. Two local random named-pipe pairs use managed
asynchronous readers, current-user-only protection and first-instance enforcement.
Both peers are created and connected by this parent; their native peer PIDs must
match it. The child receives connected handles, not pipe names. An anonymous input
pipe is closed before resume to supply EOF. Inheritance bits are enabled only
around native creation. This does not constrain unrelated broad-inheritance
launches by another embedding application or hostile code running as the same user.

Normal arguments use an original Windows quote/backslash encoder, including empty
and Unicode arguments. The complete mutable command line, quoted argv0 and NUL
must fit 32767 UTF16 characters. The internal raw route prefixes quoted argv0 and
one separator, then copies the authorized suffix unchanged. Sandboxie callers
still enforce their separate 16384-WCHAR reconstruction limit, 259-character
module path and 1019-character CWD. The same always-quoted argv0 used in their
existing budget is used here; no raw `/env:NAME="VALUE"` token is requoted.

Generic launches inherit the environment plus validated overrides. Isolated
launches retain the existing closed real Windows/profile/tool/TEMP/TMP policy.
Case-insensitive sorted UTF16 records end in two NULs and have a 1 MiB allocation
limit. Names, embedded NULs, duplicate overrides and new drive pseudo-variables
are refused. Existing inherited Windows `=C:`-style records may be preserved only
with their exact inherited value. Values and private raw arguments are not logged.

One deadline covers preparation, root exit and output EOF. The root observer fires
from the held process exit event even while descendants retain output writers.
Output is drained concurrently and retains the final 131072 characters per stream
with the existing truncation marker. Reader or observer failure triggers owned
cleanup immediately instead of waiting for other writers until the deadline.

Cleanup terminates only the held private job and, if needed, the held root handle.
It confirms job accounting reaches zero using completion-port wakeups and a final
bounded query. There is no periodic process polling or idle drain thread. The
completion-port waiter exists only while an active job is being stopped and is
joined before port closure. Failure to confirm termination, accounting or resource
release attaches `CleanupIncomplete` evidence to the primary exception. Cancel,
timeout, reader and observer failures retain their primary identity. Job-at-birth
also covers parent death; the child never inherits the job handle.

This job is containment, not a security sandbox. Broker services may create
processes outside it; Sandboxie's separate exact-box/root/creation ownership and
cleanup remain authoritative for those processes. No service or other box is
stopped by this owner. A native creation/driver call cannot safely be forcibly
interrupted in-process: it runs off the UI thread and its buffers/handles remain
owned until it returns. A hung OS call may prevent completion; no claim of cleanup
or a safe forced interruption is made in that case.

The internal, per-invocation immutable qualification observer reports only stage,
PID, creation FILETIME and exact-job-membership Boolean. Production passes null.
Only qualification runs query the exact job's process list, bounded to 1024
members, then hold a process handle and confirm creation/membership before emitting
`OwnedJobMember`. Ambiguous observations fail qualification; they never authorize
a PID kill. There are no raw handles, mutable global hook or imported/CLI trust
flags in the production seam.

Original source cases in `NativeChildChecks` cover pre-resume faults/cancellation,
resume count mismatch, controller death while suspended/resumed/with descendants,
restricted inheritance, actual argument and environment parity, output flooding,
observer faults, timeout/cancellation, incompatible nesting and measured repeated
run handle deltas. Their dispatch and execution remain gated by the controller's
all-expanded-source-complete approval. These are declared checks, not passed results.

Primary API contracts: [startup attributes](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute),
[native creation](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-createprocessw),
[jobs](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects),
[managed pipes](https://learn.microsoft.com/en-us/dotnet/api/system.io.pipes.namedpipeserverstream.-ctor?view=net-10.0).
Interop and fixture source are original C# following these ABI contracts.
