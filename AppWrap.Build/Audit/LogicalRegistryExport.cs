using System.Collections.Immutable;
using System.Globalization;
using System.Text;

namespace AppWrap.Build.Audit;

/// <summary>Closed typed decoder for private exports of an issued synthetic HKCU branch.</summary>
internal static class LogicalRegistryExport
{
    internal const int MaximumBytes = 262144;
    internal sealed record Value(string Key, string Name, string Kind, string? Text, uint? Dword);
    internal sealed record Snapshot(ImmutableArray<string> Keys, ImmutableArray<Value> Values)
    { internal string AuthorizedBranch { get; init; } = ""; }

    internal static string Branch(string key)
    {
        if (key.StartsWith("HKCU\\", StringComparison.OrdinalIgnoreCase)) key = "HKEY_CURRENT_USER\\" + key[5..];
        if (!key.StartsWith("HKEY_CURRENT_USER\\", StringComparison.OrdinalIgnoreCase) || key.Length > 2048
            || key.Any(char.IsControl) || key.Split('\\').Length > 32 || key.Split('\\').Any(part => part.Length is 0 or > 256))
            throw new InvalidDataException("The issued registry branch is outside the bounded HKCU contract.");
        return key.ToUpperInvariant();
    }

    internal static Snapshot Decode(byte[] bytes, string authorizedBranch)
    {
        var branch = Branch(authorizedBranch);
        if (bytes.Length is < 2 or > MaximumBytes || bytes.Length % 2 != 0 || bytes[0] != 255 || bytes[1] != 254)
            throw new InvalidDataException("Registry export encoding or byte budget is invalid.");
        string text;
        try { text = new UnicodeEncoding(false, false, true).GetString(bytes.AsSpan(2)); }
        catch (DecoderFallbackException) { throw new InvalidDataException("Registry export contains malformed UTF16."); }
        if (!text.EndsWith("\r\n", StringComparison.Ordinal) || text.Contains('\0') || text.Replace("\r\n", "", StringComparison.Ordinal).IndexOfAny(['\r', '\n']) >= 0)
            throw new InvalidDataException("Registry export is incomplete or has unsupported line boundaries.");
        var lines = text.Split("\r\n", StringSplitOptions.None);
        if (lines.Length > 4096 || lines[0] != "Windows Registry Editor Version 5.00") throw new InvalidDataException("Registry export header or line budget is invalid.");
        var keys = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var values = ImmutableArray.CreateBuilder<Value>();
        var names = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        string? current = null;
        for (int lineNumber = 1; lineNumber < lines.Length; lineNumber++)
        {
            var line = lines[lineNumber];
            if (line.Length == 0) continue;
            if (line.Length > 8192) throw new InvalidDataException("Registry export physical line exceeds its bound.");
            if (line[0] == '[')
            {
                if (line[^1] != ']') throw new InvalidDataException("Registry export key header is malformed.");
                current = Branch(line[1..^1]);
                if (current != branch && !current.StartsWith(branch + "\\", StringComparison.OrdinalIgnoreCase)) throw new InvalidDataException("Registry export contains an outside branch.");
                if (!keys.Add(current) || keys.Count > 128) throw new InvalidDataException("Registry export repeats a key or exceeds its key budget.");
                names.Clear();
                continue;
            }
            if (current == null || values.Count >= 2048) throw new InvalidDataException("Registry export value has no key or exceeds its value budget.");
            int offset = 0;
            var name = line[0] == '@' ? DefaultName() : Quoted(line, ref offset, 1024);
            string DefaultName() { offset = 1; return ""; }
            if (offset >= line.Length || line[offset++] != '=' || !names.Add(name)) throw new InvalidDataException("Registry export repeats a value or has malformed assignment syntax.");
            if (offset < line.Length && line[offset] == '"')
            {
                var value = Quoted(line, ref offset, 4096);
                if (offset != line.Length) throw new InvalidDataException("Registry string has unsupported trailing syntax.");
                values.Add(new(current, name.ToUpperInvariant(), "REG_SZ", value, null));
            }
            else
            {
                var data = line[offset..];
                if (!data.StartsWith("dword:", StringComparison.OrdinalIgnoreCase) || data.Length != 14
                    || !data.AsSpan(6).ToArray().All(char.IsAsciiHexDigit)
                    || !uint.TryParse(data.AsSpan(6), NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var number))
                    throw new InvalidDataException("Registry export has an unsupported type or malformed DWORD.");
                values.Add(new(current, name.ToUpperInvariant(), "REG_DWORD", null, number));
            }
        }
        if (!keys.Contains(branch)) throw new InvalidDataException("Registry export lacks its issued root key.");
        return new Snapshot(keys.Order(StringComparer.Ordinal).ToImmutableArray(), values.OrderBy(value => value.Key, StringComparer.Ordinal).ThenBy(value => value.Name, StringComparer.Ordinal).ToImmutableArray()) { AuthorizedBranch = branch };
    }

    internal static bool Restored(Snapshot before, Snapshot after, string sentinelName, string sentinelData) =>
        before.AuthorizedBranch.Length != 0 && before.AuthorizedBranch == after.AuthorizedBranch
        && before.Keys.SequenceEqual(after.Keys, StringComparer.Ordinal) && before.Values.SequenceEqual(after.Values)
        && before.Values.Any(value => value.Key == before.AuthorizedBranch && value.Name.Equals(sentinelName, StringComparison.OrdinalIgnoreCase) && value.Kind == "REG_SZ" && value.Text == sentinelData)
        && after.Values.Any(value => value.Key == after.AuthorizedBranch && value.Name.Equals(sentinelName, StringComparison.OrdinalIgnoreCase) && value.Kind == "REG_SZ" && value.Text == sentinelData);

    private static string Quoted(string line, ref int offset, int maximum)
    {
        if (offset >= line.Length || line[offset++] != '"') throw new InvalidDataException("Registry export requires a quoted literal.");
        var result = new StringBuilder();
        while (offset < line.Length)
        {
            char c = line[offset++];
            if (c == '"') return result.ToString();
            if (c == '\\')
            {
                if (offset >= line.Length || line[offset] is not ('\\' or '"')) throw new InvalidDataException("Registry export uses an unsupported escape.");
                c = line[offset++];
            }
            if (char.IsControl(c) || result.Length >= maximum) throw new InvalidDataException("Registry export literal contains unsupported characters or exceeds its bound.");
            result.Append(c);
        }
        throw new InvalidDataException("Registry export has an unterminated quoted literal.");
    }
}
