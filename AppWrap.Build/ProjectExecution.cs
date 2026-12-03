using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Projects;

namespace AppWrap.Build;

public sealed partial class BuildService
{
    public static Task<BuildResult> PublishPreparedArtifactAsync(string artifact, OutputIdentity reviewedOutput, CancellationToken token = default)
    {
        InputRules.SafePath(artifact); InputRules.SafePath(reviewedOutput.Path);
        if (BuildPlanningService.IsProtectedDestination(reviewedOutput.Path)) throw new UserInputException("Choose a destination outside protected folders.");
        return PublishSingleAsync(PrepareArtifact(artifact, reviewedOutput.Path), new(reviewedOutput.Path, reviewedOutput.Exists, false, reviewedOutput.Hash, reviewedOutput.Bytes), token);
    }
    public Task<IReadOnlyList<BuildResult>> ExecutePlanAsync(BuildPlan plan, CancellationToken token = default) => ExecutePlanAsync(plan, [], token);

    public async Task<IReadOnlyList<BuildResult>> ExecutePlanAsync(BuildPlan plan, IReadOnlyCollection<string> approvedOutputPaths,
        CancellationToken token = default, IProgress<BatchBuildPhase>? progress = null)
    {
        var refreshed = await new BuildPlanningService(baseDirectory, stateDirectory).CreatePlanAsync(plan.Snapshot, token).ConfigureAwait(false);
        if (!refreshed.CanBuild || refreshed.Plan!.PlanHash != plan.PlanHash) throw new UserInputException("Source files, tools, assets or destinations changed after review. Create and review a new build plan.");
        // Only fresh canonical inputs are executed; mutable objects exposed by a caller's plan cannot affect execution.
        var frozen = refreshed.Plan; var frozenInputs = frozen.Inputs;
        foreach (var output in frozen.Outputs)
            if (output.Exists && !approvedOutputPaths.Any(p => BuildPlanningService.Same(p, output.Path))) throw new UserInputException("Review replacement of the existing output: " + output.Path);
        foreach (var path in approvedOutputPaths)
            if (!frozen.Outputs.Any(o => BuildPlanningService.Same(o.Path, path))) throw new UserInputException("Replacement approval does not belong to this build plan.");
        var workRoot = frozen.ScratchRoot; InputRules.SafePath(workRoot); token.ThrowIfCancellationRequested(); Directory.CreateDirectory(workRoot);
        var stage = Path.Combine(workRoot, "appwrap-build-" + Guid.NewGuid().ToString("N"));
        var workspace = new OwnedBuildWorkspace(workRoot, stage);
        Core.TestHarness.CleanupOutcome? scratchCleanup = null;

        IReadOnlyList<BuildResult>? completed = null; Exception? failure = null; bool retained = false;
        try
        {
            using var invocationEvidence = workspace.Initialize(token, () => CompilerInvocationEvidence.Begin((stage, "{scratch}"), (frozen.Snapshot.SourceRoot, "{source}"), (baseDirectory, "{appwrap}"), (stateDirectory, "{state}")));
            var payload = Path.Combine(stage, "payload");
            await Task.Run(() => Snapshot(frozen.Snapshot.SourceRoot, payload, token), token).ConfigureAwait(false);
            var capturedSource = SourceSnapshot.Compute(payload, token);
            var sourceIdentity = frozen.InputIdentities.Single(i => i.Purpose == "SourceTree");
            if (capturedSource.Sha256 != sourceIdentity.Sha256 || capturedSource.TotalBytes != sourceIdentity.Bytes) throw new UserInputException("The source changed while it was captured. Review a new plan.");
            var branding = await BrandingAssets.CaptureAsync(frozenInputs[0], stage, payload, token).ConfigureAwait(false);
            foreach (var capture in new[] { branding.ApplicationIcon, branding.SetupIcon, branding.Sidebar }.Where(i => i != null).Distinct())
            {
                var expected = frozen.InputIdentities.SingleOrDefault(i => i.Purpose == "Image" && BuildPlanningService.Same(i.Path, capture!.OriginalReference));
                if (expected == null || !expected.Sha256.Equals(capture!.Sha256, StringComparison.OrdinalIgnoreCase) || expected.Bytes != capture.Bytes) throw new UserInputException("An image changed while captured. Review a new build plan.");
            }
            // Recheck original images after capture too. Branding retains the capture's own hash in its recipe.
            foreach (var image in frozen.InputIdentities.Where(i => i.Purpose == "Image")) VerifyIdentity(image);
            var backendBase = Path.Combine(stage, "tools");
            foreach (var relative in frozenInputs.Select(i => i.Mode == OutputMode.Standard ? "innosetup" : "portableapps")
                .Concat(frozenInputs.Any(i => i.Profile?.ExecutionKind == Core.PortableProfiles.PortableExecutionKind.Pal) ? ["pal"] : Array.Empty<string>()).Distinct())
            {
                var original = Path.Combine(baseDirectory, "third_party", relative); var capture = Path.Combine(backendBase, "third_party", relative);
                await Task.Run(() => Snapshot(original, capture, token), token).ConfigureAwait(false);
                var capturedTree = SourceSnapshot.Compute(capture, token); var expectedTree = frozen.InputIdentities.Single(i => i.Purpose == "ToolTree" && BuildPlanningService.Same(i.Path, original));
                if (capturedTree.Sha256 != expectedTree.Sha256 || capturedTree.TotalBytes != expectedTree.Bytes) throw new UserInputException("A backend changed while captured; create a new plan.");
                foreach (var identity in frozen.InputIdentities.Where(i => i.Purpose == "Tool" && InputRules.IsWithin(i.Path, original)))
                    VerifyIdentity(identity with { Path = Path.Combine(capture, Path.GetRelativePath(original, identity.Path)) });
            }
            if (frozenInputs.Any(i => i.Profile?.ExecutionKind == Core.PortableProfiles.PortableExecutionKind.Pal))
                PinnedPalIniReaderAdapter.Apply(PalCompiler.BackendRoot(backendBase));
            foreach (var document in frozen.Snapshot.Documents)
            {
                var path = Path.GetFullPath(Path.Combine(payload, document.RelativePath));
                if (!InputRules.IsWithin(path, payload)) throw new UserInputException("Authoring path escaped the capture.");
                Directory.CreateDirectory(Path.GetDirectoryName(path)!); await File.WriteAllTextAsync(path, document.Text, token).ConfigureAwait(false);
            }
            progress?.Report(BatchBuildPhase.SnapshotCaptured);
            var prepared = new List<PreparedArtifact>(); string? folder = null;
            for (var index = 0; index < frozenInputs.Count; index++)
            {
                var original = frozenInputs[index];
                var input = branding.ApplyTo(original) with { SourceFolder = payload };
                var targetStage = Path.Combine(stage, "target-" + index); Directory.CreateDirectory(targetStage);
                // Standard compilation reads the capture directly; the final portable target may consume it by moving.
                // Only a non-final portable target needs an extra frozen copy.
                var targetPayload = original.Mode == OutputMode.Standard || index == frozenInputs.Count - 1 ? payload : Path.Combine(targetStage, "payload");
                if (targetPayload != payload) await Task.Run(() => Snapshot(payload, targetPayload, token), token).ConfigureAwait(false);
                var compiled = await new BuildService(backendBase, stateDirectory).PrepareAsync(input, targetPayload, targetStage, token).ConfigureAwait(false);
                if (input.Mode == OutputMode.PafPackage) folder = compiled;
                else prepared.Add(PrepareArtifact(compiled, original.OutputPath));
                progress?.Report(input.Mode == OutputMode.Standard ? BatchBuildPhase.StandardPrepared : BatchBuildPhase.PortablePrepared);
            }
            token.ThrowIfCancellationRequested();
            if (folder != null)
            {
                var identity = frozen.Outputs.Single(); var hash = SourceSnapshot.Compute(folder, token);
                if (hash.Truncated || hash.Sha256 == null) throw new UserInputException("The prepared folder exceeds verification bounds.");
                var published = await FolderArtifactPublisher.PublishAsync(folder, hash.Sha256, hash.TotalBytes, identity.Path,
                    new(identity.Path, identity.Exists, identity.Sha256), token).ConfigureAwait(false);
                completed = [published.Result];
            }
            else if (prepared.Count == 2)
            {
                var published = await BatchArtifactPublisher.PublishAsync(prepared.ToArray(), frozen.Outputs.Select(o => new OutputIdentity(o.Path, o.Exists, o.Sha256, o.Bytes)).ToArray(), token).ConfigureAwait(false);
                completed = published.Results;
            }
            else completed = [await PublishSingleAsync(prepared.Single(), frozen.Outputs.Single(), token).ConfigureAwait(false)];
            try
            {
                var recordPath = BuildRecordStore.Write(stateDirectory, frozen, completed);
                completed = completed.Select(r => r with { BuildRecordPath = recordPath }).ToArray();
            }
            catch (Exception recordError) when (recordError is IOException or UnauthorizedAccessException or UserInputException)
            { completed = completed.Select(r => r with { CleanupWarning = string.Join("\n", new[] { r.CleanupWarning, "The package was published, but its local build record could not be saved: " + recordError.Message }.Where(s => s != null)) }).ToArray(); }
        }
        catch (Exception error) { failure = error; }
        finally
        {
            scratchCleanup = workspace.Cleanup();
            retained = scratchCleanup.RetainedPaths.Count != 0;

        }
        if (failure != null)
        {
            if (workspace.Created && retained) OperationCleanup.Attach(failure, scratchCleanup!);
            else if (workspace.Created) OperationCleanup.RecordOwnedTreeCleanup(failure, stage, scratchCleanup!);
            System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(failure).Throw();
        }
        return retained ? completed!.Select(r => r with { CleanupWarning = string.Join("\n", new[] { r.CleanupWarning, "Temporary build files remain at: " + stage, string.Join("\n", scratchCleanup!.Warnings) }.Where(s => s != null)) }).ToArray() : completed!;
    }

