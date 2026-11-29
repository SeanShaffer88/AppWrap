using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;

namespace AppWrap.Build.Audit;

/// <summary>One conversion runtime-audit run: install this source, then launch the installed app once.</summary>
public sealed record RuntimeAuditRequest(
    string SourcePath,
    string? LaunchExecutable = null,
    IReadOnlyList<string>? SilentArguments = null,
    IReadOnlyList<string>? RegistryRoots = null,
    TimeSpan? InstallerTimeout = null,
    TimeSpan? AppTimeout = null);

public sealed record RuntimeAuditResult(
    AuditReport Report,
    IReadOnlyList<DetectedRegistryChange> RegistryChanges,
    string InstallDirectory,
    int? InstallerExitCode,
    int? AppExitCode,
    bool AppTimedOut,
    string? CleanupWarning,
    CleanupOutcome? Cleanup = null,
    bool LifetimeComplete = true,
    IReadOnlyList<CoverageIssue>? CoverageIssues = null);

/// <summary>
/// The runtime half of the portable-conversion audit. This is an explicit,
/// user-invoked operation in the test harness's discipline — no build path
/// references it, and it runs only when the user asks for the runtime pass:
///
/// 1. The registry roots (default: the harness's HKCU/HKLM Software roots)
///    are snapshotted.
/// 2. The vendor installer runs silently (family silent switches, or the
///    caller's explicit arguments) with its install target inside a
///    throwaway scratch tree under the system temp folder.
/// 3. The installed folder is inventoried with the static auditor, and the
///    installed app is launched once from the scratch copy.
/// 4. The registry is snapshotted again; the diff becomes registry
///    findings merged into the static report.
///
/// Honest limits: the installer runs on this machine (its registry writes
/// land in the real registry — observing them is the point of the pass —
/// and AppWrap does not uninstall it afterwards; the install *files* go to
/// the scratch tree, which is deleted afterwards). An installer that needs
/// administrator rights, a reboot or interaction will fail or time out,
/// and that outcome is reported, not hidden. Windows-only at runtime.
/// </summary>
public static class RuntimeAuditor
{
    public static readonly TimeSpan DefaultInstallerTimeout = TimeSpan.FromMinutes(5);
    public static readonly TimeSpan DefaultAppTimeout = TimeSpan.FromSeconds(60);

    public static Task<RuntimeAuditResult> RunAsync(RuntimeAuditRequest request, CancellationToken token) =>
        RunAsync(request, new WindowsRegistrySnapshotProvider(), new WindowsMsiReader(), token);

