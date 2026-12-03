using System.ComponentModel;
using System.Diagnostics;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Text;
using AppWrap.Core.TestHarness;
using Microsoft.Win32.SafeHandles;

namespace AppWrap.Build;

public static partial class ProcessRunner
{
    internal static string EncodeWindowsArgument(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        if (value.Contains('\0')) throw new ArgumentException("Process arguments cannot contain NUL.");
        if (value.Length > 32766) throw new ArgumentException("A process argument exceeds the complete native command limit.");
        var result = new StringBuilder("\"");
        int slashes = 0;
        foreach (var character in value)
        {
            if (character == '\\') { slashes++; continue; }
            if (character == '"') result.Append('\\', slashes * 2 + 1).Append('"');
            else result.Append('\\', slashes).Append(character);
            slashes = 0;
        }
        return result.Append('\\', slashes * 2).Append('"').ToString();
    }

    internal static string EncodeCommandLine(string executable, IReadOnlyList<string> arguments, string? rawArguments = null)
    {
        if (!Path.IsPathFullyQualified(executable) || executable.Contains('\0') || executable.Contains('"'))
            throw new ArgumentException("Native child creation requires an absolute executable path without NUL or quotes.");
        var line = new StringBuilder(EncodeWindowsArgument(executable));
        if (rawArguments != null)
        {
            if (rawArguments.Contains('\0')) throw new ArgumentException("Raw process arguments cannot contain NUL.");
            if ((long)line.Length + (rawArguments.Length == 0 ? 0 : 1) + rawArguments.Length >= 32767)
                throw new ArgumentException("The complete native command line exceeds 32767 UTF16 characters including NUL.");
            if (rawArguments.Length != 0) line.Append(' ').Append(rawArguments); // Preserve the closed Start serializer byte-for-character.
        }
        else foreach (var argument in arguments)
        {
            ArgumentNullException.ThrowIfNull(argument);
            if (argument.Contains('\0')) throw new ArgumentException("Process arguments cannot contain NUL.");
            // Preserve ArgumentList's ordinary-token spelling. CRT parsers tolerate
            // unnecessary quotes, but explicitly selected tools such as cmd interpret them.
            // argv0 and the isolated raw route above keep their separate existing contracts.
            var encoded = argument.Length > 0 && !argument.Any(character => char.IsWhiteSpace(character) || character == '"')
                ? argument : EncodeWindowsArgument(argument);
            if ((long)line.Length + 1 + encoded.Length >= 32767) throw new ArgumentException("The complete native command line exceeds 32767 UTF16 characters including NUL.");
            line.Append(' ').Append(encoded);
        }
        if (line.Length >= 32767) throw new ArgumentException("The complete native command line exceeds 32767 UTF16 characters including NUL.");
        return line.ToString();
    }

