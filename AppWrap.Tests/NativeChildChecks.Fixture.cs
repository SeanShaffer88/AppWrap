using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json;
using AppWrap.Build;
using Microsoft.Win32.SafeHandles;

internal static partial class NativeChildChecks
{
    // Original test-only fixture. Dispatch must precede the normal Tests entry point.
    // The marker authorizes only this unique private fixture folder, never a host settings path.
    internal static bool TryRunFixture(string[] args, out int exitCode)
    {
        exitCode = 0;
        if (args.FirstOrDefault() != "--native-child-fixture") return false;
        try { exitCode = FixtureAsync(args).GetAwaiter().GetResult(); }
        catch (Exception error) { Console.Error.WriteLine(error.GetType().Name + ": " + error.Message); exitCode = 91; }
        return true;
    }
    private sealed record Identity(int Pid, long Creation);
    private sealed record Echo(string[] Arguments, string? Sentinel, bool StdinEof, bool SentinelInherited);
    private static string FixtureRoot(string[] args)
    {
        if (args.Length < 4 || !Guid.TryParseExact(args[2], "N", out _)) throw new IOException("Invalid fixture identity.");
        var root = Path.GetFullPath(args[3]);
        if (!Path.IsPathFullyQualified(args[3]) || Path.GetFileName(root) != "aw-native-" + args[2]
            || !Directory.Exists(root) || File.ReadAllText(Path.Combine(root, "owner.txt")) != args[2])
            throw new IOException("Native child fixture ownership does not match.");
        AppWrap.Core.InputRules.SafePath(root);
        return root;
    }
    private static void Receipt(string root, string name, object value)
    {
        var target = Path.Combine(root, name + ".json");
        var temporary = target + "." + Guid.NewGuid().ToString("N") + ".pending";
        File.WriteAllText(temporary, JsonSerializer.Serialize(value));
        File.Move(temporary, target);
    }
    private static Identity Self() { using var p = Process.GetCurrentProcess(); return new(p.Id, p.StartTime.ToUniversalTime().ToFileTimeUtc()); }
    private static async Task<int> FixtureAsync(string[] args)
    {
        var root = FixtureRoot(args);
        var mode = args[1];
        if (mode.StartsWith("controller-", StringComparison.Ordinal))
        {
            var state = mode[11..];
            if (state is not "suspended" and not "resumed" and not "grandchild" and not "incompatible") throw new IOException("Unknown controller mode.");
            using var blocker = EventWaitHandle.OpenExisting("Local\\AppWrap.NativeTest." + args[2]);
            // Policy setup/readback is outside the expected production-refusal catch.
            using var incompatible = state == "incompatible" ? NativeFixture.IncompatibleJob(root) : null;
            ProcessRunner.ChildLaunchStage? lastLaunchStage = null;
            try
            {
                await ProcessRunner.RunObservedAsync(Environment.ProcessPath!, ["--native-child-fixture", state == "grandchild" ? "spawn-hold" : "hold", args[2], root], root,
                    CancellationToken.None, TimeSpan.FromSeconds(45), null, point => {
                        if (point.Stage is not ProcessRunner.ChildLaunchStage.OwnedJobMember and not ProcessRunner.ChildLaunchStage.Drained and not ProcessRunner.ChildLaunchStage.Released)
                            lastLaunchStage = point.Stage;
                        var desired = state == "suspended" ? ProcessRunner.ChildLaunchStage.MembershipVerified : ProcessRunner.ChildLaunchStage.Resumed;
                        if (point.Stage != desired) return;
                        Receipt(root, "controller-child", point);
                        if (state == "suspended" && !blocker.WaitOne(TimeSpan.FromSeconds(40))) throw new TimeoutException("Owned controller was not released.");
                    });
                return state == "incompatible" ? 92 : 0;
            }
            catch (System.ComponentModel.Win32Exception failure) when (state == "incompatible")
            {
                var cleanup = OperationCleanup.GetOutcome(failure);
                bool started = File.Exists(Path.Combine(root, "started.json"));
                bool resumed = File.Exists(Path.Combine(root, "controller-child.json"));
                bool creationRefused = lastLaunchStage == ProcessRunner.ChildLaunchStage.Prepared
                    && failure.Message == "Could not create the suspended, job-bound packaging child.";
                Receipt(root, "incompatible-refusal", new { SchemaVersion = 1, failure.NativeErrorCode,
                    PrimaryType = failure.GetType().FullName, LastLaunchStage = lastLaunchStage?.ToString(), CreationRefused = creationRefused,
                    Cleanup = cleanup, Started = started, Resumed = resumed });
                return creationRefused && !started && !resumed && cleanup?.Status == "Removed" ? 0 : 93;
            }
        }
        // Inheritance is checked before fixture receipts allocate file handles. Compare the actual
        // sentinel object, not just its numeric value, which another handle could legitimately reuse.
        bool sentinelInherited = args.Length > 5 && args[4] == "sentinel"
            && NativeFixture.SameSentinel(nint.Parse(args[5], System.Globalization.CultureInfo.InvariantCulture), args[2]);
        if (mode is not "spawn-exit" and not "spawn-hold")
            Receipt(root, mode == "grandchild" ? "grandchild" : "started", Self());
        if (mode == "echo")
        {
            bool eof = Console.In.Read() == -1;
            Console.Write(JsonSerializer.Serialize(new Echo(args.Skip(4).ToArray(), Environment.GetEnvironmentVariable("APPWRAP_NATIVE_ENV_SENTINEL"), eof, sentinelInherited)));
            return 0;
        }
        if (mode == "flood") { Console.Write(new string('x', 200000)); Console.Error.Write(new string('y', 200000)); return 0; }
        if (mode == "signed-exit") return -7;
        if (mode is "spawn-exit" or "spawn-hold")
        {
            using var child = Process.Start(new ProcessStartInfo(Environment.ProcessPath!) { UseShellExecute = false, CreateNoWindow = true,
                ArgumentList = { "--native-child-fixture", "grandchild", args[2], root } }) ?? throw new IOException("Owned grandchild did not start.");
            // Spawn is this mode's first payload action after its positive fixture guard.
            Receipt(root, "started", Self());
            Receipt(root, "spawned", new Identity(child.Id, child.StartTime.ToUniversalTime().ToFileTimeUtc()));
            if (mode == "spawn-exit") return 0;
        }
        if (mode is "hold" or "grandchild" or "spawn-hold") { Console.WriteLine("owned child active"); await Task.Delay(TimeSpan.FromSeconds(40)); return 0; }
        throw new IOException("Unknown fixture action.");
    }

