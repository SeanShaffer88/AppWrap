using System.Text;
using System.Collections.Immutable;
using AppWrap.Core.Audit;
using AppWrap.Core.TestHarness;

namespace AppWrap.Core.Pipeline;

public enum RegistryDeletionMode { LegacyRetained = 0, PackagedValidationV2 = 1 }

/// <summary>One dedicated AppWrap box: its name, where its file root lives (a scratch folder), and its network posture.</summary>
public sealed record SandboxieBoxSpec(string BoxName, string FileRootPath, bool BlockNetworkFiles = true)
{
    /// <summary>Explicit validation-only engine semantics. Existing constructors and factories remain legacy.</summary>
    public RegistryDeletionMode RegistryDeletionMode { get; init; } = RegistryDeletionMode.LegacyRetained;
    /// <summary>Immutable restrictions for private V2 host-fallback masks, never execution or cleanup authority.</summary>
    public ImmutableArray<string> RegistryValidationBranches { get; init; } = [];
    /// <summary>The profiling box: vendor installers and audited apps run here.</summary>
    public static SandboxieBoxSpec Profiling(string fileRootPath) => new("AW_" + Guid.NewGuid().ToString("N")[..29], fileRootPath);

    /// <summary>The leak-verification box: the packaged app runs here against a clean host.</summary>
    public static SandboxieBoxSpec LeakTest(string fileRootPath) => new("AW_" + Guid.NewGuid().ToString("N")[..29], fileRootPath);

