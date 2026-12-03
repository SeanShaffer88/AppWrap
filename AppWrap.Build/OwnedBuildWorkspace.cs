using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
using System.Text;
using AppWrap.Core;
using AppWrap.Core.TestHarness;
using Microsoft.Win32.SafeHandles;

namespace AppWrap.Build;

internal enum BuildWorkspaceState { NotCreated, CreatedUnmarked, Owned, Removed, Retained }
/// <summary>One build child only; initialization and cleanup share its exact held directory identity.</summary>
internal sealed class OwnedBuildWorkspace(string parent, string stage)
{
    internal string Stage { get; } = Path.GetFullPath(stage);
    internal string Marker => Path.Combine(Stage, ".appwrap-owner");
    private readonly string owner = Guid.NewGuid().ToString("N");
    private SafeFileHandle? directory;
    private DirectoryIdentity? identity;
    private CleanupOutcome? outcome;
    internal BuildWorkspaceState State { get; private set; }
    internal bool Created { get; private set; }
    internal static void CreateNewDirectory(string path)
    {
        InputRules.SafePath(path);
        if (!CreateDirectoryW(Path.GetFullPath(path), 0))
            throw new IOException("A new build directory could not be created exclusively (Windows error " + Marshal.GetLastPInvokeError() + "): " + path);
    }
    internal void CreateUnmarked(CancellationToken token)
    {
        if (outcome != null || State != BuildWorkspaceState.NotCreated || !InputRules.IsWithin(Stage, Path.GetFullPath(parent)))
            throw new UserInputException("Build scratch must be one new child of its reviewed parent.");
        token.ThrowIfCancellationRequested();
        CreateNewDirectory(Stage);
        Created = true; State = BuildWorkspaceState.CreatedUnmarked;
        directory = CreateFileW(Stage, 0x80, 3, 0, 3, 0x02200000, 0);
        if (directory.IsInvalid) throw new IOException("The new build directory could not be held for verified cleanup (Windows error " + Marshal.GetLastPInvokeError() + ").");
        identity = ReadIdentity();
    }
    internal void ReleaseFence() { directory?.Dispose(); directory = null; }
    internal IDisposable Initialize(CancellationToken token, Func<IDisposable> beginEvidence, Action? beforeMarker = null)
    {
        IDisposable? evidence = null;
        try
        {
            CreateUnmarked(token);
            evidence = beginEvidence() ?? throw new IOException("Build evidence initialization returned no scope.");
            beforeMarker?.Invoke(); // Internal deterministic fixture seam, never selected by a project or runtime flag.
            token.ThrowIfCancellationRequested();
            using (var marker = new FileStream(Marker, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                marker.Write(Encoding.UTF8.GetBytes(owner));
                marker.Flush(flushToDisk: true);
            }
            State = BuildWorkspaceState.Owned;
            return evidence;
        }
        catch (Exception primary)
        {
            try { evidence?.Dispose(); }
            catch (Exception secondary) { OperationCleanup.Attach(primary, new("Incomplete", Created ? [Stage] : [], ["Build evidence initialization cleanup failed: " + secondary.Message])); }
            throw;
        }
    }
    internal CleanupOutcome Cleanup(Action? beforeRemoval = null)
    {
        if (outcome != null) return outcome;
        if (!Created) return outcome = new("NotRequired", [], []); // A colliding/preexisting path was never adopted.
        Exception? failure = null;
        try
        {
            beforeRemoval?.Invoke();
            InputRules.SafePath(Stage);
            if (identity is null || directory is null || directory.IsInvalid || ReadIdentity() != identity)
                throw new IOException("The build directory identity could not be re-established.");
            // Reacquire DELETE only for cleanup. Compiler CWD handles need not share delete.
            // The new held object's volume/file ID and final path must still match before any mutation.
            directory.Dispose();
            directory = CreateFileW(Stage, 0x10080, 3, 0, 3, 0x02200000, 0);
            if (directory.IsInvalid || ReadIdentity() != identity)
                throw new IOException("The build directory changed or is still in use; cleanup was refused.");
            if (State == BuildWorkspaceState.Owned)
            {
                using (var marker = new FileStream(Marker, FileMode.Open, FileAccess.Read, FileShare.Read))
                {
                    BrandingAssets.VerifyOpenedFile(marker, Marker);
                    if (marker.Length != 32) throw new IOException("The build ownership marker changed.");
                    var bytes = new byte[32]; marker.ReadExactly(bytes);
                    if (Encoding.UTF8.GetString(bytes) != owner) throw new IOException("The build ownership marker changed.");
                    var entries = Directory.EnumerateFileSystemEntries(Stage).Take(4097).ToArray();
                    if (entries.Length > 4096) throw new IOException("Unexpected build scratch root entry count; manual review is required.");
                    foreach (var entry in entries)
                    {
                        if (BuildPlanningService.Same(entry, Marker)) continue;
                        InputRules.SafePath(entry);
                        var attributes = File.GetAttributes(entry);
                        if ((attributes & FileAttributes.ReparsePoint) != 0) throw new IOException("A linked scratch entry needs manual review.");
                        if ((attributes & FileAttributes.Directory) != 0) Directory.Delete(entry, recursive: true);
                        else File.Delete(entry);
                    }
                }
                File.Delete(Marker); // Keep ownership evidence if any earlier child cleanup fails.
            }
            // FILE_DISPOSITION_INFO is one BOOLEAN byte. The kernel refuses nonempty directories;
            // an unmarked child is NEVER recursively cleaned. Remove this exact held object on close.
            // https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-setfileinformationbyhandle
            byte delete = 1;
            if (!SetFileInformationByHandle(directory, 4, ref delete, 1))
                throw new IOException("The build directory could not be removed without changing unknown contents (Windows error " + Marshal.GetLastPInvokeError() + ").");
        }
        catch (Exception error) { failure = error; }
        finally { directory?.Dispose(); directory = null; }
        if (failure == null)
        {
            try { _ = File.GetAttributes(Stage); failure = new IOException("The build directory remains after its removal request."); }
            catch (FileNotFoundException) { }
            catch (DirectoryNotFoundException) { }
            catch (Exception error) { failure = error; }
        }
        if (failure != null)
        {
            State = BuildWorkspaceState.Retained;
            return outcome = new("Retained", [Stage], ["Build scratch remains. Keep this exact directory unchanged until its identity, ownership marker and contents are reviewed: " + failure.Message]);
        }
        State = BuildWorkspaceState.Removed;
        return outcome = new("Removed", [], []);
    }
    private DirectoryIdentity ReadIdentity()
    {
        if (directory is null || !GetFileInformationByHandle(directory, out var info)
            || (info.Attributes & 0x400) != 0 || (info.Attributes & 0x10) == 0
            || info.Volume == 0 || (info.IndexHigh == 0 && info.IndexLow == 0))
            throw new IOException("The new build child is not a verifiable regular directory.");
        var buffer = new StringBuilder(32768);
        var length = GetFinalPathNameByHandleW(directory, buffer, (uint)buffer.Capacity, 0);
        if (length == 0 || length >= buffer.Capacity) throw new IOException("The build directory final path is unknown.");
        var actual = buffer.ToString(); if (actual.StartsWith(@"\\?\", StringComparison.Ordinal)) actual = actual[4..];
        if (!actual.Equals(Stage, StringComparison.OrdinalIgnoreCase)) throw new IOException("The build directory resolves to another path.");
        return new(info.Volume, info.IndexHigh, info.IndexLow, info.Created.dwHighDateTime, info.Created.dwLowDateTime);
    }
    private sealed record DirectoryIdentity(uint Volume, uint High, uint Low, int CreatedHigh, int CreatedLow);
    [StructLayout(LayoutKind.Sequential)] private struct ByHandleInformation
    {
        public uint Attributes; public FILETIME Created, Accessed, Written;
        public uint Volume, SizeHigh, SizeLow, Links, IndexHigh, IndexLow;
    }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CreateDirectoryW(string path, nint security);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(string path, uint access, uint share, nint security, uint creation, uint flags, nint template);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetFileInformationByHandle(SafeFileHandle file, out ByHandleInformation information);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern uint GetFinalPathNameByHandleW(SafeFileHandle file, StringBuilder path, uint capacity, uint flags);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetFileInformationByHandle(SafeFileHandle file, int informationClass, ref byte information, uint bytes);
}