    private static class NativeFixture
    {
        [StructLayout(LayoutKind.Sequential)] private struct SecurityAttributes { internal uint Size; internal nint Descriptor; [MarshalAs(UnmanagedType.Bool)] internal bool Inherit; }
        internal sealed class KernelHandle : SafeHandleZeroOrMinusOneIsInvalid
        {
            private KernelHandle() : base(true) { }
            internal KernelHandle(nint value) : this() { SetHandle(value); }
            protected override bool ReleaseHandle() => CloseHandle(handle);
        }
        internal static KernelHandle Sentinel(string id)
        {
            var security = new SecurityAttributes { Size = (uint)Marshal.SizeOf<SecurityAttributes>(), Inherit = true };
            var handle = CreateEventW(ref security, true, false, "Local\\AppWrap.NativeSentinel." + id);
            if (handle.IsInvalid) { handle.Dispose(); throw new IOException("Could not create owned inheritable sentinel."); }
            return handle;
        }
        internal static bool SameSentinel(nint handle, string id)
        {
            using var expected = OpenEventW(0x100000, false, "Local\\AppWrap.NativeSentinel." + id);
            if (expected.IsInvalid) throw new IOException("Missing fixture sentinel object.");
            return CompareObjectHandles(handle, expected);
        }
        [StructLayout(LayoutKind.Sequential)] private struct BasicLimits
        {
            internal long ProcessTime, JobTime; internal uint Flags;
            internal nuint MinimumWorkingSet, MaximumWorkingSet; internal uint ActiveProcessLimit;
            internal nuint Affinity; internal uint Priority, SchedulingClass;
        }
        [StructLayout(LayoutKind.Sequential)] private struct Accounting
        {
            internal long TotalUser, TotalKernel, PeriodUser, PeriodKernel;
            internal uint PageFaults, TotalProcesses, ActiveProcesses, TerminatedProcesses;
        }
        internal static KernelHandle IncompatibleJob(string root)
        {
            var job = CreateJobObjectW(0, null);
            try
            {
                // This controller occupies the sole permitted active slot. No breakaway flag
                // is set; its next ordinary child must remain subject to the parent job limit.
                var requested = new BasicLimits { Flags = 8, ActiveProcessLimit = 1 };
                if (job.IsInvalid || !SetJobLimits(job, 2, ref requested, (uint)Marshal.SizeOf<BasicLimits>()) || !AssignProcessToJobObject(job, GetCurrentProcess()))
                    throw new IOException("The owned incompatible-job fixture is unsupported by the outer job policy.");
                if (!QueryJobLimits(job, 2, out var actual, (uint)Marshal.SizeOf<BasicLimits>(), 0)
                    || !IsProcessInJob(GetCurrentProcess(), job, out var exact) || !exact
                    || !QueryJobAccounting(job, 1, out var accounting, (uint)Marshal.SizeOf<Accounting>(), 0)
                    || (actual.Flags & 8) == 0 || (actual.Flags & 0x1800) != 0 || actual.ActiveProcessLimit != 1 || accounting.ActiveProcesses != 1)
                    throw new IOException("The owned active-process policy could not be positively verified before the production attempt.");
                Receipt(root, "incompatible-policy", new { SchemaVersion = 1, Controller = Self(),
                    actual.Flags, actual.ActiveProcessLimit, accounting.ActiveProcesses, ExactSelfMembership = exact,
                    BreakawayAllowed = false, Boundary = "Read back before actual production launch attempt" });
                return job;
            }
            catch { job.Dispose(); throw; }
        }
        internal static void AddOwnedSuspension(Process process, long creation)
        {
            if (process.StartTime.ToUniversalTime().ToFileTimeUtc() != creation || process.Threads.Count != 1)
                throw new IOException("Cannot identify the exact owned suspended primary thread.");
            using var thread = OpenThread(2, false, (uint)process.Threads[0].Id);
            if (thread.IsInvalid || SuspendThread(thread) != 1) throw new IOException("Could not establish the original resume-count fault fixture.");
        }
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern KernelHandle CreateEventW(ref SecurityAttributes attributes, [MarshalAs(UnmanagedType.Bool)] bool manual, [MarshalAs(UnmanagedType.Bool)] bool initial, string name);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern KernelHandle OpenEventW(uint access, [MarshalAs(UnmanagedType.Bool)] bool inherit, string name);
        [DllImport("kernelbase.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool CompareObjectHandles(nint first, KernelHandle second);
        [DllImport("kernel32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool CloseHandle(nint handle);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern KernelHandle CreateJobObjectW(nint attributes, string? name);
        [DllImport("kernel32.dll", EntryPoint = "SetInformationJobObject", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool SetJobLimits(KernelHandle job, int kind, ref BasicLimits data, uint bytes);
        [DllImport("kernel32.dll", EntryPoint = "QueryInformationJobObject", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool QueryJobLimits(KernelHandle job, int kind, out BasicLimits data, uint bytes, nint returned);
        [DllImport("kernel32.dll", EntryPoint = "QueryInformationJobObject", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool QueryJobAccounting(KernelHandle job, int kind, out Accounting data, uint bytes, nint returned);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool IsProcessInJob(nint process, KernelHandle job, [MarshalAs(UnmanagedType.Bool)] out bool member);
        [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool AssignProcessToJobObject(KernelHandle job, nint process);
        [DllImport("kernel32.dll")] private static extern nint GetCurrentProcess();
        [DllImport("kernel32.dll", SetLastError = true)] private static extern KernelHandle OpenThread(uint access, [MarshalAs(UnmanagedType.Bool)] bool inherit, uint id);
        [DllImport("kernel32.dll", SetLastError = true)] private static extern uint SuspendThread(KernelHandle thread);
    }
}

