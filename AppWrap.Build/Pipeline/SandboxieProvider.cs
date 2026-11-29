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
        var startPresent = File.Exists(Path.Combine(installPath, "Start.exe"));
        return new SandboxieDetection(uninstallPresent, servicePresent, startPresent, version, installPath);
    }

    /// <summary>The install folder when a working install was detected, else null.</summary>
    public static string? InstallPath()
    {
        var detection = Detect();
        return detection.LooksInstalled ? detection.InstallPath : null;
    }
}

/// <summary>Uses only supported Sandboxie control tools, unique owned boxes and verified configuration.
/// Service-mediated process lifetime and offline hive coverage remain explicitly incomplete.</summary>
public sealed class SandboxieProvider : ISandboxProvider
{
    private readonly string? installPath;

    public SandboxieProvider() => installPath = SandboxieLocator.InstallPath();

    public bool IsAvailable => installPath is not null && File.Exists(Path.Combine(installPath, "SbieIni.exe"));

    private string StartExe => Path.Combine(installPath!, "Start.exe");

    private readonly Dictionary<string, SandboxieBoxSpec> owned = new(StringComparer.OrdinalIgnoreCase);
    private string ConfigExe => Path.Combine(installPath!, "SbieIni.exe");

    public async Task<SandboxRunOutcome> RunAsync(SandboxieBoxSpec spec, string executable, IReadOnlyList<string> arguments, TimeSpan timeout, CancellationToken token)
    {
        if (!IsAvailable || !File.Exists(ConfigExe)) throw new BuildFailureException("The sandboxed route needs Sandboxie-Plus and its supported SbieIni configuration tool. No application was launched.", "Required sandbox tools unavailable.");
        _ = SandboxieBoxConfig.Generate(spec);
        InputRules.SafePath(spec.FileRootPath);
        if (!Path.IsPathFullyQualified(spec.FileRootPath) || !spec.BoxName.StartsWith("AW_", StringComparison.Ordinal)
            || spec.BoxName.Length != 35 || !Guid.TryParseExact(spec.BoxName[^32..], "N", out _))
            throw new UserInputException("Sandbox execution requires a unique AppWrap-owned box and absolute scratch path.");
        if (!owned.ContainsKey(spec.BoxName))
        {
            var sections = await Command(ConfigExe, ["query", "*"], token).ConfigureAwait(false);
            if (Lines(sections).Contains(spec.BoxName, StringComparer.OrdinalIgnoreCase)) throw new UserInputException("The requested sandbox name already exists; no configuration was changed.");
            owned.Add(spec.BoxName, spec); // Track even partially configured boxes for finally cleanup.
            foreach (var pair in Settings(spec)) await Command(ConfigExe, ["set", spec.BoxName, pair.Key, pair.Value], token).ConfigureAwait(false);
            await Command(StartExe, ["/reload"], token).ConfigureAwait(false);
        }
        else if (owned[spec.BoxName] != spec) throw new UserInputException("The owned sandbox specification changed.");
        foreach (var pair in Settings(spec))
        {
            var effective = Lines(await Command(ConfigExe, ["query", spec.BoxName, pair.Key], token).ConfigureAwait(false));
            if (effective.Length != 1 || !string.Equals(effective[0], pair.Value, StringComparison.OrdinalIgnoreCase))
                throw new BuildFailureException("Sandbox configuration could not be verified. No application was launched.", "Setting readback mismatch: " + pair.Key);
        }
        Directory.CreateDirectory(spec.FileRootPath);
        var watch = Stopwatch.StartNew();
        var timedOut = false;
        int? exit = null;
        try
        {
            var result = await ProcessRunner.RunAsync(StartExe, new[] { "/box:" + spec.BoxName, "/wait", executable }.Concat(arguments), installPath!, token, timeout).ConfigureAwait(false);
            exit = result.ExitCode;
            while (await ActiveCount(spec, token).ConfigureAwait(false) != 0)
            {
                if (watch.Elapsed >= timeout) { timedOut = true; break; }
                await Task.Delay(50, token).ConfigureAwait(false);
            }
        }
        catch (TimeoutException) { timedOut = true; }
        catch (Exception error)
        {
            var primary = OperationCleanup.CancellationPrimary(error, token, spec.FileRootPath);
            try { await StopOwned(spec).ConfigureAwait(false); }
            catch (Exception cleanupError) { OperationCleanup.Attach(primary, new("Retained", [spec.FileRootPath], [cleanupError.Message])); }
            System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(primary).Throw();
            throw;
        }
        if (timedOut) await StopOwned(spec).ConfigureAwait(false);
        // The supported box-membership query covers service-created boxed descendants separately from the launcher job.
        return new(exit, timedOut, watch.Elapsed, true);
    }

