using System.Collections.Immutable;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;

namespace AppWrap.Build.Audit;

public sealed partial class PortabilizationService
{
    internal sealed record RelocationDataManifest(SandboxCaptureCheckpoint Source, string SourceDataRoot,
        string DestinationDataRoot, string SeedRoot, ImmutableArray<SandboxCapturedFile> Files);

    internal static RelocationDataManifest StageRelocationData(SandboxCaptureLease lease, SandboxCaptureCheckpoint source,
        string sourcePackage, string relocatedPackage, string seedRoot, PortabilizationLimits limits,
        Func<string?, bool> isIssued, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        RequireRelocationCheckpoint(lease, source);
        sourcePackage = Path.GetFullPath(sourcePackage); relocatedPackage = Path.GetFullPath(relocatedPackage); seedRoot = Path.GetFullPath(seedRoot);
        foreach (var path in new[] { sourcePackage, relocatedPackage, seedRoot }) InputRules.SafePath(path);
        bool Overlap(string a, string b) => InputRules.IsWithin(a, b) || InputRules.IsWithin(b, a);
        if (Overlap(sourcePackage, relocatedPackage) || new[] { sourcePackage, relocatedPackage, OwnedFileRoot(lease) }.Any(path => Overlap(path, seedRoot)))
            throw new IncompleteCapture("Relocation Data staging paths are not disjoint owned locations.");
        if (File.Exists(seedRoot) || Directory.Exists(seedRoot)) throw new IncompleteCapture("The new relocation Data seed is occupied.");
        var data = Path.Combine(sourcePackage, "Data");
        var entries = source.Files.Where(file => IsBelow(file.LogicalPath, data) && !isIssued(file.LogicalPath)).ToArray();
        if (entries.GroupBy(file => file.LogicalPath!, StringComparer.OrdinalIgnoreCase).Any(group => group.Count() != 1))
            throw new IncompleteCapture("Relocation Data contains ambiguous captured identities.");
        var selected = entries.Where(file => file.DeletionState == "Present").OrderBy(file => file.LogicalPath, StringComparer.Ordinal).ToImmutableArray();
        long bytes = 0;
        if (selected.Length > limits.MaxFiles) throw new IncompleteCapture("Relocation Data exceeds its file budget.");
        foreach (var file in selected)
        {
            token.ThrowIfCancellationRequested();
            var relative = RelocationRelative(data, file.LogicalPath!, limits);
            if (file.Bytes < 0 || file.Bytes > limits.MaxCaptureBytes - bytes || file.Sha256.Length != 64 || !file.Sha256.All(char.IsAsciiHexDigit)
                || !InputRules.IsWithin(file.PhysicalPath, OwnedFileRoot(lease)))
                throw new IncompleteCapture("Relocation Data lacks bounded owned captured content identities.");
            bytes += file.Bytes;
            InputRules.SafePath(file.PhysicalPath);
        }
        PortabilizationFiles.CreateNewDirectory(seedRoot);
        foreach (var file in selected)
        {
            token.ThrowIfCancellationRequested();
            var target = Path.Combine(seedRoot, RelocationRelative(data, file.LogicalPath!, limits));
            CopyVerified(file.PhysicalPath, target, file.Sha256, file.Bytes, token);
            if (new FileInfo(target).Length != file.Bytes) throw new IncompleteCapture("A captured relocation Data length changed during staging.");
        }
        return new(source, data, Path.Combine(relocatedPackage, "Data"), seedRoot, selected);
    }