    public static async Task<RuntimeAuditResult> RunAsync(RuntimeAuditRequest request,
        IRegistrySnapshotProvider registryProvider, IMsiReader msiReader, CancellationToken token)
    {
        ArgumentNullException.ThrowIfNull(request);
        ArgumentNullException.ThrowIfNull(registryProvider);
        if (!OperatingSystem.IsWindows())
            throw new BuildFailureException("The runtime audit needs Windows: it runs the vendor installer and observes the registry. The static audit works on this machine.", "Runtime audit requested on a non-Windows host.");
        InputRules.SafePath(request.SourcePath);
        if (!File.Exists(request.SourcePath)) throw new UserInputException("Choose an installer file that still exists.");
        var extension = Path.GetExtension(request.SourcePath).ToLowerInvariant();
        if (extension is not (".exe" or ".msi")) throw new UserInputException("The runtime audit takes a setup .exe or .msi file.");

        var roots = request.RegistryRoots ?? TestHarness.DefaultRegistryRoots;
        var staticReport = extension == ".msi"
            ? StaticAuditor.AuditMsi(request.SourcePath, msiReader)
            : StaticAuditor.AuditExe(request.SourcePath);
        var workRoot = Path.Combine(Path.GetTempPath(), "appwrap-audit-" + Guid.NewGuid().ToString("N"));
        var installDir = Path.Combine(workRoot, "install");
        Directory.CreateDirectory(installDir);
        RuntimeAuditResult? result = null;
        Exception? primaryFailure = null;
        try
        {
            var (executable, arguments) = InstallCommand(request, installDir);
            var registryBefore = registryProvider.Capture(roots, token);
            var installer = await OwnedProcessLifetime.RunAsync(new(executable, workRoot, new Dictionary<string, string>()), arguments, request.InstallerTimeout ?? DefaultInstallerTimeout, token).ConfigureAwait(false);
            if (installer.TimedOut) throw new TimeoutException("The installer and its owned descendants exceeded the audit timeout.");
            token.ThrowIfCancellationRequested();

            var findings = new List<AuditFinding>(staticReport.Findings);
            AuditReport? inventory = null;
            if (Directory.EnumerateFileSystemEntries(installDir).Any())
            {
                inventory = StaticAuditor.AuditFolder(installDir, request.SourcePath, AuditSourceKind.ExtractedFolder, token);
                findings.AddRange(inventory.Findings);
            }
            else
            {
                findings.Add(new AuditFinding(AuditFindingKind.StaticAuditLimited, Path.GetFileName(request.SourcePath),
                    "The installer reported success but left nothing in its scratch install folder — it may have installed to a default location instead. Registry findings below still describe what it did.",
                    "runtime audit: install folder inventory", AuditConfidence.Medium));
            }

            int? appExitCode = null;
            var appTimedOut = false;
            var launch = request.LaunchExecutable ?? inventory?.MainExecutable;
            if (launch is not null)
            {
                var launchPath = ResolveOwnedLaunch(installDir, launch);
                if (File.Exists(launchPath))
                {
                    try
                    {
                        var app = await OwnedProcessLifetime.RunAsync(new(launchPath, installDir, new Dictionary<string, string>()), [], request.AppTimeout ?? DefaultAppTimeout, token).ConfigureAwait(false);
                        appExitCode = app.ExitCode;
                        appTimedOut = app.TimedOut;
                    }
                    catch (TimeoutException) { appTimedOut = true; }
                }
            }
            var registryAfter = registryProvider.Capture(roots, token);
            var registryChanges = registryBefore.Diff(registryAfter);
            var coverage = registryBefore.CoverageIssues.Concat(registryAfter.CoverageIssues).ToArray();
            findings.AddRange(CoverageFindings(coverage));
            findings.AddRange(RuntimeFindings.FromRegistryChanges(registryChanges));
            findings.Add(TemporaryPayloadFinding());
            var merged = staticReport with { Findings = findings, PayloadFolder = null, MainExecutable = launch ?? staticReport.MainExecutable };
            result = new RuntimeAuditResult(merged, registryChanges, installDir, installer.ExitCode, appExitCode, appTimedOut, null, LifetimeComplete: true, CoverageIssues: coverage);
        }
        catch (Exception error) { primaryFailure = error; throw; }
        finally
        {
            var previousCleanup = primaryFailure is null ? null : OperationCleanup.GetOutcome(primaryFailure);
            var cleanup = previousCleanup is null ? OperationCleanup.DeleteOwnedTree(workRoot)
                : OperationCleanup.Merge(previousCleanup, new CleanupOutcome("Retained", [workRoot], []));
            if (primaryFailure is not null) OperationCleanup.Attach(primaryFailure, cleanup);
            if (result is not null) result = result with { Cleanup = cleanup, CleanupWarning = cleanup.Warnings.Count == 0 ? null : string.Join("\n", cleanup.Warnings) };
        }
        return result!;
    }

