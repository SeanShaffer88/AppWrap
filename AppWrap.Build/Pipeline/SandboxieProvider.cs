using System.Diagnostics;
using AppWrap.Build.Audit;
using AppWrap.Core;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;
using Microsoft.Win32;

namespace AppWrap.Build.Pipeline;

/// <summary>
/// Finds Sandboxie-Plus on this machine, using exactly the facts the
/// pinned lock records: the Inno Setup uninstall key the official
/// installer writes (AppId "Sandboxie-Plus"), the SbieSvc service key,
/// and Start.exe in the install folder. Windows-only at runtime.
/// </summary>
public static class SandboxieLocator
{
    public static SandboxieDetection Detect()
    {
        if (!OperatingSystem.IsWindows()) return SandboxieDetection.Absent;
        var pin = SandboxieLock.Pinned;
        string? installPath = null;
        string? version = null;
        var uninstallPresent = false;
        try
        {
            using var uninstall = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Sandboxie-Plus_is1");
            if (uninstall is not null)
            {
                uninstallPresent = true;
                version = uninstall.GetValue("DisplayVersion") as string;
                installPath = uninstall.GetValue("Inno Setup: App Path") as string;
            }
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or System.Security.SecurityException) { }
        var servicePresent = false;
        try
        {
            using var service = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Services\SbieSvc");
            servicePresent = service is not null;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or System.Security.SecurityException) { }
        installPath ??= pin.DefaultInstallDirectory;
        var startPresent = Path.IsPathFullyQualified(installPath) && !installPath.StartsWith(@"\\", StringComparison.Ordinal)
            && new DriveInfo(Path.GetPathRoot(installPath)!).DriveType == DriveType.Fixed
            && File.Exists(Path.Combine(installPath, "Start.exe"));
        return new SandboxieDetection(uninstallPresent, servicePresent, startPresent, version, installPath);
    }

    /// <summary>The install folder when a working install was detected, else null.</summary>
    public static string? InstallPath()
    {
        var detection = Detect();
        return detection.LooksInstalled ? detection.InstallPath : null;
    }
}