    private static Dictionary<string, string> Settings(SandboxieBoxSpec spec) => new()
    {
        ["Enabled"] = "y", ["FileRootPath"] = spec.FileRootPath.Replace('/', '\\'),
        ["AutoDelete"] = "n", ["AutoRecover"] = "n", ["BlockNetworkFiles"] = spec.BlockNetworkFiles ? "y" : "n",
    };
    private static string[] Lines(string output) => output.Split(['\r', '\n'], StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
    private async Task<string> Command(string executable, IReadOnlyList<string> arguments, CancellationToken token)
    {
        var result = await ProcessRunner.RunAsync(executable, arguments, installPath!, token, TimeSpan.FromSeconds(30)).ConfigureAwait(false);
        if (result.ExitCode != 0) throw new BuildFailureException("The sandbox control operation failed; execution was stopped.", result.Log);
        return result.Log.Trim();
    }
    private async Task<int> ActiveCount(SandboxieBoxSpec spec, CancellationToken token)
    {
        var lines = Lines(await Command(StartExe, ["/box:" + spec.BoxName, "/listpids"], token).ConfigureAwait(false));
        if (lines.Length == 0 || !int.TryParse(lines[0], out var count) || count < 0 || lines.Length != count + 1
            || lines.Skip(1).Any(line => !uint.TryParse(line, out var pid) || pid == 0))
            throw new IOException("Sandbox process membership could not be verified.");
        return count;
    }
    private async Task StopOwned(SandboxieBoxSpec spec)
    {
        if (!owned.TryGetValue(spec.BoxName, out var actual) || actual != spec) throw new IOException("Sandbox ownership was not established.");
        await Command(StartExe, ["/box:" + spec.BoxName, "/terminate"], CancellationToken.None).ConfigureAwait(false);
        if (await ActiveCount(spec, CancellationToken.None).ConfigureAwait(false) != 0) throw new IOException("Owned sandbox processes remain active.");
    }
    public async Task<CleanupOutcome> ReleaseAsync(SandboxieBoxSpec spec, CancellationToken token)
    {
        if (!owned.TryGetValue(spec.BoxName, out var actual)) return new("Removed", [], []);
        if (actual != spec) return new("Retained", [spec.FileRootPath], ["Sandbox ownership mismatch; no cleanup attempted."]);
        try
        {
            await StopOwned(spec).ConfigureAwait(false);
            // SbieIni set <section> * with no value removes only that section.
            await Command(ConfigExe, ["set", spec.BoxName, "*"], token).ConfigureAwait(false);
            await Command(StartExe, ["/reload"], token).ConfigureAwait(false);
            var sections = Lines(await Command(ConfigExe, ["query", "*"], token).ConfigureAwait(false));
            if (sections.Contains(spec.BoxName, StringComparer.OrdinalIgnoreCase)) throw new IOException("Owned sandbox configuration remains registered.");
            owned.Remove(spec.BoxName);
            return new("Removed", [], []);
        }
        catch (Exception error) { return new("Retained", [spec.FileRootPath], ["Owned sandbox configuration retained: " + spec.BoxName + ": " + error.Message]); }
    }

    public IReadOnlyList<string> HarvestFiles(SandboxieBoxSpec spec)
    {
        if (!Directory.Exists(spec.FileRootPath)) return [];
        return Directory.EnumerateFiles(spec.FileRootPath, "*", SearchOption.AllDirectories)
            .Select(path => Path.GetRelativePath(spec.FileRootPath, path)).ToList();
    }

    public RegistrySnapshot CaptureBoxRegistry(SandboxieBoxSpec spec, CancellationToken token)
    {
        // Loading a hive requires privileges and mutates HKLM. Refuse that hidden host mutation;
        // an empty result with explicit coverage loss is safe and cannot establish PASS.
        return new RegistrySnapshot(new Dictionary<string, IReadOnlyDictionary<string, RegistryValueSnapshot>>(),
            [new("Registry", spec.FileRootPath, "Offline Sandboxie hive decoding is unavailable; boxed registry was not observed.")]);
    }
}
