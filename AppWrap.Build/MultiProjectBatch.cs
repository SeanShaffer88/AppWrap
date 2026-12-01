using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Projects;
using AppWrap.Core.TestHarness;

namespace AppWrap.Build;

public enum MultiProjectBuildStatus { Succeeded, Failed, ValidationFailed, Cancelled, NotRun }
public sealed record MultiProjectBuildProgress(string ItemId, int ItemIndex, int ItemCount, string Phase);
public sealed record MultiProjectItemResult(string ItemId, MultiProjectBuildStatus Status, IReadOnlyList<BuildResult> Outputs,
    IReadOnlyList<BuildDiagnostic> Diagnostics, Exception? Failure = null, CleanupOutcome? Cleanup = null);
public sealed record MultiProjectBuildResult(IReadOnlyList<MultiProjectItemResult> Items, IReadOnlyList<BuildDiagnostic> GlobalDiagnostics)
{
    public bool Succeeded => Items.Count > 0 && Items.All(i => i.Status == MultiProjectBuildStatus.Succeeded);
    public IReadOnlyList<string> RetainedPaths => Array.AsReadOnly(Items.SelectMany(i => i.Cleanup?.RetainedPaths ?? []).Distinct(StringComparer.OrdinalIgnoreCase).ToArray());
    public IReadOnlyList<string> CleanupWarnings => Array.AsReadOnly(Items.SelectMany(i => i.Cleanup?.Warnings ?? [])
        .Concat(Items.SelectMany(i => i.Outputs).Select(o => o.CleanupWarning).OfType<string>().Where(w => !string.IsNullOrWhiteSpace(w))).ToArray());
}

/// <summary>Prepares every project before execution. Publication remains atomic per project, not across projects.</summary>
public sealed class MultiProjectBatchService(string baseDirectory, string stateDirectory)
{
    public async Task<PreparedMultiProjectBuild> PrepareAsync(MultiProjectBuildManifest manifest,
        Func<MultiProjectBuildItem, CancellationToken, Task<ProjectSnapshot>> snapshotProvider, CancellationToken token = default)
    {
        ArgumentNullException.ThrowIfNull(manifest); ArgumentNullException.ThrowIfNull(snapshotProvider);
        var items = new List<PreparedMultiProjectItem>();
        var planner = new BuildPlanningService(baseDirectory, stateDirectory);
        foreach (var item in manifest.Items)
        {
            if (items.Any(i => i.PreparationFailure is OperationCanceledException))
            { items.Add(new(item, null, new(null, []), PreparationNotRun: true)); continue; }
            ProjectSnapshot? snapshot = null;
            try
            {
                token.ThrowIfCancellationRequested();
                snapshot = await snapshotProvider(item, token).ConfigureAwait(false) ?? throw new UserInputException("The batch snapshot adapter returned no project.");
                var plan = await planner.CreatePlanAsync(snapshot, token).ConfigureAwait(false);
                items.Add(new(item, snapshot, plan, DeclaredScratchRoot: snapshot.Authoring.ScratchRoot ?? Path.Combine(stateDirectory, "Builds")));
            }
            catch (OperationCanceledException error)
            { items.Add(new(item, snapshot, new(null, [new("BatchPreparationCancelled", BuildDiagnosticSeverity.Warning, "Batch preparation was cancelled; no project executed.")]), error)); }
            catch (Exception error)
            {
                items.Add(new(item, snapshot, new(null, Array.AsReadOnly(new[] { new BuildDiagnostic("BatchProjectPreflight", BuildDiagnosticSeverity.Error, error.Message, item.ProjectFilePath) })), error,
                    snapshot?.Authoring.ScratchRoot ?? Path.Combine(stateDirectory, "Builds")));
            }
        }
        return new(manifest, items);
    }

    public Task<MultiProjectBuildResult> ExecuteAsync(PreparedMultiProjectBuild prepared,
        IReadOnlyDictionary<string, MultiProjectOutputApproval> approvedReplacements,
        CancellationToken token = default, IProgress<MultiProjectBuildProgress>? progress = null) =>
        ExecutePreparedAsync(prepared, approvedReplacements,
            (plan, paths, cancellation, itemProgress) => new BuildService(baseDirectory, stateDirectory).ExecutePlanAsync(plan, paths, cancellation, itemProgress), token, progress);

