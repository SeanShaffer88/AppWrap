using System.Text.Json;
using AppWrap.Core;

namespace AppWrap.Build;

public sealed record PublicationRecoveryEntry(string Destination, string Pending, string? Backup, bool OriginalExisted,
    string? OriginalSha256, string PreparedSha256, long PreparedBytes);
public sealed record PublicationRecoveryReport(int Schema, string Status, DateTimeOffset CreatedUtc, IReadOnlyList<PublicationRecoveryEntry> Entries,
    string Guidance = "Compare current SHA-256 identities with this map. Keep changed or unknown files. Restore a verified prior backup only when its destination is absent; move a verified pending output only after reviewing the exact destination. Do not remove unknown files.");
public static class PublicationRecovery
{
    internal static void Write(string path, string status, IReadOnlyList<PublicationRecoveryEntry> entries)
    {
        InputRules.SafePath(path);
        using var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.Read);
        JsonSerializer.Serialize(stream, new PublicationRecoveryReport(1, status, DateTimeOffset.UtcNow, entries), new JsonSerializerOptions { WriteIndented = true });
        stream.Flush(flushToDisk: true);
    }
    public static PublicationRecoveryReport Read(string path)
    {
        InputRules.SafePath(path);
        if (new FileInfo(path).Length > 1_000_000) throw new UserInputException("The recovery map exceeds its supported size.");
        var report = JsonSerializer.Deserialize<PublicationRecoveryReport>(File.ReadAllText(path)) ?? throw new UserInputException("The recovery map is empty.");
        if (report.Schema != 1 || report.Entries.Count is < 1 or > 2) throw new UserInputException("The recovery map has an unsupported schema.");
        return report; // Inspection only: importing a map never grants deletion or restoration authority.
    }
}
