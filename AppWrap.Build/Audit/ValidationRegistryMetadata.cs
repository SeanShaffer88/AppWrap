using System.Collections.Immutable;
using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.PortableProfiles;

namespace AppWrap.Build.Audit;

/// <summary>Closed metadata proof for the pinned PAL backup paths. Never reads registry value data.</summary>
internal static partial class ValidationRegistryMetadata
{
    internal const int MaximumBytes = 65536;
    internal enum State { Absent, RegularEmpty, RegularNonempty, Error }
    internal sealed record Requirement(string Key, bool BackupLeaf);
    internal sealed record Row(string Key, string View, State State, int OpenError, int TypeError,
        uint LinkType, int InfoError, int CloseError, uint Subkeys, uint Values);
    internal sealed record Receipt(string Nonce, string ScopeSha256, uint ProcessId, ImmutableArray<Row> Rows)
    { public ulong CreatedFileTime { get; init; } }

    internal static ImmutableArray<string> AppBranches(IsolatedProfileSynthesis synthesis,
        IsolatedProfileSynthesis? restorationProfile, IReadOnlyList<PortabilizationValueRule>? valueRules)
    {
        return WholeKeyBranches(synthesis, restorationProfile)
            .Concat((valueRules ?? []).Select(rule => LogicalRegistryExport.Branch(rule.LogicalKeyPath)))
            .Distinct(StringComparer.Ordinal).Order(StringComparer.Ordinal).ToImmutableArray();
    }

    internal static ImmutableArray<string> WholeKeyBranches(IsolatedProfileSynthesis synthesis, IsolatedProfileSynthesis? restorationProfile) =>
        synthesis.Profile.Launcher.Entries("RegistryKeys").Select(entry => entry.Value)
            .Concat(restorationProfile?.Profile.Launcher.Entries("RegistryKeys").Select(entry => entry.Value) ?? [])
            .Select(LogicalRegistryExport.Branch).Distinct(StringComparer.Ordinal).Order(StringComparer.Ordinal).ToImmutableArray();

    internal static SandboxieBoxSpec Box(string root, ImmutableArray<string> branches) => branches.Length == 0
        ? SandboxieBoxSpec.LeakTest(root) // Explicitly not applicable: preserve existing data-only validation.
        : SandboxieBoxSpec.PackagedValidation(root, branches);

    internal static bool Active(IsolatedProfileSynthesis synthesis, IReadOnlyList<PortabilizationValueRule>? valueRules) =>
        synthesis.Profile.Launcher.Entries("RegistryKeys").Any() || (valueRules?.Count ?? 0) != 0;

    internal static SandboxieBoxSpec Box(string root, IsolatedProfileSynthesis synthesis,
        IsolatedProfileSynthesis? restorationProfile, IReadOnlyList<PortabilizationValueRule>? valueRules) =>
        Active(synthesis, valueRules) ? Box(root, AppBranches(synthesis, restorationProfile, valueRules)) : SandboxieBoxSpec.LeakTest(root);

    internal static ImmutableArray<Requirement> Derive(ImmutableArray<string> branches)
    {
        if (branches.IsDefault || branches.Length > 16) throw new InvalidDataException("The metadata scope exceeds its finite app-branch budget.");
        const string backup = @"HKEY_CURRENT_USER\SOFTWARE\PORTABLEAPPS.COM\KEYS";
        var paths = new Dictionary<string, bool>(StringComparer.Ordinal);
        var seen = new HashSet<string>(StringComparer.Ordinal);
        foreach (var source in branches)
        {
            var branch = LogicalRegistryExport.Branch(source);
            if (!seen.Add(branch) || !branch.StartsWith(@"HKEY_CURRENT_USER\SOFTWARE\", StringComparison.Ordinal))
                throw new InvalidDataException("Metadata requires distinct canonical HKCU application branches.");
            // Pinned Registry.nsh ValidateRegistryKey shortens the hive BEFORE Keys/$1.
            var suffix = "HKCU\\" + branch["HKEY_CURRENT_USER\\".Length..];
            var leaf = backup + "\\" + suffix;
            Add(leaf, true);
            while (suffix.Contains('\\'))
            { suffix = suffix[..suffix.LastIndexOf('\\')]; Add(backup + "\\" + suffix, false); }
            Add(backup, false);
            Add(@"HKEY_CURRENT_USER\SOFTWARE\PORTABLEAPPS.COM", false);
        }
        return paths.OrderBy(pair => pair.Key, StringComparer.Ordinal).Select(pair => new Requirement(pair.Key, pair.Value)).ToImmutableArray();
        void Add(string key, bool leaf)
        {
            _ = LogicalRegistryExport.Branch(key);
            if (key.Split('\\').Length > 32 || key.IndexOfAny(['$', '\'', '"', '`', '|', '/']) >= 0)
                throw new InvalidDataException("The fixed metadata key cannot be represented safely by the pinned compiler.");
            paths[key] = leaf || paths.GetValueOrDefault(key);
            if (paths.Count > 128) throw new InvalidDataException("The finite PAL backup metadata scope exceeds128 paths.");
        }
    }

    internal static string ScopeHash(ImmutableArray<Requirement> requirements)
    {
        ValidateRequirements(requirements);
        return Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(string.Join("\n", requirements.Select(item => item.Key + "|" + (item.BackupLeaf ? "L" : "A"))))));
    }

