using System.Text.Json;
using AppWrap.Build.Pipeline;
using AppWrap.Core.Pipeline;

internal static partial class PortabilizationOwnedChecks
{
    private static async Task<object> RunParents(OwnedConfiguration cfg, OwnedCase scenario, SandboxieProvider provider,
        SandboxCaptureLease lease, string image, string temporary, IReadOnlyDictionary<string, string> environment,
        Func<string, string[], Task<SandboxRunOutcome>> tool, Func<string[], Task> reg,
        Func<string, Task<SandboxCaptureCheckpoint>> snapshot, Func<string, Task> normalRun, List<object> events, CancellationToken token)
    {
        _ = provider; _ = lease; _ = temporary; _ = environment;
        string parentKey = "HKCU\\Software\\" + cfg.AppName + "Parents";
        var roaming = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
        string parentDirectory = Path.Combine(roaming, cfg.AppName + "Parents");
        if (!Path.IsPathFullyQualified(roaming) || parentDirectory.IndexOfAny(['&', '|', '<', '>', '^', '%', '!', '"', '\r', '\n']) >= 0)
            throw new IOException("The owned logical directory cannot be represented by the closed boxed directory query.");
        // Commands run only through this issuing provider/lease. They never target real host registry or files.
        async Task<bool> DirectoryExistsInBox(string path)
        {
            var result = await tool("cmd.exe", ["/d", "/v:off", "/c", "if exist \"" + path + "\\.\" (exit /b 0) else (exit /b 1)"]).ConfigureAwait(false);
            if (result.ExitCode is not (0 or 1)) throw new IOException("Owned boxed directory presence query failed.");
            return result.ExitCode == 0;
        }
        async Task<bool> KeyExistsInBox(string path)
        {
            var result = await tool("reg.exe", ["QUERY", path, "/reg:64"]).ConfigureAwait(false);
            if (result.ExitCode is not (0 or 1)) throw new IOException("Owned boxed key presence query failed.");
            return result.ExitCode == 0;
        }
        // Refuse a collision rather than modifying an existing namespace inherited from the host.
        if (await KeyExistsInBox(parentKey).ConfigureAwait(false) || await DirectoryExistsInBox(parentDirectory).ConfigureAwait(false))
            throw new IOException("Original fixture parent namespace already exists; use a new compiled run ID.");
        bool preserve = scenario.Fault == "ParentsPresent";
        if (preserve)
        {
            await reg(["ADD", parentKey, "/f", "/reg:64"]).ConfigureAwait(false);
            var made = await tool("cmd.exe", ["/d", "/v:off", "/c", "mkdir \"" + parentDirectory + "\""]).ConfigureAwait(false);
            if (made.ExitCode != 0) throw new IOException("Owned empty parent setup did not complete.");
        }
        var baseline = await snapshot("parents-before").ConfigureAwait(false);
        if (KeyValues(baseline, parentKey).Length != 0 || baseline.Files.Any(file => file.DeletionState == "Present" && file.LogicalPath != null
            && file.LogicalPath.StartsWith(parentDirectory + "\\", StringComparison.OrdinalIgnoreCase))) throw new IOException("Parent baseline is not empty.");
        for (int launch = 1; launch <= 2; launch++)
        {
            token.ThrowIfCancellationRequested(); await normalRun("parent-launch-" + launch).ConfigureAwait(false);
            var after = await snapshot("parents-after-" + launch).ConfigureAwait(false);
            bool keyPresent = await KeyExistsInBox(parentKey).ConfigureAwait(false);
            bool directoryPresent = await DirectoryExistsInBox(parentDirectory).ConfigureAwait(false);
            if (keyPresent != preserve || directoryPresent != preserve || await KeyExistsInBox(parentKey + "\\Leaf").ConfigureAwait(false)
                || await DirectoryExistsInBox(Path.Combine(parentDirectory, "Leaf")).ConfigureAwait(false)
                || KeyValues(after, parentKey).Length != 0 || after.Files.Any(file => file.DeletionState == "Present" && file.LogicalPath != null
                    && file.LogicalPath.StartsWith(parentDirectory + "\\", StringComparison.OrdinalIgnoreCase)))
                throw new IOException("Parent ownership cleanup removed a preexisting empty parent or retained a newly created owned parent.");
            events.Add(new { launch, preexistingEmptyParents = preserve, actualKeyPresent = keyPresent, actualDirectoryPresent = directoryPresent });
        }
        return new { scenario.Id, scenario.Fault, status = "DeclaredEmptyParentOwnershipObserved", events };
    }
}