    /// <summary>
    /// The sandboxed route (pipeline stage 2): the same install + launch
    /// observation, but the vendor installer and the installed app run
    /// inside a dedicated Sandboxie box whose file root is a scratch
    /// folder, so nothing they write touches the real host filesystem or
    /// registry. The harvest — box files mapped back to host/PAL paths,
    /// and any supported registry observations — becomes the findings, through
    /// the same classification as the host route. Unavailable isolation is refused.
    /// Coverage limitations are explicit findings. The
    /// install target inside the box is still a scratch path, so the
    /// installer's own silent switches behave exactly as on the host
    /// route. Windows-only at runtime; Unverified.
    /// </summary>
    public static async Task<RuntimeAuditResult> RunSandboxedAsync(RuntimeAuditRequest request,
        ISandboxProvider sandbox, IMsiReader msiReader, CancellationToken token)
    {
        ArgumentNullException.ThrowIfNull(request);
        ArgumentNullException.ThrowIfNull(sandbox);
        if (!sandbox.IsAvailable)
            throw new BuildFailureException("Sandboxie-Plus is not installed, so the sandboxed profiling route cannot run. No host fallback was attempted.", "Sandboxed runtime audit requested without Sandboxie.");
        InputRules.SafePath(request.SourcePath);
        if (!File.Exists(request.SourcePath)) throw new UserInputException("Choose an installer file that still exists.");
        var extension = Path.GetExtension(request.SourcePath).ToLowerInvariant();
        if (extension is not (".exe" or ".msi")) throw new UserInputException("The runtime audit takes a setup .exe or .msi file.");

        var staticReport = extension == ".msi"
            ? StaticAuditor.AuditMsi(request.SourcePath, msiReader)
            : StaticAuditor.AuditExe(request.SourcePath);
        var workRoot = Path.Combine(Path.GetTempPath(), "appwrap-audit-box-" + Guid.NewGuid().ToString("N"));
        var installDir = Path.Combine(workRoot, "install");
        Directory.CreateDirectory(installDir);
        var spec = SandboxieBoxSpec.Profiling(Path.Combine(workRoot, "box"));
        Directory.CreateDirectory(spec.FileRootPath);
        RuntimeAuditResult? result = null;
        Exception? primaryFailure = null;
        try
        {
            var (executable, arguments) = InstallCommand(request, installDir);
            var installer = await sandbox.RunAsync(spec, executable, arguments, request.InstallerTimeout ?? DefaultInstallerTimeout, token).ConfigureAwait(false);
            if (installer.TimedOut) throw new TimeoutException("The isolated installer and its boxed descendants exceeded the audit timeout.");
            token.ThrowIfCancellationRequested();

            var context = HostContext();
            var boxFiles = sandbox.HarvestFiles(spec);
            var findings = new List<AuditFinding>(staticReport.Findings);
            findings.AddRange(SandboxieHarvest.FromBoxFiles(boxFiles, spec, context));

            int? appExitCode = null;
            var appTimedOut = false;
            var lifetimeComplete = installer.LifetimeComplete;
            var lifetimeIssues = new List<CoverageIssue>(installer.CoverageIssues ?? []);
            var launch = request.LaunchExecutable;
            if (launch is null)
            {
                // The installed app's host path, mirrored back from the box:
                // the executable the harvest saw under the install folder.
                var installPrefix = installDir.Replace('/', '\\').TrimEnd('\\') + "\\";
                var candidates = boxFiles
                    .Select(f => PalPathMapper.BoxPathToHostPath(f, context))
                    .Where(p => p is not null && p.StartsWith(installPrefix, StringComparison.OrdinalIgnoreCase)
                        && p.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
                    .Where(p => !Path.GetFileName(p!).StartsWith("unins", StringComparison.OrdinalIgnoreCase)
                        && !Path.GetFileName(p!).Contains("updat", StringComparison.OrdinalIgnoreCase)
                        && !Path.GetFileName(p!).Contains("helper", StringComparison.OrdinalIgnoreCase))
                    .Distinct(StringComparer.OrdinalIgnoreCase).Take(2).ToArray();
                launch = candidates.Length == 1 ? candidates[0] : null;
                if (candidates.Length > 1) findings.Add(new AuditFinding(AuditFindingKind.StaticAuditLimited, "Main executable",
                    "Several installed applications remain plausible; choose the launch executable explicitly. No shortest-path guess was run.",
                    "isolated audit launch selection", AuditConfidence.High, HardWarning: true));
            }
            else
            {
                launch = ResolveOwnedLaunch(installDir, launch);
            }
            if (launch is not null)
            {
                var app = await sandbox.RunAsync(spec, launch, [], request.AppTimeout ?? DefaultAppTimeout, token).ConfigureAwait(false);
                appExitCode = app.ExitCode;
                appTimedOut = app.TimedOut;
                lifetimeComplete &= app.LifetimeComplete;
                lifetimeIssues.AddRange(app.CoverageIssues ?? []);
                // Re-harvest: the app's own writes join the findings too.
                findings.AddRange(SandboxieHarvest.FromBoxFiles(sandbox.HarvestFiles(spec), spec, context));
            }
            var registrySnapshot = sandbox.CaptureBoxRegistry(spec, token);
            var registryChanges = SandboxieHarvest.FromLoadedHive(registrySnapshot, SandboxieHarvest.LoadRootFor(spec));
            findings.AddRange(RuntimeFindings.FromRegistryChanges(registryChanges));
            findings.AddRange(CoverageFindings(registrySnapshot.CoverageIssues.Concat(lifetimeIssues)));
            findings.Add(TemporaryPayloadFinding());
            var merged = staticReport with
            {
                Findings = findings.GroupBy(f => (f.Kind, f.Subject)).Select(g => g.First()).ToList(),
                PayloadFolder = null,
                MainExecutable = launch is not null ? Path.GetFileName(launch) : staticReport.MainExecutable,
            };
            result = new RuntimeAuditResult(merged, registryChanges, installDir, installer.ExitCode, appExitCode, appTimedOut, null, LifetimeComplete: lifetimeComplete, CoverageIssues: registrySnapshot.CoverageIssues.Concat(lifetimeIssues).ToArray());
        }
        catch (Exception error) { primaryFailure = error; throw; }
        finally
        {
            CleanupOutcome cleanup;
            try { cleanup = await sandbox.ReleaseAsync(spec, CancellationToken.None).ConfigureAwait(false); }
            catch (Exception error) { cleanup = new("Retained", [workRoot], [error.Message]); }
            // Retain the files if configuration/process cleanup is uncertain; do not delete active box state.
            cleanup = cleanup.Status == "Removed" ? OperationCleanup.Merge(cleanup, OperationCleanup.DeleteOwnedTree(workRoot))
                : OperationCleanup.Merge(cleanup, new CleanupOutcome("Retained", [workRoot], []));
            if (primaryFailure is not null) OperationCleanup.Attach(primaryFailure, cleanup);
            if (result is not null) result = result with { Cleanup = cleanup, CleanupWarning = cleanup.Warnings.Count == 0 ? null : string.Join("\n", cleanup.Warnings) };
        }
        return result!;
    }

    private static AuditFinding TemporaryPayloadFinding() => new(AuditFindingKind.StaticAuditLimited, "Temporary payload",
        "This observation-only audit does not export its temporary installation. Use automatic portable conversion to retain a project and recovered payload before cleanup.",
        "runtime audit payload lifetime", AuditConfidence.High, HardWarning: true);

    private static string ResolveOwnedLaunch(string installDirectory, string relative)
    {
        var root = Path.GetFullPath(installDirectory).TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
        var resolved = Path.GetFullPath(Path.Combine(installDirectory, relative.Replace('/', Path.DirectorySeparatorChar)));
        InputRules.SafePath(resolved);
        if (!resolved.StartsWith(root, StringComparison.OrdinalIgnoreCase)) throw new UserInputException("Choose an audit launch file inside the owned installation folder.");
        return resolved;
    }

    private static IEnumerable<AuditFinding> CoverageFindings(IEnumerable<CoverageIssue> issues) =>
        issues.Select(issue => new AuditFinding(AuditFindingKind.StaticAuditLimited, issue.Path,
            issue.Area + " observation incomplete: " + issue.Reason, "runtime observation coverage", AuditConfidence.High, HardWarning: true));

    private static PalPathContext HostContext() => new(
        Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
        Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
        Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86),
        Environment.GetFolderPath(Environment.SpecialFolder.Windows),
        null, null);

    /// <summary>The silent install command for a source: caller arguments win; otherwise the family switches.</summary>
    internal static (string Executable, IReadOnlyList<string> Arguments) InstallCommand(RuntimeAuditRequest request, string installDir)
    {
        if (request.SilentArguments is { Count: > 0 }) return (request.SourcePath, request.SilentArguments);
        if (Path.GetExtension(request.SourcePath).Equals(".msi", StringComparison.OrdinalIgnoreCase))
            return (Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), "msiexec.exe"),
                ["/i", request.SourcePath, "/qn", "/norestart", "INSTALLDIR=" + installDir]);
        return StaticAuditor.DetectExeFamily(request.SourcePath) switch
        {
            StaticAuditor.InstallerFamily.Nsis => (request.SourcePath, ["/S", "/D=" + installDir]),
            StaticAuditor.InstallerFamily.InnoSetup => (request.SourcePath, ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/DIR=" + installDir]),
            StaticAuditor.InstallerFamily.MsiWrapper => (request.SourcePath, ["/quiet", "/norestart"]),
            _ => throw new UserInputException("AppWrap does not know this installer's silent switches, so it will not run it unattended. Pass the silent arguments explicitly (--silent-args) if you know them."),
        };
    }

}