    internal static Receipt Decode(byte[] bytes, ImmutableArray<Requirement> requirements, string nonce, string expectedScope)
    {
        ValidateRequirements(requirements); Identity(nonce, 32); Identity(expectedScope, 64);
        if (expectedScope != ScopeHash(requirements) || bytes.Length is < 2 or > MaximumBytes || bytes.Length % 2 != 0 || bytes[0] != 255 || bytes[1] != 254)
            throw new InvalidDataException("Metadata receipt identity, encoding or byte budget is invalid.");
        string text;
        try { text = new UnicodeEncoding(false, false, true).GetString(bytes.AsSpan(2)); }
        catch (DecoderFallbackException) { throw new InvalidDataException("Metadata receipt contains malformed UTF16."); }
        if (!text.EndsWith("\r\n", StringComparison.Ordinal) || text.Contains('\0')
            || text.Replace("\r\n", "", StringComparison.Ordinal).IndexOfAny(['\r', '\n']) >= 0)
            throw new InvalidDataException("Metadata receipt is incomplete or has unsupported line boundaries.");
        var lines = text.Split("\r\n", StringSplitOptions.None);
        var header = lines[0].Split('|');
        if (header.Length != 5 || header[0] != "AWCM1" || header[1] != nonce || header[2] != expectedScope
            || !uint.TryParse(header[3], NumberStyles.None, CultureInfo.InvariantCulture, out var pid) || pid == 0
            || !ulong.TryParse(header[4], NumberStyles.None, CultureInfo.InvariantCulture, out var created) || created == 0)
            throw new InvalidDataException("Metadata receipt has the wrong fixed invocation identity.");
        if (lines.Length != requirements.Length * 2 + 2) throw new InvalidDataException("Metadata receipt does not contain its complete two-view path set.");
        var rows = ImmutableArray.CreateBuilder<Row>();
        for (int index = 0; index < requirements.Length; index++)
            foreach (var view in new[] { "Registry32", "Registry64" })
            {
                var parts = lines[rows.Count + 1].Split('|');
                if (parts.Length != 10 || parts[0] != index.ToString(CultureInfo.InvariantCulture) || parts[1] != view)
                    throw new InvalidDataException("Metadata record order, view or path identity is invalid.");
                var state = parts[2] switch { "A" => State.Absent, "E" => State.RegularEmpty, "N" => State.RegularNonempty, "X" => State.Error, _ => throw new InvalidDataException("Unknown metadata state.") };
                int open = Code(parts[3]), type = Code(parts[4]); uint linkType = Count(parts[5]);
                int info = Code(parts[6]), close = Code(parts[7]); uint subkeys = Count(parts[8]), values = Count(parts[9]);
                if (state == State.Absent && (open is not (2 or 3) || type != 0 || linkType != 0 || info != 0 || close != 0 || subkeys != 0 || values != 0)
                    || state is State.RegularEmpty or State.RegularNonempty && (open != 0 || type is not (0 or 2) || type == 2 && linkType != 0 || type == 0 && linkType == 6 || info != 0 || close != 0)
                    || state == State.RegularEmpty && (subkeys != 0 || values != 0)
                    || state == State.RegularNonempty && subkeys == 0 && values == 0
                    || state == State.Error && (open is 0 or 2 or 3) && (type is 0 or 2) && !(type == 0 && linkType == 6) && info == 0 && close == 0)
                    throw new InvalidDataException("Metadata state contradicts the actual native result fields.");
                rows.Add(new(requirements[index].Key, view, state, open, type, linkType, info, close, subkeys, values));
            }
        return new(nonce, expectedScope, pid, rows.ToImmutable()) { CreatedFileTime = created };
        static uint Count(string value) => uint.TryParse(value, NumberStyles.None, CultureInfo.InvariantCulture, out var count) ? count : throw new InvalidDataException("Invalid unsigned metadata count.");
        static int Code(string value) => int.TryParse(value, NumberStyles.None, CultureInfo.InvariantCulture, out var code) && code >= 0 ? code : throw new InvalidDataException("Invalid native metadata status.");
    }

