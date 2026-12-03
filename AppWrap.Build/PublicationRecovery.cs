using System.Text.Json;
using System.Text.Json.Serialization;
using AppWrap.Core;

namespace AppWrap.Build;

public enum PublicationArtifactKind { File, Folder }
public sealed record PublicationRecoveryEntry(string Destination, string Pending, string? Backup, bool OriginalExisted,
    string? OriginalSha256, string PreparedSha256, long PreparedBytes)
{
    // Init-only additions preserve the original seven-argument CLR constructor and schema1 file maps.
    [JsonConverter(typeof(JsonStringEnumConverter<PublicationArtifactKind>))]
    public PublicationArtifactKind ArtifactKind { get; init; } = PublicationArtifactKind.File;
    public long? OriginalBytes { get; init; }
}
public sealed record PublicationRecoveryReport(int Schema, string Status, DateTimeOffset CreatedUtc, IReadOnlyList<PublicationRecoveryEntry> Entries,
    string Guidance = PublicationRecovery.InspectionGuidance);
public static class PublicationRecovery
{
    public const string InspectionGuidance = "Inspection only; this map grants no restoration or deletion authority. Compare current identities with this map: file SHA-256 for File entries, canonical SourceSnapshot tree SHA-256 and byte totals for Folder entries. Keep changed or unknown paths. Restore a verified prior backup only when its exact destination is absent and after reviewing ownership; review the exact destination before moving a verified pending output. Multiple moves are not a power-loss atomic transaction.";
    private static readonly JsonSerializerOptions Options = new() { WriteIndented = true, MaxDepth = 16, UnmappedMemberHandling = JsonUnmappedMemberHandling.Disallow };
    internal static void Write(string path, string status, IReadOnlyList<PublicationRecoveryEntry> entries)
    {
        InputRules.SafePath(path);
        var frozen = entries.ToArray();
        var report = new PublicationRecoveryReport(frozen.Any(entry => entry is not null && entry.ArtifactKind == PublicationArtifactKind.Folder) ? 2 : 1, status, DateTimeOffset.UtcNow, frozen);
        Validate(report);
        var bytes = JsonSerializer.SerializeToUtf8Bytes(report, Options);
        if (bytes.Length > 1_000_000) throw new UserInputException("The publication recovery map exceeds its supported size. Choose shorter output paths.");
        FileStream? stream = null; Exception? failure = null; bool created = false;
        try
        {
            stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.Read); created = true;
            stream.Write(bytes);
            stream.Flush(flushToDisk: true); // The complete mapping is durable before any destination move.
        }
        catch (Exception error) { failure = error; }
        finally
        {
            try { stream?.Dispose(); }
            catch (Exception error)
            {
                if (failure == null) failure = error;
                else OperationCleanup.Attach(failure, new("Incomplete", [], ["Publication map close failed: " + error.Message]));
            }
        }
        if (failure != null)
        {
            if (created)
            {
                try { File.Delete(path); }
                catch (Exception error) when (error is IOException or UnauthorizedAccessException)
                { OperationCleanup.Attach(failure, new("Retained", [path], ["An incomplete owned publication map remains: " + error.Message])); }
            }
            System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(failure).Throw();
        }
    }
    public static PublicationRecoveryReport Read(string path)
    {
        InputRules.SafePath(path);
        try
        {
            using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
            BrandingAssets.VerifyOpenedFile(stream, path);
            if (stream.Length is < 1 or > 1_000_000) throw new UserInputException("The recovery map is empty or exceeds its supported size.");
            using var document = JsonDocument.Parse(stream, new JsonDocumentOptions { MaxDepth = 16 });
            RejectDuplicateFields(document.RootElement);
            var report = JsonSerializer.Deserialize<PublicationRecoveryReport>(document.RootElement, Options)
                ?? throw new UserInputException("The recovery map is empty.");
            Validate(report);
            return report with { Guidance = InspectionGuidance }; // Imported prose never supplies recovery authority.
        }
        catch (JsonException error) { throw new UserInputException("The recovery map has malformed or unsupported fields. Keep all recovery paths unchanged. " + error.Message); }
    }
    private static void RejectDuplicateFields(JsonElement element)
    {
        if (element.ValueKind == JsonValueKind.Object)
        {
            var names = new HashSet<string>(StringComparer.Ordinal);
            foreach (var property in element.EnumerateObject())
            {
                if (!names.Add(property.Name)) throw new UserInputException("The recovery map contains duplicate fields. Keep all recovery paths unchanged.");
                RejectDuplicateFields(property.Value);
            }
        }
        else if (element.ValueKind == JsonValueKind.Array)
            foreach (var item in element.EnumerateArray()) RejectDuplicateFields(item);
    }
    private static void Validate(PublicationRecoveryReport report)
    {
        if (report.Schema is not (1 or 2) || report.Entries is null || report.Entries.Count is < 1 or > 2
            || string.IsNullOrWhiteSpace(report.Status) || report.Status.Length > 64 || report.Status.Any(char.IsControl)
            || report.CreatedUtc == default || (report.Schema == 2 && report.Entries.Count != 1))
            throw new UserInputException("The recovery map has an unsupported schema or missing state. Keep all recovery paths unchanged.");
        var paths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var entry in report.Entries)
        {
            if (entry is null || !Enum.IsDefined(entry.ArtifactKind)
                || (report.Schema == 1 ? entry.ArtifactKind != PublicationArtifactKind.File : entry.ArtifactKind != PublicationArtifactKind.Folder)
                || !Hash(entry.PreparedSha256) || entry.PreparedBytes < 0
                || (entry.OriginalExisted ? !Hash(entry.OriginalSha256) || entry.Backup is null : entry.OriginalSha256 is not null || entry.Backup is not null)
                || entry.OriginalBytes < 0 || (!entry.OriginalExisted && entry.OriginalBytes != null) || (entry.ArtifactKind == PublicationArtifactKind.Folder && entry.OriginalExisted && entry.OriginalBytes is null))
                throw new UserInputException("The recovery map has an unsupported artifact kind or incomplete content identity. Keep all paths unchanged.");
            var destination = LocalPath(entry.Destination);
            var pending = LocalPath(entry.Pending);
            var backup = entry.Backup is null ? null : LocalPath(entry.Backup);
            var parent = Path.GetDirectoryName(destination);
            if (!paths.Add(destination) || !paths.Add(pending) || (backup != null && !paths.Add(backup))
                || !string.Equals(parent, Path.GetDirectoryName(pending), StringComparison.OrdinalIgnoreCase)
                || (backup != null && !string.Equals(parent, Path.GetDirectoryName(backup), StringComparison.OrdinalIgnoreCase)))
                throw new UserInputException("The recovery map has overlapping paths or unsupported move locations. Inspect the files without changing them.");
        }
    }
    private static bool Hash(string? value) => value is { Length: 64 } && value.All(char.IsAsciiHexDigit);
    private static string LocalPath(string? value)
    {
        if (string.IsNullOrWhiteSpace(value) || value.Length > 32760 || value.Any(char.IsControl)
            || !Path.IsPathFullyQualified(value) || value.StartsWith(@"\\", StringComparison.Ordinal)
            || value.Length < 4 || value[1] != ':' || !char.IsAsciiLetter(value[0]) || value[3..].Contains(':')
            || value.IndexOfAny(['"', '<', '>', '|', '*', '?']) >= 0
            || value[3..].Split(new char[] { Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar }).Any(part => part.Length == 0 || part.EndsWith('.') || part.EndsWith(' ')))
            throw new UserInputException("Recovery paths must be explicit local paths. The imported map grants no action authority.");
        try
        {
            var full = Path.GetFullPath(value);
            if (!full.Equals(value, StringComparison.OrdinalIgnoreCase) || Path.GetPathRoot(full) == full)
                throw new UserInputException("A recovery path is ambiguous or names a filesystem root.");
            return full;
        }
        catch (Exception error) when (error is ArgumentException or NotSupportedException or PathTooLongException)
        { throw new UserInputException("A recovery path is invalid. Keep its files unchanged."); }
    }
}