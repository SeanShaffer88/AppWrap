using System.Text.Json;
using AppWrap.Build;
using AppWrap.Core.PortableProfiles;
using AppWrap.Build.Pipeline;
using AppWrap.Core.Pipeline;

internal static partial class PortabilizationOwnedChecks
{
    internal static async Task CreateOwnedEmptyParentKey(Func<Task> create, Func<Task> deleteDefault,
        Func<Task<SandboxRunOutcome>> queryRoot)
    {
        await create().ConfigureAwait(false);
        await deleteDefault().ConfigureAwait(false);
        var root = await queryRoot().ConfigureAwait(false);
        Require(root, 0);
        // These exit codes prove setup completion and key presence. The mandatory native checkpoint below proves value emptiness.
        static void Require(SandboxRunOutcome outcome, int exit)
        {
            if (outcome.ExitCode != exit || outcome.TimedOut || !outcome.LifetimeComplete || outcome.ForcedTermination)
                throw new IOException("The owned parent registry key setup did not complete normally.");
        }
    }

    private static async Task<object> RunParents(OwnedConfiguration cfg, OwnedCase scenario, SandboxieProvider provider,
        SandboxCaptureLease lease, string image, string temporary, IReadOnlyDictionary<string, string> environment,
        Func<string, string[], Task<SandboxRunOutcome>> tool, Func<string[], Task> reg,
        Func<string, Task<SandboxCaptureCheckpoint>> snapshot, Func<string, Task> normalRun, List<object> events,
        OwnedCaseOutcomeRecorder recorder, CancellationToken token)
    {
        _ = image; _ = temporary;
        string parentKey = "HKCU\\Software\\" + cfg.AppName + "Parents";
        var roaming = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
        string parentDirectory = Path.Combine(roaming, cfg.AppName + "Parents");
        if (!Path.IsPathFullyQualified(roaming) || roaming.StartsWith(@"\\", StringComparison.Ordinal)
            || !string.Equals(Path.GetDirectoryName(parentDirectory), roaming, StringComparison.OrdinalIgnoreCase)
            || parentDirectory.Length > 470 || roaming.Concat(parentDirectory).Any(char.IsControl))
            throw new IOException("The owned logical directory cannot be represented by the closed boxed directory query.");
        // Fixed helpers run only through this issuing provider/lease and accept no command-line paths.
        async Task<SandboxRunOutcome> ParentTool(bool create, string? scope = null)
        {
            token.ThrowIfCancellationRequested();
            string operation = create && scope == null ? "create" : !create && scope == "Parent" ? "query-parent"
                : !create && scope == "Leaf" ? "query-leaf" : throw new IOException("Only the three fixed parent helper operations are supported.");
            var executable = Within(cfg.PreparedRoot, "parent-tools/" + operation + ".exe");
            var metadataPath = Within(cfg.PreparedRoot, "parent-tools/" + operation + ".compiler.private.json");
            using var metadata = JsonDocument.Parse(ReadText(metadataPath, 1_000_000));
            var record = metadata.RootElement;
            var scopes = record.GetProperty("queryScopes").EnumerateArray().Select(value => value.GetString()).ToArray();
            if (record.GetProperty("schemaVersion").GetInt32() != 1 || record.GetProperty("operation").GetString() != operation
                || !string.Equals(record.GetProperty("logicalParent").GetString(), parentDirectory, StringComparison.OrdinalIgnoreCase)
                || !string.Equals(record.GetProperty("logicalTarget").GetString(), scope == "Leaf" ? Path.Combine(parentDirectory, "Leaf") : parentDirectory, StringComparison.OrdinalIgnoreCase)
                || record.GetProperty("executable").GetString() != operation + ".exe" || record.GetProperty("exitCode").GetInt32() != 0
                || record.GetProperty("compilerSha256").GetString() != EngineLock.Pinned.NsisSha256
                || record.GetProperty("pluginSha256").GetString() != PalSystemPlugin.Sha256
                || record.GetProperty("pluginGrammar").GetString() != PalSystemPlugin.Grammar
                || (create ? scopes.Length != 0 : !scopes.SequenceEqual(new[] { scope })))
                throw new IOException("Owned parent helper identity or closed query scope changed.");
            var expectedHash = record.GetProperty("executableSha256").GetString() ?? throw new IOException("Owned parent helper hash is missing.");
            RequireHash(expectedHash);
            if (Hash(ReadBounded(executable, 16 * 1024 * 1024)) != expectedHash)
                throw new IOException("Owned parent helper binary changed before execution.");
            // All three targets are baked into separate binaries. Only private TEMP/TMP reaches unboxed Start.
            var outcome = await provider.RunCapturedAsync(lease, executable, [], environment, TimeSpan.FromSeconds(15), token,
                SandboxCaptureRunPurpose.Extraction).ConfigureAwait(false);
            recorder.Record("tool-parent-" + operation, executable, [], SandboxCaptureRunPurpose.Extraction, outcome,
                observed =>
                {
                    if (observed.TimedOut || !observed.LifetimeComplete || observed.ForcedTermination
                        || (create ? observed.ExitCode != 0 : observed.ExitCode is not (0 or 1)))
                        throw new IOException("Owned boxed parent directory helper did not complete normally.");
                });
            events.Add(new { parentTool = operation, queryScope = scope, outcome.ExitCode });
            return outcome;
        }
        async Task<bool> DirectoryExistsInBox(string path)
        {
            string scope = path.Equals(parentDirectory, StringComparison.OrdinalIgnoreCase) ? "Parent"
                : path.Equals(Path.Combine(parentDirectory, "Leaf"), StringComparison.OrdinalIgnoreCase) ? "Leaf"
                : throw new IOException("Owned parent directory query escaped its two fixed scopes.");
            var result = await ParentTool(false, scope).ConfigureAwait(false);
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
            await CreateOwnedEmptyParentKey(
                () => reg(["ADD", parentKey, "/f", "/reg:64"]),
                () => reg(["DELETE", parentKey, "/ve", "/f", "/reg:64"]),
                () => tool("reg.exe", ["QUERY", parentKey, "/reg:64"])).ConfigureAwait(false);
            await ParentTool(true).ConfigureAwait(false);
            if (!await DirectoryExistsInBox(parentDirectory).ConfigureAwait(false))
                throw new IOException("Owned newly created parent did not pass its strict native query.");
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