    internal static void RequireBaseline(ImmutableArray<Requirement> requirements, Receipt before)
    {
        RequireReceipt(requirements, before);
        if (before.Rows.Any(row => row.State == State.Error) || requirements.Where(item => item.BackupLeaf).Any(item => before.Rows.Any(row => row.Key == item.Key && row.State != State.Absent)))
            throw new InvalidDataException("A metadata query failed or an exact PAL backup key already exists; validation was refused before PAL.");
    }

    internal static bool RestoredAbsent(ImmutableArray<Requirement> requirements, Receipt before, Receipt after, string key, string view)
    {
        RequireReceipt(requirements, before); RequireReceipt(requirements, after);
        if (before.Nonce != after.Nonce || before.ScopeSha256 != after.ScopeSha256 || !requirements.Any(item => item.Key == key)) return false;
        var views = view switch { "Registry32" => new[] { "Registry32" }, "Registry64" => new[] { "Registry64" }, "Shared" => new[] { "Registry32", "Registry64" }, _ => Array.Empty<string>() };
        return views.Length != 0 && views.All(required => before.Rows.Single(row => row.Key == key && row.View == required).State == State.Absent
            && after.Rows.Single(row => row.Key == key && row.View == required).State == State.Absent);
    }

    internal static void RequirePost(ImmutableArray<Requirement> requirements, Receipt before, Receipt after)
    {
        RequireBaseline(requirements, before); RequireReceipt(requirements, after);
        if (before.Nonce != after.Nonce || before.ScopeSha256 != after.ScopeSha256 || after.Rows.Any(row => row.State == State.Error)
            || requirements.Where(item => item.BackupLeaf).Any(item => !RestoredAbsent(requirements, before, after, item.Key, "Shared")))
            throw new InvalidDataException("The complete post-lifetime metadata query failed or an exact PAL backup leaf remained in either view.");
        foreach (var original in before.Rows.Where(row => row.State is State.RegularEmpty or State.RegularNonempty))
            if (after.Rows.Single(row => row.Key == original.Key && row.View == original.View).State == State.Absent)
                throw new InvalidDataException("A preexisting PAL backup ancestor disappeared.");
    }

    private static void RequireReceipt(ImmutableArray<Requirement> requirements, Receipt receipt)
    {
        ValidateRequirements(requirements);
        if (receipt.ProcessId == 0 || receipt.CreatedFileTime == 0 || receipt.ScopeSha256 != ScopeHash(requirements) || receipt.Rows.Length != requirements.Length * 2
            || requirements.Any(item => new[] { "Registry32", "Registry64" }.Any(view => receipt.Rows.Count(row => row.Key == item.Key && row.View == view) != 1)))
            throw new InvalidDataException("The complete immutable metadata receipt does not match its exact declared path/view set.");
    }
    private static void ValidateRequirements(ImmutableArray<Requirement> requirements)
    {
        if (requirements.IsDefault || requirements.Length > 128 || requirements.Select(item => item.Key).Distinct(StringComparer.Ordinal).Count() != requirements.Length
            || requirements.Any(item => LogicalRegistryExport.Branch(item.Key) != item.Key)) throw new InvalidDataException("Invalid finite metadata requirements.");
    }
    private static void Identity(string value, int length)
    { if (value.Length != length || !value.All(char.IsAsciiHexDigit)) throw new InvalidDataException("Use one fixed hexadecimal metadata identity."); }
}
