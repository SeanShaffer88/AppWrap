using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using System.Text.Json;

namespace AppWrap.Build;

/// <summary>Redacted local receipts. No source text, usernames, absolute payload paths or network operations.</summary>
public static class BuildRecordStore
{
    internal static string WriteRecipe(string stateDirectory, string reviewedRecipeHash, BuildResult result, IReadOnlyList<AppWrap.Core.Projects.TrustApproval> approvals, RecipeScratchIdentity? scratch = null)
    {
        var directory = Path.Combine(stateDirectory, "BuildRecords"); InputRules.SafePath(directory); Directory.CreateDirectory(directory);
        var path = Path.Combine(directory, "recipe-" + Guid.NewGuid().ToString("N") + ".json");
        using var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.Read);
        JsonSerializer.Serialize(stream, new { schemaVersion = 1, completedUtc = DateTimeOffset.UtcNow, reviewedRecipeHash,
            templatePatchVersion = PinnedInstallerTemplate.PatchVersion, compilerInvocations = CompilerInvocationEvidence.Records,
            runtimeSourceApprovals = approvals, scratch, output = new { name = Path.GetFileName(result.OutputPath), result.Sha256, result.Bytes },
            scope = "Recipe binds exact captured backend/package inventories. Nested wizard compiler invocation is defined by pinned source, not independently process-observed." }, new JsonSerializerOptions { WriteIndented = true });
        stream.Flush(true); return path;
    }
    internal static string Write(string stateDirectory, BuildPlan plan, IReadOnlyList<BuildResult> results)
    {
        var directory = Path.Combine(stateDirectory, "BuildRecords"); InputRules.SafePath(directory); Directory.CreateDirectory(directory);
        var path = Path.Combine(directory, DateTimeOffset.UtcNow.ToString("yyyyMMddTHHmmssfffffff") + "-" + Guid.NewGuid().ToString("N") + ".json");
        using var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.Read);
        JsonSerializer.Serialize(stream, new
        {
            schemaVersion = 1, completedUtc = DateTimeOffset.UtcNow, plan.PlanHash, snapshotRevision = plan.Snapshot.Revision,
            sourceKind = plan.SourceKind.ToString(), source = plan.InputIdentities.Where(i => i.Purpose == "SourceTree").Select(i => new { i.Sha256, i.Bytes }),
            inputs = plan.InputIdentities.Where(i => i.Purpose != "SourceTree").Select(i => new { name = Path.GetFileName(i.Path), i.Purpose, i.Sha256, i.Bytes }),
            authoring = plan.Snapshot.Documents.Select(d => new { d.Id, d.RelativePath, d.Language, sha256 = BuildPlanningService.Hash(d.Text) }),
            outputs = results.Select(r => new { name = Path.GetFileName(r.OutputPath), r.Sha256, r.Bytes }),
            compilerInvocations = CompilerInvocationEvidence.Records,
            compilerExecution = "Pinned offline local tool capture; no signing certificate or implicit download. Arguments use declared path placeholders. Nested wizard NSIS invocation is determined by the pinned modified wizard/template source; it is not independently process-observed.",
            policyDecisions = plan.Diagnostics.Where(d => d.Code == "OrganizationPolicy" || d.Effect != null).Select(d => new { d.Code, severity = d.Severity.ToString(), effect = d.Effect?.ToString() }),
            runtimeSourceApprovals = plan.Snapshot.Approvals.Select(a => new { a.RelativePath, a.Sha256, a.Purpose, a.Scope })
        }, new JsonSerializerOptions { WriteIndented = true });
        stream.Flush(flushToDisk: true); return path;
    }
}
