using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AppWrap.Core;
using Microsoft.Win32.SafeHandles;

namespace AppWrap.Build;

public sealed record UpgradeRetirementFile(string RelativePath, string Sha256, long Bytes, uint VolumeSerialNumber, ulong FileId);
public sealed record UpgradeRetirementDirectory(string RelativePath, uint VolumeSerialNumber, ulong FileId);
public sealed record UpgradeRetentionDiagnostic(string RelativePath, string Code, string Message);
public sealed record UpgradeRetirementFileRule(string RelativePath, string Sha256, long Bytes);
public sealed record UpgradeRetirementRules(string PredecessorManifestSha256, string CandidateManifestSha256,
    string PredecessorVersion, string CandidateVersion, IReadOnlyList<UpgradeRetirementFileRule> Files,
    IReadOnlyList<string> DirectoryCandidates, IReadOnlyList<UpgradeRetentionDiagnostic> Retained)
{
    public int SchemaVersion => 1;
    public string Guidance => "Frozen manifest rules only; no installed state was inspected and no deletion is authorized. An installer must authenticate the exact predecessor manifest/version, recheck each regular file's old hash and length without following links, preserve Data and uncertain paths, and remove directories only when empty. Native execution and setup integration are deferred.";
}
public sealed record UpgradeRetirementPlan(string PredecessorVersion, string CandidateVersion, bool InspectionComplete,
    IReadOnlyList<UpgradeRetirementFile> Files, IReadOnlyList<UpgradeRetirementDirectory> EmptyDirectories,
    IReadOnlyList<UpgradeRetentionDiagnostic> Retained)
{
    public string Guidance => "Inspection only. No file was removed. This snapshot grants no deletion authority: a future installer must revalidate exact identities, hashes, lengths and directory emptiness immediately before each action. Changed, linked, unknown and user-data paths must remain. No rollback or crash-atomic upgrade is claimed.";
}

/// <summary>Read-only predecessor-minus-candidate ownership inspection. Never deletes, restores or launches anything.</summary>
public static class UpgradeRetirementPlanner
{
    private const int MaximumEntries = 20_000;
    private const long MaximumBytes = 8L * 1024 * 1024 * 1024;
    private sealed record OwnedFile(string Path, long Bytes, string Hash);
    private sealed record Manifest(string Version, Dictionary<string, OwnedFile> Files, HashSet<string> Directories);

    /// <summary>Pure rule derivation from copied, hash-pinned manifest bytes. Performs no filesystem or native calls.</summary>
    public static UpgradeRetirementRules CreateRules(ReadOnlyMemory<byte> predecessorManifest, string predecessorManifestSha256,
        ReadOnlyMemory<byte> candidateManifest, string candidateManifestSha256)
    {
        var previous = ParsePinnedBytes(predecessorManifest, predecessorManifestSha256);
        var candidate = ParsePinnedBytes(candidateManifest, candidateManifestSha256);
        var required = RequiredPaths(candidate);
        var retained = new List<UpgradeRetentionDiagnostic>();
        var files = new List<UpgradeRetirementFileRule>();
        foreach (var old in previous.Files.Values.OrderBy(f => f.Path, StringComparer.Ordinal))
        {
            if (IsData(old.Path)) retained.Add(new(old.Path, "ProtectedData", "Data is user state even when listed in a predecessor manifest."));
            else if (required.Contains(old.Path)) retained.Add(new(old.Path, "CandidatePath", "The candidate still requires this file or its path as a directory."));
            else files.Add(new(old.Path, old.Hash.ToUpperInvariant(), old.Bytes));
        }
        var directories = previous.Directories.Where(p => !IsData(p) && !required.Contains(p))
            .OrderByDescending(p => p.Count(c => c == '/')).ThenBy(p => p, StringComparer.Ordinal).ToArray();
        foreach (var path in previous.Directories.Where(IsData).OrderBy(p => p, StringComparer.Ordinal))
            retained.Add(new(path, "ProtectedData", "Data directories are excluded from retirement rules."));
        return new(predecessorManifestSha256.ToUpperInvariant(), candidateManifestSha256.ToUpperInvariant(), previous.Version, candidate.Version,
            Array.AsReadOnly(files.ToArray()), Array.AsReadOnly(directories), Array.AsReadOnly(retained.ToArray()));
    }

