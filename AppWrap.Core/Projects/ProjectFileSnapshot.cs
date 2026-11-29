using System.Security.Cryptography;
using System.Text;
using AppWrap.Core.IO;

namespace AppWrap.Core.Projects;

/// <summary>One captured observation. Missing is distinct from an unobserved/error state.
/// The immutable text and identity both come from the same bounded opened file.</summary>
internal sealed class ProjectFileSnapshot
{
    internal string SourcePath { get; }
    internal bool Exists { get; }
    internal string? Sha256 { get; }
    internal long Length { get; }
    internal string? Text { get; }
    private ProjectFileSnapshot(string path, bool exists, string? sha256, long length, string? text)
    { SourcePath = path; Exists = exists; Sha256 = sha256; Length = length; Text = text; }

    internal static ProjectFileSnapshot Read(string path, bool optional, CancellationToken token = default)
    {
        var full = Path.GetFullPath(path); InputRules.SafePath(full); token.ThrowIfCancellationRequested();
        FileStream stream;
        try { stream = new FileStream(full, FileMode.Open, FileAccess.Read, FileShare.Read); }
        catch (FileNotFoundException) when (optional) { return new(full, false, null, 0, null); }
        catch (DirectoryNotFoundException) when (optional) { return new(full, false, null, 0, null); }
        using (stream)
        {
            OpenedFileIdentity.VerifyOpenedFile(stream, full);
            long length = stream.Length;
            if (length > ProjectStore.MaxBytes) throw new UserInputException("The project file exceeds the supported authoring size.");
            var bytes = new byte[checked((int)length)]; int offset = 0;
            while (offset < bytes.Length)
            {
                token.ThrowIfCancellationRequested();
                int read = stream.Read(bytes, offset, Math.Min(81920, bytes.Length - offset));
                if (read == 0) throw new IOException("The opened project changed during capture.");
                offset = checked(offset + read);
                if (offset > ProjectStore.MaxBytes) throw new UserInputException("The project file exceeds the supported authoring size.");
            }
            if (stream.ReadByte() != -1 || stream.Length != length) throw new IOException("The opened project changed during capture.");
            OpenedFileIdentity.VerifyOpenedFile(stream, full);
            return FromBytes(full, bytes);
        }
    }
    internal static ProjectFileSnapshot FromWritten(string path, byte[] bytes) => FromBytes(Path.GetFullPath(path), bytes);
    private static ProjectFileSnapshot FromBytes(string full, byte[] bytes)
    {
        if (bytes.Length > ProjectStore.MaxBytes) throw new UserInputException("The project file exceeds the supported authoring size.");
        // Match File.ReadAllText's UTF8 default and BOM detection, including existing BOM-encoded projects.
        using var memory = new MemoryStream(bytes, writable: false);
        using var reader = new StreamReader(memory, Encoding.UTF8, detectEncodingFromByteOrderMarks: true);
        var text = reader.ReadToEnd();
        return new(full, true, Convert.ToHexString(SHA256.HashData(bytes)), bytes.LongLength, text);
    }
    internal PafProject? DecodeProject() => Exists ? PafProject.FromJson(Text!) : null;
    internal bool SameIdentity(ProjectFileSnapshot other) => SourcePath.Equals(other.SourcePath, StringComparison.OrdinalIgnoreCase)
        && Exists == other.Exists && Length == other.Length && Sha256 == other.Sha256;
}
