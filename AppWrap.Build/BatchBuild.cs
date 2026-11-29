using AppWrap.Core;

namespace AppWrap.Build;

public sealed record BatchBuildResult(BuildResult Standard, BuildResult Portable, string? CleanupWarning = null);
public enum BatchBuildPhase { SnapshotCaptured, StandardPrepared, PortablePrepared }

public sealed partial class BuildService
{
    public async Task<BatchBuildResult> BuildBothAsync(AppWrapInput standardInput, AppWrapInput portableInput,
        CancellationToken cancellationToken, bool overwriteExisting = false, IProgress<BatchBuildPhase>? progress = null,
        IReadOnlyList<OutputIdentity>? expectedOutputs = null)
    {
        var result = await new BuildPlanningService(baseDirectory, stateDirectory).CreatePlanAsync(BuildPlanningService.SnapshotFromInputs(standardInput, portableInput), cancellationToken).ConfigureAwait(false);
        if (!result.CanBuild) throw new UserInputException(string.Join("\n", result.Diagnostics.Select(d => d.Message)));
        if (expectedOutputs != null)
        {
            if (expectedOutputs.Count != 2 || !BuildPlanningService.Same(expectedOutputs[0].Path, standardInput.OutputPath) || !BuildPlanningService.Same(expectedOutputs[1].Path, portableInput.OutputPath)) throw new UserInputException("The destinations changed; review them again.");
            foreach (var output in expectedOutputs) output.Verify();
        }
        var results = await ExecutePlanAsync(result.Plan!, overwriteExisting ? result.Plan!.Outputs.Where(o => o.Exists).Select(o => o.Path).ToArray() : [], cancellationToken, progress).ConfigureAwait(false);
        return new(results[0], results[1], string.Join("\n", results.Select(r => r.CleanupWarning).Where(s => !string.IsNullOrEmpty(s))));
    }

    private static PreparedArtifact PrepareArtifact(string path, string destination)
    {
        if (!File.Exists(path) || new FileInfo(path).Length < 2) throw new BuildFailureException("A packaging component did not produce its package. Try again.", "Missing prepared file: " + path);
        return new(path, destination, OutputIdentity.HashFile(path), new FileInfo(path).Length);
    }
}