/// <summary>Version-qualified, positively owned Sandboxie control and retained-state capture.</summary>
public sealed partial class SandboxieProvider : ISandboxNativeLaunchProvider
{
    private readonly string? installPath;
    private readonly Dictionary<string, SandboxieBoxSpec> owned = new(StringComparer.OrdinalIgnoreCase);
    private readonly SemaphoreSlim operations = new(1, 1);
    public SandboxieProvider() => installPath = SandboxieLocator.InstallPath();
    public bool IsAvailable => InspectCapture().Available;
    private string StartExe => Path.Combine(installPath!, "Start.exe");
    private string ConfigExe => Path.Combine(installPath!, "SbieIni.exe");
    private static string[] Lines(string output) => output.Split(['\r', '\n'], StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
    private async Task<string> Command(string executable, IReadOnlyList<string> arguments, CancellationToken token)
    {
        var result = await ProcessRunner.RunAsync(executable, arguments, installPath!, token, TimeSpan.FromSeconds(30)).ConfigureAwait(false);
        if (result.ExitCode != 0) throw new BuildFailureException("The sandbox control operation failed; execution was stopped.", "Sandbox control returned " + result.ExitCode + ".");
        return result.Log.Trim();
    }
    public async Task<SandboxRunOutcome> RunAsync(SandboxieBoxSpec spec, string executable, IReadOnlyList<string> arguments, TimeSpan timeout, CancellationToken token)
    {
        SandboxCaptureLease? lease;
        lock (captures) lease = captures.Values.SingleOrDefault(state => state.Spec == spec)?.Lease;
        lease ??= await OpenCaptureAsync(spec, new(), token).ConfigureAwait(false);
        return await RunCapturedAsync(lease, executable, arguments, new Dictionary<string, string>(), timeout, token).ConfigureAwait(false);
    }
    /// <summary>
    /// The working-directory run (a zip app's extracted payload folder):
    /// the boxed launch starts from that folder instead of the Sandboxie
    /// install folder, through the same owned capture lease.
    /// </summary>
    public async Task<SandboxRunOutcome> RunAsync(SandboxieBoxSpec spec, string executable, IReadOnlyList<string> arguments, TimeSpan timeout, CancellationToken token, string? workingDirectory)
    {
        if (workingDirectory is not null)
        {
            InputRules.SafePath(workingDirectory);
            if (!Path.IsPathFullyQualified(workingDirectory) || !Directory.Exists(workingDirectory))
                throw new UserInputException("Choose an existing working folder for the sandboxed run.");
        }
        SandboxCaptureLease? lease;
        lock (captures) lease = captures.Values.SingleOrDefault(state => state.Spec == spec)?.Lease;
        lease ??= await OpenCaptureAsync(spec, new(), token).ConfigureAwait(false);
        return await RunCapturedCoreAsync(lease, executable, arguments, new Dictionary<string, string>(), timeout, token,
            SandboxCaptureRunPurpose.Installer, null, workingDirectory).ConfigureAwait(false);
    }
    public async Task<CleanupOutcome> ReleaseAsync(SandboxieBoxSpec spec, CancellationToken token)
    {
        SandboxCaptureLease? lease;
        lock (captures) lease = captures.Values.SingleOrDefault(state => state.Spec == spec)?.Lease;
        if (lease != null) return await CloseCaptureAsync(lease, token).ConfigureAwait(false);
        // Failed configuration can leave an owned receipt before the native lease exists.
        if (!owned.TryGetValue(spec.BoxName, out var actual)) return new("Removed", [], []);
        if (actual != spec) return new("Retained", [spec.FileRootPath], ["Sandbox ownership mismatch; no cleanup attempted."]);
        // A partial configuration never grants process-termination authority. Remove it only
        // after querying the exact owned roots and proving that it has no active members.
        try
        {
            using var native = new PortabilizationSandboxNative(installPath!);
            var roots = native.Roots(spec.BoxName); ValidateRoots(spec, roots);
            if (native.Members(spec.BoxName, roots, 0).Count != 0)
                return new("Retained", [spec.FileRootPath], ["Partially configured owned box has active members; automatic cleanup was refused: " + spec.BoxName]);
            return await RemoveConfiguration(spec, token).ConfigureAwait(false);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or System.ComponentModel.Win32Exception)
        { return new("Retained", [spec.FileRootPath], ["Partially configured owned box requires recovery: " + spec.BoxName + " (" + error.GetType().Name + ")."]); }
    }
    private async Task<CleanupOutcome> RemoveConfiguration(SandboxieBoxSpec spec, CancellationToken token)
    {
        try
        {
            await Command(ConfigExe, ["set", spec.BoxName, "*"], token).ConfigureAwait(false);
            await Command(StartExe, ["/reload"], token).ConfigureAwait(false);
            if (Lines(await Command(ConfigExe, ["query", "*"], token).ConfigureAwait(false)).Contains(spec.BoxName, StringComparer.OrdinalIgnoreCase))
                throw new IOException("Owned sandbox configuration remains registered.");
            owned.Remove(spec.BoxName);
            return new("Removed", [], []);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or BuildFailureException or OperationCanceledException or TimeoutException)
        { return new("Retained", [spec.FileRootPath], ["Owned sandbox configuration retained: " + spec.BoxName + ": " + error.GetType().Name]); }
    }
    public IReadOnlyList<string> HarvestFiles(SandboxieBoxSpec spec)
    {
        CaptureState state;
        lock (captures) state = captures.Values.SingleOrDefault(item => item.Spec == spec) ?? throw new IOException("An owned capture lease is required.");
        return CaptureAsync(state.Lease, AppWrap.Core.Audit.PortabilizationStage.CapturingRuntime, CancellationToken.None)
            .GetAwaiter().GetResult().Files.Where(item => item.DeletionState == "Present").Select(item => item.BoxRelativePath).ToArray();
    }
    public RegistrySnapshot CaptureBoxRegistry(SandboxieBoxSpec spec, CancellationToken token)
    {
        CaptureState state;
        lock (captures) state = captures.Values.SingleOrDefault(item => item.Spec == spec) ?? throw new IOException("An owned capture lease is required.");
        var checkpoint = CaptureAsync(state.Lease, AppWrap.Core.Audit.PortabilizationStage.CapturingRuntime, token).GetAwaiter().GetResult();
        var keys = new Dictionary<string, IReadOnlyDictionary<string, RegistryValueSnapshot>>(StringComparer.OrdinalIgnoreCase);
        foreach (var group in checkpoint.Registry.Where(item => item.DeletionState == "Present").GroupBy(item => item.LogicalKeyPath, StringComparer.OrdinalIgnoreCase))
            keys[SandboxieHarvest.LoadRootFor(spec) + "\\" + group.Key] = group.ToDictionary(item => item.Name,
                item => new RegistryValueSnapshot(item.Name, item.Kind, LegacyData(item.Data)), StringComparer.OrdinalIgnoreCase);
        return new(keys, checkpoint.CoverageIssues);
    }
    private static string LegacyData(object? data) => data switch
    {
        null => "", byte[] bytes => Convert.ToHexString(bytes), string[] strings => string.Join("\0", strings),
        _ => Convert.ToString(data, System.Globalization.CultureInfo.InvariantCulture) ?? ""
    };
    /// <summary>
    /// The fail-closed exit check for a checked sandbox control step: a
    /// timeout or a nonzero exit stops the audit instead of letting the
    /// step's absence masquerade as a clean result.
    /// </summary>
    internal static void EnsureSuccessfulExit(string operation, int? exitCode, bool timedOut)
    {
        if (timedOut)
            throw new BuildFailureException($"AppWrap couldn't {operation} before the timeout; the Sandboxie audit stopped instead of claiming a clean result.",
                $"{operation} exceeded 30 seconds.");
        if (exitCode is not 0)
            throw new BuildFailureException($"AppWrap couldn't {operation}; the Sandboxie audit stopped instead of claiming a clean result.",
                $"{operation} exited with code {exitCode?.ToString() ?? "unknown"}.");
    }
}
