using AppWrap.Core.Pipeline;
using System.Collections.Immutable;
using System.Security.Cryptography;
using AppWrap.Build.Audit;
using AppWrap.Core;
using AppWrap.Core.Audit;
using Microsoft.Win32.SafeHandles;

namespace AppWrap.Build.Pipeline;

/// <summary>
/// Locates the prepared extraction engines (stage 1) under
/// <c>third_party\engines</c> beside AppWrap — the same backend layout
/// discipline as <c>third_party\pal</c>: prepared by
/// tools/Prepare-EngineBackend.ps1 from the pinned releases in
/// <see cref="ExtractionEngineLock"/>, never downloaded at runtime.
/// An engine that was not prepared is simply absent from the result;
/// the audit degrades to its stated limits, never to an error.
/// </summary>
public static class EngineBackend
{
    public static string Root(string baseDirectory) => Path.Combine(baseDirectory, "third_party", "engines");

    public static string FolderName(ExtractionEngineKind kind) => kind switch
    {
        ExtractionEngineKind.SevenZip => "7zip",
        ExtractionEngineKind.InnoExtract => "innoextract",
        ExtractionEngineKind.LessMsi => "lessmsi",
        _ => throw new ArgumentOutOfRangeException(nameof(kind)),
    };

    public static EngineAvailability Locate(string baseDirectory)
    {
        var found = new Dictionary<ExtractionEngineKind, string>();
        foreach (var pin in ExtractionEngineLock.Pinned)
        {
            var candidate = Path.Combine(Root(baseDirectory), FolderName(pin.Kind), pin.ExecutablePath);
            if (File.Exists(candidate)) found[pin.Kind] = candidate;
        }
        return new EngineAvailability(found);
    }
    internal static IReadOnlyList<string> LessMsiArguments(string source, string destination) =>
        ["x", source, destination.TrimEnd('\\', '/') + Path.DirectorySeparatorChar];
}

/// <summary>
/// Runs a prepared extraction engine over a source. 7-Zip's console
/// extractor handles NSIS/archive payloads, innoextract unpacks Inno
/// Setup, lessMSI extracts MSI payloads. Exit code 0 (7-Zip: also 1,
/// its "warning" success) counts as extracted; anything else is a
/// failed extraction and the audit degrades. Windows-only in practice
/// (the pinned engines are Windows binaries); the seam is what checks
/// exercise.
/// </summary>
public sealed class ProcessExtractionRunner : IExtractionRunner
{
    public static readonly TimeSpan DefaultTimeout = TimeSpan.FromMinutes(10);

    public async Task<bool> ExtractAsync(ExtractionEngineKind engine, string executablePath, string sourcePath, string destinationDirectory, CancellationToken token)
    {
        Directory.CreateDirectory(destinationDirectory);
        IReadOnlyList<string> arguments = engine switch
        {
            // -y: assume yes; -o<dir>: output folder (no space after -o).
            ExtractionEngineKind.SevenZip => ["x", "-y", "-o" + destinationDirectory, sourcePath],
            ExtractionEngineKind.InnoExtract => ["--extract", "--output-dir", destinationDirectory, sourcePath],
            // lessmsi x <msi> <path\> — the target path takes a trailing separator.
            ExtractionEngineKind.LessMsi => EngineBackend.LessMsiArguments(sourcePath, destinationDirectory),
            _ => throw new ArgumentOutOfRangeException(nameof(engine)),
        };
        try
        {
            var result = await ProcessRunner.RunAsync(executablePath, arguments, destinationDirectory, token, DefaultTimeout).ConfigureAwait(false);
            return engine == ExtractionEngineKind.SevenZip ? result.ExitCode is 0 or 1 : result.ExitCode == 0;
        }
        catch (Exception error) when (error is IOException or InvalidOperationException or System.ComponentModel.Win32Exception)
        {
            return false;
        }
    }
}

internal sealed record MsiExtractorFile(string RelativePath, string Sha256, long Bytes);
internal sealed record MsiExtractorSnapshot(string Root, ImmutableArray<MsiExtractorFile> Files)
{
    internal ImmutableArray<string> Directories { get; init; } = [];
}

/// <summary>Finite prepared lessMSI cohort identity; never executes or loads the inspected files.</summary>
internal static class MsiExtractorCohort
{
    private const long MaximumFileBytes = 32L * 1024 * 1024, MaximumTotalBytes = 128L * 1024 * 1024;
    internal static MsiExtractorSnapshot Capture(string root, CancellationToken token = default)
    {
        var directories = new List<SafeFileHandle>();
        try { return Read(root, directories, token); }
        finally { foreach (var directory in directories) directory.Dispose(); }
    }
    internal static MsiExtractorPin Hold(MsiExtractorSnapshot snapshot, CancellationToken token = default) => new(snapshot, token);