    private static Manifest ParsePinnedBytes(ReadOnlyMemory<byte> manifest, string expected)
    {
        if (!IsHash(expected)) throw new UserInputException("Supply the exact reviewed manifest SHA-256.");
        if (manifest.Length is < 1 or > 2 * 1024 * 1024) throw new UserInputException("A manifest must be between 1 byte and 2 MiB.");
        byte[] captured = manifest.ToArray();
        if (!StringComparer.OrdinalIgnoreCase.Equals(Convert.ToHexString(SHA256.HashData(captured)), expected)) throw new UserInputException("The manifest identity changed.");
        using var stream = new MemoryStream(captured, false);
        return ParseManifest(stream, CancellationToken.None);
    }

    private static HashSet<string> RequiredPaths(Manifest candidate)
    {
        var required = new HashSet<string>(candidate.Files.Keys.Concat(candidate.Directories), StringComparer.OrdinalIgnoreCase);
        foreach (var path in required.ToArray()) foreach (var parent in Parents(path)) required.Add(parent);
        return required;
    }

    public static UpgradeRetirementPlan Plan(string installedRoot, string predecessorManifestPath, string predecessorManifestSha256,
        string candidateManifestPath, string candidateManifestSha256, CancellationToken token = default)
    {
        if (!OperatingSystem.IsWindows()) throw new PlatformNotSupportedException("Upgrade retirement inspection requires Windows.");
        token.ThrowIfCancellationRequested();
        var previous = ReadManifest(predecessorManifestPath, predecessorManifestSha256, token);
        var candidate = ReadManifest(candidateManifestPath, candidateManifestSha256, token);
        var requiredPaths = RequiredPaths(candidate);
        string root = LocalPath(installedRoot);
        using var ancestors = PinAncestors(root);
        using var rootPin = Open(root, false);
        RequireDirectory(rootPin);
        var files = new List<UpgradeRetirementFile>(); var directories = new List<UpgradeRetirementDirectory>();
        var retained = new List<UpgradeRetentionDiagnostic>(); var observed = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        int entries = 0; long hashed = 0; bool complete = true;
        void Keep(string path, string code, string message) => retained.Add(new(path, code, message));
        foreach (var path in previous.Files.Keys.Where(IsData)) Keep(path, "ProtectedData", "Data is user state, even when a predecessor manifest lists it.");
        bool Walk(string directory, string relative, int depth)
        {
            if (depth > 32) throw new InspectionException("LimitExceeded", "The inspection depth budget was exceeded.");
            bool empty = true;
            foreach (string entry in Directory.EnumerateFileSystemEntries(directory))
            {
                token.ThrowIfCancellationRequested(); empty = false;
                if (++entries > MaximumEntries) throw new InspectionException("LimitExceeded", "The inspection entry budget was exceeded.");
                string path = relative.Length == 0 ? Path.GetFileName(entry) : relative + "/" + Path.GetFileName(entry);
                if (IsData(path)) { Keep(path, "ProtectedData", "Data was preserved without traversing it."); continue; }
                try
                {
                    ValidateRelative(path); observed.Add(path);
                    using var metadata = Open(entry, false);
                    var info = Information(metadata);
                    if ((info.Attributes & 0x10) != 0)
                    {
                        bool childEmpty = Walk(entry, path, depth + 1);
                        bool oldOwned = previous.Directories.Contains(path);
                        bool stillRequired = requiredPaths.Contains(path);
                        if (oldOwned && !stillRequired && childEmpty)
                            directories.Add(new(path, info.Volume, FileId(info)));
                        else if (oldOwned && !stillRequired) Keep(path, "DirectoryNotEmpty", "Only currently empty predecessor-owned directories are eligible.");
                        else if (!oldOwned && !stillRequired) Keep(path, "Untracked", "No predecessor ownership exists for this directory.");
                    }
                    else if (previous.Files.TryGetValue(path, out var old) && !candidate.Files.ContainsKey(path))
                    {
                        if (requiredPaths.Contains(path)) { Keep(path, "CandidatePath", "The candidate still requires this path; type migration is not retirement."); continue; }
                        using var file = Open(entry, true);
                        var identity = Information(file);
                        if ((identity.Attributes & 0x10) != 0) { Keep(path, "TypeChanged", "The predecessor file became a directory."); continue; }
                        if (identity.Links != 1) { Keep(path, "Linked", "Multiple hard links make ownership uncertain."); continue; }
                        using var stream = new FileStream(file, FileAccess.Read);
                        if (stream.Length != old.Bytes) { Keep(path, "LengthChanged", "The installed length differs from the predecessor."); continue; }
                        hashed = checked(hashed + stream.Length);
                        if (hashed > MaximumBytes) throw new InspectionException("LimitExceeded", "The inspection hashing budget was exceeded.");
                        string hash = Hash(stream, token);
                        if (!StringComparer.OrdinalIgnoreCase.Equals(hash, old.Hash)) { Keep(path, "ContentChanged", "The installed bytes differ from the predecessor."); continue; }
                        files.Add(new(path, hash, stream.Length, identity.Volume, FileId(identity)));
                    }
                    else if (!previous.Files.ContainsKey(path) && !candidate.Files.ContainsKey(path)) Keep(path, "Untracked", "No predecessor file ownership exists; the file remains untouched.");
                }
                catch (Exception error) when (error is IOException or UnauthorizedAccessException or Win32Exception or UserInputException or InspectionException)
                {
                    string code = error is InspectionException inspection ? inspection.Code : "Unknown";
                    if (code == "LimitExceeded") throw;
                    if (code == "Unknown") complete = false;
                    Keep(path, code, "The path could not be safely inspected; preserve it.");
                }
            }
            return empty;
        }
        try { Walk(root, "", 0); }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or Win32Exception or InspectionException)
        {
            complete = false; files.Clear(); directories.Clear();
            Keep("", error is InspectionException inspection ? inspection.Code : "Unknown", "Inspection was incomplete; all retirement proposals were withheld.");
        }
        foreach (var old in previous.Files.Keys.Where(p => !IsData(p) && !candidate.Files.ContainsKey(p) && !observed.Contains(p)))
            Keep(old, complete ? "NotObserved" : "Unknown", "The predecessor path was not observed as an eligible regular file; preserve any subsequently appearing path.");
        if (!complete) { files.Clear(); directories.Clear(); }
        return new(previous.Version, candidate.Version, complete,
            Array.AsReadOnly(files.OrderBy(f => f.RelativePath, StringComparer.Ordinal).ToArray()),
            Array.AsReadOnly(directories.OrderByDescending(d => d.RelativePath.Count(c => c == '/')).ThenBy(d => d.RelativePath, StringComparer.Ordinal).ToArray()),
            Array.AsReadOnly(retained.ToArray()));
    }

    private static Manifest ReadManifest(string path, string expected, CancellationToken token)
    {
        if (!IsHash(expected)) throw new UserInputException("Supply the exact reviewed manifest SHA-256.");
        path = LocalPath(path);
        using var ancestors = PinAncestors(path);
        using var pin = Open(path, true);
        var info = Information(pin);
        if ((info.Attributes & 0x10) != 0 || info.Links != 1) throw new UserInputException("A manifest must be a single-link regular file.");
        using var stream = new FileStream(pin, FileAccess.Read);
        if (stream.Length is < 1 or > 2 * 1024 * 1024) throw new UserInputException("A manifest must be between 1 byte and 2 MiB.");
        if (!StringComparer.OrdinalIgnoreCase.Equals(Hash(stream, token), expected)) throw new UserInputException("The manifest identity changed.");
        stream.Position = 0;
        return ParseManifest(stream, token);
    }

    private static Manifest ParseManifest(Stream stream, CancellationToken token)
    {
        try
        {
            using var json = JsonDocument.Parse(stream, new JsonDocumentOptions { MaxDepth = 16 });
            RejectDuplicates(json.RootElement);
            var root = json.RootElement;
            if (root.GetProperty("schemaVersion").GetInt32() != 2 || root.GetProperty("platform").GetString() != "win-x64") throw new UserInputException("A canonical schema2 win-x64 distribution manifest is required.");
            string version = root.GetProperty("version").GetString() ?? "";
            if (version.Length is < 1 or > 64 || version.Any(char.IsControl)) throw new UserInputException("Manifest version is invalid.");
            var files = new Dictionary<string, OwnedFile>(StringComparer.OrdinalIgnoreCase); var dirs = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var file in root.GetProperty("files").EnumerateArray())
            {
                token.ThrowIfCancellationRequested(); string relative = file.GetProperty("path").GetString() ?? ""; ValidateRelative(relative);
                long bytes = file.GetProperty("bytes").GetInt64(); string hash = file.GetProperty("sha256").GetString() ?? "";
                if (bytes is < 0 or > MaximumBytes || !IsHash(hash) || files.Count >= MaximumEntries || !files.TryAdd(relative, new(relative, bytes, hash))) throw new UserInputException("The manifest has duplicate or invalid file ownership.");
            }
            foreach (var directory in root.GetProperty("directories").EnumerateArray())
            {
                string relative = directory.GetString() ?? ""; ValidateRelative(relative);
                if (files.Count + dirs.Count >= MaximumEntries || files.ContainsKey(relative) || !dirs.Add(relative)) throw new UserInputException("The manifest has duplicate or conflicting directory ownership.");
            }
            foreach (var entry in files.Keys.Concat(dirs))
                if (Parents(entry).Any(files.ContainsKey)) throw new UserInputException("A manifest file cannot be an ancestor of another entry.");
            return new(version, files, dirs);
        }
        catch (Exception error) when (error is JsonException or KeyNotFoundException or InvalidOperationException or FormatException or OverflowException)
        { throw new UserInputException("The ownership manifest is malformed or unsupported: " + error.GetType().Name); }
    }
    private static bool Below(string path, string parent) => path.StartsWith(parent + "/", StringComparison.OrdinalIgnoreCase);
    private static IEnumerable<string> Parents(string path)
    { for (int slash = path.LastIndexOf('/'); slash >= 0; slash = path.LastIndexOf('/', slash - 1)) { yield return path[..slash]; if (slash == 0) break; } }
    private static bool IsData(string path) => path.Equals("Data", StringComparison.OrdinalIgnoreCase) || Below(path, "Data");
    private static bool IsHash(string value) => value is { Length: 64 } && value.All(Uri.IsHexDigit);
    private static void RejectDuplicates(JsonElement value)
    {
        if (value.ValueKind == JsonValueKind.Object)
        {
            var names = new HashSet<string>(StringComparer.Ordinal);
            foreach (var property in value.EnumerateObject()) { if (!names.Add(property.Name)) throw new UserInputException("Duplicate manifest fields are not supported."); RejectDuplicates(property.Value); }
        }
        else if (value.ValueKind == JsonValueKind.Array) foreach (var child in value.EnumerateArray()) RejectDuplicates(child);
    }
    private static void ValidateRelative(string path)
    {
        if (string.IsNullOrEmpty(path) || path.Length > 240 || path.Contains('\\') || path.Any(char.IsControl)) throw new UserInputException("A canonical relative manifest path is required.");
        var parts = path.Split('/');
        if (parts.Length > 32 || parts.Any(p => p is "" or "." or ".." || p.TrimEnd(' ', '.') != p || p.IndexOfAny(['<', '>', ':', '"', '\\', '|', '?', '*']) >= 0 || Device(p))) throw new UserInputException("Unsafe or ambiguous manifest path.");
    }
    private static bool Device(string part)
    {
        string name = part.Split('.')[0];
        return name.Equals("CON", StringComparison.OrdinalIgnoreCase) || name.Equals("PRN", StringComparison.OrdinalIgnoreCase) || name.Equals("AUX", StringComparison.OrdinalIgnoreCase) || name.Equals("NUL", StringComparison.OrdinalIgnoreCase)
            || name.Equals("CONIN$", StringComparison.OrdinalIgnoreCase) || name.Equals("CONOUT$", StringComparison.OrdinalIgnoreCase)
            || (name.Length == 4 && (name.StartsWith("COM", StringComparison.OrdinalIgnoreCase) || name.StartsWith("LPT", StringComparison.OrdinalIgnoreCase)) && (name[3] is >= '1' and <= '9' or '¹' or '²' or '³'));
    }
    private static string LocalPath(string path)
    {
        if (string.IsNullOrEmpty(path) || path.Length < 3 || !char.IsAsciiLetter(path[0]) || path[1] != ':' || path[2] != '\\' || path.Contains('/')) throw new UserInputException("Use an absolute local drive path.");
        string suffix = path[3..].TrimEnd('\\');
        if (suffix.Length != 0) foreach (var part in suffix.Split('\\')) ValidateRelative(part);
        string full = Path.GetFullPath(path).TrimEnd('\\'); if (full.Length == 2) full += "\\";
        uint type = GetDriveType(Path.GetPathRoot(full)!);
        if (type is 0 or 1 or 4) throw new UserInputException("Remote or unknown drives are not supported.");
        return full;
    }
    private sealed class Pins : IDisposable
    {
        public List<SafeFileHandle> Handles { get; } = [];
        public void Dispose() { for (int i = Handles.Count - 1; i >= 0; i--) Handles[i].Dispose(); }
    }
    private static Pins PinAncestors(string path)
    {
        var pins = new Pins();
        try
        {
            string current = Path.GetPathRoot(path)!; var root = Open(current, false); pins.Handles.Add(root); RequireDirectory(root);
            foreach (var part in Path.GetRelativePath(current, path).Split('\\').SkipLast(1))
            { if (part is "" or ".") continue; current = Path.Combine(current, part); var pin = Open(current, false); pins.Handles.Add(pin); RequireDirectory(pin); }
            return pins;
        }
        catch { pins.Dispose(); throw; }
    }
    private static SafeFileHandle Open(string path, bool read)
    {
        var handle = CreateFile("\\\\?\\" + path, read ? 0x80000080u : 0x80u, read ? 1u : 3u, IntPtr.Zero, 3, 0x02200000, IntPtr.Zero);
        if (handle.IsInvalid) { int error = Marshal.GetLastWin32Error(); handle.Dispose(); throw new Win32Exception(error); }
        try
        {
            var info = Information(handle);
            if ((info.Attributes & 0x400) != 0) throw new InspectionException("Linked", "A reparse point is not an owned regular path.");
            if (GetFileType(handle) != 1) throw new InspectionException("Unknown", "Only local disk entries are supported.");
            var final = new StringBuilder(32768); uint length = GetFinalPathName(handle, final, (uint)final.Capacity, 0);
            if (length == 0 || length >= final.Capacity || !StringComparer.OrdinalIgnoreCase.Equals(final.ToString(), "\\\\?\\" + path)) throw new InspectionException("Unknown", "The opened path identity differs from the requested path.");
            return handle;
        }
        catch { handle.Dispose(); throw; }
    }
    private static void RequireDirectory(SafeFileHandle handle) { if ((Information(handle).Attributes & 0x10) == 0) throw new UserInputException("The installed root and ancestors must be regular directories."); }
    private static NativeInfo Information(SafeFileHandle handle) { if (!GetFileInformationByHandle(handle, out var value)) throw new Win32Exception(Marshal.GetLastWin32Error()); return value; }
    private static ulong FileId(NativeInfo value) => ((ulong)value.IndexHigh << 32) | value.IndexLow;
    private static string Hash(Stream stream, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256); var buffer = new byte[81920]; int read;
        while ((read = stream.Read(buffer)) != 0) { token.ThrowIfCancellationRequested(); hash.AppendData(buffer, 0, read); }
        return Convert.ToHexString(hash.GetHashAndReset());
    }
    private sealed class InspectionException(string code, string message) : Exception(message) { public string Code { get; } = code; }
    [StructLayout(LayoutKind.Sequential)] private struct NativeInfo
    { public uint Attributes; public System.Runtime.InteropServices.ComTypes.FILETIME Created, Accessed, Written; public uint Volume, SizeHigh, SizeLow, Links, IndexHigh, IndexLow; }
    [DllImport("kernel32.dll", EntryPoint = "CreateFileW", CharSet = CharSet.Unicode, SetLastError = true)] private static extern SafeFileHandle CreateFile(string path, uint access, uint share, IntPtr security, uint creation, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool GetFileInformationByHandle(SafeFileHandle handle, out NativeInfo info);
    [DllImport("kernel32.dll", EntryPoint = "GetFinalPathNameByHandleW", CharSet = CharSet.Unicode, SetLastError = true)] private static extern uint GetFinalPathName(SafeFileHandle handle, StringBuilder path, uint length, uint flags);
    [DllImport("kernel32.dll")] private static extern uint GetFileType(SafeFileHandle handle);
    [DllImport("kernel32.dll", EntryPoint = "GetDriveTypeW", CharSet = CharSet.Unicode)] private static extern uint GetDriveType(string root);
}
