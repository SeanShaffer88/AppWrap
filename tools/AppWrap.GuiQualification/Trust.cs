using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace AppWrap.GuiQualification;
internal static class Trust
{
    const int MaxFiles = 20000;
    const long MaxTotal = 4L * 1024 * 1024 * 1024, MaxFile = 512L * 1024 * 1024;
    [StructLayout(LayoutKind.Sequential)] struct Tag { public uint Attributes, Value; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern SafeFileHandle CreateFileW(string p, uint a, uint s, nint sec, uint d, uint f, nint t);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool GetFileInformationByHandleEx(SafeFileHandle h, int k, out Tag t, uint n);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern uint GetFinalPathNameByHandleW(SafeFileHandle h, StringBuilder b, uint n, uint f);
    public static string PathCheck(string path)
    {
        if (!Path.IsPathFullyQualified(path) || path.StartsWith(@"\\", StringComparison.Ordinal) || path.Any(char.IsControl)) throw new IOException("Use an explicit regular local drive path.");
        string full = Path.GetFullPath(path).TrimEnd('\\');
        if (full.Length < 4 || full.Length > 1000 || full[1] != ':' || full[2] != '\\' || full[3..].Contains(':') || !string.Equals(full, path.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase)) throw new IOException("Ambiguous/root/device/alternate-stream path refused.");
        if (new DriveInfo(Path.GetPathRoot(full)!).DriveType is not (DriveType.Fixed or DriveType.Removable)) throw new IOException("Only local fixed/removable paths are supported.");
        foreach (string part in full[3..].Split('\\')) if (part.Length == 0 || part is "." or ".." || part.EndsWith('.') || part.EndsWith(' ')) throw new IOException("Ambiguous path component.");
        for (string? current = full; current is { Length: > 3 }; current = Path.GetDirectoryName(current))
        {
            try { if ((File.GetAttributes(current) & FileAttributes.ReparsePoint) != 0) throw new IOException("Reparse path refused: " + current); }
            catch (FileNotFoundException) { } catch (DirectoryNotFoundException) { }
        }
        return full;
    }
    public static string Within(string root, string relative)
    {
        if (string.IsNullOrWhiteSpace(relative) || relative.Length > 512 || relative.Contains('\\') || Path.IsPathRooted(relative) || relative.Any(char.IsControl) || relative.IndexOfAny([':', '*', '?', '"', '<', '>', '|']) >= 0 || relative.Split('/').Any(p => p.Length == 0 || p is "." or ".." || p.EndsWith('.') || p.EndsWith(' '))) throw new IOException("Unsafe closure-relative path.");
        string path = PathCheck(Path.Combine(root, relative.Replace('/', '\\')));
        if (!path.StartsWith(root.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase)) throw new IOException("Path escaped owned root.");
        return path;
    }
    public static bool Inside(string path, string root) => path.Equals(root, StringComparison.OrdinalIgnoreCase) || path.StartsWith(root.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase);
    public static SafeFileHandle Open(string path, bool directory = false)
    {
        path = PathCheck(path); var h = CreateFileW(path, 0x80000000, 1, 0, 3, 0x00200000u | (directory ? 0x02000000u : 0), 0);
        try
        {
            if (h.IsInvalid) throw new Win32Exception(Marshal.GetLastWin32Error());
            if (!GetFileInformationByHandleEx(h, 9, out var t, 8) || (t.Attributes & 0x400) != 0 || ((t.Attributes & 0x10) != 0) != directory) throw new IOException("Opened file type/link changed.");
            var b = new StringBuilder(32768); uint n = GetFinalPathNameByHandleW(h, b, (uint)b.Capacity, 0); if (n == 0 || n >= b.Capacity) throw new IOException("Opened identity unavailable.");
            string actual = b.ToString(); if (actual.StartsWith(@"\\?\", StringComparison.Ordinal)) actual = actual[4..];
            if (!string.Equals(path, actual.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase)) throw new IOException("Opened path identity changed.");
            return h;
        }
        catch { h.Dispose(); throw; }
    }
    public static byte[] ReadBytes(string path, long maximum)
    {
        using var stream = new FileStream(Open(path), FileAccess.Read); if (stream.Length > maximum) throw new IOException("Input exceeds byte budget.");
        using var buffer = new MemoryStream(); stream.CopyTo(buffer); if (buffer.Length > maximum) throw new IOException("Input grew past byte budget."); return buffer.ToArray();
    }
    public static void WriteNewBytes(string path, byte[] bytes)
    {
        PathCheck(path); using var parent = Open(Path.GetDirectoryName(path)!, true);
        using var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.Read); stream.Write(bytes); stream.Flush(true);
    }
    public static string Hash(byte[] bytes) => Convert.ToHexString(SHA256.HashData(bytes));
    public static void Expected(string value) { if (value.Length != 64 || value.Any(c => !Uri.IsHexDigit(c))) throw new IOException("Exact SHA256 required."); }
    public static byte[] ReadExpected(string path, string sha, long maximum = 4 * 1024 * 1024)
    { Expected(sha); byte[] bytes = ReadBytes(path, maximum); if (!Hash(bytes).Equals(sha, StringComparison.OrdinalIgnoreCase)) throw new IOException("Reviewed input SHA mismatch: " + path); return bytes; }
    public static ClosureManifest ReadManifest(string path, string sha)
    {
        byte[] data = ReadExpected(path, sha); var manifest = System.Text.Json.JsonSerializer.Deserialize<ClosureManifest>(data, Json.Options) ?? throw new IOException("Invalid closure manifest.");
        if (manifest.SchemaVersion != 1 || manifest.Files is null || manifest.Files.Length is < 1 or > MaxFiles) throw new IOException("Closure requires schema1 and finite files.");
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase); long total = 0;
        foreach (var file in manifest.Files)
        {
            if (!seen.Add(file.Path) || file.Bytes < 0 || file.Bytes > MaxFile || (total += file.Bytes) > MaxTotal) throw new IOException("Duplicate path/closure byte budget.");
            Expected(file.Sha256); _ = Within(Path.GetDirectoryName(Path.GetFullPath(path))!, file.Path);
            if (file.Path.Split('/').Any(p => p.Equals("Data", StringComparison.OrdinalIgnoreCase))) throw new IOException("Do not copy developer/user Data in executable closures.");
        }
        return manifest;
    }
    public static List<IDisposable> Verify(string root, ClosureManifest manifest, bool copy, string? target = null)
    {
        root = PathCheck(root); var locks = new List<IDisposable>(); long count = 0;
        try
        {
            locks.Add(Open(root, true));
            foreach (var file in manifest.Files)
            {
                string source = Within(root, file.Path); locks.Add(Open(Path.GetDirectoryName(source)!, true));
                var stream = new FileStream(Open(source), FileAccess.Read); locks.Add(stream);
                if (stream.Length != file.Bytes || !Convert.ToHexString(SHA256.HashData(stream)).Equals(file.Sha256, StringComparison.OrdinalIgnoreCase)) throw new IOException("Closure bytes changed: " + file.Path);
                if (!copy) continue;
                string destination = Within(target ?? throw new IOException("Missing capture target."), file.Path); Directory.CreateDirectory(Path.GetDirectoryName(destination)!);
                stream.Position = 0; using var output = new FileStream(destination, FileMode.CreateNew, FileAccess.Write, FileShare.None); stream.CopyTo(output); output.Flush(true);
            }
            var declared = manifest.Files.Select(f => f.Path).ToHashSet(StringComparer.OrdinalIgnoreCase);
            Walk(root, 0);
            return locks;
            void Walk(string directory, int depth)
            {
                if (depth > 64) throw new IOException("Closure depth budget.");
                foreach (string entry in Directory.EnumerateFileSystemEntries(directory))
                {
                    if (++count > 50000) throw new IOException("Closure inventory budget."); PathCheck(entry);
                    if ((File.GetAttributes(entry) & FileAttributes.Directory) != 0)
                    { if (Path.GetFileName(entry).Equals("Data", StringComparison.OrdinalIgnoreCase)) continue; using var directoryLock = Open(entry, true); Walk(entry, depth + 1); }
                    else if (!declared.Contains(Path.GetRelativePath(root, entry).Replace('\\', '/'))) throw new IOException("Unlisted executable/resource closure member: " + entry);
                }
            }
        }
        catch { foreach (var item in locks.AsEnumerable().Reverse()) item.Dispose(); throw; }
    }
    public static void NewDirectory(string path)
    {
        path = PathCheck(path); if (Directory.Exists(path) || File.Exists(path)) throw new IOException("Owned run destination must be new.");
        using var parent = Open(Path.GetDirectoryName(path)!, true); Directory.CreateDirectory(path);
        using var marker = new FileStream(Path.Combine(path, ".qualification-owner"), FileMode.CreateNew); byte[] bytes = Encoding.UTF8.GetBytes(Guid.NewGuid().ToString("N")); marker.Write(bytes);
    }
}
