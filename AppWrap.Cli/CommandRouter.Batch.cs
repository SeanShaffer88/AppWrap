using System.Text.Json;
using System.Text.Json.Nodes;
using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.BuildPlanning;

namespace AppWrap.Cli;

public static partial class CommandRouter
{
    private static async Task<CliResult> BuildBatchAsync(CliInvocation invocation, CliEnvironment environment, CancellationToken token)
    {
        var manifest = MultiProjectBuildManifest.Load(invocation.Positionals[0]);
        if (invocation.Has("continue-on-error")) manifest = new(manifest.ManifestPath, manifest.Items, continueOnError: true);
        var approvals = ReadBatchSourceApprovals(invocation.Value("approve-sources"), manifest);
        var service = new MultiProjectBatchService(environment.BaseDirectory, environment.StateDirectory);
        var prepared = await service.PrepareAsync(manifest, (item, cancellation) => Task.Run(() =>
        {
            cancellation.ThrowIfCancellationRequested();
            if (!File.Exists(item.ProjectFilePath)) throw new UserInputException("Saved batch project does not exist: " + item.ProjectFilePath);
            var session = OpenProjectTarget(item.ProjectFilePath); session.DiscoverSourceIncludes();
            ApplySourceApprovals(session, approvals.GetValueOrDefault(item.Id));
            return session.CreateSnapshot();
        }, cancellation), token).ConfigureAwait(false);
        var result = new CliResult { Command = invocation.CommandKey };
        var itemData = prepared.Items.Select(item => new JsonObject
        {
            ["id"] = item.Item.Id, ["projectFilePath"] = item.Item.ProjectFilePath,
            ["planHash"] = item.Planning.Plan?.PlanHash, ["revision"] = item.Snapshot?.Revision,
            ["status"] = item.PreparationFailure is OperationCanceledException ? "Cancelled" : item.PreparationNotRun || item.CanBuild ? "NotRun" : "ValidationFailed",
            ["eligible"] = item.CanBuild, ["outputs"] = JsonSerializer.SerializeToNode(item.Planning.Plan?.Outputs),
            ["diagnostics"] = JsonSerializer.SerializeToNode(item.Planning.Diagnostics),
            ["reviewRequests"] = item.Snapshot == null ? null : JsonSerializer.SerializeToNode(SourceReviewRequests(item.Snapshot))
        }).ToArray();
        result.Data = new JsonObject
        {
            ["manifest"] = manifest.ManifestPath, ["dryRun"] = invocation.DryRun,
            ["continueOnError"] = manifest.ContinueOnError, ["atomicAcrossProjects"] = false,
            ["globalDiagnostics"] = JsonSerializer.SerializeToNode(prepared.GlobalDiagnostics),
            ["items"] = new JsonArray(itemData.Select(i => (JsonNode)i).ToArray())
        };
        foreach (var diagnostic in prepared.GlobalDiagnostics.Concat(prepared.Items.SelectMany(i => i.Planning.Diagnostics)))
            result.Diagnostics.Add(new CliDiagnostic(diagnostic.Severity.ToString().ToLowerInvariant(), diagnostic.Code, diagnostic.Path, null, null, diagnostic.Message, diagnostic.Hint));
        if (invocation.DryRun)
        {
            var valid = !prepared.WasCancelled && !prepared.HasGlobalErrors && prepared.Items.All(i => i.CanBuild);
            result.ExitCode = prepared.WasCancelled ? 4 : valid ? 0 : 3;
            result.Lines.Add(prepared.WasCancelled ? "Batch preparation cancelled; nothing was written or executed." : valid ? "Batch preflight passed; nothing was written or executed." : "Batch preflight found errors; nothing was written or executed.");
            AddDiagnosticLines(result); return result;
        }
        var replacements = new Dictionary<string, MultiProjectOutputApproval>(StringComparer.Ordinal);
        if (invocation.Has("overwrite"))
            foreach (var item in prepared.Items.Where(i => i.CanBuild))
            {
                var plan = item.Planning.Plan!;
                replacements.Add(item.Item.Id, new(plan.PlanHash, Array.AsReadOnly(plan.Outputs.Where(o => o.Exists).ToArray())));
            }
        var executed = await service.ExecuteAsync(prepared, replacements, token, environment.Verbose == null ? null
            : new SynchronousProgress<MultiProjectBuildProgress>(p => environment.Verbose($"batch {p.ItemIndex + 1}/{p.ItemCount} {p.ItemId}: {p.Phase}"))).ConfigureAwait(false);
        for (var index = 0; index < executed.Items.Count; index++)
        {
            var item = executed.Items[index]; var data = itemData[index];
            data["status"] = item.Status.ToString(); data["outputs"] = JsonSerializer.SerializeToNode(item.Outputs);
            data["failure"] = item.Failure?.Message; data["failureType"] = item.Failure?.GetType().Name;
            data["failureDetails"] = item.Failure is BuildFailureException buildFailure ? buildFailure.Details : null;
            data["failureEvidence"] = item.Failure == null ? null : FailureEvidence(item.Failure);
            data["cleanup"] = JsonSerializer.SerializeToNode(item.Cleanup);
            result.Lines.Add(item.ItemId + ": " + item.Status + (item.Failure == null ? "" : " — " + item.Failure.Message));
            foreach (var output in item.Outputs) result.Lines.Add("  Built " + output.OutputPath + " (sha256 " + output.Sha256 + ")");
        }
        result.Data["globalDiagnostics"] = JsonSerializer.SerializeToNode(executed.GlobalDiagnostics);
        result.Data["retainedPaths"] = JsonSerializer.SerializeToNode(executed.RetainedPaths);
        result.Data["cleanupWarnings"] = JsonSerializer.SerializeToNode(executed.CleanupWarnings);
        result.ExitCode = executed.Succeeded ? 0 : executed.Items.Any(i => i.Status is MultiProjectBuildStatus.Succeeded or MultiProjectBuildStatus.Failed or MultiProjectBuildStatus.Cancelled)
            || executed.GlobalDiagnostics.Any(d => d.Code == "BatchCancelled") ? 4 : 3;
        if (result.ExitCode != 0) result.Error = result.ExitCode == 3 ? "Batch preflight prevented execution." : "Batch did not complete every project; inspect per-item results and retained paths.";
        AddDiagnosticLines(result); return result;
    }

    private static IReadOnlyDictionary<string, string> ReadBatchSourceApprovals(string? json, MultiProjectBuildManifest manifest)
    {
        var result = new Dictionary<string, string>(StringComparer.Ordinal);
        if (json == null) return result;
        if (System.Text.Encoding.UTF8.GetByteCount(json) > MultiProjectBuildManifest.MaximumBytes) throw new CliUsageException("Batch source approvals exceed 4 MiB.", "batch");
        try
        {
            using var document = JsonDocument.Parse(json, new JsonDocumentOptions { MaxDepth = 32 });
            if (document.RootElement.ValueKind != JsonValueKind.Object) throw new JsonException("Expected an object keyed by exact batch item ID.");
            foreach (var property in document.RootElement.EnumerateObject())
            {
                if (!manifest.Items.Any(i => i.Id.Equals(property.Name, StringComparison.Ordinal)) || !result.TryAdd(property.Name, property.Value.GetRawText()))
                    throw new JsonException("Approval item ID is unknown or duplicated: " + property.Name);
                _ = ReadApprovalArguments(result[property.Name]);
            }
            return result;
        }
        catch (JsonException error) { throw new CliUsageException("--approve-sources must map batch IDs to explicit approval arrays: " + error.Message, "batch"); }
    }
}
