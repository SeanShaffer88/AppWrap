using System.Collections.Immutable;
using System.Security.Cryptography;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;

namespace AppWrap.Build.Audit;

public sealed partial class PortabilizationService
{
    private sealed record RegistryBranchRequirement(string Branch, ImmutableArray<string> SentinelNames);
    private sealed record RegistryReceipt(string Branch, string View, string ToolSha256, string FileSha256,
        DateTimeOffset CapturedAt, LogicalRegistryExport.Snapshot State);
    private sealed record LogicalRestorationProof(SandboxCaptureCheckpoint Baseline, SandboxCaptureCheckpoint After,
        ImmutableArray<RegistryReceipt> BeforeReceipts, ImmutableArray<RegistryReceipt> AfterReceipts)
    {
        internal ControlRestorationProof? Controls { get; init; }
        internal bool Covers(SandboxCaptureCheckpoint before, SandboxCaptureCheckpoint after, SandboxCapturedRegistryValue value)
        {
            if (!ReferenceEquals(Baseline, before) || !ReferenceEquals(After, after) || before.LeaseId != after.LeaseId
                || before.BoxName != after.BoxName || before.Roots != after.Roots || value.View is not ("Registry32" or "Registry64" or "Shared")) return false;
            if (Controls?.Covers(before, after, value) == true) return true;
            string key; try { key = LogicalRegistryExport.Branch(value.LogicalKeyPath); } catch (InvalidDataException) { return false; }
            var views = value.View == "Shared" ? new[] { "Registry32", "Registry64" } : new[] { value.View };
            return AfterReceipts.Where(receipt => key == receipt.Branch || key.StartsWith(receipt.Branch + "\\", StringComparison.Ordinal))
                .Select(receipt => receipt.Branch).Distinct(StringComparer.Ordinal).Any(branch => views.All(view =>
                    AfterReceipts.Any(receipt => receipt.Branch == branch && receipt.View == view
                        && BeforeReceipts.Any(original => original.Branch == branch && original.View == view && original.ToolSha256 == receipt.ToolSha256))));
        }
    }

