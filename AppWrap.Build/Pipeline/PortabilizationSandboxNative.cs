using System.ComponentModel;
using System.Buffers.Binary;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using System.Text;
using System.Text.Json;
using System.Collections.Immutable;
using AppWrap.Core;
using AppWrap.Core.Pipeline;
using Microsoft.Win32.SafeHandles;

namespace AppWrap.Build.Pipeline;

/// <summary>Original MIT interop adapter. ABI declarations only are taken from Sandboxie v1.19.1 sbieapi.h.
/// Query path lengths and QueryConf lengths are BYTES. QueryProcess image capacity is WCHARs.
/// common/defines.h sets BOXNAME_COUNT=40; the header's wchar34 comments are obsolete.</summary>
internal sealed class PortabilizationSandboxNative : IDisposable
{
    private nint module;
    private readonly QueryBoxPath boxPath;
    private readonly QueryProcessPath processPath;
    private readonly EnumProcess enumProcess;
    private readonly QueryProcess process;
    private readonly QueryConf configuration;
    private readonly Dictionary<string, FileStream> pinned = new(StringComparer.OrdinalIgnoreCase);
    internal static readonly IReadOnlyDictionary<string, string> KnownHashes = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase)
    {
        // Official v1.19.1 Classic x64 core cohort; rotation requires offline adapter qualification.
        ["SbieIni.exe"] = "4DD9F05FB9F9DE0789678759AD9B77E42A7539B31C8894463B27F287FDD31F29",
        ["SbieSvc.exe"] = "6BA437F8D45E1C0A0C54FEA39942431B4FEAC4B725AAE07DC6E527E3E57EF34D",
        ["Start.exe"] = "1711f06241b00e3c4450897a0d07198bbb564a7b3a5c99bd9f38e98426dac413",
        ["SbieDll.dll"] = "7c0272e146dcd4162b40cd551ccabde45eeb6f0031e8cdbb523c551900039fef",
        ["SbieDrv.sys"] = "4bca736871acfdba6b4ad54a0cce2a99b953a87e43270644e5992d564685cca0",
        // Exact same official Classic x64 package's injected Win32 dependency, not the x64 API module.
        [@"32\SbieDll.dll"] = "A938B81BE83A13C4A239A19E5BAC2CB4137DAC3540BCB132920C5A045E631E9D"
    };
    internal static string[] ToolNames => ["Start.exe", "SbieIni.exe", "SbieDll.dll", "SbieDrv.sys", "SbieSvc.exe", @"32\SbieDll.dll"];
    // Presence/path preflight only. Signature, version, PE and held content identity are
    // independently required below; relative keys preserve both distinct DLL identities.
    internal static IReadOnlyDictionary<string, string> ResolveToolPaths(string directory)
    {
        var paths = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var name in ToolNames)
        {
            var path = Path.Combine(directory, name); InputRules.SafePath(path);
            if (!File.Exists(path) || (File.GetAttributes(path) & (FileAttributes.Directory | FileAttributes.ReparsePoint)) != 0)
                throw new IOException("A required pinned Sandboxie dependency is missing or is not a regular file.");
            paths.Add(name, path);
        }
        return paths;
    }
    internal static void ValidateToolMachine(string relativeName, ushort machine)
    {
        if (!KnownHashes.ContainsKey(relativeName) || machine != (relativeName.Equals(@"32\SbieDll.dll", StringComparison.OrdinalIgnoreCase) ? 0x014c : 0x8664))
            throw new IOException("The pinned Sandboxie dependency has an unsupported role or PE architecture.");
    }
    internal static void InspectInstallation(string directory)
    {
        if (!OperatingSystem.IsWindows() || RuntimeInformation.ProcessArchitecture != Architecture.X64)
            throw new IOException("Owned native capture currently requires Windows x64 AppWrap.");
        if (!Path.IsPathFullyQualified(directory) || directory.StartsWith(@"\\", StringComparison.Ordinal)
            || new DriveInfo(Path.GetPathRoot(directory)!).DriveType != DriveType.Fixed)
            throw new IOException("Sandboxie tools must be installed on a fixed local volume.");
        foreach (var (name, path) in ResolveToolPaths(directory))
        {
            var info = FileVersionInfo.GetVersionInfo(path);
            if (info.FileMajorPart != 5 || info.FileMinorPart != 74 || info.FileBuildPart != 1)
                throw new IOException("The installed Sandboxie core version is not the qualified 5.74.1 adapter. Keep the current installation unchanged and qualify that exact version offline before retrying.");
            using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
            BrandingAssets.VerifyOpenedFile(stream, path);
            if (stream.Length < 256 || stream.Length > 64 * 1024 * 1024) throw new IOException("Unexpected Sandboxie tool size.");
            using var reader = new BinaryReader(stream, Encoding.UTF8, leaveOpen: true);
            if (reader.ReadUInt16() != 0x5a4d) throw new IOException("Invalid installed tool image.");
            stream.Position = 0x3c; var offset = reader.ReadInt32();
            if (offset < 64 || offset > stream.Length - 24) throw new IOException("Invalid installed tool PE boundary.");
            stream.Position = offset;
            if (reader.ReadUInt32() != 0x4550) throw new IOException("Invalid installed tool PE signature.");
            ValidateToolMachine(name, reader.ReadUInt16());
            stream.Position = 0;
            var hash = Convert.ToHexString(SHA256.HashData(stream));
            if (!KnownHashes.TryGetValue(name, out var expected) || !hash.Equals(expected, StringComparison.OrdinalIgnoreCase))
                throw new IOException("Installed Sandboxie identity changed; adapter qualification is required.");
        }
    }
    internal PortabilizationSandboxNative(string directory)
    {
        InspectInstallation(directory);
        try
        {
            foreach (var name in ToolNames)
            {
                var path = Path.Combine(directory, name);
                var handle = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
                pinned.Add(name, handle); BrandingAssets.VerifyOpenedFile(handle, path);
                if (!KnownHashes.TryGetValue(name, out var hash) || !Convert.ToHexString(SHA256.HashData(handle)).Equals(hash, StringComparison.OrdinalIgnoreCase))
                    throw new IOException("The pinned installed Sandboxie file changed before native use.");
                handle.Position = 0;
                var version = FileVersionInfo.GetVersionInfo(path);
                if (version.FileMajorPart != 5 || version.FileMinorPart != 74 || version.FileBuildPart != 1) throw new IOException("Pinned Sandboxie tool version changed before use.");
                VerifyVendorSignature(path);
            }
            // LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32: never ambient PATH/current directory.
            module = LoadLibraryExW(Path.Combine(directory, "SbieDll.dll"), 0, 0x100 | 0x800);
            if (module == 0) throw new Win32Exception(Marshal.GetLastPInvokeError(), "Could not load the identity checked Sandboxie API.");
            boxPath = Export<QueryBoxPath>("SbieApi_QueryBoxPath");
            processPath = Export<QueryProcessPath>("SbieApi_QueryProcessPath");
            enumProcess = Export<EnumProcess>("SbieApi_EnumProcessEx");
            process = Export<QueryProcess>("SbieApi_QueryProcessEx2");
            configuration = Export<QueryConf>("SbieApi_QueryConf");
        }
        catch (Exception error)
        {
            try { Dispose(); }
            catch (Exception cleanupError) { error.Data["AppWrap.NativeReaderCleanup"] = cleanupError.GetType().Name; }
            throw;
        }
    }
    private T Export<T>(string name) where T : Delegate
    {
        var pointer = GetProcAddress(module, name);
        if (pointer == 0) throw new IOException("The installed Sandboxie API is missing a required export.");
        return Marshal.GetDelegateForFunctionPointer<T>(pointer);
    }
    internal SandboxCaptureRoots Roots(string name) => ReadRoots((nint f, nint k, nint i, ref uint fl, ref uint kl, ref uint il) => boxPath(name, f, k, i, ref fl, ref kl, ref il));
    private delegate int RootsCall(nint f, nint k, nint i, ref uint fl, ref uint kl, ref uint il);
    private static SandboxCaptureRoots ReadRoots(RootsCall query)
    {
        uint fl = 0, kl = 0, il = 0;
        int status = query(0, 0, 0, ref fl, ref kl, ref il);
        if (status != 0 && status != unchecked((int)0xc0000023) && status != unchecked((int)0x80000005)) Fail(status);
        ValidateLength(fl); ValidateLength(kl); ValidateLength(il);
        nint f = 0, k = 0, i = 0;
        try
        {
            uint fc = fl + 2, kc = kl + 2, ic = il + 2;
            f = Marshal.AllocHGlobal((int)fc); k = Marshal.AllocHGlobal((int)kc); i = Marshal.AllocHGlobal((int)ic);
            Marshal.Copy(new byte[fc], 0, f, (int)fc); Marshal.Copy(new byte[kc], 0, k, (int)kc); Marshal.Copy(new byte[ic], 0, i, (int)ic);
            fl = fc; kl = kc; il = ic;
            status = query(f, k, i, ref fl, ref kl, ref il); if (status != 0) Fail(status);
            if (fl > fc || kl > kc || il > ic) throw new IOException("Sandboxie returned invalid path lengths.");
            var roots = new SandboxCaptureRoots(ReadPath(f, fl), ReadPath(k, kl), ReadPath(i, il));
            if (roots.FileRoot.Length == 0 || roots.KeyRoot.Length == 0 || roots.IpcRoot.Length == 0) throw new IOException("Sandboxie returned empty owned roots.");
            return roots;
        }
        finally { if (f != 0) Marshal.FreeHGlobal(f); if (k != 0) Marshal.FreeHGlobal(k); if (i != 0) Marshal.FreeHGlobal(i); }
    }
    private static void ValidateLength(uint bytes)
    { if (bytes < 2 || bytes > 65530 || bytes % 2 != 0) throw new IOException("Invalid native path byte length."); }
    private static string ReadPath(nint pointer, uint bytes)
    {
        ValidateLength(bytes);
        var value = Marshal.PtrToStringUni(pointer, checked((int)bytes / 2)) ?? "";
        var terminator = value.IndexOf('\0');
        if (terminator < 0) throw new IOException("Unterminated native root path.");
        return value[..terminator];
    }
    internal IReadOnlyList<(uint Pid, ulong Created)> Members(string name, SandboxCaptureRoots roots, ulong earliestCreation)
    {
        var pids = QueryMemberIds((uint[] buffer, ref uint count) => enumProcess(name, true, uint.MaxValue, buffer, ref count));
        var result = new List<(uint, ulong)>();
        foreach (var pid in pids)
        {
            var box = new StringBuilder(40); var image = new StringBuilder(1024); var sid = new StringBuilder(96);
            var status = process((nint)pid, 1024, box, image, sid, out _, out var created);
            if (status != 0) Fail(status);
            if (!box.ToString().Equals(name, StringComparison.Ordinal) || created < earliestCreation || created == 0)
                throw new IOException("Boxed process identity or creation time mismatch.");
            var memberRoots = ReadRoots((nint f, nint k, nint i, ref uint fl, ref uint kl, ref uint il) => processPath((nint)pid, f, k, i, ref fl, ref kl, ref il));
            if (!SameRoots(memberRoots, roots)) throw new IOException("Boxed process roots differ from the owned lease.");
            result.Add((pid, created));
        }
        return result;
    }
    private delegate int EnumerateOwnedPids(uint[] buffer, ref uint count);
    private static uint[] QueryMemberIds(EnumerateOwnedPids query)
    {
        var buffer = new uint[512]; uint count = (uint)buffer.Length;
        // Explicit-count EnumProcessEx takes INPUT CAPACITY and writes a flat PID
        // array from index0. Only its null-count legacy route has a count header.
        int status = query(buffer, ref count);
        if (status != 0) Fail(status);
        // The driver truncates to capacity without reporting the unseen remainder.
        // A full buffer is therefore incomplete even if exactly512 members exist.
        if (count >= buffer.Length) throw new IOException("Native process membership reached or exceeded its finite capacity.");
        var pids = buffer[..checked((int)count)];
        if (pids.Any(pid => pid == 0) || pids.Distinct().Count() != pids.Length) throw new IOException("Invalid native process membership.");
        return pids;
    }
    internal static bool SameRoots(SandboxCaptureRoots left, SandboxCaptureRoots right) =>
        left.FileRoot.Equals(right.FileRoot, StringComparison.OrdinalIgnoreCase) && left.KeyRoot.Equals(right.KeyRoot, StringComparison.OrdinalIgnoreCase) && left.IpcRoot.Equals(right.IpcRoot, StringComparison.OrdinalIgnoreCase);
    internal IReadOnlyList<string> Effective(string box, string key)
    {
        var values = new List<string>();
        for (uint index = 0; index < 1024; index++)
        {
            var output = new StringBuilder(4096);
            int status = configuration(box, key, index, output, 8192);
            // Conf_Api_Query v1.19.1 returns STATUS_RESOURCE_NAME_NOT_FOUND at the end.
            if (status == unchecked((int)0xc000008b)) return values;
            if (status != 0) Fail(status);
            if (output.Length >= 4095) throw new IOException("Effective sandbox configuration is too large.");
            values.Add(output.ToString());
        }
        throw new IOException("Effective sandbox configuration exceeds its finite limit.");
    }
    internal static string DosPath(string path)
    {
        if (path.StartsWith(@"\??\", StringComparison.Ordinal)) return Path.GetFullPath(path[4..]);
        foreach (var drive in DriveInfo.GetDrives())
        {
            var name = drive.Name[..2]; var buffer = new StringBuilder(32768);
            if (QueryDosDeviceW(name, buffer, (uint)buffer.Capacity) == 0) continue;
            var target = buffer.ToString();
            if (path.StartsWith(target + "\\", StringComparison.OrdinalIgnoreCase)) return Path.GetFullPath(name + path[target.Length..]);
        }
        throw new IOException("The queried sandbox file root has no supported local drive mapping.");
    }
    private static void Fail(int status) => throw new IOException("Sandboxie native operation failed (NTSTATUS " + unchecked((uint)status).ToString("X8") + ").");
    private sealed class InventoryDirectoryOpenException(int error, string? relative) : Win32Exception(error, "The owned inventory directory could not be pinned.")
    {
        // ToString is retained by private failure evidence; Message remains the public, path-free refusal.
        public override string ToString()
        {
            string text = relative ?? "(not supplied)";
            if (Path.IsPathRooted(text) || text.Contains(':') || text.Replace('\\', '/').Split('/').Contains("..")) text = "(unavailable)";
            int retained = Math.Min(512, text.Length);
            if (retained > 0 && retained < text.Length && char.IsHighSurrogate(text[retained - 1]) && char.IsLowSurrogate(text[retained])) retained--;
            return base.ToString() + Environment.NewLine + "Private owned inventory context: relative=" + JsonSerializer.Serialize(text[..retained])
                + "; originalUnits=" + (relative?.Length ?? 0) + "; retainedUnits=" + retained + "; Win32=" + NativeErrorCode;
        }
    }
    internal static string InventoryKernelDirectoryPath(string path)
    {
        // Only the native open receives an extended path. Ownership and handle identity keep DOS paths.
        if (string.IsNullOrEmpty(path) || path.Length < 3 || path.Length > 32762
            || !char.IsAsciiLetter(path[0]) || path[1] != ':' || path[2] != '\\' || path.Any(char.IsControl))
            throw new IOException("Owned inventory requires a bounded absolute local-drive directory path.");
        if (path.Length > 3 && path.EndsWith("\\\\", StringComparison.Ordinal))
            throw new IOException("Owned inventory directory path contains an empty component.");
        string normal = path.Length > 3 && path.EndsWith('\\') ? path[..^1] : path;
        if (normal.Length != 3)
            foreach (string part in normal[3..].Split('\\'))
            {
                if (part is "." or "..") throw new IOException("Owned inventory directory traversal is refused.");
                ValidateInventoryLeaf(part);
            }
        for (int index = 0; index < normal.Length; index++)
            if (char.IsSurrogate(normal[index]))
            {
                if (!char.IsHighSurrogate(normal[index]) || index + 1 == normal.Length || !char.IsLowSurrogate(normal[++index]))
                    throw new IOException("Owned inventory directory path contains invalid UTF-16.");
            }
        if (!Path.GetFullPath(normal).Equals(normal, StringComparison.OrdinalIgnoreCase))
            throw new IOException("Owned inventory directory path is not canonical.");
        return @"\\?\" + normal;
    }
    private static string NormalInventoryHandlePath(string actual) => actual.Length >= 7
        && actual.StartsWith(@"\\?\", StringComparison.Ordinal) && char.IsAsciiLetter(actual[4]) && actual[5] == ':' && actual[6] == '\\'
        ? actual[4..] : actual;
    internal static SafeFileHandle PinDirectory(string path, bool exclusive, string? privateRelativePath = null)
    {
        // Attribute-only opens are exempt from sharing checks; LIST_DIRECTORY makes no-delete sharing effective.
        // https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew
        var handle = CreateFileW(InventoryKernelDirectoryPath(path), 0x81, exclusive ? 1U : 3U, 0, 3, 0x02000000 | 0x00200000, 0);
        if (handle.IsInvalid) { int error = Marshal.GetLastPInvokeError(); handle.Dispose(); throw new InventoryDirectoryOpenException(error, privateRelativePath); }
        if (!GetFileInformationByHandleEx(handle, 9, out var tag, (uint)Marshal.SizeOf<FileAttributeTag>()) || (tag.Attributes & 0x400) != 0 || (tag.Attributes & 0x10) == 0)
        { handle.Dispose(); throw new IOException("Linked or non-directory owned inventory entries are refused."); }
        var final = new StringBuilder(32768);
        var count = GetFinalPathNameByHandleW(handle, final, (uint)final.Capacity, 0);
        var actual = NormalInventoryHandlePath(final.ToString());
        if (count == 0 || count >= final.Capacity || count != final.Length || !actual.TrimEnd('\\').Equals(Path.GetFullPath(path).TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))
        { handle.Dispose(); throw new IOException("The owned directory resolved through a link or alias."); }
        return handle;
    }
    // Active budget sampling uses metadata from this very handle, never a pathname reopen.
    // FILE_FULL_DIR_INFO: https://learn.microsoft.com/windows/win32/api/winbase/ns-winbase-file_full_dir_info
    internal sealed record InventoryEntry(string Name, FileAttributes Attributes, long Length);
    internal delegate bool DirectoryInventoryQuery(SafeFileHandle handle, int informationClass, nint buffer, uint bytes, out int error);
    private const int InventoryBufferBytes = 65536;
    internal static SafeFileHandle PinActiveDirectory(string path, string root, string relative)
    {
        if (!InputRules.IsWithin(path, root) || Path.GetFullPath(path).TrimEnd('\\').Equals(Path.GetFullPath(root).TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))
            throw new IOException("Active inventory requires a proper owned descendant.");
        var handle = CreateFileW(InventoryKernelDirectoryPath(path), 0x81, 7, 0, 3, 0x02000000 | 0x00200000, 0);
        if (handle.IsInvalid) { int error = Marshal.GetLastPInvokeError(); handle.Dispose(); throw new InventoryDirectoryOpenException(error, relative); }
        try { VerifyInventoryDirectory(handle, path, root); return handle; }
        catch { handle.Dispose(); throw; }
    }
    private static void VerifyInventoryDirectory(SafeFileHandle handle, string expectedPath, string root)
    {
        bool IsOwned(string path) => InputRules.IsWithin(path, root)
            || Path.GetFullPath(path).TrimEnd('\\').Equals(Path.GetFullPath(root).TrimEnd('\\'), StringComparison.OrdinalIgnoreCase);
        if (handle.IsInvalid || handle.IsClosed || !IsOwned(expectedPath))
            throw new IOException("Active inventory directory identity is unavailable.");
        if (!GetFileInformationByHandleEx(handle, 9, out var tag, (uint)Marshal.SizeOf<FileAttributeTag>()))
        { int error = Marshal.GetLastPInvokeError(); throw new InventoryDirectoryOpenException(error, Path.GetRelativePath(root, expectedPath)); }
        if ((tag.Attributes & 0x400) != 0 || (tag.Attributes & 0x10) == 0)
            throw new IOException("Linked or non-directory active inventory entries are refused.");
        var final = new StringBuilder(32768);
        uint count = GetFinalPathNameByHandleW(handle, final, (uint)final.Capacity, 0);
        if (count == 0) { int error = Marshal.GetLastPInvokeError(); throw new InventoryDirectoryOpenException(error, Path.GetRelativePath(root, expectedPath)); }
        string actual = final.ToString();
        if (count >= final.Capacity || count != actual.Length) throw new IOException("Invalid held directory path length.");
        actual = NormalInventoryHandlePath(actual);
        if (!actual.TrimEnd('\\').Equals(Path.GetFullPath(expectedPath).TrimEnd('\\'), StringComparison.OrdinalIgnoreCase) || !IsOwned(actual))
            throw new IOException("The held active inventory directory changed its owned identity.");
    }
    internal static IReadOnlyList<InventoryEntry> DecodeDirectoryInventory(ReadOnlySpan<byte> buffer, CancellationToken token = default)
    {
        token.ThrowIfCancellationRequested();
        if (buffer.Length < 68 || buffer.Length > InventoryBufferBytes) throw new IOException("Invalid active inventory metadata buffer size.");
        var entries = new List<InventoryEntry>();
        int offset = 0;
        while (true)
        {
            token.ThrowIfCancellationRequested();
            if (offset > buffer.Length - 68) throw new IOException("Truncated active inventory metadata header.");
            var record = buffer[offset..];
            uint next = BinaryPrimitives.ReadUInt32LittleEndian(record);
            uint nameBytes = BinaryPrimitives.ReadUInt32LittleEndian(record[60..]);
            if (nameBytes == 0 || (nameBytes & 1) != 0 || nameBytes > record.Length - 68)
                throw new IOException("Invalid active inventory filename byte length.");
            int extent = record.Length;
            if (next != 0)
            {
                if ((next & 7) != 0 || next > record.Length - 68 || next < 68L + nameBytes)
                    throw new IOException("Invalid active inventory metadata record chain.");
                extent = checked((int)next);
            }
            if (nameBytes > extent - 68) throw new IOException("Active inventory filename exceeds its record.");
            string name;
            try { name = new UnicodeEncoding(false, false, true).GetString(record.Slice(68, checked((int)nameBytes))); }
            catch (DecoderFallbackException error) { throw new IOException("Invalid active inventory filename UTF-16.", error); }
            ValidateInventoryLeaf(name);
            var attributes = (FileAttributes)BinaryPrimitives.ReadUInt32LittleEndian(record[56..]);
            long length = BinaryPrimitives.ReadInt64LittleEndian(record[40..]);
            if ((attributes & FileAttributes.ReparsePoint) != 0 || ((attributes & FileAttributes.Directory) == 0 && length < 0))
                throw new IOException("Linked or invalid-length active inventory metadata is refused.");
            entries.Add(new(name, attributes, length));
            if (next == 0) return entries;
            offset = checked(offset + (int)next);
        }
    }
    private static void ValidateInventoryLeaf(string name)
    {
        // Pure record validation: SafePath walks the filesystem and is not metadata authority here.
        if (name is "." or "..") return;
        if (name.Length == 0 || name.Length > 255 || name.EndsWith('.') || name.EndsWith(' ')
            || name.Any(character => character < 32 || "\\/:*?\"<>|".Contains(character)))
            throw new IOException("An active inventory filename is not a canonical Windows leaf.");
        string device = name.Split('.')[0];
        if (device.Equals("CON", StringComparison.OrdinalIgnoreCase) || device.Equals("PRN", StringComparison.OrdinalIgnoreCase)
            || device.Equals("AUX", StringComparison.OrdinalIgnoreCase) || device.Equals("NUL", StringComparison.OrdinalIgnoreCase)
            || device.Equals("CONIN$", StringComparison.OrdinalIgnoreCase) || device.Equals("CONOUT$", StringComparison.OrdinalIgnoreCase)
            || (device.Length == 4 && (device.StartsWith("COM", StringComparison.OrdinalIgnoreCase) || device.StartsWith("LPT", StringComparison.OrdinalIgnoreCase))
                && (device[3] is >= '0' and <= '9' or '¹' or '²' or '³')))
            throw new IOException("A device alias cannot be an active inventory filename.");
    }
    internal static IEnumerable<InventoryEntry> ReadDirectoryInventory(SafeFileHandle handle, string expectedPath, string root,
        CancellationToken token, Action chargeQuery, Action? beforeQuery = null, DirectoryInventoryQuery? query = null)
    {
        token.ThrowIfCancellationRequested();
        var buffer = new byte[InventoryBufferBytes];
        nint allocation = Marshal.AllocHGlobal(InventoryBufferBytes);
        try
        {
            if ((allocation & 7) != 0) throw new IOException("Unaligned active inventory buffer.");
            bool first = true;
            while (true)
            {
                token.ThrowIfCancellationRequested(); chargeQuery();
                beforeQuery?.Invoke(); token.ThrowIfCancellationRequested();
                VerifyInventoryDirectory(handle, expectedPath, root);
                Array.Clear(buffer); Marshal.Copy(buffer, 0, allocation, buffer.Length);
                int error;
                bool success;
                if (query != null) success = query(handle, first ? 15 : 14, allocation, (uint)buffer.Length, out error);
                else { success = GetDirectoryInformationByHandleEx(handle, first ? 15 : 14, allocation, (uint)buffer.Length); error = success ? 0 : Marshal.GetLastPInvokeError(); }
                // Failed buffers are never decoded; only ERROR_NO_MORE_FILES is completion.
                if (!success)
                {
                    if (error != 18) throw new InventoryDirectoryOpenException(error, Path.GetRelativePath(root, expectedPath));
                    VerifyInventoryDirectory(handle, expectedPath, root); yield break;
                }
                VerifyInventoryDirectory(handle, expectedPath, root);
                Marshal.Copy(allocation, buffer, 0, buffer.Length);
                var entries = DecodeDirectoryInventory(buffer, token);
                first = false;
                foreach (var entry in entries)
                {
                    token.ThrowIfCancellationRequested();
                    VerifyInventoryDirectory(handle, expectedPath, root);
                    yield return entry;
                }
            }
        }
        finally { Marshal.FreeHGlobal(allocation); }
    }
    internal static void VerifySingleLinkFile(FileStream file)
    {
        if (!GetFileInformationByHandle(file.SafeFileHandle, out var info) || info.Links != 1)
            throw new IOException("File capture requires a regular file with one link inside the owned root.");
    }
    internal IReadOnlyList<string> RequestNormalClose(string box, SandboxCaptureRoots roots, ulong earliestCreation)
    {
        var members = Members(box, roots, earliestCreation).ToDictionary(item => item.Pid, item => item.Created);
        var applications = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        int windows = 0;
        Exception? callbackError = null;
        WindowCallback callback = (window, parameter) =>
        {
            try
            {
            if (++windows > 16384) return false;
            _ = GetWindowThreadProcessId(window, out var pid);
            if (!members.TryGetValue(pid, out var creation)) return true;
            // Recheck the native box, creation identity and all three roots at the action boundary.
            var stillOwned = Members(box, roots, earliestCreation).Any(item => item.Pid == pid && item.Created == creation);
            if (!stillOwned) return true;
            _ = GetWindowThreadProcessId(window, out var currentPid);
            if (currentPid != pid) return true;
            var image = OwnedImage(pid, creation);
            if (image != null) applications.Add(image);
            _ = PostMessageW(window, 0x0010, 0, 0); // WM_CLOSE: ordinary application close, no GUI clicks or focus changes.
            return true;
            }
            catch (Exception error) { callbackError = error; return false; }
        };
        var enumerated = EnumWindows(callback, 0);
        if (callbackError != null) throw new IOException("Owned normal-close identity verification failed.", callbackError);
        if (!enumerated && windows <= 16384) throw new Win32Exception(Marshal.GetLastPInvokeError(), "Owned normal-close window enumeration failed.");
        if (windows > 16384) throw new IOException("Owned normal-close window enumeration exceeded its bound.");
        GC.KeepAlive(callback);
        return applications.ToArray();
    }
    private static string? OwnedImage(uint pid, ulong creation)
    {
        using var handle = OpenProcess(0x1000, false, pid);
        if (handle.IsInvalid || !GetProcessTimes(handle, out var actual, out _, out _, out _) || unchecked((ulong)actual) != creation) return null;
        var image = new StringBuilder(32768); uint length = (uint)image.Capacity;
        if (!QueryFullProcessImageNameW(handle, 0, image, ref length) || length == 0 || length >= image.Capacity) return null;
        var path = image.ToString();
        return Path.IsPathFullyQualified(path) && !path.Any(char.IsControl) ? path : null;
    }
    internal static string? ObserveOwnedImage(uint pid, ulong creation) => OwnedImage(pid, creation);
    public void Dispose()
    {
        var ownedModule = Interlocked.Exchange(ref module, 0);
        // Idempotent endpoint: dispose every pinned read-only stream even if one reports failure.
        Exception? failure = null;
        if (ownedModule != 0 && !FreeLibrary(ownedModule)) failure = new IOException("The owned native module reference could not be released.");
        foreach (var file in pinned.Values)
            try { file.Dispose(); } catch (Exception error) { failure ??= error; }
        pinned.Clear();
        if (failure != null) throw new IOException("Owned native reader handles could not all be closed.", failure);
    }
    private static void VerifyVendorSignature(string path)
    {
        using var fileInfo = new NativeAllocation(new TrustFile { Size = (uint)Marshal.SizeOf<TrustFile>(), Path = path });
        var trust = new TrustData { Size = (uint)Marshal.SizeOf<TrustData>(), UIChoice = 2, UnionChoice = 1, File = fileInfo.Pointer,
            StateAction = 1, ProviderFlags = 0x1000 | 0x10, RevocationChecks = 0 };
        var action = new Guid("00AAC56B-CD44-11d0-8CC2-00C04FC295EE");
        try
        {
            if (WinVerifyTrust((nint)(-1), ref action, ref trust) != 0) throw new IOException("Sandboxie vendor signature could not be verified using offline cached trust.");
            // Preserve the existing offline signed-PE publisher extraction; certificate-file loaders do not replace this PE factory.
#pragma warning disable SYSLIB0057
            using var certificate = X509Certificate.CreateFromSignedFile(path);
#pragma warning restore SYSLIB0057
            if (!IsExpectedPublisher(Path.GetFileName(path), certificate.Subject, certificate.Issuer,
                Convert.ToHexString(certificate.GetCertHash(HashAlgorithmName.SHA256))))
                throw new IOException("The Sandboxie signing identity does not match this exact supported tool role. No payload was started; qualify the installed version offline before retrying.");
        }
        finally { trust.StateAction = 2; _ = WinVerifyTrust((nint)(-1), ref action, ref trust); }
    }
    // WinVerifyTrust still establishes offline cryptographic trust first. These exact signer identities
    // belong to the independently hashed official 5.74.1 cohort, not arbitrary executables from either CA.
    internal static bool IsExpectedPublisher(string fileName, string subject, string issuer, string certificateSha256)
    {
        if (fileName.IndexOfAny(['\\', '/']) >= 0 || !KnownHashes.ContainsKey(fileName)) return false;
        var driver = fileName.Equals("SbieDrv.sys", StringComparison.OrdinalIgnoreCase);
        var expectedSubject = driver ? @"CN=Microsoft Windows Hardware Compatibility Publisher, O=Microsoft Corporation, L=Redmond, S=Washington, C=US" : @"CN=NOVASYNC LABS PTE. LTD., O=NOVASYNC LABS PTE. LTD., STREET=""10 Selegie Road, #01-45, Selegie House"", L=SINGAPORE, S=SINGAPORE, C=SG, OID.1.3.6.1.4.1.311.60.2.1.3=SG, SERIALNUMBER=202406244E, OID.2.5.4.15=Private Organization";
        var expectedIssuer = driver ? @"CN=Microsoft Windows Third Party Component CA 2014, O=Microsoft Corporation, L=Redmond, S=Washington, C=US" : @"CN=GlobalSign GCC R45 EV CodeSigning CA 2020, O=GlobalSign nv-sa, C=BE";
        var expectedCertificate = driver ? "735521239659D359CC4AAEF67A4432D36CA585B4DB26E93593905A77F5B3EFA4" : "03AF7D9987F6737C9FF309A69BF2B3B1BB55B7752322A23546CA49F55D7DE78A";
        return subject.Equals(expectedSubject, StringComparison.Ordinal)
            && issuer.Equals(expectedIssuer, StringComparison.Ordinal)
            && certificateSha256.Equals(expectedCertificate, StringComparison.OrdinalIgnoreCase);
    }
    private sealed class NativeAllocation : IDisposable
    {
        internal nint Pointer { get; }
        internal NativeAllocation(TrustFile value) { Pointer = Marshal.AllocHGlobal(Marshal.SizeOf<TrustFile>()); Marshal.StructureToPtr(value, Pointer, false); }
        public void Dispose() { Marshal.DestroyStructure<TrustFile>(Pointer); Marshal.FreeHGlobal(Pointer); }
    }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] private struct TrustFile { public uint Size; [MarshalAs(UnmanagedType.LPWStr)] public string Path; public nint Handle, Subject; }
    [StructLayout(LayoutKind.Sequential)] private struct TrustData { public uint Size; public nint Policy, Sip; public uint UIChoice, RevocationChecks, UnionChoice; public nint File; public uint StateAction; public nint State, Url; public uint ProviderFlags, UIContext; public nint SignatureSettings; }
    [UnmanagedFunctionPointer(CallingConvention.Cdecl, CharSet = CharSet.Unicode)] private delegate int QueryBoxPath(string name, nint file, nint key, nint ipc, ref uint fileBytes, ref uint keyBytes, ref uint ipcBytes);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int QueryProcessPath(nint pid, nint file, nint key, nint ipc, ref uint fileBytes, ref uint keyBytes, ref uint ipcBytes);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl, CharSet = CharSet.Unicode)] private delegate int QueryProcess(nint pid, uint imageCharacters, StringBuilder box, StringBuilder image, StringBuilder sid, out uint session, out ulong created);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl, CharSet = CharSet.Unicode)] private delegate int EnumProcess(string name, [MarshalAs(UnmanagedType.U1)] bool allSessions, uint session, [Out] uint[] pids, ref uint count);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl, CharSet = CharSet.Unicode)] private delegate int QueryConf(string section, string setting, uint index, StringBuilder output, uint bytes);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern nint LoadLibraryExW(string file, nint reserved, uint flags);
    [DllImport("kernel32.dll", CharSet = CharSet.Ansi, ExactSpelling = true)] private static extern nint GetProcAddress(nint handle, string name);
    [DllImport("kernel32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool FreeLibrary(nint handle);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern uint QueryDosDeviceW(string device, StringBuilder target, uint size);
    [DllImport("wintrust.dll", ExactSpelling = true)] private static extern int WinVerifyTrust(nint window, ref Guid action, ref TrustData trust);
    [StructLayout(LayoutKind.Sequential)] private struct FileAttributeTag { public uint Attributes, Tag; }
    [StructLayout(LayoutKind.Sequential)] private struct ByHandleInformation { public uint Attributes; public System.Runtime.InteropServices.ComTypes.FILETIME Created, Accessed, Written; public uint Volume, SizeHigh, SizeLow, Links, IndexHigh, IndexLow; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern SafeFileHandle CreateFileW(string path, uint access, uint share, nint security, uint disposition, uint flags, nint template);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool GetFileInformationByHandleEx(SafeFileHandle file, int informationClass, out FileAttributeTag info, uint bytes);
    [DllImport("kernel32.dll", EntryPoint = "GetFileInformationByHandleEx", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)] private static extern bool GetDirectoryInformationByHandleEx(SafeFileHandle file, int informationClass, nint buffer, uint bytes);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool GetFileInformationByHandle(SafeFileHandle file, out ByHandleInformation info);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern uint GetFinalPathNameByHandleW(SafeFileHandle file, StringBuilder path, uint characters, uint flags);
    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    [return: MarshalAs(UnmanagedType.Bool)] private delegate bool WindowCallback(nint window, nint parameter);
    [DllImport("user32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool EnumWindows(WindowCallback callback, nint parameter);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(nint window, out uint pid);
    [DllImport("user32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool PostMessageW(nint window, uint message, nint wparam, nint lparam);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern SafeProcessHandle OpenProcess(uint access, [MarshalAs(UnmanagedType.Bool)] bool inherit, uint pid);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool GetProcessTimes(SafeProcessHandle process, out long created, out long exited, out long kernel, out long user);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool QueryFullProcessImageNameW(SafeProcessHandle process, uint flags, StringBuilder image, ref uint characters);
}

// Per-checkpoint private evidence only. It never changes registry acceptance or ownership.
internal sealed class RegistryCaptureDiagnostics
{
    private readonly List<SandboxCapturePrivateDiagnostic> records = [];
    private int originalCount;
    private static string? Clip(string? value, int maximum)
    {
        if (value == null || value.Length <= maximum) return value;
        int length = maximum;
        if (length > 0 && char.IsHighSurrogate(value[length - 1]) && char.IsLowSurrogate(value[length])) length--;
        return value[..length];
    }
    internal void Add(string code, string operation, string ownedRoot, string relativeKey, Exception? error = null,
        string? valueName = null, uint? registryType = null, long? checkedDataLength = null)
    {
        originalCount++;
        var lengths = new Dictionary<string, int>(StringComparer.Ordinal);
        bool truncated = false;
        string? Bound(string field, string? value, int maximum)
        {
            if (value != null) lengths.Add(field, value.Length);
            var text = Clip(value, maximum); truncated |= text?.Length != value?.Length; return text;
        }
        var record = new SandboxCapturePrivateDiagnostic(Bound("Area", "Registry", 128)!, Bound("Code", code, 128)!, Bound("Operation", operation, 128)!,
            Bound("OwnedNativeRoot", ownedRoot, 2048)!, Bound("RelativeOwnedKeyContext", relativeKey, 2048)!,
            Bound("ExceptionType", error?.GetType().FullName, 512), Bound("Message", error?.Message, 4096), error?.HResult,
            error is Win32Exception native ? native.NativeErrorCode : null, Bound("StackTrace", error?.StackTrace, 8192))
        {
            RegistryValueName = Bound("RegistryValueName", valueName, 1024), RegistryType = registryType, CheckedDataLength = checkedDataLength
        };
        record = record with { OriginalStringUnits = lengths.ToImmutableDictionary(), Truncated = truncated };
        // At most32 records x7800 bytes plus array/count metadata stays below256KiB,
        // including worst-case JSON escaping. Primary type/code/op/HResult are retained.
        while (JsonSerializer.SerializeToUtf8Bytes(record).Length > 7800)
        {
            int[] sizes = [record.Message?.Length ?? 0, record.StackTrace?.Length ?? 0, record.OwnedNativeRoot.Length,
                record.RelativeOwnedKeyContext.Length, record.RegistryValueName?.Length ?? 0];
            int largest = Array.IndexOf(sizes, sizes.Max());
            record = largest switch
            {
                0 => record with { Message = Clip(record.Message, sizes[0] / 2), Truncated = true },
                1 => record with { StackTrace = Clip(record.StackTrace, sizes[1] / 2), Truncated = true },
                2 => record with { OwnedNativeRoot = Clip(record.OwnedNativeRoot, sizes[2] / 2)!, Truncated = true },
                3 => record with { RelativeOwnedKeyContext = Clip(record.RelativeOwnedKeyContext, sizes[3] / 2)!, Truncated = true },
                _ => record with { RegistryValueName = Clip(record.RegistryValueName, sizes[4] / 2), Truncated = true }
            };
        }
        if (records.Count < 32) records.Add(record);
        else if (record.ExceptionType != null)
        {
            int replace = records.FindLastIndex(item => item.ExceptionType == null);
            if (replace >= 0) records[replace] = record;
        }
    }
    internal ImmutableArray<SandboxCapturePrivateDiagnostic> Snapshot()
    {
        if (records.Count == 0) return [];
        return records.Select((record, index) => index == 0 ? record with { OriginalDiagnosticCount = originalCount,
            CapturedDiagnosticCount = records.Count, DiagnosticsTruncated = originalCount > records.Count } : record).ToImmutableArray();
    }
}

/// <summary>Private owned-hive reader. Opens every child relative with REG_OPTION_OPEN_LINK;
/// never mounts under HKLM/HKU and never follows a REG_LINK into a host key.</summary>
internal static class SandboxRegistryCapture
{
    private const uint Read = 0x20019, OpenLink = 8;
    private const int NoMoreItems = 259, MoreData = 234;
    private const int ValueLimit = 1024 * 1024, AggregateLimit = 32 * 1024 * 1024;
    private static bool IsKnownClassesAlias(string relative, string issuedNativeRoot, uint registryType, byte[] linkBytes,
        uint childCount, uint valueCount)
    {
        const string prefix = @"\Registry\User\AppWrap_AW_";
        if (!relative.Equals(@"user\current\software\classes", StringComparison.OrdinalIgnoreCase)
            || !issuedNativeRoot.StartsWith(prefix, StringComparison.OrdinalIgnoreCase) || issuedNativeRoot.Length != prefix.Length + 29
            || issuedNativeRoot[prefix.Length..].Any(character => !char.IsAsciiHexDigit(character))
            || registryType != 6 || childCount != 0 || valueCount != 1 || linkBytes.Length is < 2 or > 8192 || linkBytes.Length % 2 != 0) return false;
        var expected = issuedNativeRoot + @"\user\current_classes";
        if (linkBytes.Length != Encoding.Unicode.GetByteCount(expected)) return false;
        try { return new UnicodeEncoding(false, false, true).GetString(linkBytes).Equals(expected, StringComparison.OrdinalIgnoreCase); }
        catch (DecoderFallbackException) { return false; }
    }
    private static void ChargeAliasMetadata(uint bytes, AppWrap.Core.Audit.PortabilizationLimits limits, ref int valueCount, ref long totalBytes)
    {
        if (bytes is < 2 or > 8192 || bytes % 2 != 0 || valueCount < 0 || valueCount >= limits.MaxRegistryValues
            || totalBytes < 0 || totalBytes > AggregateLimit || bytes > AggregateLimit - totalBytes)
            throw new IOException("Owned registry alias metadata exceeded its checked budget.");
        valueCount++; totalBytes += bytes;
    }
    private static IReadOnlyList<SandboxCapturedRegistryValue> DeduplicateRegistryValues(IReadOnlyList<SandboxCapturedRegistryValue> values)
    {
        var unique = new Dictionary<string, SandboxCapturedRegistryValue>(StringComparer.OrdinalIgnoreCase);
        static bool SameData(object? left, object? right) => (left, right) switch
        {
            (null, null) => true,
            (byte[] a, byte[] b) => a.AsSpan().SequenceEqual(b),
            (string[] a, string[] b) => a.SequenceEqual(b, StringComparer.Ordinal),
            (string a, string b) => a.Equals(b, StringComparison.Ordinal),
            (uint a, uint b) => a == b,
            (ulong a, ulong b) => a == b,
            _ => false
        };
        foreach (var value in values)
        {
            if (value.Data is not (null or byte[] or string[] or string or uint or ulong))
                throw new IOException("Owned registry data has an unsupported native representation.");
            var key = value.LogicalKeyPath + "\0" + value.Name + "\0" + value.View;
            if (unique.TryGetValue(key, out var previous))
            {
                if (previous.Kind != value.Kind || previous.DeletionState != value.DeletionState || !SameData(previous.Data, value.Data))
                    throw new IOException("Owned registry paths produced conflicting logical value identities.");
            }
            else unique.Add(key, value);
        }
        return unique.Values.ToArray();
    }
    internal static SafeRegistryHandle? TryOpenOwnedRoot(string nativeRoot)
    {
        const string prefix = @"\Registry\User\";
        if (!nativeRoot.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)) throw new IOException("Owned registry root is not a supported user hive.");
        var leaf = nativeRoot[prefix.Length..];
        if (!leaf.StartsWith("AppWrap_AW_", StringComparison.Ordinal) || leaf.Contains('\\') || leaf.Contains('/')) throw new IOException("Unexpected owned registry root.");
        int error = RegOpenKeyExW((nint)unchecked((int)0x80000003), leaf, OpenLink, Read, out var handle);
        if (error is 2 or 3) { handle?.Dispose(); return null; }
        if (error != 0) { handle?.Dispose(); throw new Win32Exception(error, "Owned registry root cannot be opened."); }
        try { RejectLink(handle); return handle; } catch { handle.Dispose(); throw; }
    }
    internal static IReadOnlyList<SandboxCapturedRegistryValue> Capture(SafeRegistryHandle? pinnedRoot, string nativeRoot,
        string fileRoot, AppWrap.Core.Audit.PortabilizationLimits limits, CancellationToken token,
        List<AppWrap.Core.TestHarness.CoverageIssue> issues, RegistryCaptureDiagnostics? diagnostics = null, bool legacyDeletionMarkers = true,
        int journalKeys = 0, int journalValues = 0, long journalBytes = 0)
    {
        SafeRegistryHandle? temporary = null;
        string? copy = null, privateFolder = null;
        string operation = "SelectOwnedHive", relativeContext = "";
        string? valueContext = null; uint? typeContext = null; long? lengthContext = null;
        void Context(string next, string relative = "", string? name = null, uint? type = null, long? length = null)
        { operation = next; relativeContext = relative; valueContext = name; typeContext = type; lengthContext = length; }
        void Diagnostic(string code, Exception? error = null) => diagnostics?.Add(code, operation, nativeRoot, relativeContext,
            error, valueContext, typeContext, lengthContext);
        try
        {
            var root = pinnedRoot;
            Context("OpenOwnedHive");
            root ??= temporary = TryOpenOwnedRoot(nativeRoot);
            if (root == null)
            {
                var hive = Path.Combine(fileRoot, "RegHive");
                Context("CheckOwnedHiveFile");
                if (!File.Exists(hive))
                {
                    issues.Add(new("Registry", nativeRoot, "Owned registry root is not mounted and no owned RegHive exists; registry coverage is unavailable at this checkpoint."));
                    Diagnostic("OwnedHiveUnavailable");
                    return [];
                }
                Context("OpenOwnedHiveFile");
                InputRules.SafePath(hive);
                using var source = new FileStream(hive, FileMode.Open, FileAccess.Read, FileShare.Read);
                BrandingAssets.VerifyOpenedFile(source, hive);
                PortabilizationSandboxNative.VerifySingleLinkFile(source);
                if (source.Length < 4096 || source.Length > 128L * 1024 * 1024) throw new IOException("Owned registry hive size is outside the supported bound.");
                Context("ReadHiveSignature");
                var signature = new byte[4]; source.ReadExactly(signature);
                if (!signature.AsSpan().SequenceEqual("regf"u8)) throw new IOException("Owned hive has an unsupported registry format.");
                source.Position = 0;
                Context("HashOwnedHive");
                var before = SHA256.HashData(source); source.Position = 0;
                privateFolder = Path.Combine(Path.GetDirectoryName(fileRoot)!, ".appwrap-registry-" + Guid.NewGuid().ToString("N"));
                if (Directory.Exists(privateFolder) || File.Exists(privateFolder)) throw new IOException("Private hive copy destination already exists.");
                Context("CreatePrivateHiveCopy");
                Directory.CreateDirectory(privateFolder); InputRules.SafePath(privateFolder);
                copy = Path.Combine(privateFolder, "capture.hive");
                using (var destination = new FileStream(copy, FileMode.CreateNew, FileAccess.Write, FileShare.None))
                {
                    Context("CopyOwnedHive");
                    var buffer = new byte[81920]; int count;
                    while ((count = source.Read(buffer)) != 0) { token.ThrowIfCancellationRequested(); destination.Write(buffer, 0, count); }
                    destination.Flush(true);
                }
                source.Position = 0;
                Context("VerifySourceHive");
                if (!before.AsSpan().SequenceEqual(SHA256.HashData(source))) throw new IOException("Owned hive changed while it was copied.");
                Context("VerifyPrivateHiveCopy");
                using (var verify = new FileStream(copy, FileMode.Open, FileAccess.Read, FileShare.Read))
                { BrandingAssets.VerifyOpenedFile(verify, copy); if (!before.AsSpan().SequenceEqual(SHA256.HashData(verify))) throw new IOException("Private hive copy identity mismatch."); }
                // REG_PROCESS_APPKEY=1: only this process, handle-based, no global mount or elevation.
                Context("LoadPrivateHiveCopy");
                int result = RegLoadAppKeyW(copy, out temporary, Read, 1, 0);
                if (result != 0) throw new Win32Exception(result, "The private owned hive copy could not be opened.");
                root = temporary;
                issues.Add(new("Registry consistency", nativeRoot, "A quiescent, hash-pinned owned hive copy was read; unflushed driver state cannot be proven complete."));
                Diagnostic("PrivateHiveCopyConsistencyLimited");
            }
            if (journalKeys < 0 || journalValues < 0 || journalBytes < 0 || journalKeys > limits.MaxRegistryKeys
                || journalValues > limits.MaxRegistryValues || journalBytes > AggregateLimit) throw new IOException("V2 journal metadata exceeds the owned registry budget.");
            var values = new List<SandboxCapturedRegistryValue>(); int keys = journalKeys, valueCount = journalValues; long totalBytes = journalBytes; bool mappingReported = false, viewReported = false;
            bool classesAliasObserved = false, physicalClassesVisited = false;
            Context("ResolveCurrentUserSid");
            var currentSid = System.Security.Principal.WindowsIdentity.GetCurrent().User?.Value;
            void Walk(SafeRegistryHandle handle, string relative, int depth)
            {
                token.ThrowIfCancellationRequested();
                Context("KeyBudget", relative);
                if (++keys > limits.MaxRegistryKeys || depth > limits.MaxDepth) throw new IOException("Owned registry key/depth budget exceeded.");
                if (relative.Equals(@"user\current\software\classes", StringComparison.OrdinalIgnoreCase))
                {
                    Context("ReadKnownClassesAliasMetadata", relative, "SymbolicLinkValue");
                    uint linkBytes = 0;
                    int aliasStatus = RegQueryValueExW(handle, "SymbolicLinkValue", 0, out var linkType, null, ref linkBytes);
                    if (aliasStatus != 0 && aliasStatus != 2 && aliasStatus != MoreData) throw new Win32Exception(aliasStatus, "Owned Classes alias metadata could not be read.");
                    if (aliasStatus != 2 && linkType == 6)
                    {
                        Context("ValidateKnownClassesAliasShape", relative, "SymbolicLinkValue", linkType, linkBytes);
                        int metadataStatus = RegQueryInfoKeyW(handle, null, 0, 0, out var children, out _, out _, out var leafValues, out _, out _, out _, out _);
                        if (metadataStatus != 0) throw new Win32Exception(metadataStatus, "Owned Classes alias shape could not be read.");
                        if (children != 0 || leafValues != 1) throw new IOException("Owned Classes alias contains additional data or children.");
                        if (linkBytes != Encoding.Unicode.GetByteCount(nativeRoot + @"\user\current_classes"))
                            throw new IOException("Owned Classes alias target length is not the exact expected owned path length.");
                        ChargeAliasMetadata(linkBytes, limits, ref valueCount, ref totalBytes);
                        var linkData = new byte[linkBytes]; uint linkCapacity = linkBytes;
                        Context("ReadKnownClassesAliasTargetMetadata", relative, "SymbolicLinkValue", linkType, linkBytes);
                        aliasStatus = RegQueryValueExW(handle, "SymbolicLinkValue", 0, out linkType, linkData, ref linkCapacity);
                        if (aliasStatus != 0) throw new Win32Exception(aliasStatus, "Owned Classes alias target metadata changed or could not be read.");
                        if (linkCapacity != linkBytes || !IsKnownClassesAlias(relative, nativeRoot, linkType, linkData, children, leafValues))
                            throw new IOException("Owned Classes alias target is not the exact supported owned physical sibling; no target was followed.");
                        Context("RecheckKnownClassesAliasShape", relative, "SymbolicLinkValue", linkType, linkBytes);
                        metadataStatus = RegQueryInfoKeyW(handle, null, 0, 0, out children, out _, out _, out leafValues, out _, out _, out _, out _);
                        if (metadataStatus != 0) throw new Win32Exception(metadataStatus, "Owned Classes alias shape could not be rechecked.");
                        if (children != 0 || leafValues != 1) throw new IOException("Owned Classes alias shape changed during metadata capture.");
                        Context("ValidatePhysicalClassesBudget", @"user\current_classes");
                        if (keys > limits.MaxRegistryKeys - 2) throw new IOException("Owned registry key budget exceeded while checking Classes backing storage.");
                        keys += 2;
                        token.ThrowIfCancellationRequested(); Context("OpenPhysicalClassesUser", "user");
                        int open = RegOpenKeyExW(root.DangerousGetHandle(), "user", OpenLink, Read, out var physicalUser);
                        if (open != 0) { physicalUser?.Dispose(); throw new Win32Exception(open, "Owned Classes physical parent is unavailable."); }
                        using (physicalUser)
                        {
                            RejectLink(physicalUser); token.ThrowIfCancellationRequested(); Context("OpenPhysicalClassesBacking", @"user\current_classes");
                            open = RegOpenKeyExW(physicalUser.DangerousGetHandle(), "current_classes", OpenLink, Read, out var physicalClasses);
                            if (open != 0) { physicalClasses?.Dispose(); throw new Win32Exception(open, "Owned Classes physical sibling is unavailable."); }
                            using (physicalClasses) RejectLink(physicalClasses);
                        }
                        classesAliasObserved = true;
                        Context("PhysicalBacking:user/current_classes;TargetNotFollowed", relative, "SymbolicLinkValue", linkType, linkBytes);
                        Diagnostic("KnownClassesAliasObserved");
                        return; // Metadata only: ordinary DFS visits the physical sibling, never the absolute target.
                    }
                }
                Context("RejectRegistryLink", relative);
                RejectLink(handle);
                if (relative.Equals(@"user\current_classes", StringComparison.OrdinalIgnoreCase)) physicalClassesVisited = true;
                Context("QueryKeyMetadata", relative);
                var query = RegQueryInfoKeyW(handle, null, 0, 0, out _, out _, out _, out _, out _, out _, out _, out var written);
                if (query != 0) throw new Win32Exception(query, "Owned registry metadata read failed.");
                var logical = LogicalKey(relative, currentSid);
                var view = RegistryViewForLogicalKey(logical);
                void ReportUnknownView()
                {
                    if (logical == null || view != "Unknown" || viewReported) return;
                    viewReported = true;
                    issues.Add(new("Registry view", nativeRoot, "Some retained registry paths have unsupported or shared/redirected view semantics; their view is Unknown and must not be synthesized automatically."));
                    Diagnostic("RegistryViewUnknown");
                }
                if (legacyDeletionMarkers && written == unchecked((long)0x01B01234DEAD44A0))
                {
                    ReportUnknownView();
                    if (logical != null) values.Add(new(logical, "", "Key", null, view, "DeletedNativeMarker"));
                    return;
                }
                for (uint index = 0; ; index++)
                {
                    token.ThrowIfCancellationRequested();
                    var name = new StringBuilder(16384); uint nameChars = 16384, bytes = 0;
                    Context("ValueSize", relative);
                    int result = RegEnumValueW(handle, index, name, ref nameChars, 0, out var type, null, ref bytes);
                    if (result == NoMoreItems) break;
                    if (++valueCount > limits.MaxRegistryValues) throw new IOException("Owned registry value budget exceeded.");
                    if (result != 0 && result != MoreData) throw new Win32Exception(result, "Owned registry value size read failed.");
                    Context("ValueBufferValidation", relative, name.ToString(), type, bytes);
                    if (type == 6) throw new IOException("Registry symbolic links are excluded; no host target was followed.");
                    if (nameChars >= 16384 || bytes > ValueLimit || totalBytes + bytes > AggregateLimit) throw new IOException("Owned registry data budget exceeded.");
                    var data = new byte[bytes]; uint capacity = bytes; nameChars = 16384; name.Clear();
                    Context("ReadValueData", relative, valueContext, type, bytes);
                    result = RegEnumValueW(handle, index, name, ref nameChars, 0, out type, data, ref capacity);
                    if (result == 0) Context("ValidateValueData", relative, name.ToString(), type, capacity);
                    if (result != 0 || capacity > bytes || nameChars >= 16384) throw new IOException("Owned registry value changed or exceeded its checked buffer.");
                    if (type == 6) throw new IOException("Registry symbolic links are excluded.");
                    totalBytes += capacity;
                    if (logical != null) { ReportUnknownView(); Context("DecodeValue", relative, name.ToString(), type, capacity);
                        var retained = data.AsSpan(0, checked((int)capacity)).ToArray();
                        values.Add(ProjectRetainedValue(logical, name.ToString(), type, retained, view, legacyDeletionMarkers)); }
                    else if (!mappingReported)
                    {
                        mappingReported = true;
                        issues.Add(new("Registry mapping", nativeRoot, "An owned hive subtree has no supported current-user or machine logical mapping."));
                        Diagnostic("RegistryMappingUnavailable");
                    }
                }
                for (uint index = 0; ; index++)
                {
                    token.ThrowIfCancellationRequested();
                    var name = new StringBuilder(16384); uint length = 16384;
                    Context("EnumerateChildKey", relative);
                    int result = RegEnumKeyExW(handle, index, name, ref length, 0, null, 0, 0);
                    if (result == NoMoreItems) break;
                    if (result != 0 || length == 0 || length >= 16384 || name.ToString().Contains('\\')) throw new IOException("Invalid owned registry child enumeration.");
                    Context("OpenChildKey", relative.Length == 0 ? name.ToString() : relative + "\\" + name);
                    result = RegOpenKeyExW(handle.DangerousGetHandle(), name.ToString(), OpenLink, Read, out var child);
                    if (result != 0) { child?.Dispose(); throw new Win32Exception(result, "Owned registry child could not be read without link following."); }
                    using (child) Walk(child, relative.Length == 0 ? name.ToString() : relative + "\\" + name, depth + 1);
                }
            }
            Walk(root, "", 0);
            Context("VerifyPhysicalClassesEnumeration", @"user\current_classes");
            if (classesAliasObserved && !physicalClassesVisited) throw new IOException("Owned Classes alias backing was not captured by the physical traversal.");
            Context("DeduplicateLogicalRegistryValues");
            return DeduplicateRegistryValues(values);
        }
        catch (Exception error) when (error is IOException or Win32Exception or UnauthorizedAccessException or System.Security.SecurityException)
        {
            issues.Add(new("Registry", nativeRoot, "Owned registry capture is incomplete: " + error.GetType().Name + ". No host registry fallback was used."));
            Diagnostic("RegistryCaptureFailed", error);
            return [];
        }
        finally
        {
            temporary?.Dispose();
            if (copy != null)
            {
                try
                {
                    InputRules.SafePath(privateFolder!);
                    foreach (var name in new[] { "capture.hive", "capture.hive.LOG1", "capture.hive.LOG2" })
                    {
                        var path = Path.Combine(privateFolder!, name);
                        if (File.Exists(path)) { InputRules.SafePath(path); File.Delete(path); }
                    }
                    Directory.Delete(privateFolder!, recursive: false);
                }
                catch (Exception error) when (error is IOException or UnauthorizedAccessException)
                { issues.Add(new("Registry recovery", privateFolder!, "Private registry capture files were retained; delete this owned private folder after AppWrap exits.")); Context("CleanupPrivateHiveCopy"); Diagnostic("PrivateHiveCleanupRetained", error); }
            }
        }
    }
    private static void RejectLink(SafeRegistryHandle key)
    {
        uint bytes = 0;
        int result = RegQueryValueExW(key, "SymbolicLinkValue", 0, out var type, null, ref bytes);
        if (result == 0 && type == 6) throw new IOException("Owned registry key is a symbolic link; no target was followed.");
        if (result != 0 && result != 2 && result != MoreData) throw new Win32Exception(result, "Owned registry link metadata could not be read.");
        if (type == 6) throw new IOException("Owned registry symbolic link capture was refused.");
    }
    private static string? LogicalKey(string relative, string? sid)
    {
        var segments = relative.Split('\\', StringSplitOptions.RemoveEmptyEntries);
        if (segments.Length >= 1 && segments[0].Equals("machine", StringComparison.OrdinalIgnoreCase)) return "HKLM" + (segments.Length > 1 ? "\\" + string.Join('\\', segments.Skip(1)) : "");
        if (segments.Length >= 2 && segments[0].Equals("user", StringComparison.OrdinalIgnoreCase) && !string.IsNullOrEmpty(sid)
            && segments[1].Equals("current_classes", StringComparison.OrdinalIgnoreCase))
            return @"HKCU\Software\Classes" + (segments.Length > 2 ? "\\" + string.Join('\\', segments.Skip(2)) : "");
        // v1.19.1 key.c stores the issuing current user's copy path as USER\CURRENT.
        // This mapper receives only paths read beneath the verified owned hive handle and
        // the current SID captured by that operation; CURRENT is not an arbitrary SID alias.
        if (segments.Length >= 2 && segments[0].Equals("user", StringComparison.OrdinalIgnoreCase) && !string.IsNullOrEmpty(sid)
            && (segments[1].Equals(sid, StringComparison.OrdinalIgnoreCase) || segments[1].Equals("CURRENT", StringComparison.OrdinalIgnoreCase)))
            return "HKCU" + (segments.Length > 2 ? "\\" + string.Join('\\', segments.Skip(2)) : "");
        return null;
    }
    /// <summary>Conservative Windows 7+ x64 physical-hive classification. Logical paths remain unchanged.
    /// https://learn.microsoft.com/windows/win32/winprog64/shared-registry-keys
    /// Canonical machine Software/Wow6432Node is the supported redirected prefix; Classes aliases
    /// and other partially shared machine Software trees require explicit view evidence.</summary>
    private static string RegistryViewForLogicalKey(string? logical)
    {
        if (logical == null) return "Unknown";
        bool Under(string key) => logical.Equals(key, StringComparison.OrdinalIgnoreCase) || logical.StartsWith(key + "\\", StringComparison.OrdinalIgnoreCase);
        if (Under(@"HKCU\Software\Classes")) return "Unknown";
        if (Under("HKCU")) return "Shared";
        if (Under(@"HKLM\Software\Wow6432Node\Classes")) return "Unknown";
        if (Under(@"HKLM\Software\Wow6432Node")) return "Registry32";
        if (Under(@"HKLM\Software")) return "Unknown";
        if (Under("HKLM")) return "Shared";
        return "Unknown";
    }
    private static SandboxCapturedRegistryValue ProjectValue(string logical, string name, uint type, byte[] data, string view) =>
        ProjectRetainedValue(logical, name, type, data, view, legacyDeletionMarkers: true);
    private static SandboxCapturedRegistryValue ProjectRetainedValue(string logical, string name, uint type, byte[] data, string view, bool legacyDeletionMarkers) =>
        // v1.19.1 dllmain.c:47/key.c:2749: the old deletion scheme uses a type-only,
        // zero-data marker for this exact value name. Never treat it as a deleted key.
        legacyDeletionMarkers && type == 0x786F6273 && data.Length == 0
            ? new(logical, name, "Value", null, view, "DeletedNativeMarker")
            : new(logical, name, Kind(type), Decode(type, data), view);
    private static string Kind(uint type) => type switch { 0 => "None", 1 => "String", 2 => "ExpandString", 3 => "Binary", 4 => "DWord", 7 => "MultiString", 11 => "QWord", _ => "Unsupported-" + type };
    private static object Decode(uint type, byte[] data)
    {
        if (type is 1 or 2 or 7)
        {
            if (data.Length % 2 != 0) throw new IOException("Invalid owned registry UTF-16 byte length.");
            var text = Encoding.Unicode.GetString(data).TrimEnd('\0');
            return type == 7 ? text.Split('\0') : text;
        }
        if (type == 4 && data.Length == 4) return BitConverter.ToUInt32(data);
        if (type == 11 && data.Length == 8) return BitConverter.ToUInt64(data);
        return data;
    }
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)] private static extern int RegOpenKeyExW(nint key, string subkey, uint options, uint access, out SafeRegistryHandle result);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)] private static extern int RegLoadAppKeyW(string file, out SafeRegistryHandle result, uint access, uint options, uint reserved);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)] private static extern int RegQueryValueExW(SafeRegistryHandle key, string name, nint reserved, out uint type, [Out] byte[]? data, ref uint bytes);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)] private static extern int RegEnumValueW(SafeRegistryHandle key, uint index, StringBuilder name, ref uint nameCharacters, nint reserved, out uint type, [Out] byte[]? data, ref uint bytes);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)] private static extern int RegEnumKeyExW(SafeRegistryHandle key, uint index, StringBuilder name, ref uint nameCharacters, nint reserved, StringBuilder? keyClass, nint classCharacters, nint written);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)] private static extern int RegQueryInfoKeyW(SafeRegistryHandle key, StringBuilder? keyClass, nint classLength, nint reserved, out uint children, out uint maxName, out uint maxClass, out uint values, out uint maxValueName, out uint maxData, out uint securityBytes, out long written);
}
