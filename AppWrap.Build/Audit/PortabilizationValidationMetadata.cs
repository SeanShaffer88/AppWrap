using System.Collections.Immutable;
using System.Security.Cryptography;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Build.Pipeline;

namespace AppWrap.Build.Audit;

public sealed partial class PortabilizationService
{
    private sealed record ControlMetadataReceipt(SandboxCaptureCheckpoint Boundary, SandboxCaptureCheckpoint Observed,
        ValidationRegistryMetadata.Probe Probe, ValidationRegistryMetadata.Receipt State, string LogicalPath, string FileSha256, long FileBytes,
        ImmutableArray<SandboxObservedProcess> ObservedProcesses, DateTimeOffset RunCompletedAt);

    private sealed class ControlMetadataContext(SandboxCaptureLease lease, ValidationRegistryMetadata.Probe probe,
        string evidence, PortabilizationLimits limits, CancellationToken token)
    {
        private readonly HashSet<string> issued = new(StringComparer.OrdinalIgnoreCase);
        internal async Task<ControlMetadataReceipt> Collect(string phase, SandboxCaptureCheckpoint boundary,
            ISandboxCaptureProvider capture, Func<string, IReadOnlyList<string>, Task<SandboxRunOutcome>> run)
        {
            if (issued.Count >= 4 || boundary.LeaseId != lease.LeaseId || boundary.BoxName != lease.BoxName || boundary.Roots != lease.Roots || !boundary.Quiescent)
                throw new IncompleteCapture("The control metadata query does not belong to the bounded current validation lease.");
            using var held = PortabilizationFiles.Open(probe.Executable);
            if (!Convert.ToHexString(SHA256.HashData(held)).Equals(probe.ExecutableSha256, StringComparison.OrdinalIgnoreCase))
                throw new IncompleteCapture("The compiled control metadata probe changed.");
            var outcome = await run(probe.Executable, []).ConfigureAwait(false);
            var completedAt = DateTimeOffset.UtcNow;
            WritePrivate(Path.Combine(evidence, phase + "-metadata-run.private.json"), new
            {
                probe.ExecutableSha256, probe.SourceSha256, completedAt, outcome.ExitCode, outcome.LifetimeComplete,
                outcome.TimedOut, outcome.ForcedTermination, outcome.OwnedProcessObservationsTruncated, outcome.OwnedProcesses
            });
            if (outcome.ExitCode != 0 || outcome.ForcedTermination || outcome.TimedOut || !outcome.LifetimeComplete || outcome.OwnedProcessObservationsTruncated
                || outcome.OwnedProcesses.IsDefaultOrEmpty || outcome.OwnedProcesses.Length > 1024)
                throw new IncompleteCapture("The metadata probe lacks a normal complete owned process lifetime.");
            var snapshot = await capture.CaptureAsync(lease, PortabilizationStage.Validating, token).ConfigureAwait(false);
            if (snapshot.LeaseId != lease.LeaseId || snapshot.BoxName != lease.BoxName || snapshot.Roots != lease.Roots || !snapshot.Quiescent
                || snapshot.CapturedAt < boundary.CapturedAt || snapshot.CapturedAt < completedAt)
                throw new IncompleteCapture("The metadata receipt checkpoint has the wrong lease or chronology.");
            RequireCapture(snapshot);
            WritePrivate(Path.Combine(evidence, phase + "-metadata-checkpoint.private.json"), snapshot);
            var files = snapshot.Files.Where(file => file.LogicalPath != null && IsBelow(file.LogicalPath, probe.Directory)).ToArray();
            if (files.Length > 4 || files.Any(file => file.DeletionState != "Present" || !string.Equals(Path.GetDirectoryName(file.LogicalPath), probe.Directory, StringComparison.OrdinalIgnoreCase)
                || !string.Equals(Path.GetExtension(file.LogicalPath), ".tmp", StringComparison.OrdinalIgnoreCase)))
                throw new IncompleteCapture("The issued metadata directory contains an unexpected or removed entry.");
            var fresh = files.Where(file => !issued.Contains(file.LogicalPath!)).ToArray();
            if (fresh.Length != 1 || fresh[0].Bytes is < 2 or > ValidationRegistryMetadata.MaximumBytes)
                throw new IncompleteCapture("Exactly one new bounded boxed metadata receipt was required.");
            var receiptFile = fresh[0];
            var folder = Path.Combine(evidence, phase + "-control-metadata");
            var bytes = ExportLogicalRegistryReceipt(lease, snapshot, receiptFile.LogicalPath!, folder, limits, token);
            ValidationRegistryMetadata.Receipt state;
            try { state = ValidationRegistryMetadata.Decode(bytes, probe.Requirements, probe.Nonce, probe.ScopeSha256); }
            catch (InvalidDataException) { throw new IncompleteCapture("The complete owned metadata receipt is malformed or outside its declared scope; its exact private bytes were retained."); }
            if (outcome.OwnedProcesses.IsDefaultOrEmpty
                || outcome.OwnedProcesses.Count(process => process.ProcessId == state.ProcessId && process.CreationFileTime == state.CreatedFileTime) != 1
                || outcome.OwnedProcesses.Any(process => process.ProcessId == state.ProcessId && process.CreationFileTime != state.CreatedFileTime))
                throw new IncompleteCapture("The metadata header PID and creation time do not identify exactly one process observed in this owned run.");
            issued.Add(receiptFile.LogicalPath!);
            var result = new ControlMetadataReceipt(boundary, snapshot, probe, state, receiptFile.LogicalPath!, Convert.ToHexString(SHA256.HashData(bytes)), bytes.LongLength,
                outcome.OwnedProcesses, completedAt);
            WritePrivate(Path.Combine(folder, "typed.private.json"), result);
            return result;
        }
    }

