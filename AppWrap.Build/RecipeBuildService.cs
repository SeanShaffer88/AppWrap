using AppWrap.Core;
using AppWrap.Core.Projects;

namespace AppWrap.Build;

internal sealed record RecipeScratchIdentity(string RootPathSha256, DateTime RootCreatedUtc, string WorkspaceNonce);

public sealed class RecipeBuildService(string baseDirectory, string stateDirectory)
{
    public async Task<BuildResult> ExecuteAsync(string recipePath, string reviewedRecipeSha256, string destination, bool overwriteExisting,
        IReadOnlyList<TrustApproval> approvals, CancellationToken token = default, string? scratchRoot = null)
    {
        InputRules.SafePath(destination);
        if (!destination.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) || BuildPlanningService.IsProtectedDestination(destination)) throw new UserInputException("Choose an installer output outside protected folders.");
        var reviewedOutput = OutputIdentity.Capture(destination, overwriteExisting);
        var workRoot = ValidateScratchRoot(baseDirectory, stateDirectory, recipePath, destination, scratchRoot);
        Directory.CreateDirectory(workRoot);
        var workspaceNonce = Guid.NewGuid().ToString("N");
        var stage = Path.Combine(workRoot, "appwrap-recipe-" + workspaceNonce); Directory.CreateDirectory(stage);
        using var invocationEvidence = CompilerInvocationEvidence.Begin((stage, "{scratch}"), (Path.GetDirectoryName(Path.GetFullPath(recipePath))!, "{recipe}"), (baseDirectory, "{appwrap}"), (stateDirectory, "{state}"));
        var owner = Guid.NewGuid().ToString("N"); var marker = Path.Combine(stage, ".appwrap-owner"); File.WriteAllText(marker, owner);
        var scratchIdentity = new RecipeScratchIdentity(BuildPlanningService.Hash(workRoot.ToUpperInvariant()), Directory.GetCreationTimeUtc(workRoot), workspaceNonce);
        BuildResult? result = null; Exception? failure = null; bool retained = false;
        try
        {
            var artifact = await BrandingRecipe.CompileAsync(recipePath, reviewedRecipeSha256, baseDirectory, stage,
                (package, cancellation) => RecipePackageValidation.ValidateAsync(package, approvals, cancellation), token, evidenceStateDirectory: stateDirectory).ConfigureAwait(false);
            result = await BuildService.PublishPreparedArtifactAsync(artifact, reviewedOutput, token).ConfigureAwait(false);
            try { result = result with { BuildRecordPath = BuildRecordStore.WriteRecipe(stateDirectory, reviewedRecipeSha256, result, approvals, scratchIdentity) }; }
            catch (Exception recordError) when (recordError is IOException or UnauthorizedAccessException or UserInputException)
            { result = result with { CleanupWarning = string.Join("\n", new[] { result.CleanupWarning, "The package was published, but its local recipe record could not be saved: " + recordError.Message }.Where(s => s != null)) }; }
        }
        catch (Exception error) { failure = error; }
        finally
        {
            try { InputRules.SafePath(stage); if (!InputRules.IsWithin(stage, workRoot) || File.ReadAllText(marker) != owner) retained = true; else Directory.Delete(stage, true); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException or UserInputException) { retained = true; }
        }
        if (failure != null)
        {
            if (retained) OperationCleanup.Attach(failure, new("Incomplete", [stage], ["Owned recipe scratch remains. Review it before manual cleanup."]));
            else OperationCleanup.RecordOwnedTreeCleanup(failure, stage, new("Removed", [], []));
            System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(failure).Throw();
        }
        return retained ? result! with { CleanupWarning = string.Join("\n", new[] { result!.CleanupWarning, "Owned recipe scratch remains at: " + stage }.Where(s => s != null)) } : result!;
    }
    internal static string ValidateScratchRoot(string baseDirectory, string stateDirectory, string recipePath, string destination, string? requested)
    {
        InputRules.SafePath(recipePath);
        var root = Path.TrimEndingDirectorySeparator(Path.GetFullPath(requested ?? Path.Combine(stateDirectory, "RecipeBuilds")));
        InputRules.SafePath(root);
        if (requested != null && !Directory.Exists(root)) throw new UserInputException("Recipe --scratch must name an existing local folder without links.");
        if (BuildPlanningService.IsProtectedDestination(root)) throw new UserInputException("Choose recipe scratch outside filesystem roots and protected system folders.");
        var package = Path.GetFullPath(Path.Combine(Path.GetDirectoryName(Path.GetFullPath(recipePath))!, "../../.."));
        var backend = Path.GetFullPath(Path.Combine(baseDirectory, "third_party", "portableapps"));
        bool Overlap(string left, string right) => BuildPlanningService.Same(left, right) || InputRules.IsWithin(left, right) || InputRules.IsWithin(right, left);
        if (Overlap(root, package) || Overlap(root, backend) || Overlap(root, Path.GetFullPath(destination)))
            throw new UserInputException("Recipe scratch must be separate from the source package, offline backend and published output. Choose an existing short local scratch folder.");
        return root;
    }
}
