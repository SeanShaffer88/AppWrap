using System.Collections.Immutable;
using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;

namespace AppWrap.Build.Pipeline;

/// <summary>Original closed decoder for the pinned V2 registry HOST-fallback mask file.
/// It never merges host data, removes physical copy values, follows targets or grants proof.</summary>
// Format/precedence reference only (no vendor implementation copied): Sandboxie v1.19.1
// core/dll/file_del.c:375-400,463-476,632-703; key_del.c:28-41,224-280;
// key_merge.c:893/998 and1220-1348. file_del.c SHA256:
// 3D8BC7B9EB2712A6E72DA6238314559286DC9FC0D2CFACE45FA5A0B1BACDCE8D.
internal static class RegistryDeletionJournal
{
    internal const int MaximumBytes = 1024 * 1024;
    internal const int MaximumRecords = 4096;
    internal const string BootstrapSourceIdentity = "Sandboxie-v1.19.1/custom.c:89892AA1B6A970BA49433A9305B235522BBB349B7D97F247CA2B941312071B19;dllmain.c:E518A550960E9B976FA8D93CC705E1A54B086D60DAA5F4A5096203F42EEF1DF2";
    // These are the complete fixed Custom_OpenWith value deletions, not a machine-key namespace grant.
    internal static ImmutableArray<string> BootstrapMachinePaths { get; } =
    [
        @"SOFTWARE\CLASSES\UNDECIDED\SHELL\OPEN\COMMAND",
        @"SOFTWARE\CLASSES\UNKNOWN\SHELL\OPEN\COMMAND",
        @"SOFTWARE\CLASSES\UNKNOWN\SHELL\OPENAS\COMMAND",
        @"SOFTWARE\CLASSES\UNKNOWN\SHELL\OPENWITHSETDEFAULTON\COMMAND"
    ];
    internal static string BootstrapEngineIdentity { get; } = Convert.ToHexString(SHA256.HashData(Encoding.ASCII.GetBytes(
        string.Join("\n", PortabilizationSandboxNative.KnownHashes.OrderBy(pair => pair.Key, StringComparer.Ordinal)
            .Select(pair => pair.Key + "=" + pair.Value.ToUpperInvariant())))));
    internal static ImmutableArray<SandboxRegistryDeletionRecord> BootstrapRecords { get; } = BootstrapMachinePaths
        .Select(path => new SandboxRegistryDeletionRecord(@"HKEY_LOCAL_MACHINE\" + path, "DelegateExecute", "Unknown", SandboxRegistryDeletionScope.EngineBootstrap))
        .OrderBy(row => row.LogicalKeyPath, StringComparer.Ordinal).ToImmutableArray();
    internal static SandboxRegistryDeletionJournal AbsentBaseline(bool validationLaunchAttempted, bool previouslyObserved)
    {
        if (validationLaunchAttempted || previouslyObserved) throw new IOException("The required post-lifetime V2 registry journal is missing.");
        return new("AbsentBaseline", null, 0, []);
    }

    internal static SandboxRegistryDeletionJournal Parse(byte[] bytes, SandboxieBoxSpec spec, string currentSid,
        PortabilizationLimits limits, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        if (spec.RegistryDeletionMode != RegistryDeletionMode.PackagedValidationV2)
            throw new InvalidDataException("V2 journal parsing requires the explicit issued validation mode.");
        var validated = SandboxieBoxSpec.PackagedValidation(spec.FileRootPath, spec.RegistryValidationBranches);
        if (!validated.RegistryValidationBranches.SequenceEqual(spec.RegistryValidationBranches, StringComparer.Ordinal))
            throw new InvalidDataException("The issued registry validation restrictions are not canonical.");
        if (bytes.Length > MaximumBytes || bytes.Length % 2 != 0 || bytes.AsSpan().StartsWith(new byte[] { 255, 254 })
            || currentSid.Length is < 5 or > 184 || !currentSid.StartsWith("S-1-", StringComparison.Ordinal)
            || currentSid.Any(c => !char.IsAsciiDigit(c) && c is not 'S' and not '-'))
            throw new InvalidDataException("V2 registry journal identity, encoding or byte bound is invalid.");
        var sidParts = currentSid.Split('-');
        if (sidParts.Length is < 4 or > 18 || sidParts[0] != "S" || sidParts[1] != "1" || sidParts.Skip(2).Any(part => part.Length == 0 || !part.All(char.IsAsciiDigit)))
            throw new InvalidDataException("The issuing current-user SID is not a supported literal identity.");
        string text;
        try { text = new UnicodeEncoding(false, false, true).GetString(bytes); }
        catch (DecoderFallbackException) { throw new InvalidDataException("V2 registry journal contains malformed UTF16."); }
        if (text.Contains('\0') || (text.Length != 0 && !text.EndsWith("\r\n", StringComparison.Ordinal))
            || text.Replace("\r\n", "", StringComparison.Ordinal).IndexOfAny(['\r', '\n']) >= 0)
            throw new InvalidDataException("V2 registry journal has incomplete or unsupported record boundaries.");
        var records = ImmutableArray.CreateBuilder<SandboxRegistryDeletionRecord>();
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        int rows = 0, keys = 0, values = 0;
        var scopes = Scopes(spec.RegistryValidationBranches);
        foreach (var line in text.Split("\r\n", StringSplitOptions.None).SkipLast(1))
        {
            token.ThrowIfCancellationRequested();
            if (++rows > MaximumRecords || line.Length is 0 or > 8192) throw new InvalidDataException("V2 registry journal record bound is invalid.");
            var fields = line.Split('|');
            if (fields.Length != 2 || fields[1].Length is 0 or > 8 || !fields[1].All(char.IsAsciiHexDigit)
                || !uint.TryParse(fields[1], NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var flags) || flags != 1)
                throw new InvalidDataException("V2 registry journal has unsupported flags or relocation data.");
            var raw = fields[0];
            if (raw.Length > 4096) throw new InvalidDataException("V2 registry journal path bound is invalid.");
            var bootstrap = BootstrapMachinePaths.FirstOrDefault(path => raw.Equals(@"\REGISTRY\MACHINE\" + path + @"\$DelegateExecute", StringComparison.OrdinalIgnoreCase));
            if (bootstrap != null)
            {
                if (++values > limits.MaxRegistryValues) throw new InvalidDataException("V2 registry journal value budget exceeded.");
                var logicalBootstrap = @"HKEY_LOCAL_MACHINE\" + bootstrap;
                if (seen.Add(logicalBootstrap + "\0VDelegateExecute"))
                    records.Add(new(logicalBootstrap, "DelegateExecute", "Unknown", SandboxRegistryDeletionScope.EngineBootstrap));
                continue;
            }
            var prefix = @"\REGISTRY\USER\" + currentSid + "\\";
            if (!raw.StartsWith(prefix, StringComparison.OrdinalIgnoreCase))
                throw new InvalidDataException("V2 registry journal is not bound to the issuing current-user identity.");
            var relative = raw[prefix.Length..]; string? valueName = null;
            int valueAt = relative.IndexOf(@"\$", StringComparison.Ordinal);
            if (valueAt >= 0)
            {
                valueName = relative[(valueAt + 2)..]; relative = relative[..valueAt];
                if (++values > limits.MaxRegistryValues || valueName.Length > 1024
                    || valueName.Any(c => char.IsControl(c) || c is '\\' or '/' or '|' or '$'))
                    throw new InvalidDataException("V2 registry journal value identity is ambiguous or exceeds its bound.");
            }
            else if (++keys > limits.MaxRegistryKeys) throw new InvalidDataException("V2 registry journal key budget exceeded.");
            var parts = relative.Split('\\');
            if (relative.Length == 0 || relative.Length + 18 > 2048 || parts.Length + 1 > 32
                || parts.Any(part => part.Length is 0 or > 256 || part is "." or ".." || part.EndsWith(' ') || part.EndsWith('.')
                    || part.Any(c => char.IsControl(c) || c is '/' or ':' or '|' or '%' or '$' or '"' or '*' or '?')))
                throw new InvalidDataException("V2 registry journal key path is not a supported literal.");
            var logical = @"HKEY_CURRENT_USER\" + relative.ToUpperInvariant();
            var scope = scopes.Where(item => logical.Equals(item.Path, StringComparison.Ordinal)
                || (item.Scope != SandboxRegistryDeletionScope.BackupAncestor && logical.StartsWith(item.Path + "\\", StringComparison.Ordinal)))
                .OrderByDescending(item => item.Path.Length).FirstOrDefault();
            if (scope == null || logical.Equals(@"HKEY_CURRENT_USER\SOFTWARE\CLASSES", StringComparison.Ordinal)
                || logical.StartsWith(@"HKEY_CURRENT_USER\SOFTWARE\CLASSES\", StringComparison.Ordinal))
                throw new InvalidDataException("V2 registry journal contains outside or unknown-view effects.");
            if (scope.Scope == SandboxRegistryDeletionScope.BackupAncestor && valueName != null)
                throw new InvalidDataException("V2 registry journal has unsupported backup-ancestor value effects.");
            // Source File_SetPathFlags_internal ORs flags into a case-insensitive tree.
            // Since this closed adapter accepts only flag1, identical rows are idempotent.
            if (seen.Add(logical + "\0" + (valueName == null ? "K" : "V" + valueName)))
                records.Add(new(logical, valueName, "Shared", scope.Scope));
        }
        token.ThrowIfCancellationRequested();
        return new("Parsed", Convert.ToHexString(SHA256.HashData(bytes)), bytes.LongLength, records.ToImmutable())
            { RawBytes = bytes.ToImmutableArray(), ObservedKeyRecords = keys, ObservedValueRecords = values };
    }

    // Called only at the completed quiescent provider checkpoint boundary. No policy reads,
    // registry queries, physical-value filtering or enrollment authority comes from this DTO.
    internal static SandboxRegistryEngineBootstrapBaseline BindBootstrapBaseline(SandboxRegistryEngineBootstrapBaseline? previous,
        SandboxCaptureCheckpoint checkpoint, SandboxCaptureLease lease, string issuedEngineIdentity, bool validationLaunchAttempted)
    {
        if (checkpoint.LeaseId != lease.LeaseId || checkpoint.BoxName != lease.BoxName || checkpoint.Roots != lease.Roots
            || checkpoint.CheckpointId == Guid.Empty || !checkpoint.Quiescent
            || checkpoint.CoverageIssues.Any(issue => issue.Area is "Registry" or "Registry mapping" or "Registry consistency" or "Files")
            || checkpoint.RegistryDeletionJournal is not { Status: "Parsed", Sha256: { Length: 64 } } journal
            || issuedEngineIdentity != BootstrapEngineIdentity)
            throw new InvalidDataException("The engine-mask baseline requires a complete owned checkpoint and the issued pinned engine identity.");
        var observed = journal.Records.Where(row => row.Scope == SandboxRegistryDeletionScope.EngineBootstrap)
            .OrderBy(row => row.LogicalKeyPath, StringComparer.Ordinal).ToImmutableArray();
        // This adapter qualifies the actual four-record initialization case only. Empty or
        // partial initialization is not silently enrolled as an equivalent source condition.
        if (!observed.SequenceEqual(BootstrapRecords)) throw new InvalidDataException("The fixed engine initialization mask set is missing or changed.");
        if (previous == null)
        {
            if (validationLaunchAttempted) throw new InvalidDataException("An engine initialization baseline cannot first appear after a validation launch attempt.");
            return new(lease.LeaseId, lease.BoxName, lease.Roots, issuedEngineIdentity, BootstrapSourceIdentity,
                journal.Sha256, checkpoint.CheckpointId, checkpoint.CapturedAt, observed);
        }
        if (previous.LeaseId != lease.LeaseId || previous.BoxName != lease.BoxName || previous.Roots != lease.Roots
            || previous.EngineIdentity != issuedEngineIdentity || previous.SourceIdentity != BootstrapSourceIdentity
            || previous.CheckpointId == Guid.Empty || previous.JournalSha256.Length != 64
            || previous.CapturedAt > checkpoint.CapturedAt || !previous.Records.SequenceEqual(observed))
            throw new InvalidDataException("The engine initialization mask baseline does not match this issued lease, engine or checkpoint.");
        return previous;
    }

    private sealed record ScopePath(string Path, SandboxRegistryDeletionScope Scope);
    private static ImmutableArray<ScopePath> Scopes(ImmutableArray<string> apps)
    {
        const string hive = "HKEY_CURRENT_USER", backup = @"HKEY_CURRENT_USER\SOFTWARE\PORTABLEAPPS.COM\KEYS";
        var scopes = new Dictionary<string, SandboxRegistryDeletionScope>(StringComparer.Ordinal);
        foreach (var app in apps)
        {
            scopes.Add(app, SandboxRegistryDeletionScope.AppBranch);
            var suffix = "HKCU" + app[hive.Length..];
            scopes[backup + "\\" + suffix] = SandboxRegistryDeletionScope.BackupKey;
            while (true)
            {
                var separator = suffix.LastIndexOf('\\');
                suffix = separator < 0 ? "" : suffix[..separator];
                scopes.TryAdd(suffix.Length == 0 ? backup : backup + "\\" + suffix, SandboxRegistryDeletionScope.BackupAncestor);
                if (suffix.Length == 0) break;
            }
        }
        scopes.TryAdd(@"HKEY_CURRENT_USER\SOFTWARE\PORTABLEAPPS.COM", SandboxRegistryDeletionScope.BackupAncestor);
        if (scopes.Count > 128) throw new InvalidDataException("V2 registry restriction path budget exceeded.");
        return scopes.Select(item => new ScopePath(item.Key, item.Value)).ToImmutableArray();
    }
}