    private sealed record ControlRestorationProof(SandboxCaptureCheckpoint Before, SandboxCaptureCheckpoint After,
        ControlMetadataReceipt Baseline, ControlMetadataReceipt Current)
    {
        internal bool Covers(SandboxCaptureCheckpoint before, SandboxCaptureCheckpoint after, SandboxCapturedRegistryValue value)
        {
            if (!ReferenceEquals(before, Before) || !ReferenceEquals(after, After) || before.LeaseId != after.LeaseId || before.BoxName != after.BoxName || before.Roots != after.Roots
                || value.View is not ("Registry32" or "Registry64" or "Shared")) return false;
            string key; try { key = LogicalRegistryExport.Branch(value.LogicalKeyPath); } catch (InvalidDataException) { return false; }
            return Baseline.Probe.Requirements.Any(requirement => (key == requirement.Key || requirement.BackupLeaf && key.StartsWith(requirement.Key + "\\", StringComparison.Ordinal))
                && ValidationRegistryMetadata.RestoredAbsent(Baseline.Probe.Requirements, Baseline.State, Current.State, requirement.Key, value.View));
        }
    }

    private static ControlRestorationProof VerifyControlRestoration(SandboxCaptureLease lease,
        SandboxCaptureCheckpoint before, SandboxCaptureCheckpoint after, LogicalRestorationProof appProof,
        ControlMetadataReceipt baseline, ControlMetadataReceipt current, SandboxieProvider? bootstrapIssuer = null)
    {
        if (!ReferenceEquals(appProof.Baseline, before) || !ReferenceEquals(appProof.After, after)
            || !ReferenceEquals(baseline.Boundary, before) || !ReferenceEquals(current.Boundary, after)
            || !ReferenceEquals(baseline.Probe, current.Probe) || baseline.LogicalPath.Equals(current.LogicalPath, StringComparison.OrdinalIgnoreCase)
            || baseline.State.ProcessId == current.State.ProcessId && baseline.State.CreatedFileTime == current.State.CreatedFileTime
            || baseline.Observed.CapturedAt > after.CapturedAt || current.Observed.CapturedAt < after.CapturedAt
            || baseline.State.Nonce != current.State.Nonce || baseline.State.ScopeSha256 != current.State.ScopeSha256
            || baseline.State.Rows.Any(row => row.State == ValidationRegistryMetadata.State.Error)
            || current.State.Rows.Any(row => row.State == ValidationRegistryMetadata.State.Error))
            throw new IncompleteCapture("Control metadata restoration is missing its complete original lease, phase, path or compiler-context binding.");
        foreach (var checkpoint in new[] { before, after, baseline.Observed, current.Observed })
        {
            if (checkpoint.LeaseId != lease.LeaseId || checkpoint.BoxName != lease.BoxName || checkpoint.Roots != lease.Roots || !checkpoint.Quiescent)
                throw new IncompleteCapture("Control metadata evidence belongs to another or nonquiescent lease.");
            RequireCapture(checkpoint);
        }
        foreach (var receipt in new[] { baseline, current })
        {
            if (receipt.State.Nonce != receipt.Probe.Nonce || receipt.State.ScopeSha256 != receipt.Probe.ScopeSha256
                || receipt.State.ScopeSha256 != ValidationRegistryMetadata.ScopeHash(receipt.Probe.Requirements)
                || receipt.RunCompletedAt > receipt.Observed.CapturedAt || receipt.RunCompletedAt < receipt.Boundary.CapturedAt
                || receipt.ObservedProcesses.IsDefaultOrEmpty || receipt.ObservedProcesses.Length > 1024
                || receipt.ObservedProcesses.Count(process => process.ProcessId == receipt.State.ProcessId && process.CreationFileTime == receipt.State.CreatedFileTime) != 1
                || receipt.ObservedProcesses.Any(process => process.ProcessId == receipt.State.ProcessId && process.CreationFileTime != receipt.State.CreatedFileTime))
                throw new IncompleteCapture("Control metadata lacks its exact compiled scope and uniquely observed current PID/creation identity.");
            var matches = receipt.Observed.Files.Where(file => string.Equals(file.LogicalPath, receipt.LogicalPath, StringComparison.OrdinalIgnoreCase)).ToArray();
            if (!Path.IsPathFullyQualified(receipt.LogicalPath) || !Path.IsPathFullyQualified(receipt.Probe.Directory)
                || !string.Equals(Path.GetDirectoryName(receipt.LogicalPath), receipt.Probe.Directory, StringComparison.OrdinalIgnoreCase)
                || !string.Equals(Path.GetExtension(receipt.LogicalPath), ".tmp", StringComparison.OrdinalIgnoreCase)
                || receipt.FileSha256.Length != 64 || !receipt.FileSha256.All(char.IsAsciiHexDigit)
                || receipt.FileBytes is < 2 or > ValidationRegistryMetadata.MaximumBytes || matches.Length != 1
                || matches[0].DeletionState != "Present" || matches[0].Bytes != receipt.FileBytes
                || !matches[0].Sha256.Equals(receipt.FileSha256, StringComparison.OrdinalIgnoreCase)
                || !InputRules.IsWithin(matches[0].PhysicalPath, OwnedFileRoot(lease)))
                throw new IncompleteCapture("The exact metadata receipt path, digest and byte count are not bound to one owned observed file.");
        }
        try { ValidationRegistryMetadata.RequirePost(baseline.Probe.Requirements, baseline.State, current.State); }
        catch (InvalidDataException) { throw new IncompleteCapture("Complete control metadata restoration failed: a query is unknown, a backup leaf remains, or a preexisting ancestor disappeared."); }
        var proof = new ControlRestorationProof(before, after, baseline, current);
        var snapshots = new[] { before, after, baseline.Observed, current.Observed };
        var bootstrap = RequireEngineBootstrapBaseline(bootstrapIssuer, lease, before, snapshots);
        foreach (var checkpoint in snapshots)
        {
            var journal = checkpoint.RegistryDeletionJournal;
            if (journal == null || journal.Mode != RegistryDeletionMode.PackagedValidationV2 || journal.Version != 1 || journal.Records.IsDefault || journal.RawBytes.IsDefault
                || journal.Status is not ("Parsed" or "AbsentBaseline")
                || journal.Status == "AbsentBaseline" && (!journal.Records.IsEmpty || !journal.RawBytes.IsEmpty || journal.Bytes != 0 || journal.Sha256 != null)
                || journal.Status == "Parsed" && (journal.Sha256 == null || journal.Bytes != journal.RawBytes.Length
                    || !Convert.ToHexString(SHA256.HashData(journal.RawBytes.AsSpan())).Equals(journal.Sha256, StringComparison.OrdinalIgnoreCase)))
                throw new IncompleteCapture("The validation checkpoint lacks its complete stable owned V2 journal evidence.");
            if ((ReferenceEquals(checkpoint, after) || ReferenceEquals(checkpoint, current.Observed)) && journal.Status != "Parsed")
                throw new IncompleteCapture("The completed portable lifetime requires its parsed deletion journal.");
            foreach (var record in journal.Records)
            {
                if (record.Scope == SandboxRegistryDeletionScope.EngineBootstrap)
                {
                    if (bootstrap == null || !bootstrap.Records.Contains(record))
                        throw new IncompleteCapture("An engine initialization mask lacks its exact provider-issued pre-PAL baseline binding.");
                    continue; // Only this host-fallback mask; never a physical row or Unknown-view exemption.
                }
                if (record.View is not ("Registry32" or "Registry64" or "Shared")) throw new IncompleteCapture("A journal mask has an unqualified view.");
                var value = new SandboxCapturedRegistryValue(record.LogicalKeyPath, record.ValueName ?? "", "HostFallbackMask", null, record.View);
                bool covered = record.Scope switch
                {
                    SandboxRegistryDeletionScope.AppBranch => appProof.Covers(before, after, value),
                    SandboxRegistryDeletionScope.BackupKey => proof.Covers(before, after, value)
                        && baseline.Probe.Requirements.Any(requirement => requirement.BackupLeaf
                            && (record.LogicalKeyPath == requirement.Key || record.LogicalKeyPath.StartsWith(requirement.Key + "\\", StringComparison.Ordinal))),
                    SandboxRegistryDeletionScope.BackupAncestor => proof.Covers(before, after, value)
                        && baseline.Probe.Requirements.Any(requirement => !requirement.BackupLeaf && requirement.Key == record.LogicalKeyPath),
                    _ => false
                };
                if (!covered) throw new IncompleteCapture("A host-fallback mask lacks exact full application restoration or independently absent-before/absent-after control metadata proof.");
            }
        }
        return proof;
    }

