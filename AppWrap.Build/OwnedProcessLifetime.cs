using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using AppWrap.Core;
using AppWrap.Core.TestHarness;

namespace AppWrap.Build;

/// <summary>Starts suspended, assigns an owned non-breakaway job, then resumes. Waits for every job member.</summary>
internal static class OwnedProcessLifetime
{
    internal static async Task<TestProcessOutcome> RunAsync(TestProcessStart start, IReadOnlyList<string> arguments, TimeSpan timeout, CancellationToken token)
    {
        if (!OperatingSystem.IsWindows()) throw new UserInputException("Complete process lifetime observation requires Windows job objects. No application was launched.");
        if (timeout <= TimeSpan.Zero || timeout > TimeSpan.FromHours(24)) throw new UserInputException("Choose a positive process timeout of at most 24 hours.");
        token.ThrowIfCancellationRequested();
        var watch = Stopwatch.StartNew();
        var job = CreateJobObjectW(0, null);
        if (job == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
        var info = new ExtendedLimits { Basic = new BasicLimits { Flags = 0x2000 } }; // kill on close; no breakaway
        ProcessInformation child = default;
        nint environment = 0;
        try
        {
            if (!SetInformationJobObject(job, 9, ref info, (uint)Marshal.SizeOf<ExtendedLimits>())) throw new Win32Exception(Marshal.GetLastWin32Error());
            var variables = new SortedDictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (System.Collections.DictionaryEntry entry in Environment.GetEnvironmentVariables()) variables[(string)entry.Key] = (string)entry.Value!;
            foreach (var pair in start.Environment) variables[pair.Key] = pair.Value;
            environment = Marshal.StringToHGlobalUni(string.Join('\0', variables.Select(pair => pair.Key + "=" + pair.Value)) + "\0\0");
            var startup = new StartupInfo { Size = (uint)Marshal.SizeOf<StartupInfo>() };
            var command = new StringBuilder(string.Join(" ", new[] { start.Executable }.Concat(arguments).Select(Quote)));
            if (!CreateProcessW(start.Executable, command, 0, 0, false, 0x00000004 | 0x00000400 | 0x08000000, environment, start.WorkingDirectory, ref startup, out child))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            if (!AssignProcessToJobObject(job, child.Process)) throw new Win32Exception(Marshal.GetLastWin32Error(), "Cannot track the application's complete process lifetime; launch was stopped before execution.");
            if (ResumeThread(child.Thread) == uint.MaxValue) throw new Win32Exception(Marshal.GetLastWin32Error());
            var timedOut = false;
            while (true)
            {
                token.ThrowIfCancellationRequested(); // Establish cancellation before native cleanup/query failures.
                if (Active(job) == 0) break;
                if (watch.Elapsed >= timeout)
                {
                    timedOut = true;
                    if (!TerminateJobObject(job, 1)) throw new Win32Exception(Marshal.GetLastWin32Error(), "The owned process tree could not be stopped.");
                    var stopWatch = Stopwatch.StartNew();
                    while (Active(job) != 0 && stopWatch.Elapsed < TimeSpan.FromSeconds(5)) await Task.Delay(25).ConfigureAwait(false);
                    if (Active(job) != 0) throw new IOException("Owned descendants did not become quiescent; final observation is incomplete.");
                    if (token.IsCancellationRequested) throw new OperationCanceledException(token);
                    break;
                }
                await Task.Delay(25).ConfigureAwait(false); // active run only; no idle monitoring
            }
            if (!GetExitCodeProcess(child.Process, out var exit)) throw new Win32Exception(Marshal.GetLastWin32Error());
            return new(unchecked((int)exit), timedOut, watch.Elapsed, true);
        }
        catch (Exception error)
        {
            var primary = OperationCleanup.CancellationPrimary(error, token, start.WorkingDirectory);
            // Preserve the primary error/cancellation and separately retain any uncertain lifetime cleanup.
            try
            {
                if (!TerminateJobObject(job, 1)) throw new Win32Exception(Marshal.GetLastWin32Error());
                if (child.Process != 0 && GetExitCodeProcess(child.Process, out var rootCode) && rootCode == 259)
                    if (!TerminateProcess(child.Process, 1)) throw new Win32Exception(Marshal.GetLastWin32Error());
                var cleanupWatch = Stopwatch.StartNew();
                while (Active(job) != 0 && cleanupWatch.Elapsed < TimeSpan.FromSeconds(5)) await Task.Delay(25).ConfigureAwait(false);
                if (Active(job) != 0 || (child.Process != 0 && WaitForSingleObject(child.Process, 5000) != 0))
                    throw new IOException("The owned process lifetime could not be confirmed complete.");
            }
            catch (Exception cleanupError)
            { OperationCleanup.Attach(primary, new("Unknown", [start.WorkingDirectory], [cleanupError.Message])); }
            System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(primary).Throw();
            throw; // Compiler flow guard; ExceptionDispatchInfo.Throw never returns.
        }
        finally
        {
            // Also stop a suspended root when assignment/resume failed. Only handles created here are touched.
            if (child.Process != 0) { if (GetExitCodeProcess(child.Process, out var code) && code == 259) TerminateProcess(child.Process, 1); CloseHandle(child.Process); }
            if (child.Thread != 0) CloseHandle(child.Thread);
            CloseHandle(job);
            if (environment != 0) Marshal.FreeHGlobal(environment);
        }
    }

    private static uint Active(nint job)
    {
        if (!QueryInformationJobObject(job, 1, out var accounting, (uint)Marshal.SizeOf<Accounting>(), 0)) throw new Win32Exception(Marshal.GetLastWin32Error());
        return accounting.Active;
    }
    private static string Quote(string value)
    {
        var result = new StringBuilder("\""); var slashes = 0;
        foreach (var c in value)
        {
            if (c == '\\') { slashes++; continue; }
            result.Append('\\', c == '"' ? slashes * 2 + 1 : slashes).Append(c); slashes = 0;
        }
        return result.Append('\\', slashes * 2).Append('"').ToString();
    }
    [StructLayout(LayoutKind.Sequential)] private struct StartupInfo { public uint Size; public nint Reserved, Desktop, Title; public uint X, Y, XSize, YSize, XChars, YChars, Fill, Flags; public ushort Show, ReservedSize; public nint ReservedPointer, Input, Output, Error; }
    [StructLayout(LayoutKind.Sequential)] private struct ProcessInformation { public nint Process, Thread; public uint ProcessId, ThreadId; }
    [StructLayout(LayoutKind.Sequential)] private struct BasicLimits { public long ProcessTime, JobTime; public uint Flags; public nuint MinWorkingSet, MaxWorkingSet; public uint ActiveLimit; public nuint Affinity; public uint Priority, Scheduling; }
    [StructLayout(LayoutKind.Sequential)] private struct IoCounters { public ulong Read, Write, Other, ReadBytes, WriteBytes, OtherBytes; }
    [StructLayout(LayoutKind.Sequential)] private struct ExtendedLimits { public BasicLimits Basic; public IoCounters Io; public nuint ProcessMemory, JobMemory, PeakProcess, PeakJob; }
    [StructLayout(LayoutKind.Sequential)] private struct Accounting { public long User, Kernel, PeriodUser, PeriodKernel; public uint Faults, Total, Active, Terminated; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern nint CreateJobObjectW(nint attributes, string? name);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool SetInformationJobObject(nint job, int kind, ref ExtendedLimits info, uint length);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool QueryInformationJobObject(nint job, int kind, out Accounting info, uint length, nint returned);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern bool CreateProcessW(string app, StringBuilder command, nint pa, nint ta, bool inherit, uint flags, nint environment, string directory, ref StartupInfo startup, out ProcessInformation info);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool AssignProcessToJobObject(nint job, nint process);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern uint ResumeThread(nint thread);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool TerminateJobObject(nint job, uint exit);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool TerminateProcess(nint process, uint exit);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool GetExitCodeProcess(nint process, out uint exit);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern uint WaitForSingleObject(nint handle, uint milliseconds);
    [DllImport("kernel32.dll")] private static extern bool CloseHandle(nint handle);
}