    /// <summary>Per-validation issued paths and evidence; never a public/ambient exclusion authority.</summary>
    private sealed class RegistryReceiptContext(SandboxCaptureLease lease, string evidence, string operation,
        ImmutableArray<RegistryBranchRequirement> requirements, ImmutableArray<QualifiedRegistryExportTool> exporters,
        PortabilizationLimits limits, CancellationToken token)
    {
        private readonly HashSet<string> issued = new(StringComparer.OrdinalIgnoreCase);
        internal bool IsIssued(string? path) => path != null && issued.Contains(path);

        internal void PrepareDirectory(string package)
        {
            if (requirements.Length == 0) return;
            var data = Path.GetFullPath(Path.Combine(package, "Data"));
            var directory = Path.GetFullPath(Path.Combine(data, "AppWrap", "ValidationReceipts", operation));
            if (!InputRules.IsWithin(directory, data) || Directory.Exists(directory) || File.Exists(directory))
                throw new IOException("The issued private receipt parent is not a new contained clone directory.");
            InputRules.SafePath(package); InputRules.SafePath(directory);
            Directory.CreateDirectory(directory); InputRules.SafePath(directory);
        }

        internal async Task<ImmutableArray<RegistryReceipt>> Collect(string package, string phase, SandboxCaptureCheckpoint prior,
            ISandboxCaptureProvider capture, Func<string, IReadOnlyList<string>, Task<SandboxRunOutcome>> run)
        {
            if (requirements.Length == 0) return [];
            var outputs = new List<(RegistryBranchRequirement Requirement, QualifiedRegistryExportTool Tool, string Path, int Index)>();
            for (int index = 0; index < requirements.Length; index++)
            {
                var requirement = requirements[index];
                foreach (var tool in exporters)
                {
                    var path = Path.GetFullPath(Path.Combine(package, "Data", "AppWrap", "ValidationReceipts", operation, phase + "-" + index + "-" + tool.View + ".reg"));
                    if (!issued.Add(path) || prior.Files.Any(file => string.Equals(file.LogicalPath, path, StringComparison.OrdinalIgnoreCase)))
                        throw new IncompleteCapture("An issued boxed registry receipt path is occupied or repeated.");
                    using var held = PortabilizationFiles.Open(tool.Path);
                    if (held.Length != tool.Bytes || Convert.ToHexString(SHA256.HashData(held)) != tool.Sha256)
                        throw new IncompleteCapture("A qualified OS registry exporter changed before its boxed invocation.");
                    token.ThrowIfCancellationRequested();
                    await run(tool.Path, ["EXPORT", requirement.Branch, path, "/y"]).ConfigureAwait(false);
                    outputs.Add((requirement, tool, path, index));
                }
            }
            var snapshot = await Checkpoint(capture, lease, PortabilizationStage.Validating, evidence, phase + "-registry-receipts", token).ConfigureAwait(false);
            RequireCapture(snapshot);
            var result = ImmutableArray.CreateBuilder<RegistryReceipt>();
            foreach (var output in outputs)
            {
                var folder = Path.Combine(evidence, "registry-receipts", operation, phase + "-" + output.Index + "-" + output.Tool.View);
                try
                {
                    var bytes = ExportLogicalRegistryReceipt(lease, snapshot, output.Path, folder, limits, token);
                    var decoded = LogicalRegistryExport.Decode(bytes, output.Requirement.Branch);
                    var receipt = new RegistryReceipt(output.Requirement.Branch, output.Tool.View, output.Tool.Sha256,
                        Convert.ToHexString(SHA256.HashData(bytes)), snapshot.CapturedAt, decoded);
                    WritePrivate(Path.Combine(folder, "typed.private.json"), receipt);
                    result.Add(receipt);
                }
                catch (IOException) { throw new IncompleteCapture("The issued logical registry receipt is missing, malformed, unsupported, changed or could not be retained privately; available recovery evidence was preserved."); }
            }
            return result.ToImmutable();
        }

        internal LogicalRestorationProof Verify(SandboxCaptureCheckpoint before, SandboxCaptureCheckpoint after,
            ImmutableArray<RegistryReceipt> baseline, ImmutableArray<RegistryReceipt> current, string sentinelData)
        {
            if (baseline.Length != requirements.Length * 2 || current.Length != requirements.Length * 2)
                throw new IncompleteCapture("Logical restoration lacks its exact two-view receipt set.");
            if (before.LeaseId != lease.LeaseId || after.LeaseId != lease.LeaseId || before.BoxName != lease.BoxName || after.BoxName != lease.BoxName
                || before.Roots != lease.Roots || after.Roots != lease.Roots || !before.Quiescent || !after.Quiescent)
                throw new IncompleteCapture("Logical restoration evidence belongs to a different checkpoint pair.");
            foreach (var requirement in requirements)
                foreach (var view in new[] { "Registry32", "Registry64" })
                {
                    var tool = exporters.SingleOrDefault(exporter => exporter.View == view);
                    var original = baseline.SingleOrDefault(receipt => receipt.Branch == requirement.Branch && receipt.View == view);
                    var restored = current.SingleOrDefault(receipt => receipt.Branch == requirement.Branch && receipt.View == view);
                    if (tool == null || original == null || restored == null || original.State.AuthorizedBranch != requirement.Branch || restored.State.AuthorizedBranch != requirement.Branch
                        || original.ToolSha256 != tool.Sha256 || original.ToolSha256 != restored.ToolSha256 || original.CapturedAt < before.CapturedAt
                        || original.CapturedAt > after.CapturedAt || restored.CapturedAt < after.CapturedAt
                        || requirement.SentinelNames.Any(name => !LogicalRegistryExport.Restored(original.State, restored.State, name, sentinelData)))
                        throw new IncompleteCapture("The complete typed logical boxed registry branch or its exact sentinel was not restored in both qualified views.");
                }
            return new(before, after, baseline, current);
        }
    }

    internal static byte[] ExportLogicalRegistryReceipt(SandboxCaptureLease lease, SandboxCaptureCheckpoint checkpoint,
        string issuedLogicalPath, string privateFolder, PortabilizationLimits limits, CancellationToken token)
    {
        if (checkpoint.LeaseId != lease.LeaseId || checkpoint.BoxName != lease.BoxName || checkpoint.Roots != lease.Roots || !checkpoint.Quiescent)
            throw new IOException("Registry receipt checkpoint is not bound to the current owned lease.");
        var matches = checkpoint.Files.Where(file => string.Equals(file.LogicalPath, issuedLogicalPath, StringComparison.OrdinalIgnoreCase)).ToArray();
        if (matches.Length != 1 || matches[0].DeletionState != "Present" || matches[0].Bytes is < 2 or > LogicalRegistryExport.MaximumBytes)
            throw new IOException("The exact issued boxed registry receipt is missing, ambiguous or outside its byte bound.");
        var file = matches[0];
        if (!InputRules.IsWithin(file.PhysicalPath, OwnedFileRoot(lease))) throw new IOException("A registry receipt physical source escaped its owned box.");
        // Reuse the existing positively owned checkpoint/path/hash/resource export boundary.
        ExportPayload(lease, checkpoint with { Files = [file] }, Path.GetDirectoryName(issuedLogicalPath)!, privateFolder, limits, token);
        var copy = Path.Combine(privateFolder, Path.GetFileName(issuedLogicalPath));
        using var stream = PortabilizationFiles.Open(copy);
        if (stream.Length != file.Bytes) throw new IOException("Registry receipt byte count changed during private export.");
        var bytes = new byte[checked((int)stream.Length)]; stream.ReadExactly(bytes);
        if (Convert.ToHexString(SHA256.HashData(bytes)) != file.Sha256.ToUpperInvariant()) throw new IOException("Registry receipt digest changed during private export.");
        return bytes;
    }
}