    private static SandboxRegistryEngineBootstrapBaseline? RequireEngineBootstrapBaseline(SandboxieProvider? issuer,
        SandboxCaptureLease lease, SandboxCaptureCheckpoint original, IReadOnlyList<SandboxCaptureCheckpoint> snapshots)
    {
        var baseline = original.RegistryEngineBootstrapBaseline;
        bool observed = snapshots.Any(snapshot => snapshot.RegistryEngineBootstrapBaseline != null
            || snapshot.RegistryDeletionJournal is { } journal && !journal.Records.IsDefault
                && journal.Records.Any(record => record.Scope == SandboxRegistryDeletionScope.EngineBootstrap));
        if (!observed) return null;
        // The Core DTO alone grants nothing: the sealed live provider must still own this exact object.
        bool issued = false;
        if (baseline != null && issuer != null)
        {
            try { issued = issuer.OwnsRegistryEngineBootstrapBaseline(lease, baseline); }
            catch (UserInputException) { /* A foreign/closed lease cannot issue proof. */ }
        }
        if (baseline == null || !issued)
            throw new IncompleteCapture("Engine initialization evidence was not issued by the current owned provider lease.");
        try { ValidateEngineBootstrapBaselineFields(baseline, lease, original, snapshots); }
        catch (InvalidDataException) { throw new IncompleteCapture("The engine initialization baseline changed or lacks its exact original checkpoint, source, journal or record set."); }
        return baseline;
    }