    internal static void VerifyRelocationData(RelocationDataManifest manifest, SandboxCaptureLease lease,
        SandboxCaptureCheckpoint observed, PortabilizationLimits limits, CancellationToken token = default)
    {
        token.ThrowIfCancellationRequested();
        RequireRelocationCheckpoint(lease, manifest.Source); RequireRelocationCheckpoint(lease, observed);
        if (ReferenceEquals(manifest.Source, observed) || observed.CapturedAt < manifest.Source.CapturedAt || manifest.Files.IsDefault)
            throw new IncompleteCapture("The relocation Data checkpoint is not a new same-lease observation.");
        var expected = new Dictionary<string, SandboxCapturedFile>(StringComparer.OrdinalIgnoreCase);
        long bytes = 0;
        foreach (var file in manifest.Files)
        {
            token.ThrowIfCancellationRequested();
            var relative = RelocationRelative(manifest.SourceDataRoot, file.LogicalPath!, limits);
            if (file.DeletionState != "Present" || file.Bytes < 0 || file.Bytes > limits.MaxCaptureBytes - bytes
                || !expected.TryAdd(relative, file) || expected.Count > limits.MaxFiles)
                throw new IncompleteCapture("The immutable relocation Data manifest is inconsistent or over budget.");
            bytes += file.Bytes;
            var staged = Path.Combine(manifest.SeedRoot, relative);
            using var held = PortabilizationFiles.Open(staged);
            if (held.Length != file.Bytes || !PortabilizationFiles.Hash(staged, file.Bytes, token).Equals(file.Sha256, StringComparison.OrdinalIgnoreCase))
                throw new IncompleteCapture("The relocation Data seed changed during boxed transport.");
        }
        var seedSeen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        int seedEntries = 0;
        void CheckSeed(string directory, int depth)
        {
            token.ThrowIfCancellationRequested();
            if (depth > limits.MaxDepth) throw new IncompleteCapture("The relocation seed exceeds its depth budget.");
            InputRules.SafePath(directory);
            foreach (var path in Directory.EnumerateFileSystemEntries(directory))
            {
                token.ThrowIfCancellationRequested();
                InputRules.SafePath(path);
                if (++seedEntries > limits.MaxFiles) throw new IncompleteCapture("The relocation Data seed exceeds its entry budget.");
                if (Directory.Exists(path)) { CheckSeed(path, depth + 1); continue; }
                var relative = Path.GetRelativePath(manifest.SeedRoot, path);
                if (!seedSeen.Add(relative) || !expected.ContainsKey(relative) || seedSeen.Count > limits.MaxFiles)
                    throw new IncompleteCapture("The relocation Data seed contains unexpected or duplicate files.");
            }
        }
        CheckSeed(manifest.SeedRoot, 0);
        if (seedSeen.Count != expected.Count) throw new IncompleteCapture("The relocation Data seed lost an expected file.");
        var selectedActual = new List<SandboxCapturedFile>();
        foreach (var file in observed.Files)
        {
            token.ThrowIfCancellationRequested();
            if (IsBelow(file.LogicalPath, manifest.DestinationDataRoot)) selectedActual.Add(file);
        }
        var actual = selectedActual.ToArray();
        if (actual.Length != expected.Count) throw new IncompleteCapture("The boxed relocation Data preflight has missing or unexpected files; PAL was not launched.");
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var file in actual)
        {
            token.ThrowIfCancellationRequested();
            var relative = RelocationRelative(manifest.DestinationDataRoot, file.LogicalPath!, limits);
            if (!seen.Add(relative) || file.DeletionState != "Present" || !expected.TryGetValue(relative, out var original)
                || file.Bytes != original.Bytes || !file.Sha256.Equals(original.Sha256, StringComparison.OrdinalIgnoreCase)
                || !InputRules.IsWithin(file.PhysicalPath, OwnedFileRoot(lease)))
                throw new IncompleteCapture("The boxed relocation Data preflight does not match every selected captured byte identity; PAL was not launched.");
            InputRules.SafePath(file.PhysicalPath);
        }
    }

    private static void RequireRelocationCheckpoint(SandboxCaptureLease lease, SandboxCaptureCheckpoint snapshot)
    {
        RequireCapture(snapshot);
        if (snapshot.LeaseId != lease.LeaseId || snapshot.BoxName != lease.BoxName || snapshot.Roots != lease.Roots
            || snapshot.Stage != PortabilizationStage.Validating || !snapshot.Quiescent || snapshot.Files.Any(file => file.LogicalPath == null))
            throw new IncompleteCapture("Relocation Data requires a complete mapped quiescent checkpoint from the same owned lease.");
    }
    private static string RelocationRelative(string root, string path, PortabilizationLimits limits)
    {
        if (path.Split(new[] { '\\', '/' }).Any(part => part is "." or ".."))
            throw new IncompleteCapture("A relocation Data entry uses a noncanonical logical alias.");
        if (!IsBelow(path, root) || string.Equals(Path.GetFullPath(path), Path.GetFullPath(root), StringComparison.OrdinalIgnoreCase))
            throw new IncompleteCapture("A relocation Data entry escapes its exact logical root.");
        InputRules.SafePath(path);
        var relative = Path.GetRelativePath(root, path);
        var parts = relative.Split(new[] { '\\', '/' });
        if (parts.Length > limits.MaxDepth || parts.Any(part => part.Length == 0 || part is "." or ".."))
            throw new IncompleteCapture("A relocation Data path is ambiguous or exceeds its depth budget.");
        return relative;
    }
}