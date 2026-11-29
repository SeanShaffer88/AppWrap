using System.Collections.Immutable;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using AppWrap.Build.Audit;

namespace AppWrap.Build.Pipeline;

internal sealed record QualifiedRegistryExportTool(string View, string Path, string Sha256, long Bytes);

/// <summary>Read-only qualification of the OS's two explicit default-view registry exporters.
/// No child process, certificate provisioning, ambient PATH or inferred /reg export flag.</summary>
internal static class BoxedRegistryTools
{
    internal static ImmutableArray<QualifiedRegistryExportTool> Qualify(CancellationToken token = default)
    {
        if (!OperatingSystem.IsWindows() || RuntimeInformation.OSArchitecture != Architecture.X64 || RuntimeInformation.ProcessArchitecture != Architecture.X64)
            throw new IOException("Both-view registry export requires the qualified Windows x64 process and OS.");
        token.ThrowIfCancellationRequested();
        var nativeDirectory = QueryDirectory(GetSystemDirectoryW, token);
        var x86Directory = QueryDirectory(GetSystemWow64DirectoryW, token);
        if (!Path.IsPathFullyQualified(nativeDirectory) || !Path.IsPathFullyQualified(x86Directory)
            || nativeDirectory.StartsWith(@"\\", StringComparison.Ordinal) || x86Directory.StartsWith(@"\\", StringComparison.Ordinal)
            || nativeDirectory.Equals(x86Directory, StringComparison.OrdinalIgnoreCase))
            throw new IOException("The OS registry-tool directories are not distinct local absolute paths.");
        return [QualifyOne("Registry64", nativeDirectory, token), QualifyOne("Registry32", x86Directory, token)];
    }

    internal static string QueryDirectory(Func<StringBuilder, uint, uint> query, CancellationToken token)
    {
        int capacity = 260;
        for (int attempt = 0; attempt < 3; attempt++)
        {
            token.ThrowIfCancellationRequested();
            var buffer = new StringBuilder(capacity);
            uint count = query(buffer, (uint)capacity);
            if (count == 0) throw new IOException("Windows did not return a registry-tool directory.");
            if (count < capacity)
            {
                if (buffer.Length == 0 || buffer.Length != count)
                    throw new IOException("Windows registry-tool directory text did not match its returned character count.");
                return buffer.ToString();
            }
            uint next;
            try { next = checked(count + 1); }
            catch (OverflowException) { throw new IOException("Windows registry-tool directory capacity overflowed."); }
            if (next <= capacity || next > 32767 || attempt == 2)
                throw new IOException("Windows registry-tool directory exceeded its bounded query capacity.");
            capacity = (int)next;
        }
        throw new IOException("Windows registry-tool directory query did not complete.");
    }

    private static QualifiedRegistryExportTool QualifyOne(string view, string directory, CancellationToken token)
    {
        var path = Path.Combine(directory, "reg.exe");
        using var source = PortabilizationFiles.Open(path); // Existing no-follow, opened-path identity contract; no delete/write sharing.
        if (source.Length < 256 || source.Length > 64 * 1024 * 1024) throw new IOException("Unexpected OS registry-tool size.");
        var bytes = source.Length;
        ValidateImageArchitecture(source, view);
        source.Position = 0;
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        var buffer = new byte[81920]; long read = 0; int count;
        while ((count = source.Read(buffer)) != 0)
        {
            token.ThrowIfCancellationRequested(); read += count;
            if (read > bytes) throw new IOException("The OS registry tool changed while qualified.");
            hash.AppendData(buffer, 0, count);
        }
        if (read != bytes || source.Length != bytes) throw new IOException("The OS registry-tool length changed while qualified.");
        BrandingAssets.VerifyOpenedFile(source, path);
        return new(view, path, Convert.ToHexString(hash.GetHashAndReset()), bytes);
    }

    internal static void ValidateImageArchitecture(Stream image, string view)
    {
        if (view is not ("Registry32" or "Registry64")) throw new IOException("Unsupported registry export view.");
        if (!image.CanRead || !image.CanSeek || image.Length < 256) throw new IOException("Invalid registry exporter image boundary.");
        using var reader = new BinaryReader(image, Encoding.UTF8, leaveOpen: true);
        image.Position = 0;
        if (reader.ReadUInt16() != 0x5a4d) throw new IOException("Invalid registry exporter DOS signature.");
        image.Position = 0x3c; var pe = reader.ReadInt32();
        if (pe < 64 || pe > image.Length - 26) throw new IOException("Invalid registry exporter PE boundary.");
        image.Position = pe;
        if (reader.ReadUInt32() != 0x4550 || reader.ReadUInt16() != (view == "Registry64" ? 0x8664 : 0x14c))
            throw new IOException("The OS registry exporter architecture does not match its explicit view.");
        image.Position = pe + 20; var optionalBytes = reader.ReadUInt16(); var characteristics = reader.ReadUInt16();
        if (optionalBytes < 2 || optionalBytes > image.Length - pe - 24 || (characteristics & 2) == 0 || (characteristics & 0x2000) != 0
            || reader.ReadUInt16() != (view == "Registry64" ? 0x20b : 0x10b))
            throw new IOException("The OS registry exporter is not the required executable image.");
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] private static extern uint GetSystemDirectoryW(StringBuilder buffer, uint characters);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] private static extern uint GetSystemWow64DirectoryW(StringBuilder buffer, uint characters);
}