    /// <summary>Host execution adapter seam. Tests may inject an inert executor; production uses ExecuteAsync.</summary>
    public static async Task<MultiProjectBuildResult> ExecutePreparedAsync(PreparedMultiProjectBuild prepared,
        IReadOnlyDictionary<string, MultiProjectOutputApproval> approvedReplacements,
        Func<BuildPlan, IReadOnlyCollection<string>, CancellationToken, IProgress<BatchBuildPhase>?, Task<IReadOnlyList<BuildResult>>> executor,
        CancellationToken token = default, IProgress<MultiProjectBuildProgress>? progress = null)
    {
        ArgumentNullException.ThrowIfNull(prepared); ArgumentNullException.ThrowIfNull(approvedReplacements); ArgumentNullException.ThrowIfNull(executor);
        // Reconstruct the cross-project proof before invoking even an injected executor.
        prepared = new(prepared.Manifest, prepared.Items);
        var replacementPaths = new Dictionary<string, IReadOnlyCollection<string>>(StringComparer.OrdinalIgnoreCase);
        foreach (var pair in approvedReplacements)
        {
            var item = prepared.Items.SingleOrDefault(i => i.Item.Id.Equals(pair.Key, StringComparison.Ordinal))
                ?? throw new UserInputException("Replacement approval names an unknown exact batch item ID: " + pair.Key);
            if (pair.Value == null || pair.Value.Outputs == null || item.Planning.Plan == null || pair.Value.PlanHash != item.Planning.Plan.PlanHash)
                throw new UserInputException("Replacement approvals require the exact eligible prepared plan hash.");
            var unique = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var approval in pair.Value.Outputs)
            {
                if (approval == null || !approval.Exists || !unique.Add(approval.Path) || !item.Planning.Plan.Outputs.Contains(approval))
                    throw new UserInputException("Replacement approval differs from the exact prepared output identity for " + pair.Key + ".");
            }
            replacementPaths.Add(pair.Key, Array.AsReadOnly(pair.Value.Outputs.Select(o => o.Path).ToArray()));
        }
        var results = new List<MultiProjectItemResult>(); var progressWarnings = new List<BuildDiagnostic>();
        var stopped = !prepared.CanExecute; var cancelled = prepared.WasCancelled;
        for (var index = 0; index < prepared.Items.Count; index++)
        {
            var item = prepared.Items[index];
            if (token.IsCancellationRequested) { cancelled = true; stopped = true; }
            if (!item.CanBuild)
            {
                var status = item.PreparationNotRun ? MultiProjectBuildStatus.NotRun : item.PreparationFailure is OperationCanceledException ? MultiProjectBuildStatus.Cancelled : MultiProjectBuildStatus.ValidationFailed;
                results.Add(new(item.Item.Id, status, [], item.Planning.Diagnostics, item.PreparationFailure,
                    item.PreparationFailure == null ? null : OperationCleanup.GetOutcome(item.PreparationFailure)));
                if (!prepared.Manifest.ContinueOnError) stopped = true;
                continue;
            }
            if (stopped)
            {
                results.Add(new(item.Item.Id, MultiProjectBuildStatus.NotRun, [], item.Planning.Diagnostics)); continue;
            }
            Report("Starting");
            try
            {
                var outputs = await executor(item.Planning.Plan!, replacementPaths.GetValueOrDefault(item.Item.Id) ?? [], token,
                    new InlineProgress<BatchBuildPhase>(phase => Report(phase.ToString()))).ConfigureAwait(false);
                results.Add(new(item.Item.Id, MultiProjectBuildStatus.Succeeded, Array.AsReadOnly(outputs.ToArray()), item.Planning.Diagnostics)); Report("Succeeded");
            }
            catch (OperationCanceledException error)
            {
                cancelled = true; stopped = true;
                results.Add(new(item.Item.Id, MultiProjectBuildStatus.Cancelled, [], item.Planning.Diagnostics, error, OperationCleanup.GetOutcome(error))); Report("Cancelled");
            }
            catch (Exception error)
            {
                results.Add(new(item.Item.Id, MultiProjectBuildStatus.Failed, [], item.Planning.Diagnostics, error, OperationCleanup.GetOutcome(error))); Report("Failed");
                if (!prepared.Manifest.ContinueOnError) stopped = true;
            }
            void Report(string phase)
            {
                try { progress?.Report(new(item.Item.Id, index, prepared.Items.Count, phase)); }
                catch (Exception error) { progressWarnings.Add(new("BatchProgressCallback", BuildDiagnosticSeverity.Warning, "Host progress reporting failed: " + error.GetType().Name)); }
            }
        }
        var global = prepared.GlobalDiagnostics.ToList();
        global.AddRange(progressWarnings);
        if (cancelled) global.Add(new("BatchCancelled", BuildDiagnosticSeverity.Warning, "Cancellation stopped future projects; completed outputs remain published."));
        return new(Array.AsReadOnly(results.ToArray()), global.AsReadOnly());
    }
    private sealed class InlineProgress<T>(Action<T> report) : IProgress<T> { public void Report(T value) => report(value); }
}
