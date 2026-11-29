using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace AppWrap.GuiQualification;
internal static class OwnedChild
{
    [StructLayout(LayoutKind.Sequential)] struct Startup { public int Size; public nint Reserved, Desktop, Title; public uint X, Y, XSize, YSize, XChars, YChars, Fill, Flags; public ushort Show, Reserved2; public nint ReservedPtr, Input, Output, Error; }
    [StructLayout(LayoutKind.Sequential)] struct ProcessInfo { public nint Process, Thread; public uint Pid, Tid; }
    [StructLayout(LayoutKind.Sequential)] struct BasicLimit { public long ProcessTime, JobTime; public uint Flags; public nuint Min, Max; public uint Active; public nuint Affinity; public uint Priority, Scheduling; }
    [StructLayout(LayoutKind.Sequential)] struct Io { public ulong A, B, C, D, E, F; }
    [StructLayout(LayoutKind.Sequential)] struct Limits { public BasicLimit Basic; public Io Io; public nuint ProcessMemory, JobMemory, PeakProcess, PeakJob; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern nint CreateJobObjectW(nint security, string? name);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetInformationJobObject(nint job, int kind, ref Limits limits, uint bytes);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CreateProcessW(string application, StringBuilder command, nint processSecurity, nint threadSecurity, bool inherit, uint flags, nint environment, string directory, ref Startup startup, out ProcessInfo info);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool AssignProcessToJobObject(nint job, nint process);
    [DllImport("kernel32.dll", SetLastError = true)] static extern uint ResumeThread(nint thread);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool TerminateProcess(nint process, uint code);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool TerminateJobObject(nint job, uint code);
    [DllImport("kernel32.dll", SetLastError = true)] static extern uint WaitForSingleObject(nint handle, uint milliseconds);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool GetExitCodeProcess(nint handle, out uint code);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool CloseHandle(nint handle);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetHandleInformation(nint handle, uint mask, uint flags);
    public static object Run(string executable, string[] arguments, string output, int timeoutSeconds, uint activeProcesses = 1)
    {
        using var stdout = new FileStream(Path.Combine(output, "stdout.log"), FileMode.CreateNew, FileAccess.Write, FileShare.Read);
        using var stderr = new FileStream(Path.Combine(output, "stderr.log"), FileMode.CreateNew, FileAccess.Write, FileShare.Read);
        nint job = 0, environment = 0; ProcessInfo info = default; bool assigned = false, complete = false;
        string lease = Guid.NewGuid().ToString("N");
        try
        {
            job = CreateJobObjectW(0, null); if (job == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
            var limits = new Limits { Basic = new BasicLimit { Flags = 0x2000 | 0x8, Active = activeProcesses } }; // owned job; one case process, or bounded nested supervisor/case processes
            if (!SetInformationJobObject(job, 9, ref limits, (uint)Marshal.SizeOf<Limits>())) throw new Win32Exception(Marshal.GetLastWin32Error());
            if (!SetHandleInformation(stdout.SafeFileHandle.DangerousGetHandle(), 1, 1) || !SetHandleInformation(stderr.SafeFileHandle.DangerousGetHandle(), 1, 1)) throw new Win32Exception(Marshal.GetLastWin32Error());
            var start = new Startup { Size = Marshal.SizeOf<Startup>(), Flags = 0x100, Output = stdout.SafeFileHandle.DangerousGetHandle(), Error = stderr.SafeFileHandle.DangerousGetHandle() };
            string windows = Environment.GetFolderPath(Environment.SpecialFolder.Windows), system = Environment.GetFolderPath(Environment.SpecialFolder.System);
            string scratch = Path.Combine(output, "temp"), profile = Path.Combine(output, "profile"); Directory.CreateDirectory(scratch); Directory.CreateDirectory(profile);
            var variables = new SortedDictionary<string, string>(StringComparer.OrdinalIgnoreCase) {
                ["SystemRoot"] = windows, ["WINDIR"] = windows, ["PATH"] = system + ";" + windows, ["ComSpec"] = Path.Combine(system, "cmd.exe"),
                ["ProgramFiles"] = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), ["ProgramFiles(x86)"] = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86),
                ["TEMP"] = scratch, ["TMP"] = scratch, ["USERPROFILE"] = profile, ["APPDATA"] = Path.Combine(profile, "AppData", "Roaming"), ["LOCALAPPDATA"] = Path.Combine(profile, "AppData", "Local"),
                ["DOTNET_CLI_TELEMETRY_OPTOUT"] = "1", ["DOTNET_NOLOGO"] = "1", ["APPWRAP_QUALIFICATION_LEASE"] = lease };
            foreach (string key in new[] { "APPDATA", "LOCALAPPDATA" }) Directory.CreateDirectory(variables[key]);
            environment = Marshal.StringToHGlobalUni(string.Join('\0', variables.Select(v => v.Key + "=" + v.Value)) + "\0\0");
            var command = new StringBuilder(string.Join(' ', new[] { executable }.Concat(arguments).Concat(new[] { "--lease", lease }).Select(Quote)));
            if (!CreateProcessW(executable, command, 0, 0, true, 0x00000004 | 0x00000400 | 0x08000000, environment, Path.GetDirectoryName(executable)!, ref start, out info)) throw new Win32Exception(Marshal.GetLastWin32Error());
            if (!AssignProcessToJobObject(job, info.Process)) throw new Win32Exception(Marshal.GetLastWin32Error()); assigned = true;
            if (ResumeThread(info.Thread) == uint.MaxValue) throw new Win32Exception(Marshal.GetLastWin32Error());
            var clock = System.Diagnostics.Stopwatch.StartNew();
            while (true)
            {
                uint wait = WaitForSingleObject(info.Process, 250);
                if (wait == 0) { complete = true; break; }
                if (wait != 258) throw new Win32Exception(Marshal.GetLastWin32Error());
                if (clock.Elapsed.TotalSeconds > timeoutSeconds || new FileInfo(Path.Combine(output, "stdout.log")).Length > 2 * 1024 * 1024 || new FileInfo(Path.Combine(output, "stderr.log")).Length > 2 * 1024 * 1024)
                {
                    bool stopped = TerminateJobObject(job, 124); uint joined = WaitForSingleObject(info.Process, 5000);
                    return new { pid = info.Pid, exitCode = 124, status = "Incomplete", timeoutOrOutputBudget = true, terminatedOwnedJob = stopped, processJoined = joined == 0, retained = output };
                }
            }
            if (!GetExitCodeProcess(info.Process, out uint code)) throw new Win32Exception(Marshal.GetLastWin32Error());
            return new { pid = info.Pid, exitCode = code, status = code == 0 ? "Passed" : "FailedOrIncomplete", timeoutOrOutputBudget = false, retained = output };
        }
        finally
        {
            if (info.Process != 0 && !complete && !assigned) { _ = TerminateProcess(info.Process, 125); _ = WaitForSingleObject(info.Process, 5000); } // only our suspended, never-resumed child
            if (job != 0) { CloseHandle(job); if (!complete && assigned && info.Process != 0) _ = WaitForSingleObject(info.Process, 5000); }
            if (info.Thread != 0) CloseHandle(info.Thread); if (info.Process != 0) CloseHandle(info.Process); if (environment != 0) Marshal.FreeHGlobal(environment);
        }
    }
    private static string Quote(string value)
    {
        var result = new StringBuilder("\""); int slashes = 0;
        foreach (char c in value) { if (c == '\\') { slashes++; continue; } if (c == '"') { result.Append('\\', slashes * 2 + 1).Append(c); slashes = 0; continue; } result.Append('\\', slashes).Append(c); slashes = 0; }
        return result.Append('\\', slashes * 2).Append('"').ToString();
    }
}