    /// <summary>Pure field consistency only. Production separately requires the live provider's issuance check.</summary>
    internal static void ValidateEngineBootstrapBaselineFields(SandboxRegistryEngineBootstrapBaseline baseline,
        SandboxCaptureLease lease, SandboxCaptureCheckpoint original, IReadOnlyList<SandboxCaptureCheckpoint> snapshots)
    {
        var expected = RegistryDeletionJournal.BootstrapRecords;
        if (baseline.LeaseId != lease.LeaseId || baseline.BoxName != lease.BoxName || baseline.Roots != lease.Roots
            || baseline.EngineIdentity != RegistryDeletionJournal.BootstrapEngineIdentity || baseline.SourceIdentity != RegistryDeletionJournal.BootstrapSourceIdentity
            || baseline.CheckpointId == Guid.Empty || baseline.CheckpointId != original.CheckpointId || baseline.CapturedAt != original.CapturedAt
            || baseline.Records.IsDefault || !baseline.Records.SequenceEqual(expected)
            || !ReferenceEquals(original.RegistryEngineBootstrapBaseline, baseline)
            || original.RegistryDeletionJournal?.Sha256 != baseline.JournalSha256
            || snapshots.Count != 4 || !snapshots.Any(snapshot => ReferenceEquals(snapshot, original))
            || snapshots.Any(snapshot => snapshot.CheckpointId == Guid.Empty)
            || snapshots.Select(snapshot => snapshot.CheckpointId).Distinct().Count() != snapshots.Count)
            throw new InvalidDataException("The fixed engine bootstrap fields do not identify the original checkpoint.");
        foreach (var snapshot in snapshots)
        {
            var journal = snapshot.RegistryDeletionJournal;
            if (!ReferenceEquals(snapshot.RegistryEngineBootstrapBaseline, baseline) || snapshot.LeaseId != lease.LeaseId
                || snapshot.BoxName != lease.BoxName || snapshot.Roots != lease.Roots || snapshot.Stage != PortabilizationStage.Validating
                || !snapshot.Quiescent || snapshot.CapturedAt < baseline.CapturedAt
                || journal == null || journal.Status != "Parsed" || journal.Mode != RegistryDeletionMode.PackagedValidationV2 || journal.Version != 1
                || journal.RawBytes.IsDefault || journal.RawBytes.Length > RegistryDeletionJournal.MaximumBytes || journal.Bytes != journal.RawBytes.Length
                || !string.Equals(Convert.ToHexString(SHA256.HashData(journal.RawBytes.AsSpan())), journal.Sha256, StringComparison.OrdinalIgnoreCase)
                || journal.Records.IsDefault || !journal.Records.Where(record => record.Scope == SandboxRegistryDeletionScope.EngineBootstrap)
                    .OrderBy(record => record.LogicalKeyPath, StringComparer.Ordinal).SequenceEqual(expected))
                throw new InvalidDataException("The exact pre-PAL engine initialization set changed or belongs to another checkpoint/lease.");
        }
    }
}