    private static void ValidateEnvironmentOverrides(IReadOnlyDictionary<string, string?>? overrides)
    {
        if (overrides == null) return;
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var (key, value) in overrides)
            if (string.IsNullOrEmpty(key) || key.IndexOfAny(['=', '\0']) >= 0 || value?.Contains('\0') == true || !seen.Add(key))
                throw new ArgumentException("Process environment overrides contain invalid or duplicate names or NUL.");
    }

    internal static string EncodeEnvironment(IEnumerable<KeyValuePair<string, string?>> environment, bool isolated)
    {
        var inherited = Environment.GetEnvironmentVariables();
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var entries = new List<KeyValuePair<string, string>>();
        long characters = 1; // Final second terminator; each record accounts for its own first terminator.
        foreach (var (name, value) in environment)
        {
            bool pseudo = name is { Length: 3 } && name[0] == '=' && char.IsAsciiLetter(name[1]) && name[2] == ':';
            if (string.IsNullOrEmpty(name) || name.Contains('\0') || value == null || value.Contains('\0') || !seen.Add(name)
                || (name.Contains('=') && !(pseudo && !isolated && inherited[name] is string original && original == value)))
                throw new ArgumentException("The process environment contains an invalid, duplicate or unowned drive variable.");
            characters += (long)name.Length + value.Length + 2;
            if (characters > 524288) throw new ArgumentException("The process environment exceeds the 1 MiB UTF16 allocation limit.");
            entries.Add(new(name, value));
        }
        var block = new StringBuilder();
        foreach (var (name, value) in entries.OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase))
        {
            if ((long)block.Length + name.Length + value.Length + 3 > 524288)
                throw new ArgumentException("The process environment exceeds the 1 MiB UTF16 allocation limit.");
            block.Append(name).Append('=').Append(value).Append('\0');
        }
        block.Append('\0');
        if (entries.Count == 0) block.Append('\0');
        return block.ToString();
    }

    /// <summary>Owns one native child from allocation through drain. No inherited job, ambient handle or host fallback.</summary>
    private sealed class WindowsChild(Action<ChildLaunchMilestone>? observer) : IDisposable
    {
        private ProcessJob? job;
        private SafeProcessHandle? process;
        private SafeKernelHandle? thread;
        private OutputPipe? output, error;
        private AnonymousPipeServerStream? input;
        private ProcessExitWait? exitWait;
        private int processId;
        private long creation;
        private bool membership, released;
        internal Task RootExit => exitWait?.Completion ?? Task.CompletedTask;
        internal Task<string> Stdout { get; private set; } = Task.FromResult("");
        internal Task<string> Stderr { get; private set; } = Task.FromResult("");
        internal int ExitCode
        {
            get
            {
                if (process == null || !Native.GetExitCodeProcess(process, out var exit)) throw Native.Error("Could not read the owned child exit code.");
                return unchecked((int)exit);
            }
        }
        internal void Report(ChildLaunchStage stage) => observer?.Invoke(new(stage, processId, creation, membership));

        internal async Task StartAsync(string executable, string commandLine, string workingDirectory, string environment,
            CancellationToken token, Action recordInvocation)
        {
            if (!OperatingSystem.IsWindowsVersionAtLeast(10)) throw new PlatformNotSupportedException("Atomic packaging child creation requires Windows 10 or later.");
            if (!Path.IsPathFullyQualified(workingDirectory) || workingDirectory.Contains('\0') || !Directory.Exists(workingDirectory))
                throw new ArgumentException("Native child creation requires an existing absolute working directory.");
            token.ThrowIfCancellationRequested();
            job = ProcessJob.Create();
            output = await OutputPipe.CreateAsync(token).ConfigureAwait(false);
            error = await OutputPipe.CreateAsync(token).ConfigureAwait(false);
            input = new AnonymousPipeServerStream(PipeDirection.Out, HandleInheritability.None);
            var childHandles = new[] { input.ClientSafePipeHandle.DangerousGetHandle(), output.Writer.SafePipeHandle.DangerousGetHandle(), error.Writer.SafePipeHandle.DangerousGetHandle() };
            using (var attributes = new StartupAttributes(childHandles, job))
            using (var block = new EnvironmentAllocation(environment))
            {
                var startup = new Native.StartupInfoEx { StartupInfo = new Native.StartupInfo {
                    Size = (uint)Marshal.SizeOf<Native.StartupInfoEx>(), Flags = 0x100,
                    StdInput = childHandles[0], StdOutput = childHandles[1], StdError = childHandles[2] }, Attributes = attributes.Pointer };
                Report(ChildLaunchStage.Prepared);
                token.ThrowIfCancellationRequested();
                recordInvocation();
                try
                {
                    foreach (var handle in childHandles) Native.Inheritance(handle, true);
                    // lpApplicationName is explicit. JOB_LIST makes kill-on-close containment atomic with birth.
                    // Outputs on FALSE are undefined: do not adopt or close them in that branch.
                    if (!Native.CreateProcessW(executable, new StringBuilder(commandLine), 0, 0, true,
                        0x4 | 0x400 | 0x8000000 | 0x80000, block.Pointer, workingDirectory, ref startup, out var info))
                        throw Native.Error("Could not create the suspended, job-bound packaging child.");
                    // Adoption immediately follows a SUCCESSFUL call and precedes all fallible observations.
                    process = new SafeProcessHandle(info.Process, ownsHandle: true);
                    thread = new SafeKernelHandle(info.Thread);
                    processId = checked((int)info.ProcessId);
                    if (process.IsInvalid || thread.IsInvalid || processId <= 0)
                        throw new IOException("Native creation returned incomplete owned process information.");
                    if (!Native.GetProcessTimes(process, out creation, out _, out _, out _)) throw Native.Error("Could not read owned child creation identity.");
                    Report(ChildLaunchStage.CreatedSuspendedAndJobBound);
                    if (!Native.IsProcessInJob(process, job, out membership) || !membership)
                        throw new IOException("The suspended child is not positively a member of this exact job.");
                    Report(ChildLaunchStage.MembershipVerified);
                    exitWait = new ProcessExitWait(process);
                    Stdout = Drain(output.Reader, token);
                    Stderr = Drain(error.Reader, token);
                }
                finally
                {
                    // Streams still own these handles even on creation failure. Only their inheritance bits change here.
                    foreach (var handle in childHandles) Native.Inheritance(handle, false, throwOnError: false);
                }
            }
            // Attribute list/value buffers are gone before their referenced child endpoints are closed.
            input.DisposeLocalCopyOfClientHandle(); input.Dispose(); input = null;
            output.CloseWriter(); error.CloseWriter();
            token.ThrowIfCancellationRequested();
            Report(ChildLaunchStage.BeforeResume);
            token.ThrowIfCancellationRequested();
            var previous = Native.ResumeThread(thread!);
            if (previous != 1) throw new IOException("The owned primary thread did not have exactly one creation suspension.");
            thread!.Dispose(); thread = null;
            Report(ChildLaunchStage.Resumed);
        }

        internal async Task<CleanupOutcome> StopAndDrainAsync(bool preservePrimary = false)
        {
            if (released || job == null) return new("Removed", [], []);
            Exception? observationFailure = null;
            if (observer != null)
            {
                try { job.ObserveMembers(observer); }
                catch (Exception error) { observationFailure = error; }
            }
            CleanupOutcome outcome;
            try
            {
                // Held root termination is a second exact-owner backstop, never a process-name/tree lookup.
                var jobDrained = await job.StopAndDrainAsync().ConfigureAwait(false);
                bool rootStopped = process == null; // Known no successful creation, not an unknown PID.
                if (process is { IsInvalid: false })
                {
                    var initialRootWait = Native.WaitForSingleObject(process, 0);
                    rootStopped = initialRootWait == 0;
                    if (initialRootWait == 258) // Only a valid unsignaled wait authorizes this backstop path.
                    {
                        // Job accounting can reach zero before the held root becomes signaled.
                        // A stop request can fail because that exact process is already terminating;
                        // its final held-handle wait, not the request Boolean, establishes exit.
                        _ = Native.TerminateProcess(process, 1);
                        var root = process;
                        rootStopped = await Task.Run(() => Native.WaitForSingleObject(root, 2000)).ConfigureAwait(false) == 0;
                    }
                }
                // Never infer an empty job from root exit alone, or root exit from job messages.
                bool finalJobEmpty = job.ConfirmEmpty();
                outcome = jobDrained && rootStopped && finalJobEmpty ? new("Removed", [], [])
                    : new("Incomplete", [], [!jobDrained ? "CleanupIncomplete: the exact packaging job did not confirm zero active processes within its bounded drain."
                        : !rootStopped ? "CleanupIncomplete: exit of the exact held packaging root was not confirmed by its bounded native wait."
                        : "CleanupIncomplete: final exact-job accounting still reported active processes."]);
            }
            catch (Exception failure) when (failure is IOException or Win32Exception or InvalidOperationException)
            {
                if (process is { IsInvalid: false } && !Native.IsExited(process)) _ = Native.TerminateProcess(process, 1);
                outcome = new("Incomplete", [], ["CleanupIncomplete: owned process termination/accounting failed (" + failure.GetType().Name + ")."]);
            }
            if (observationFailure != null)
            {
                outcome = OperationCleanup.Merge(outcome, new("Incomplete", [], ["Owned job membership qualification failed (" + observationFailure.GetType().Name + "); the exact job was stopped independently of PID observations."]));
                if (!preservePrimary)
                {
                    OperationCleanup.Attach(observationFailure, outcome);
                    System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(observationFailure).Throw();
                }
            }
            return outcome;
        }
        internal CleanupOutcome CloseReaders()
        {
            var failures = new List<string>();
            TryDispose(() => output?.CloseReader(), failures);
            TryDispose(() => error?.CloseReader(), failures);
            return Outcome(failures);
        }
        private static void TryDispose(Action release, List<string> failures)
        { try { release(); } catch (Exception failure) { failures.Add("CleanupIncomplete: an owned native/pipe resource failed to release (" + failure.GetType().Name + ")."); } }
        private static CleanupOutcome Outcome(List<string> failures) => failures.Count == 0 ? new("Removed", [], []) : new("Incomplete", [], failures);
        internal CleanupOutcome Release()
        {
            if (released) return new("Removed", [], []);
            released = true;
            var failures = new List<string>();
            TryDispose(() => exitWait?.Dispose(), failures); exitWait = null;
            TryDispose(() => thread?.Dispose(), failures); thread = null;
            TryDispose(() => process?.Dispose(), failures); process = null;
            TryDispose(() => input?.DisposeLocalCopyOfClientHandle(), failures);
            TryDispose(() => input?.Dispose(), failures); input = null;
            TryDispose(() => output?.Dispose(), failures); output = null;
            TryDispose(() => error?.Dispose(), failures); error = null;
            TryDispose(() => job?.Dispose(), failures); job = null;
            return Outcome(failures);
        }
        public void Dispose() { _ = Release(); }
    }

    private sealed class OutputPipe : IDisposable
    {
        private readonly NamedPipeServerStream server;
        internal NamedPipeClientStream Writer { get; }
        internal StreamReader Reader { get; }
        private OutputPipe(NamedPipeServerStream server, NamedPipeClientStream writer)
        {
            this.server = server; Writer = writer;
            // Match Process.StandardOutput's current Windows console code-page choice, rather
            // than a possibly cached/overridden managed Console.OutputEncoding value.
            int page = checked((int)Native.GetConsoleOutputCP());
            var encoding = CodePagesEncodingProvider.Instance.GetEncoding(page) ?? Encoding.GetEncoding(page);
            Reader = new StreamReader(server, encoding, detectEncodingFromByteOrderMarks: true, bufferSize: 4096, leaveOpen: false);
        }
        internal static async Task<OutputPipe> CreateAsync(CancellationToken token)
        {
            var name = "AppWrap.Child." + Guid.NewGuid().ToString("N");
            var server = new NamedPipeServerStream(name, PipeDirection.In, 1, PipeTransmissionMode.Byte,
                PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly | PipeOptions.FirstPipeInstance, 4096, 0);
            NamedPipeClientStream? writer = null;
            Task? connection = null;
            try
            {
                writer = new NamedPipeClientStream(".", name, PipeDirection.Out, PipeOptions.None);
                connection = server.WaitForConnectionAsync(token);
                await writer.ConnectAsync(token).ConfigureAwait(false);
                await connection.ConfigureAwait(false);
                if (!Native.GetNamedPipeClientProcessId(server.SafePipeHandle, out var clientPid)
                    || !Native.GetNamedPipeServerProcessId(writer.SafePipeHandle, out var serverPid)
                    || clientPid != Environment.ProcessId || serverPid != Environment.ProcessId)
                    throw new IOException("The private output pipe peer is not this parent process.");
                Native.Inheritance(server.SafePipeHandle.DangerousGetHandle(), false);
                Native.Inheritance(writer.SafePipeHandle.DangerousGetHandle(), false);
                return new(server, writer);
            }
            catch (Exception primary)
            {
                var failures = new List<string>();
                try { writer?.Dispose(); } catch { failures.Add("Owned output writer release failed."); }
                try { server.Dispose(); } catch { failures.Add("Owned output reader release failed."); }
                if (connection != null && !await WaitBounded(connection).ConfigureAwait(false)) failures.Add("Owned pipe connection cancellation did not settle within two seconds.");
                if (failures.Count != 0) OperationCleanup.Attach(primary, new("Incomplete", [], failures));
                throw;
            }
        }
        internal void CloseWriter() => Writer.Dispose();
        internal void CloseReader() => Reader.Dispose();
        public void Dispose()
        { try { Writer.Dispose(); } finally { try { Reader.Dispose(); } finally { server.Dispose(); } } }
    }

    private sealed class EnvironmentAllocation : IDisposable
    {
        internal nint Pointer { get; }
        private readonly int bytes;
        internal EnvironmentAllocation(string value)
        {
            bytes = checked(value.Length * 2); Pointer = Marshal.AllocHGlobal(bytes);
            try { Marshal.Copy(value.ToCharArray(), 0, Pointer, value.Length); }
            catch { Marshal.FreeHGlobal(Pointer); throw; }
        }
        public void Dispose()
        {
            try { Marshal.Copy(new byte[bytes], 0, Pointer, bytes); }
            finally { Marshal.FreeHGlobal(Pointer); }
        }
    }

    private sealed class StartupAttributes : IDisposable
    {
        internal nint Pointer { get; private set; }
        private nint handles, jobs;
        private bool initialized;
        internal StartupAttributes(nint[] childHandles, ProcessJob job)
        {
            try
            {
                nuint size = 0;
                _ = Native.InitializeProcThreadAttributeList(0, 2, 0, ref size);
                if (size == 0 || size > 65536) throw new IOException("The native startup attribute allocation is unsupported.");
                Pointer = Marshal.AllocHGlobal(checked((int)size));
                if (!Native.InitializeProcThreadAttributeList(Pointer, 2, 0, ref size)) throw Native.Error("Could not initialize native startup attributes.");
                initialized = true;
                handles = Marshal.AllocHGlobal(checked(3 * IntPtr.Size));
                for (int i = 0; i < 3; i++) Marshal.WriteIntPtr(handles, i * IntPtr.Size, childHandles[i]);
                jobs = Marshal.AllocHGlobal(IntPtr.Size); Marshal.WriteIntPtr(jobs, job.DangerousGetHandle());
                if (!Native.UpdateProcThreadAttribute(Pointer, 0, 0x20002, handles, (nuint)(3 * IntPtr.Size), 0, 0)
                    || !Native.UpdateProcThreadAttribute(Pointer, 0, 0x2000D, jobs, (nuint)IntPtr.Size, 0, 0))
                    throw Native.Error("Atomic job/stdio startup attributes are unsupported or incompatible.");
            }
            catch { Dispose(); throw; }
        }
        public void Dispose()
        {
            if (initialized) { Native.DeleteProcThreadAttributeList(Pointer); initialized = false; }
            if (Pointer != 0) { Marshal.FreeHGlobal(Pointer); Pointer = 0; }
            if (handles != 0) { Marshal.FreeHGlobal(handles); handles = 0; }
            if (jobs != 0) { Marshal.FreeHGlobal(jobs); jobs = 0; }
        }
    }

    private sealed class ProcessExitWait : IDisposable
    {
        private sealed class KernelWait : WaitHandle
        {
            internal KernelWait(SafeWaitHandle handle) { SafeWaitHandle = handle; }
        }
        private readonly KernelWait wait;
        private readonly RegisteredWaitHandle registration;
        private readonly TaskCompletionSource completion = new(TaskCreationOptions.RunContinuationsAsynchronously);
        internal Task Completion => completion.Task;
        internal ProcessExitWait(SafeProcessHandle process)
        {
            if (!Native.DuplicateHandle(Native.GetCurrentProcess(), process, Native.GetCurrentProcess(), out var duplicate,
                0x100000, false, 0)) throw Native.Error("Could not register the owned process exit wait.");
            wait = new KernelWait(duplicate);
            try
            {
                // The callback only signals a managed task. It never dereferences child/native owners.
                // RegisteredWaitHandle keeps its SafeWaitHandle reference until unregistration/callback completion.
                registration = ThreadPool.RegisterWaitForSingleObject(wait, static (state, _) =>
                    ((TaskCompletionSource)state!).TrySetResult(), completion, Timeout.Infinite, executeOnlyOnce: true);
            }
            catch { wait.Dispose(); throw; }
        }
        public void Dispose() { registration.Unregister(null); wait.Dispose(); }
    }

    private sealed class ProcessJob : SafeHandleZeroOrMinusOneIsInvalid
    {
        private SafeKernelHandle? port;
        private ProcessJob() : base(ownsHandle: true) { }
        internal static ProcessJob Create()
        {
            var job = Native.CreateJobObjectW(0, null);
            try
            {
                if (job.IsInvalid) throw Native.Error("Could not create packaging process containment.");
                var limits = new Native.ExtendedLimitInformation { BasicLimitInformation = new Native.BasicLimitInformation { LimitFlags = 0x2000 } };
                if (!Native.SetJobLimits(job, 9, ref limits, (uint)Marshal.SizeOf<Native.ExtendedLimitInformation>()))
                    throw Native.Error("Could not configure kill-on-close process containment.");
                job.port = Native.CreateIoCompletionPort(-1, 0, 0, 1);
                if (job.port.IsInvalid) throw Native.Error("Could not create owned process drain notification.");
                var association = new Native.CompletionAssociation { CompletionKey = 1, CompletionPort = job.port.DangerousGetHandle() };
                if (!Native.SetJobCompletion(job, 7, ref association, (uint)Marshal.SizeOf<Native.CompletionAssociation>()))
                    throw Native.Error("Could not associate owned process drain notification.");
                return job;
            }
            catch { job.Dispose(); throw; }
        }
        private uint ActiveProcesses()
        {
            if (!Native.QueryJobAccounting(this, 1, out var accounting, (uint)Marshal.SizeOf<Native.BasicAccounting>(), 0))
                throw Native.Error("Could not query exact job active-process accounting.");
            return accounting.ActiveProcesses;
        }
        internal bool ConfirmEmpty() => ActiveProcesses() == 0;
        internal void ObserveMembers(Action<ChildLaunchMilestone> observer)
        {
            const int maximum = 1024;
            var bytes = checked(8 + maximum * IntPtr.Size);
            var memory = Marshal.AllocHGlobal(bytes);
            try
            {
                if (!Native.QueryJobProcessList(this, 3, memory, (uint)bytes, 0)) throw Native.Error("Exact job member observation was incomplete.");
                int assigned = Marshal.ReadInt32(memory), count = Marshal.ReadInt32(memory, 4);
                if (assigned < 0 || count < 0 || count > maximum || assigned > count) throw new IOException("Exact job member observation exceeded its bound.");
                for (int index = 0; index < count; index++)
                {
                    var pid = checked((int)Marshal.ReadIntPtr(memory, 8 + index * IntPtr.Size));
                    if (pid <= 0) throw new IOException("Invalid exact job process identity.");
                    using var member = Native.OpenProcess(0x101000, false, (uint)pid);
                    if (member.IsInvalid || !Native.GetProcessTimes(member, out var created, out _, out _, out _)
                        || !Native.IsProcessInJob(member, this, out var exact) || !exact)
                        throw new IOException("A member's held creation/job identity could not be verified.");
                    observer(new(ChildLaunchStage.OwnedJobMember, pid, created, true));
                    // Observations never authorize a PID kill. Cleanup only uses this held job and held root.
                }
            }
            finally { Marshal.FreeHGlobal(memory); }
        }
        internal Task<bool> StopAndDrainAsync()
        {
            // No waiter thread runs during a normal child lifetime, and no periodic query timer exists.
            if (ActiveProcesses() == 0) return Task.FromResult(true);
            if (!Native.TerminateJobObject(this, 1)) throw Native.Error("Could not stop the owned packaging job.");
            return Task.Run(() =>
            {
                var elapsed = Stopwatch.StartNew();
                while (elapsed.Elapsed < TimeSpan.FromSeconds(2))
                {
                    if (ActiveProcesses() == 0) return true;
                    uint remaining = (uint)Math.Clamp(2000 - (int)elapsed.ElapsedMilliseconds, 1, 2000);
                    if (!Native.GetQueuedCompletionStatus(port!, out _, out _, out _, remaining))
                    {
                        var nativeError = Marshal.GetLastPInvokeError();
                        if (nativeError != 258) throw new Win32Exception(nativeError, "Owned job notification failed.");
                        break;
                    }
                    // A message is a wakeup, never proof of drain. Recheck this exact job.
                }
                return ActiveProcesses() == 0;
            });
        }
        protected override bool ReleaseHandle()
        {
            // No completion waiter remains: every StopAndDrainAsync is awaited before ownership release.
            var closed = Native.CloseHandle(handle);
            port?.Dispose(); port = null;
            return closed;
        }
    }

    private sealed class SafeKernelHandle : SafeHandleZeroOrMinusOneIsInvalid
    {
        private SafeKernelHandle() : base(ownsHandle: true) { }
        internal SafeKernelHandle(nint value) : this() { SetHandle(value); }
        protected override bool ReleaseHandle() => Native.CloseHandle(handle);
    }

    // Original interop declarations following the Windows SDK ABI; no external implementation is used.
    private static class Native
    {
        internal static Win32Exception Error(string message) => new(Marshal.GetLastPInvokeError(), message);
        internal static void Inheritance(nint value, bool inherit, bool throwOnError = true)
        {
            if (!SetHandleInformation(value, 1, inherit ? 1u : 0u) && throwOnError) throw Error("Could not configure an owned stdio inheritance flag.");
        }
        internal static bool IsExited(SafeProcessHandle process) => WaitForSingleObject(process, 0) == 0;
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] internal struct StartupInfo
        {
            internal uint Size; internal nint Reserved, Desktop, Title;
            internal uint X, Y, XSize, YSize, XCountChars, YCountChars, FillAttribute, Flags;
            internal ushort ShowWindow, ReservedBytes; internal nint ReservedData, StdInput, StdOutput, StdError;
        }
        [StructLayout(LayoutKind.Sequential)] internal struct StartupInfoEx { internal StartupInfo StartupInfo; internal nint Attributes; }
        [StructLayout(LayoutKind.Sequential)] internal struct ProcessInformation { internal nint Process, Thread; internal uint ProcessId, ThreadId; }
        [StructLayout(LayoutKind.Sequential)] internal struct BasicLimitInformation
        {
            internal long PerProcessUserTimeLimit, PerJobUserTimeLimit;
            internal uint LimitFlags; internal nuint MinimumWorkingSetSize, MaximumWorkingSetSize;
            internal uint ActiveProcessLimit; internal nuint Affinity; internal uint PriorityClass, SchedulingClass;
        }
        [StructLayout(LayoutKind.Sequential)] internal struct IoCounters
        {
            internal ulong ReadOperationCount, WriteOperationCount, OtherOperationCount, ReadTransferCount, WriteTransferCount, OtherTransferCount;
        }
        [StructLayout(LayoutKind.Sequential)] internal struct ExtendedLimitInformation
        {
            internal BasicLimitInformation BasicLimitInformation; internal IoCounters IoInfo;
            internal nuint ProcessMemoryLimit, JobMemoryLimit, PeakProcessMemoryUsed, PeakJobMemoryUsed;
        }
        [StructLayout(LayoutKind.Sequential)] internal struct CompletionAssociation { internal nint CompletionKey, CompletionPort; }
        [StructLayout(LayoutKind.Sequential)] internal struct BasicAccounting
        {
            internal long TotalUserTime, TotalKernelTime, ThisPeriodTotalUserTime, ThisPeriodTotalKernelTime;
            internal uint TotalPageFaultCount, TotalProcesses, ActiveProcesses, TotalTerminatedProcesses;
        }
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool CreateProcessW(string application, StringBuilder commandLine, nint processAttributes,
            nint threadAttributes, [MarshalAs(UnmanagedType.Bool)] bool inherit, uint flags, nint environment, string directory,
            ref StartupInfoEx startup, out ProcessInformation information);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool InitializeProcThreadAttributeList(nint list, uint count, uint flags, ref nuint size);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool UpdateProcThreadAttribute(nint list, uint flags, nuint attribute, nint value, nuint size, nint previous, nint returned);
        [DllImport("kernel32.dll")] internal static extern void DeleteProcThreadAttributeList(nint list);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool SetHandleInformation(nint handle, uint mask, uint flags);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool GetNamedPipeClientProcessId(SafePipeHandle pipe, out uint pid);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool GetNamedPipeServerProcessId(SafePipeHandle pipe, out uint pid);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool GetProcessTimes(SafeProcessHandle process, out long creation, out long exit, out long kernel, out long user);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool IsProcessInJob(SafeProcessHandle process, ProcessJob job, [MarshalAs(UnmanagedType.Bool)] out bool member);
        [DllImport("kernel32.dll", SetLastError = true)] internal static extern uint ResumeThread(SafeKernelHandle thread);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool GetExitCodeProcess(SafeProcessHandle process, out uint code);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool TerminateProcess(SafeProcessHandle process, uint code);
        [DllImport("kernel32.dll", SetLastError = true)] internal static extern uint WaitForSingleObject(SafeProcessHandle process, uint milliseconds);
        [DllImport("kernel32.dll")] internal static extern nint GetCurrentProcess();
        [DllImport("kernel32.dll")] internal static extern uint GetConsoleOutputCP();
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool DuplicateHandle(nint source, SafeProcessHandle handle, nint target, out SafeWaitHandle duplicate,
            uint access, [MarshalAs(UnmanagedType.Bool)] bool inherit, uint options);
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)] internal static extern ProcessJob CreateJobObjectW(nint attributes, string? name);
        [DllImport("kernel32.dll", EntryPoint = "SetInformationJobObject", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool SetJobLimits(ProcessJob job, int kind, ref ExtendedLimitInformation value, uint size);
        [DllImport("kernel32.dll", EntryPoint = "SetInformationJobObject", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool SetJobCompletion(ProcessJob job, int kind, ref CompletionAssociation value, uint size);
        [DllImport("kernel32.dll", EntryPoint = "QueryInformationJobObject", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool QueryJobAccounting(ProcessJob job, int kind, out BasicAccounting value, uint size, nint returned);
        [DllImport("kernel32.dll", EntryPoint = "QueryInformationJobObject", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool QueryJobProcessList(ProcessJob job, int kind, nint value, uint size, nint returned);
        [DllImport("kernel32.dll", SetLastError = true)] internal static extern SafeProcessHandle OpenProcess(uint access, [MarshalAs(UnmanagedType.Bool)] bool inherit, uint pid);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] internal static extern bool TerminateJobObject(ProcessJob job, uint code);
        [DllImport("kernel32.dll", SetLastError = true)] internal static extern SafeKernelHandle CreateIoCompletionPort(nint file, nint existing, nuint key, uint threads);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool GetQueuedCompletionStatus(SafeKernelHandle port, out uint bytes, out nuint key, out nint overlapped, uint milliseconds);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] internal static extern bool CloseHandle(nint handle);
    }
}
