using System.Collections.Immutable;
using System.IO.Compression;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;

namespace AppWrap.Build.Audit;

public sealed partial class PortabilizationService
{
    private static async Task<CleanupOutcome> CloseCapture(ISandboxCaptureProvider provider, SandboxCaptureLease lease)
    {
        try { return await provider.CloseCaptureAsync(lease, CancellationToken.None).ConfigureAwait(false); }
        catch (Exception error) { return new("Retained", [lease.Roots.FileRoot], ["Owned sandbox cleanup failed: " + error.GetType().Name]); }
    }
    private static void RequireRun(SandboxRunOutcome outcome, string action, string receiptId)
    {
        var facts = $" ForcedTermination={outcome.ForcedTermination}, LifetimeComplete={outcome.LifetimeComplete}, TimedOut={outcome.TimedOut}, ExitCode={outcome.ExitCode?.ToString(System.Globalization.CultureInfo.InvariantCulture) ?? "unavailable"}, Receipt={receiptId}.";
        if (outcome.ExitCode is 1641 or 3010) throw new NeedsInput("RebootRequired", "The isolated installer requested a reboot; no host reboot or administrator retry was attempted." + facts);
        if (outcome.ForcedTermination || !outcome.LifetimeComplete) throw new IncompleteCapture("Owned process lifetime or graceful shutdown could not be established for " + action + "." + facts);
        if (outcome.TimedOut) throw new NeedsInput("IsolatedInteractionRequired", "The isolated " + action + " did not finish in its bounded time. Supply a full offline installer or documented unattended recipe." + facts);
        if (outcome.ExitCode != 0) throw new NeedsInput("IsolatedCommandFailed", "The isolated " + action + " failed; no host fallback, elevation or network retry was attempted." + facts);
    }
    private static void RequireCapture(SandboxCaptureCheckpoint checkpoint)
    {
        if (!checkpoint.Quiescent || checkpoint.CoverageIssues.Any(i => i.Area is "Registry" or "Registry mapping" or "Registry consistency" or "Files"))
            throw new IncompleteCapture("Mandatory retained file/registry capture is incomplete. The exported recovery evidence was retained; an empty registry was not treated as success.");
    }
    private static IEnumerable<PortabilizationCoverage> Coverage(SandboxCaptureCheckpoint snapshot)
    {
        yield return new(snapshot.Stage, "Retained files", PortabilizationCoverageState.Observed, "Bounded content identities at a quiescent checkpoint.");
        yield return new(snapshot.Stage, "Owned registry", snapshot.CoverageIssues.Any(i => i.Area.StartsWith("Registry", StringComparison.Ordinal))
            ? PortabilizationCoverageState.Incomplete : PortabilizationCoverageState.Observed, "Only the positively identified owned hive; never host HKCU/HKLM snapshots.");
        foreach (var issue in snapshot.CoverageIssues)
            yield return new(snapshot.Stage, issue.Area, PortabilizationCoverageState.Incomplete, issue.Reason);
    }
    private static async Task<SandboxCaptureCheckpoint> Checkpoint(ISandboxCaptureProvider provider, SandboxCaptureLease lease,
        PortabilizationStage stage, string evidence, string name, CancellationToken token)
    {
        var snapshot = await provider.CaptureAsync(lease, stage, token).ConfigureAwait(false);
        if (snapshot.LeaseId != lease.LeaseId || snapshot.BoxName != lease.BoxName || snapshot.Roots != lease.Roots)
            throw new IOException("The capture receipt does not belong to the current owned box.");
        WritePrivate(Path.Combine(evidence, name + ".private.json"), snapshot);
        return snapshot;
    }
    private static string OwnedFileRoot(SandboxCaptureLease lease) => Path.IsPathFullyQualified(lease.Roots.FileRoot)
        ? Path.GetFullPath(lease.Roots.FileRoot) : AppWrap.Build.Pipeline.PortabilizationSandboxNative.DosPath(lease.Roots.FileRoot);
    private static Dictionary<string, string> OwnedTemporaryEnvironment(string ownedTemporaryRoot)
    {
        // Real logical known folders are virtualized by Sandboxie. No fake profile variables leak into trusted Start.exe.
        var temporary = Path.Combine(ownedTemporaryRoot, "Temp"); Directory.CreateDirectory(temporary);
        return new(StringComparer.OrdinalIgnoreCase) { ["TEMP"] = temporary, ["TMP"] = temporary };
    }
    private static PalPathContext PathContext(string unusedProfile, string payload) => new(
        Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
        Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86),
        Environment.GetFolderPath(Environment.SpecialFolder.Windows), payload, null);
    private static bool IsBelow(string? path, string root) => path != null && Path.IsPathFullyQualified(path)
        && InputRules.IsWithin(path, root);
    private static (string Executable, IReadOnlyList<string> Arguments) InstallerCommand(PortabilizationInputFamily family,
        ImmutableArray<string> supplied, string source, string install)
    {
        if (family == PortabilizationInputFamily.Msi)
            return (Path.Combine(Environment.SystemDirectory, "msiexec.exe"), new[] { "/i", source }.Concat(supplied.Length == 0 ? ["/qn", "/norestart"] : supplied).ToArray());
        if (supplied.Length > 0) return (source, supplied);
        return family switch
        {
            PortabilizationInputFamily.InnoSetup => (source, ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/DIR=" + install]),
            PortabilizationInputFamily.Nsis => (source, ["/S", "/D=" + install]),
            _ => throw new NeedsInput("InstallerArgumentsRequired", "Supply documented unattended arguments for this installer."),
        };
    }
    private static ImmutableArray<string> DiscoverUnattendedHelp(SandboxRunOutcome help, SandboxCaptureCheckpoint checkpoint)
    {
        if (help.ExitCode != 0 || help.TimedOut || help.ForcedTermination || !help.LifetimeComplete
            || checkpoint.Files.Any(f => f.DeletionState == "Present" && f.LogicalPath?.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) == true)) return [];
        foreach (var line in help.CapturedOutput.Split('\n').Take(2048))
        {
            var match = Regex.Match(line, @"^\s*(/S|/silent|/verysilent|--silent|--quiet)(?:\s|,|$).*\b(silent|unattended|quiet)\b", RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);
            if (match.Success) return [match.Groups[1].Value];
        }
        return [];
    }
    private static string DiscoverPayloadRoot(SandboxCaptureCheckpoint installed, string requested, PortabilizationMetadata metadata,
        string? exactRelativeExecutable = null)
    {
        if (exactRelativeExecutable != null)
        {
            ValidateRelativeExecutable(exactRelativeExecutable);
            var segments = exactRelativeExecutable.Replace('\\', '/').Split('/');
            var payload = installed.Files.Where(f => f.DeletionState == "Present" && IsBelow(f.LogicalPath, requested))
                .Select(f => Path.GetFullPath(f.LogicalPath!)).ToArray();
            var direct = Path.GetFullPath(Path.Combine(requested, Path.Combine(segments)));
            if (payload.Contains(direct, StringComparer.OrdinalIgnoreCase)) return requested;
            var anchoredRoots = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var file in payload)
            {
                var relative = Path.GetRelativePath(requested, file).Replace('\\', '/').Split('/');
                if (relative.Length <= segments.Length || !relative.TakeLast(segments.Length).SequenceEqual(segments, StringComparer.OrdinalIgnoreCase)) continue;
                var root = file;
                foreach (var unused in segments) root = Path.GetDirectoryName(root)!;
                if (!root.Equals(Path.GetFullPath(requested), StringComparison.OrdinalIgnoreCase) && IsBelow(root, requested)) anchoredRoots.Add(root);
            }
            // A narrower MSI root must retain every present payload file, including companion data.
            if (anchoredRoots.Count == 1 && payload.All(file => IsBelow(file, anchoredRoots.Single()))) return anchoredRoots.Single();
            return requested; // Preserve the whole tree for the existing durable LaunchChoiceRequired recovery path.
        }
        if (installed.Files.Any(f => f.DeletionState == "Present" && IsBelow(f.LogicalPath, requested))) return requested;
        var roots = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var file in installed.Files.Where(f => f.DeletionState == "Present" && f.LogicalPath?.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) == true))
        {
            foreach (var root in new[] { Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86),
                Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs"), Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData) }
                .Where(s => s.Length > 0).OrderByDescending(s => s.Length))
            {
                if (!IsBelow(file.LogicalPath, root)) continue;
                var first = Path.GetRelativePath(root, file.LogicalPath!).Split(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar)[0];
                if (first.Equals("Common Files", StringComparison.OrdinalIgnoreCase)) continue;
                roots.Add(Path.Combine(root, first));
                break;
            }
        }
        var agreeing = roots.Where(p => PortabilizationPolicy.Identity(Path.GetFileName(p)) == PortabilizationPolicy.Identity(metadata.AppName)).ToArray();
        if (agreeing.Length == 1) return agreeing[0];
        if (roots.Count == 1) return roots.Single();
        throw new NeedsInput("PayloadRootChoiceRequired", "No single owned application installation root could be established. Supply a documented destination recipe.");
    }
    private static void ExportPayload(SandboxCaptureLease lease, SandboxCaptureCheckpoint snapshot, string logicalRoot,
        string destination, PortabilizationLimits limits, CancellationToken token)
    {
        if (Directory.Exists(destination) || File.Exists(destination)) throw new IOException("Captured payload destination is not new.");
        Directory.CreateDirectory(destination); long total = 0; int count = 0;
        foreach (var file in snapshot.Files.Where(f => f.DeletionState == "Present" && IsBelow(f.LogicalPath, logicalRoot)))
        {
            token.ThrowIfCancellationRequested();
            if (++count > limits.MaxFiles || (total += file.Bytes) > limits.MaxCaptureBytes) throw new IOException("Export exceeds the declared capture budget.");
            if (!InputRules.IsWithin(file.PhysicalPath, OwnedFileRoot(lease))) throw new IOException("Captured file escaped the positively owned box root.");
            var relative = Path.GetRelativePath(logicalRoot, file.LogicalPath!);
            var parts = relative.Replace('\\', '/').Split('/');
            if (parts.Any(p => p is "" or "." or ".." || p.Contains(':')) || parts.Length > limits.MaxDepth) throw new IOException("Unmapped captured payload path.");
            CopyVerified(file.PhysicalPath, Path.Combine(destination, relative), file.Sha256, file.Bytes, token);
        }
        if (count == 0) throw new NeedsInput("PayloadUnavailable", "The isolated command produced no supported application payload.");
    }
    private static IReadOnlyList<ObservedPortableSetting> ObserveSettings(SandboxCaptureCheckpoint installed, SandboxCaptureCheckpoint first,
        SandboxCaptureCheckpoint second, PalPathContext context)
    {
        var result = new List<ObservedPortableSetting>();
        string Key(SandboxCapturedRegistryValue v) => v.LogicalKeyPath + "\0" + v.Name + "\0" + v.View;
        static bool KnownView(SandboxCapturedRegistryValue value) => value.View is "Registry32" or "Registry64" or "Shared";
        var before = installed.Registry.Where(v => v.DeletionState == "Present" && KnownView(v)).ToDictionary(Key, v => JsonSerializer.Serialize(v.Data), StringComparer.OrdinalIgnoreCase);
        var after = second.Registry.Where(v => v.DeletionState == "Present" && KnownView(v)).Select(Key).ToHashSet(StringComparer.OrdinalIgnoreCase);
        foreach (var value in first.Registry.Where(v => v.DeletionState == "Present" && KnownView(v)))
            if (after.Contains(Key(value)) && (!before.TryGetValue(Key(value), out var original) || original != JsonSerializer.Serialize(value.Data)))
                result.Add(new(value.LogicalKeyPath, true, true, PortabilizationStage.CapturingRuntime, true, first.Quiescent && second.Quiescent)
                    { ValueName = value.Name, ValueKind = value.Kind switch { "String" => "REG_SZ", "DWord" => "REG_DWORD", _ => value.Kind }, View = value.View });
        var beforeFiles = installed.Files.Where(f => f.DeletionState == "Present").ToDictionary(f => f.BoxRelativePath, f => f.Sha256, StringComparer.OrdinalIgnoreCase);
        var afterFiles = second.Files.Where(f => f.DeletionState == "Present").Select(f => f.BoxRelativePath).ToHashSet(StringComparer.OrdinalIgnoreCase);
        foreach (var file in first.Files.Where(f => f.DeletionState == "Present" && f.LogicalPath != null))
        {
            if (!afterFiles.Contains(file.BoxRelativePath) || beforeFiles.TryGetValue(file.BoxRelativePath, out var original) && original.Equals(file.Sha256, StringComparison.OrdinalIgnoreCase)) continue;
            var tokenized = PalPathMapper.ToPalPath(file.LogicalPath!, context);
            var parts = tokenized.Replace('/', '\\').Split('\\');
            if (parts.Length >= 3 && parts[0] is "%APPDATA%" or "%LOCALAPPDATA%")
            {
                result.Add(new(string.Join('\\', parts.Take(2)), false, true, PortabilizationStage.CapturingRuntime, true, first.Quiescent && second.Quiescent));
                if (parts.Length >= 4) result.Add(new(string.Join('\\', parts.Take(3)), false, true, PortabilizationStage.CapturingRuntime, true, first.Quiescent && second.Quiescent));
            }
        }
        return result;
    }
    private static IEnumerable<string> ObservedLegacyQtCaches(SandboxCaptureCheckpoint installed, SandboxCaptureCheckpoint first,
        SandboxCaptureCheckpoint second, string logicalApplicationRoot)
    {
        const string root = @"HKCU\Software\Trolltech\OrganizationDefaults\";
        var known = new[] { @"Qt Factory Cache 4.6\com.trolltech.Qt.QImageIOHandlerFactoryInterface:", "Qt Plugin Cache 4.6.false" };
        string Identity(SandboxCapturedRegistryValue value) => value.LogicalKeyPath + "\0" + value.Name + "\0" + value.View;
        var original = installed.Registry.ToDictionary(Identity, value => JsonSerializer.Serialize(value.Data), StringComparer.OrdinalIgnoreCase);
        var retained = second.Registry.Where(value => value.DeletionState == "Present").Select(Identity).ToHashSet(StringComparer.OrdinalIgnoreCase);
        if (!first.Quiescent || !second.Quiescent) yield break;
        foreach (var prefix in known)
        {
            var path = root + prefix + "\\" + logicalApplicationRoot.TrimEnd('\\');
            if (first.Registry.Any(value => value.DeletionState == "Present" && value.View == "Shared" && SameOrNestedKey(value.LogicalKeyPath, path)
                && retained.Contains(Identity(value)) && (!original.TryGetValue(Identity(value), out var prior) || prior != JsonSerializer.Serialize(value.Data)))) yield return prefix;
        }
    }

    private static void SeedSafePreferences(SandboxCaptureLease lease, SandboxCaptureCheckpoint snapshot, IsolatedProfileSynthesis synthesis,
        PalPathContext context, string source, ImmutableArray<PortabilizationDecision>.Builder decisions, CancellationToken token)
    {
        foreach (var move in synthesis.Profile.Launcher.Entries("DirectoriesMove"))
        {
            var target = ResolveDataPath(move.Value, context);
            // Existing real profile content is never imported, even if a later copy-on-write appears in the box.
            if (Directory.Exists(target) || File.Exists(target)) continue;
            foreach (var file in snapshot.Files.Where(f => f.DeletionState == "Present" && IsBelow(f.LogicalPath, target) && f.Bytes <= 16384))
            {
                token.ThrowIfCancellationRequested();
                var relative = Path.GetRelativePath(target, file.LogicalPath!);
                if (relative.Replace('\\', '/').Contains('/') || Path.GetFileName(relative).ToLowerInvariant() is not
                    ("settings.ini" or "preferences.ini" or "config.ini" or "settings.json" or "preferences.json")) continue;
                if (!InputRules.IsWithin(file.PhysicalPath, OwnedFileRoot(lease))) throw new IOException("Seed escaped its owned capture root.");
                if (!PortabilizationPolicy.IsSafePreferenceSeed(Path.GetExtension(file.LogicalPath!), PortabilizationFiles.ReadText(file.PhysicalPath, 16384))) continue;
                CopyVerified(file.PhysicalPath, Path.Combine(source, "App", "DefaultData", move.Key, relative), file.Sha256, 16384, token);
            }
        }
    }
    private static string ResolveDataPath(string tokenized, PalPathContext context)
    {
        foreach (var pair in new[] { ("%APPDATA%", context.RoamingAppData), ("%LOCALAPPDATA%", context.LocalAppData) })
            if (tokenized.StartsWith(pair.Item1 + "\\", StringComparison.Ordinal)) return Path.Combine(pair.Item2, tokenized[(pair.Item1.Length + 1)..]);
        throw new IOException("Only exact app-specific profile data leaves may be seeded.");
    }
    private static void InspectZip(string source, PortabilizationLimits limits)
    {
        using var stream = PortabilizationFiles.Open(source);
        using var zip = new ZipArchive(stream, ZipArchiveMode.Read);
        long total = 0; var paths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        if (zip.Entries.Count > limits.MaxFiles) throw new UserInputException("The archive exceeds the entry budget.");
        foreach (var entry in zip.Entries)
        {
            var name = entry.FullName.Replace('\\', '/').TrimEnd('/');
            if (!paths.Add(name) || name.Split('/').Any(p => p is "" or "." or ".." || p.Contains(':')) || name.StartsWith('/')
                || (entry.ExternalAttributes >> 16 & 0xf000) == 0xa000 || (entry.ExternalAttributes & 0x400) != 0
                || entry.Length < 0 || (total += entry.Length) > limits.MaxCaptureBytes
                || entry.Length > 1024 * 1024 && entry.Length / Math.Max(1, entry.CompressedLength) > 1000)
                throw new UserInputException("Use a bounded archive without links, aliases, traversal, duplicates or excessive expansion.");
        }
    }
    private static void InspectSevenZipListing(string output, PortabilizationLimits limits)
    {
        if (output.Contains("[earlier log output truncated]", StringComparison.Ordinal))
            throw new NeedsInput("ArchiveListingIncomplete", "The bounded 7z listing is incomplete. Supply an equivalent ZIP or a smaller archive.");
        var body = false; long total = 0; int count = 0; var paths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var raw in output.Split('\n'))
        {
            var line = raw.Trim();
            if (line == "----------") { body = true; continue; }
            if (line.StartsWith("Volumes = ", StringComparison.Ordinal) && line != "Volumes = 1") throw new NeedsInput("UnsupportedArchive", "Supply a single-volume archive.");
            if (!body) continue;
            if (line.StartsWith("Path = ", StringComparison.Ordinal))
            {
                var path = line[7..].Replace('\\', '/');
                if (++count > limits.MaxFiles || !paths.Add(path) || Path.IsPathRooted(path)
                    || path.Split('/').Any(p => p is "" or "." or ".." || p.Contains(':') || p.Any(char.IsControl)))
                    throw new UserInputException("The archive listing contains an unsafe, duplicate or excessive path.");
            }
            else if (line.StartsWith("Size = ", StringComparison.Ordinal))
            {
                if (!long.TryParse(line[7..], System.Globalization.NumberStyles.None, System.Globalization.CultureInfo.InvariantCulture, out var size)
                    || size < 0 || size > limits.MaxCaptureBytes - total) throw new UserInputException("The archive exceeds the expansion budget.");
                total += size;
            }
        }
        if (!body || count == 0) throw new NeedsInput("ArchiveListingIncomplete", "The archive did not provide a complete supported file listing.");
    }
    private static void CopyVerified(string source, string destination, string expectedHash, long maximum, CancellationToken token)
    {
        InputRules.SafePath(destination); Directory.CreateDirectory(Path.GetDirectoryName(destination)!); InputRules.SafePath(destination);
        using var reader = PortabilizationFiles.Open(source);
        if (reader.Length > maximum) throw new IOException("Captured file exceeds its expected byte budget.");
        using var writer = new FileStream(destination, FileMode.CreateNew, FileAccess.Write, FileShare.None);
        using var hash = System.Security.Cryptography.IncrementalHash.CreateHash(System.Security.Cryptography.HashAlgorithmName.SHA256);
        var buffer = new byte[81920]; long bytes = 0; int count;
        while ((count = reader.Read(buffer, 0, buffer.Length)) > 0)
        { token.ThrowIfCancellationRequested(); if ((bytes += count) > maximum) throw new IOException("Captured input grew beyond its bound."); writer.Write(buffer, 0, count); hash.AppendData(buffer, 0, count); }
        writer.Flush(true);
        if (!Convert.ToHexString(hash.GetHashAndReset()).Equals(expectedHash, StringComparison.OrdinalIgnoreCase)) throw new IOException("Captured bytes changed during export.");
    }
    private static void CopyTree(string source, string destination, PortabilizationLimits limits, CancellationToken token)
    {
        var count = 0; long bytes = 0;
        void Walk(string directory, int depth)
        {
            if (depth > limits.MaxDepth) throw new IOException("Captured tree exceeds the depth budget.");
            InputRules.SafePath(directory);
            foreach (var path in Directory.EnumerateFileSystemEntries(directory))
            {
                token.ThrowIfCancellationRequested(); InputRules.SafePath(path);
                if (++count > limits.MaxFiles) throw new IOException("Captured tree exceeds the entry budget.");
                if (Directory.Exists(path)) Walk(path, depth + 1);
                else
                {
                    var size = new FileInfo(path).Length; if ((bytes += size) > limits.MaxCaptureBytes) throw new IOException("Captured tree exceeds the byte budget.");
                    CopyVerified(path, Path.Combine(destination, Path.GetRelativePath(source, path)), PortabilizationFiles.Hash(path, size, token), size, token);
                }
            }
        }
        Directory.CreateDirectory(destination); Walk(source, 0);
    }
    // Only the provider's already-captured immutable record is eligible. Never requery a failed guard.
    internal static void PersistPolicyRefusal(string evidence, Pipeline.PolicyRefusalException refusal)
    {
        var id = refusal.Snapshot.VerificationId.ToString("N");
        try
        {
            InputRules.SafePath(evidence);
            if (!Directory.Exists(evidence)) throw new IOException("Owned private evidence is unavailable.");
            var bytes = JsonSerializer.SerializeToUtf8Bytes(refusal.Snapshot);
            if (bytes.Length > 512 * 1024) throw new IOException("Private policy refusal exceeds its byte budget.");
            WriteText(Path.Combine(evidence, "policy-refusal-" + id + ".private.json"), Encoding.UTF8.GetString(bytes));
        }
        catch
        {
            // The known refusal remains primary and unqualified even when storage is unavailable.
            try { refusal.Data["AppWrap.PolicyRefusalReceiptWriteFailure"] = id; } catch { }
        }
    }
    private static void WritePrivate(string path, object value) => WriteText(path, JsonSerializer.Serialize(value, new JsonSerializerOptions { WriteIndented = true, Converters = { new System.Text.Json.Serialization.JsonStringEnumConverter() } }));
    private static void WriteText(string path, string text)
    {
        InputRules.SafePath(path); Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        using var output = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None);
        var bytes = new UTF8Encoding(false).GetBytes(text); output.Write(bytes); output.Flush(true);
    }
    private class IncompleteCapture(string message) : Exception(message);
}