    private static void VerifyIdentity(CapturedInputIdentity identity)
    {
        InputRules.SafePath(identity.Path);
        if (!File.Exists(identity.Path) || new FileInfo(identity.Path).Length != identity.Bytes || OutputIdentity.HashFile(identity.Path) != identity.Sha256)
            throw new UserInputException("A captured input changed: " + identity.Path);
    }

    private static async Task<BuildResult> PublishSingleAsync(PreparedArtifact artifact, ReviewedOutputIdentity reviewed, CancellationToken token)
    {
        var parent = Path.GetDirectoryName(Path.GetFullPath(reviewed.Path))!;
        var pending = Path.Combine(parent, ".appwrap-" + Guid.NewGuid().ToString("N") + ".tmp");
        string? backup = null; bool committed = false;
        var journal = Path.Combine(parent, ".appwrap-publication-" + Guid.NewGuid().ToString("N") + ".json"); bool journalCreated = false; Exception? failure = null;
        BuildResult? result = null;
        try
        {
            await using (var source = File.OpenRead(artifact.Path))
            await using (var destination = new FileStream(pending, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                await source.CopyToAsync(destination, token).ConfigureAwait(false);
                await destination.FlushAsync(token).ConfigureAwait(false);
                destination.Flush(flushToDisk: true);
            }
            if (OutputIdentity.HashFile(pending) != artifact.Hash) throw new IOException("Prepared output hash mismatch.");
            token.ThrowIfCancellationRequested();
            var expected = new OutputIdentity(reviewed.Path, reviewed.Exists, reviewed.Sha256, reviewed.Bytes); expected.Verify();
            if (reviewed.Exists) backup = Path.Combine(parent, ".appwrap-" + Guid.NewGuid().ToString("N") + ".backup");
            PublicationRecovery.Write(journal, "Prepared", [new(reviewed.Path, pending, backup, reviewed.Exists, reviewed.Sha256, artifact.Hash, artifact.Bytes) { OriginalBytes = reviewed.Exists ? reviewed.Bytes : null }]); journalCreated = true;
            if (reviewed.Exists)
            {
                File.Move(reviewed.Path, backup!);
                if (OutputIdentity.HashFile(backup!) != reviewed.Sha256) throw new IOException("The previous output changed; its preserved backup is retained at: " + backup);
            }
            File.Move(pending, reviewed.Path); committed = true;
            string? warning = null;
            if (backup != null) { try { File.Delete(backup); backup = null; } catch (IOException) { warning = "The prior output backup remains at: " + backup + "; recovery map: " + journal; } catch (UnauthorizedAccessException) { warning = "The prior output backup remains at: " + backup + "; recovery map: " + journal; } }
            result = new(reviewed.Path, artifact.Hash, artifact.Bytes, warning);
        }
        catch (Exception error)
        {
            failure = error;
            if (!committed && backup != null && !File.Exists(reviewed.Path))
            { try { File.Move(backup, reviewed.Path); backup = null; } catch (Exception restore) when (restore is IOException or UnauthorizedAccessException) { OperationCleanup.Attach(error, new("Incomplete", [backup!], [restore.Message])); } }
            throw;
        }
        finally
        {
            var retained = new List<string>();
            try { if (File.Exists(pending)) File.Delete(pending); } catch (IOException) { retained.Add(pending); } catch (UnauthorizedAccessException) { retained.Add(pending); }
            if (backup != null && File.Exists(backup)) retained.Add(backup);
            if (journalCreated)
            {
                if (retained.Count == 0) { try { File.Delete(journal); } catch (IOException) { retained.Add(journal); } catch (UnauthorizedAccessException) { retained.Add(journal); } }
                else retained.Add(journal);
            }
            if (failure != null && retained.Count != 0) OperationCleanup.Attach(failure, new("Incomplete", retained, ["Review the durable publication map before recovery."]));
            if (failure == null && retained.Count != 0 && result != null) result = result with { CleanupWarning = "Publication completed; recovery files remain at: " + string.Join(", ", retained) };
        }
        return result!;
    }
}