    private static MsiExtractorSnapshot Read(string root, List<SafeFileHandle> pins, CancellationToken token)
    {
        token.ThrowIfCancellationRequested(); InputRules.SafePath(root);
        root = Path.GetFullPath(root);
        for (string? ancestor = root; ancestor != null; ancestor = Path.GetDirectoryName(ancestor))
        {
            token.ThrowIfCancellationRequested();
            pins.Add(PortabilizationSandboxNative.PinDirectory(ancestor, false));
        }
        var files = ImmutableArray.CreateBuilder<MsiExtractorFile>();
        var directories = ImmutableArray.CreateBuilder<string>();
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var pending = new Stack<(string Path, int Depth)>(); pending.Push((root, 0));
        long total = 0; int entries = 0;
        while (pending.TryPop(out var current))
        {
            token.ThrowIfCancellationRequested();
            if (current.Depth > 0) pins.Add(PortabilizationSandboxNative.PinDirectory(current.Path, false));
            foreach (string path in Directory.EnumerateFileSystemEntries(current.Path))
            {
                token.ThrowIfCancellationRequested();
                if (++entries > 4096) throw new UserInputException("The prepared MSI extractor tree exceeds its entry budget.");
                string relative = Path.GetRelativePath(root, path).Replace('\\', '/');
                if (!InputRules.IsWithin(path, root) || !seen.Add(relative)) throw new UserInputException("The prepared MSI extractor has ambiguous membership.");
                var attributes = File.GetAttributes(path);
                if ((attributes & FileAttributes.ReparsePoint) != 0) throw new UserInputException("The prepared MSI extractor contains a linked member.");
                if ((attributes & FileAttributes.Directory) != 0)
                {
                    if (current.Depth >= 32) throw new UserInputException("The prepared MSI extractor exceeds its depth budget.");
                    directories.Add(relative); pending.Push((path, current.Depth + 1));
                }
                else
                {
                    if (files.Count >= 1024) throw new UserInputException("The prepared MSI extractor exceeds its file budget.");
                    using var file = PortabilizationFiles.Open(path);
                    long bytes = file.Length;
                    if (bytes > MaximumFileBytes || bytes > MaximumTotalBytes - total) throw new UserInputException("The prepared MSI extractor exceeds its byte budget.");
                    total += bytes;
                    files.Add(new(relative, Hash(file, token), bytes));
                }
            }
        }
        if (files.Count == 0) throw new UserInputException("The prepared MSI extractor tree is empty.");
        return new(root, files.OrderBy(file => file.RelativePath, StringComparer.Ordinal).ToImmutableArray())
        { Directories = directories.OrderBy(path => path, StringComparer.Ordinal).ToImmutableArray() };
    }
    private static string Hash(FileStream file, CancellationToken token)
    {
        token.ThrowIfCancellationRequested(); file.Position = 0;
        long expected = file.Length, total = 0;
        if (expected > MaximumFileBytes) throw new UserInputException("A prepared MSI extractor file exceeds its byte budget.");
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        var buffer = new byte[81920];
        while (true)
        {
            token.ThrowIfCancellationRequested();
            int count = file.Read(buffer, 0, buffer.Length);
            if (count == 0) break;
            if (count > expected - total) throw new UserInputException("A prepared MSI extractor file changed during hashing.");
            total += count; hash.AppendData(buffer, 0, count);
        }
        if (total != expected || file.Length != expected) throw new UserInputException("A prepared MSI extractor file changed during hashing.");
        return Convert.ToHexString(hash.GetHashAndReset());
    }
    private static void Same(MsiExtractorSnapshot expected, MsiExtractorSnapshot actual)
    {
        if (!expected.Root.Equals(actual.Root, StringComparison.OrdinalIgnoreCase)
            || !expected.Files.SequenceEqual(actual.Files) || !expected.Directories.SequenceEqual(actual.Directories))
            throw new UserInputException("The prepared MSI extractor cohort changed. Review a new plan.");
    }
    internal sealed class MsiExtractorPin : IDisposable
    {
        private readonly MsiExtractorSnapshot snapshot;
        private readonly List<SafeFileHandle> directories = [];
        private readonly List<FileStream> files = [];
        private bool disposed;
        internal string Root => snapshot.Root;
        internal MsiExtractorPin(MsiExtractorSnapshot snapshot, CancellationToken token)
        {
            this.snapshot = snapshot;
            try
            {
                Same(snapshot, Read(snapshot.Root, directories, token));
                foreach (var entry in snapshot.Files)
                {
                    token.ThrowIfCancellationRequested();
                    var file = PortabilizationFiles.Open(Path.Combine(snapshot.Root, entry.RelativePath.Replace('/', Path.DirectorySeparatorChar)));
                    files.Add(file);
                    if (file.Length != entry.Bytes || Hash(file, token) != entry.Sha256) throw new UserInputException("A prepared MSI extractor file changed before it could be retained.");
                }
                Verify(token);
            }
            catch { try { Dispose(); } catch { /* Retain the original acquisition failure after all releases were attempted. */ } throw; }
        }
        internal void Verify(CancellationToken token = default)
        {
            token.ThrowIfCancellationRequested();
            if (disposed) throw new ObjectDisposedException(nameof(MsiExtractorPin));
            Same(snapshot, Capture(snapshot.Root, token));
            for (int index = 0; index < files.Count; index++)
                if (files[index].Length != snapshot.Files[index].Bytes || Hash(files[index], token) != snapshot.Files[index].Sha256)
                    throw new UserInputException("A retained MSI extractor file changed.");
        }
        internal void VerifyExecutable(PortabilizationToolIdentity engine, CancellationToken token)
        {
            Verify(token);
            if (engine.Role != ExtractionEngineKind.LessMsi.ToString()
                || !Path.GetFullPath(engine.Path).Equals(Path.Combine(snapshot.Root, "lessmsi.exe"), StringComparison.OrdinalIgnoreCase)
                || !snapshot.Files.Any(file => file.RelativePath.Equals("lessmsi.exe", StringComparison.OrdinalIgnoreCase) && file.Sha256 == engine.Sha256))
                throw new UserInputException("The MSI extractor command is not the retained prepared-cohort executable.");
        }
        public void Dispose()
        {
            if (disposed) return;
            disposed = true;
            Exception? failure = null;
            foreach (var file in files) try { file.Dispose(); } catch (Exception error) { failure ??= error; }
            foreach (var directory in directories) try { directory.Dispose(); } catch (Exception error) { failure ??= error; }
            if (failure != null) throw new IOException("MSI extractor read handles could not all be closed.", failure);
        }
    }
}