    public static SandboxieBoxSpec PackagedValidation(string fileRootPath, ImmutableArray<string> appBranches)
    {
        if (appBranches.IsDefaultOrEmpty || appBranches.Length > 64) throw new UserInputException("Use a bounded nonempty set of exact validation registry branches.");
        const string hive = "HKEY_CURRENT_USER";
        var branches = ImmutableArray.CreateBuilder<string>(); var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var controls = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        const string backup = @"HKEY_CURRENT_USER\SOFTWARE\PORTABLEAPPS.COM\KEYS";
        foreach (var supplied in appBranches)
        {
            if (supplied == null) throw new UserInputException("A validation registry branch is missing.");
            var key = supplied.StartsWith(@"HKCU\", StringComparison.OrdinalIgnoreCase) ? hive + supplied[4..] : supplied;
            key = key.ToUpperInvariant();
            try { _ = new UnicodeEncoding(false, false, true).GetByteCount(key); }
            catch (EncoderFallbackException) { throw new UserInputException("A validation registry branch contains invalid UTF16."); }
            var parts = key.Split('\\');
            if (!key.StartsWith(hive + @"\SOFTWARE\", StringComparison.Ordinal) || parts.Length is < 3 or > 28 || key.Length > 2048
                || parts.Any(part => part.Length is 0 or > 256 || part is "." or ".." || part.EndsWith(' ') || part.EndsWith('.')
                    || part.Any(c => char.IsControl(c) || c is '/' or ':' or '|' or '%' or '$' or '"' or '*' or '?'))
                || parts[2] is "CLASSES" or "PORTABLEAPPS.COM" || !seen.Add(key))
                throw new UserInputException("Validation requires distinct literal app-specific HKCU Software branches with supported views.");
            branches.Add(key);
            var suffix = "HKCU" + key[hive.Length..];
            var leaf = backup + "\\" + suffix;
            if (leaf.Length > 2048) throw new UserInputException("The exact PAL backup branch exceeds its bound.");
            while (true)
            {
                controls.Add(suffix.Length == 0 ? backup : backup + "\\" + suffix);
                var separator = suffix.LastIndexOf('\\');
                if (separator < 0) { if (suffix.Length == 0) break; suffix = ""; }
                else suffix = suffix[..separator];
            }
        }
        controls.Add(@"HKEY_CURRENT_USER\SOFTWARE\PORTABLEAPPS.COM");
        if (controls.Count + branches.Count > 128) throw new UserInputException("The exact validation registry scope exceeds its path bound.");
        return LeakTest(fileRootPath) with { RegistryDeletionMode = RegistryDeletionMode.PackagedValidationV2,
            RegistryValidationBranches = branches.Order(StringComparer.Ordinal).ToImmutableArray() };
    }
}

/// <summary>
/// Generates the Sandboxie.ini section for a dedicated AppWrap box. The
/// box root is a scratch folder the caller owns (so harvest and cleanup
/// never touch the user's own boxes), the box never auto-recovers files
/// into the host profile, and network *file* access is blocked —
/// profiling needs no network. Pure text generation: check-covered.
/// Installing the section into the live Sandboxie configuration is the
/// Build provider's platform work.
/// </summary>
public static class SandboxieBoxConfig
{
    public static string Generate(SandboxieBoxSpec spec)
    {
        ArgumentNullException.ThrowIfNull(spec);
        if (string.IsNullOrWhiteSpace(spec.BoxName) || spec.BoxName.Any(c => !(char.IsAsciiLetterOrDigit(c) || c is '_' or '-')))
            throw new UserInputException("Choose a sandbox name with letters, digits, '-' or '_' only.");
        // The file root is a Windows path for the box, not a path this
        // process touches: it is validated for shape only, never resolved.
        if (string.IsNullOrWhiteSpace(spec.FileRootPath) || spec.FileRootPath.Any(char.IsControl))
            throw new UserInputException("Choose a sandbox file root folder.");
        var builder = new StringBuilder();
        builder.Append('[').Append(spec.BoxName).AppendLine("]");
        builder.AppendLine("Enabled=y");
        builder.Append("FileRootPath=").AppendLine(spec.FileRootPath.Replace('/', '\\'));
        builder.AppendLine("AutoDelete=n");
        builder.AppendLine("AutoRecover=n");
        builder.AppendLine("NotifyDirectAccessDenied=n");
        if (spec.BlockNetworkFiles) builder.AppendLine("BlockNetworkFiles=y");
        return builder.ToString();
    }

    /// <summary>
    /// Replaces this AppWrap box's existing section, or appends it when
    /// absent. The fallback writer uses this to refresh the per-run file
    /// root without leaving duplicate or stale box configuration behind.
    /// </summary>
    public static string UpsertSection(string existing, SandboxieBoxSpec spec)
    {
        ArgumentNullException.ThrowIfNull(existing);
        var section = Generate(spec).TrimEnd('\r', '\n');
        var lines = existing.Replace("\r\n", "\n", StringComparison.Ordinal)
            .Replace('\r', '\n')
            .Split('\n')
            .ToList();
        var header = "[" + spec.BoxName + "]";
        var start = lines.FindIndex(line => string.Equals(line.Trim(), header, StringComparison.OrdinalIgnoreCase));
        var sectionLines = section.Split('\n');
        if (start < 0)
        {
            while (lines.Count > 0 && lines[^1].Length == 0) lines.RemoveAt(lines.Count - 1);
            if (lines.Count > 0) lines.Add("");
            lines.AddRange(sectionLines);
        }
        else
        {
            var end = start + 1;
            while (end < lines.Count && !(lines[end].TrimStart().StartsWith('[') && lines[end].TrimEnd().EndsWith(']')))
                end++;
            lines.RemoveRange(start, end - start);
            lines.InsertRange(start, sectionLines);
        }
        return string.Join("\r\n", lines);
    }
}

/// <summary>Private diagnostic identity observed in one issued box/run, never process-control authority.</summary>
public sealed record SandboxObservedProcess(uint ProcessId, ulong CreationFileTime);
/// <summary>How a sandboxed run ended (the Sandboxie Start.exe launcher reports the boxed program's exit code).</summary>
public sealed record SandboxRunOutcome(int? ExitCode, bool TimedOut, TimeSpan Duration, bool LifetimeComplete = true, IReadOnlyList<CoverageIssue>? CoverageIssues = null)
{
    /// <summary>Bounded private discovery output; never include in ordinary UI or audit logs.</summary>
    public string CapturedOutput { get; init; } = "";
    public IReadOnlyList<string> AutoLaunchedApplications { get; init; } = [];
    public bool ForcedTermination { get; init; }
    /// <summary>Private diagnostic observations from the exact issuing provider/run; never process-control authority.</summary>
    public ImmutableArray<SandboxObservedProcess> OwnedProcesses { get; init; } = [];
    public bool OwnedProcessObservationsTruncated { get; init; }
}

/// <summary>
/// The Sandboxie execution seam. The production implementation
/// (AppWrap.Build) drives the installed Sandboxie-Plus Start.exe;
/// checks substitute a fake. A caller that requires sandboxing must fail
/// closed when no provider is available; when no implementation reports
/// itself unavailable, callers must refuse an explicitly isolated run.
/// A host route is a separate, explicit choice.
/// </summary>
public interface ISandboxProvider
{
    bool IsAvailable { get; }

    Task<CleanupOutcome> ReleaseAsync(SandboxieBoxSpec spec, CancellationToken token) =>
        Task.FromResult(new CleanupOutcome("Unknown", [spec.FileRootPath], ["The provider does not report owned configuration cleanup."]));

    /// <summary>Runs one executable inside the box described by <paramref name="spec"/> and waits for it.</summary>
    Task<SandboxRunOutcome> RunAsync(SandboxieBoxSpec spec, string executable, IReadOnlyList<string> arguments, TimeSpan timeout, CancellationToken token);

    /// <summary>
    /// Runs one executable inside the box with a requested working
    /// directory (the extracted payload folder for a zip's app).
    /// Providers that cannot honor it use the plain run; the production
    /// provider threads it into the boxed launch.
    /// </summary>
    Task<SandboxRunOutcome> RunAsync(SandboxieBoxSpec spec, string executable, IReadOnlyList<string> arguments, TimeSpan timeout, CancellationToken token, string? workingDirectory)
        => RunAsync(spec, executable, arguments, timeout, token);

    /// <summary>Box-root-relative paths of every file the box currently holds (the harvest source).</summary>
    IReadOnlyList<string> HarvestFiles(SandboxieBoxSpec spec);

    /// <summary>
    /// A snapshot of the box's own registry hive (loaded under
    /// <see cref="SandboxieHarvest.LoadRootFor"/>), or an empty snapshot
    /// when the box wrote no registry state. A present hive that cannot be
    /// loaded must fail the audit rather than appear to contain no changes.
    /// Convert the snapshot with SandboxieHarvest.FromLoadedHive.
    /// </summary>
    RegistrySnapshot CaptureBoxRegistry(SandboxieBoxSpec spec, CancellationToken token);
}

/// <summary>
/// Turns a Sandboxie harvest into audit findings in the same shape the
/// host runtime pass produces, so both observation backends feed one
/// report and one draft synthesis. Box file paths are mapped back to
/// host paths and then to PAL tokens; AppData/ProgramData app folders
/// become data-location findings (grouped per app folder — the folder is
/// the portable unit), driver files stay hard warnings.
/// </summary>
public static class SandboxieHarvest
{
    /// <summary>The scratch HKLM key the Build provider loads a box hive under; one per box name.</summary>
    public static string LoadRootFor(SandboxieBoxSpec spec) => @"HKLM\AppWrapSandboxHive-" + spec.BoxName;

    public static IReadOnlyList<AuditFinding> FromBoxFiles(IEnumerable<string> boxRelativePaths, SandboxieBoxSpec spec, PalPathContext context)
    {
        ArgumentNullException.ThrowIfNull(boxRelativePaths);
        ArgumentNullException.ThrowIfNull(spec);
        ArgumentNullException.ThrowIfNull(context);
        var findings = new List<AuditFinding>();
        var dataFolders = new SortedSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var relative in boxRelativePaths)
        {
            var host = PalPathMapper.BoxPathToHostPath(relative, context);
            if (host is null) continue;
            var tokenized = PalPathMapper.ToPalPath(host, context);
            var name = Path.GetFileName(host);
            if (name.EndsWith(".sys", StringComparison.OrdinalIgnoreCase))
            {
                findings.Add(new AuditFinding(AuditFindingKind.ServiceOrDriver, tokenized,
                    "A driver file was written inside the sandbox. PAL cannot make drivers portable; the package will still install the driver on the host.",
                    "sandboxie box harvest: " + relative.Replace('\\', '/'), AuditConfidence.High, HardWarning: true));
                continue;
            }
            if (TryAppFolder(tokenized, out var folder)) { dataFolders.Add(folder); continue; }
            if (name.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
                findings.Add(new AuditFinding(AuditFindingKind.Executable, tokenized,
                    "Executable written inside the sandbox.", "sandboxie box harvest: " + relative.Replace('\\', '/'), AuditConfidence.High));
        }
        foreach (var folder in dataFolders)
            findings.Add(new AuditFinding(AuditFindingKind.FileDataLocation, folder,
                "The sandboxed app keeps data in this host location; the draft profile redirects it into the portable Data folder.",
                "sandboxie box harvest", AuditConfidence.High, SubjectIsDirectory: true));
        return findings;
    }

    /// <summary>The app folder (token + first segment) of an AppData/ProgramData-shaped tokenized path.</summary>
    private static bool TryAppFolder(string tokenized, out string folder)
    {
        folder = "";
        foreach (var token in new[] { "%APPDATA%", "%LOCALAPPDATA%", "%PROGRAMDATA%" })
        {
            if (!tokenized.StartsWith(token + "\\", StringComparison.OrdinalIgnoreCase)) continue;
            var first = tokenized[(token.Length + 1)..].Split('\\')[0];
            if (first.Length == 0) return false;
            folder = token + "\\" + first;
            return true;
        }
        return false;
    }

    /// <summary>
    /// Converts a snapshot of a box's registry hive (loaded under
    /// <paramref name="loadRoot"/> by the Build provider) into detected
    /// changes. A fresh box's hive holds only what boxed programs wrote,
    /// so every value is a creation relative to the clean host. Hive
    /// layout prefixes are normalized: a MACHINE subtree becomes HKLM,
    /// a USER\&lt;sid&gt; subtree becomes HKCU; anything unrecognized is
    /// skipped rather than misattributed. The changes then flow through
    /// the audit's runtime-findings conversion like any other runtime
    /// observation.
    /// </summary>
    public static IReadOnlyList<DetectedRegistryChange> FromLoadedHive(RegistrySnapshot boxSnapshot, string loadRoot)
    {
        ArgumentNullException.ThrowIfNull(boxSnapshot);
        var prefix = RegistrySnapshot.NormalizeKeyPath(loadRoot).TrimEnd('\\') + "\\";
        var changes = new List<DetectedRegistryChange>();
        foreach (var (key, values) in boxSnapshot.Keys)
        {
            var normalized = RegistrySnapshot.NormalizeKeyPath(key);
            if (!normalized.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)) continue;
            var rest = normalized[prefix.Length..];
            var segments = rest.Split('\\', StringSplitOptions.RemoveEmptyEntries);
            if (segments.Length == 0) continue;
            string mapped;
            if (segments[0].Equals("MACHINE", StringComparison.OrdinalIgnoreCase))
                mapped = "HKLM" + (segments.Length > 1 ? "\\" + string.Join("\\", segments.Skip(1)) : "");
            else if (segments[0].Equals("USER", StringComparison.OrdinalIgnoreCase) && segments.Length >= 2)
                mapped = "HKCU" + (segments.Length > 2 ? "\\" + string.Join("\\", segments.Skip(2)) : "");
            else if (segments[0] is "HKCU" or "HKLM" or "HKCR" or "HKU" or "HKCC")
                mapped = rest;
            else continue;
            foreach (var value in values.Values)
                changes.Add(RegistryClassifier.Describe(mapped, value.Name, RegistryChangeKind.ValueCreated, value.Data, value.Kind));
        }
        return changes;
    }
}
