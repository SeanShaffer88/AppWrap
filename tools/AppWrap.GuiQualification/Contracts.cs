using System.Text.Json;
using System.Text.Json.Serialization;

namespace AppWrap.GuiQualification;
internal static class Json
{
    public static readonly JsonSerializerOptions Options = new() { PropertyNamingPolicy = JsonNamingPolicy.CamelCase, PropertyNameCaseInsensitive = true, WriteIndented = true, Converters = { new JsonStringEnumConverter() } };
    public static T Read<T>(string path) { var value = JsonSerializer.Deserialize<T>(Trust.ReadBytes(path, 4 * 1024 * 1024), Options); if (value is null) throw new InvalidDataException("Missing JSON object."); return value; }
    public static void Write(string path, object value)
    {
        Trust.PathCheck(path); using var parent = Trust.Open(Path.GetDirectoryName(path)!, true); using var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.Read);
        using var limited = new LimitedJsonStream(stream, 32 * 1024 * 1024); JsonSerializer.Serialize(limited, value, Options); stream.Flush(true);
    }
}
internal sealed record ManifestFile(string Path, long Bytes, string Sha256);
internal sealed record ClosureManifest(int SchemaVersion, ManifestFile[] Files);
internal sealed record ActionSpec(string Kind, string? Id = null, string? Value = null, string? Fixture = null,
    Dictionary<string, JsonElement>? Expect = null, string[]? Present = null, string[]? Absent = null, string[]? ComparePaths = null);
internal sealed record CaseSpec(string Id, ActionSpec[] Actions, bool Required = true);
internal sealed record CaseSet(int SchemaVersion, CaseSpec[] Cases);
internal sealed record ChildRequest(string Candidate, string Manifest, string ManifestSha256, string Fixtures,
    string FixtureManifest, string FixtureManifestSha256, string CaseFile, string CaseFileSha256, string CaseId, string Output, string SourceRevision);
internal sealed class Options
{
    public Dictionary<string, string> Values { get; } = new(StringComparer.Ordinal);
    public bool Child { get; private set; }
    public bool SupervisorChild { get; private set; }
    public static Options Parse(string[] args)
    {
        if (args.Length > 40 || args.Any(a => a.Length > 1000 || a.Any(char.IsControl))) throw new ArgumentException("Argument budget exceeded.");
        var result = new Options();
        for (int i = 0; i < args.Length; i++)
        {
            if (args[i] == "--trusted-owned") { if (!result.Values.TryAdd(args[i], "true")) throw new ArgumentException("Duplicate trust flag."); continue; }
            if (args[i] == "--supervisor-child") { if (result.SupervisorChild) throw new ArgumentException("Duplicate supervisor mode."); result.SupervisorChild = true; continue; }
            if (args[i] == "--case-child") { if (result.Child) throw new ArgumentException("Duplicate child mode."); result.Child = true; continue; }
            if (!args[i].StartsWith("--", StringComparison.Ordinal) || ++i >= args.Length || !result.Values.TryAdd(args[i - 1], args[i])) throw new ArgumentException("Expected unique explicit option/value pairs.");
        }
        if (!result.Values.ContainsKey("--trusted-owned")) throw new ArgumentException("Explicit --trusted-owned acknowledgement is required.");
        var allowed = result.Child ? new[] { "--trusted-owned", "--request", "--request-sha256", "--lease" } : new[] { "--trusted-owned", "--candidate", "--manifest", "--manifest-sha256", "--fixtures", "--fixture-manifest", "--fixture-manifest-sha256", "--harness", "--harness-manifest", "--harness-manifest-sha256", "--cases", "--cases-sha256", "--run", "--source-revision" };
        if (result.Child && result.SupervisorChild) throw new ArgumentException("Conflicting internal modes.");
        if (result.SupervisorChild) allowed = [.. allowed, "--lease"];
        if (result.Values.Keys.Except(allowed, StringComparer.Ordinal).Any() || allowed.Any(key => !result.Values.ContainsKey(key))) throw new ArgumentException("Unknown or missing required option. See README.");
        return result;
    }
    public string this[string key] => Values[key];
}

internal sealed class LimitedJsonStream(Stream inner, long maximum) : Stream
{
    long bytes;
    public override bool CanRead => false; public override bool CanSeek => false; public override bool CanWrite => true;
    public override long Length => bytes; public override long Position { get => bytes; set => throw new NotSupportedException(); }
    public override void Flush() => inner.Flush();
    public override void Write(byte[] buffer, int offset, int count) { if (bytes + count > maximum) throw new IOException("JSON evidence exceeds32MiB; partial owned file retained."); inner.Write(buffer, offset, count); bytes += count; }
    public override void Write(ReadOnlySpan<byte> buffer) { if (bytes + buffer.Length > maximum) throw new IOException("JSON evidence exceeds32MiB; partial owned file retained."); inner.Write(buffer); bytes += buffer.Length; }
    public override int Read(byte[] buffer, int offset, int count) => throw new NotSupportedException();
    public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException(); public override void SetLength(long value) => throw new NotSupportedException();
}
