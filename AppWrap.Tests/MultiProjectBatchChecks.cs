using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Projects;

/// <summary>Deferred checks use synthetic immutable plans and an inert execution adapter; no packaging tools run.</summary>
internal static class MultiProjectBatchChecks
{
    public static async Task RunAsync(string repositoryRoot, string evidence, Action<string, bool> check)
    {
        _ = repositoryRoot;
        var root = Path.Combine(evidence, "batch-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var manifestPath = Path.Combine(root, "batch.json");
        var selections = new[] { new MultiProjectBuildItem("first", "one.json"), new MultiProjectBuildItem("second", "two.json"), new MultiProjectBuildItem("third", "three.json") };
        var manifest = new MultiProjectBuildManifest(manifestPath, selections, true);
        check("Batch manifest paths resolve relative to manifest", manifest.Items[0].ProjectFilePath == Path.Combine(root, "one.json"));
        check("Batch manifest retains explicit deterministic order", manifest.Items.Select(i => i.Id).SequenceEqual(new[] { "first", "second", "third" }));
        foreach (var json in new[]
        {
            "null", "{}", "{\"schemaVersion\":2,\"items\":[]}", "{\"schemaVersion\":1,\"items\":[null]}",
            "{\"schemaVersion\":1,\"items\":[{\"id\":\"x\"}]}",
            "{\"schemaVersion\":1,\"items\":[{\"id\":\"x\",\"projectFilePath\":\"one.json\",\"trust\":true}]}",
            "{\"schemaVersion\":1,\"schemaVersion\":1,\"items\":[{\"id\":\"x\",\"projectFilePath\":\"one.json\"}]}",
            "{\"schemaVersion\":1,\"items\":[{\"id\":\"x\",\"projectFilePath\":\"one.json\"},{\"id\":\"X\",\"projectFilePath\":\"two.json\"}]}"
        })
        {
            File.WriteAllText(manifestPath, json); var refused = false;
            try { _ = MultiProjectBuildManifest.Load(manifestPath); } catch (UserInputException) { refused = true; }
            check("Malformed batch refused: " + json, refused);
        }
        bool TooMany()
        {
            try { _ = new MultiProjectBuildManifest(manifestPath, Enumerable.Range(0, 65).Select(n => new MultiProjectBuildItem("item" + n, n + ".json"))); return false; }
            catch (UserInputException) { return true; }
        }
        check("Batch is bounded to 64 items", TooMany());
        var items = manifest.Items.Select((item, index) => Prepared(item, index)).ToArray();
        var valid = new PreparedMultiProjectBuild(manifest, items);
        check("Independent ordered batch eligible with shared owned scratch base", valid.CanExecute && !valid.HasGlobalErrors);
        var duplicate = items.ToArray(); duplicate[1] = Prepared(manifest.Items[1], 1, items[0].Planning.Plan!.Outputs[0].Path);
        var collided = new PreparedMultiProjectBuild(manifest, duplicate);
        check("Cross-project duplicate outputs block every item", !collided.CanExecute && collided.GlobalDiagnostics.Any(d => d.Code == "BatchOutputOverlap"));
        var nested = items.ToArray(); nested[1] = Prepared(manifest.Items[1], 1, Path.Combine(items[0].Planning.Plan!.Outputs[0].Path, "child.exe"));
        check("Nested cross-project outputs blocked", new PreparedMultiProjectBuild(manifest, nested).HasGlobalErrors);
        var sourceCollision = items.ToArray(); sourceCollision[1] = Prepared(manifest.Items[1], 1, Path.Combine(items[0].Snapshot!.SourceRoot, "installer.exe"));
        check("Another project's source cannot become output", new PreparedMultiProjectBuild(manifest, sourceCollision).GlobalDiagnostics.Any(d => d.Code == "BatchSourceOutputOverlap"));
        var invalidSourceCollision = sourceCollision.ToArray();
        invalidSourceCollision[0] = items[0] with { Planning = new(null, [new("InvalidProject", BuildDiagnosticSeverity.Error, "invalid")]) };
        check("Invalid item's source remains protected during continuation", new PreparedMultiProjectBuild(manifest, invalidSourceCollision).HasGlobalErrors);
        foreach (var declaredKind in new[] { "icon", "sidebar", "setup-icon", "policy", "executable" })
        {
            var declarations = items.ToArray(); var invalidProject = items[0].Snapshot!.Project;
            var externalFolder = Path.Combine(root, "external-" + declaredKind);
            var missingDeclaredFile = Path.Combine(externalFolder, "missing-input.bin");
            if (declaredKind == "icon") invalidProject.IconPath = missingDeclaredFile;
            else if (declaredKind == "sidebar") invalidProject.SidebarImagePath = missingDeclaredFile;
            else if (declaredKind == "setup-icon") invalidProject.Authoring!.SetupIconPath = missingDeclaredFile;
            else if (declaredKind == "policy") invalidProject.Authoring!.PolicyPath = Path.GetRelativePath(root, missingDeclaredFile);
            else invalidProject.Authoring!.MainExecutable = missingDeclaredFile;
            declarations[0] = items[0] with { Snapshot = new ProjectSnapshot(root, invalidProject), Planning = new(null, [new("InvalidProject", BuildDiagnosticSeverity.Error, "invalid")]) };
            declarations[1] = Prepared(manifest.Items[1], 1, externalFolder, folder: true);
            var protectedBatch = new PreparedMultiProjectBuild(manifest, declarations);
            check("Invalid project retains missing external " + declaredKind + " declaration against folder replacement", !protectedBatch.CanExecute
                && protectedBatch.DeclaredInputs.Any(d => d.ItemId == "first" && d.Path == missingDeclaredFile)
                && protectedBatch.GlobalDiagnostics.Any(d => d.Code == "BatchDeclaredInputOutputOverlap"));
        }
        var unresolvedItems = items.ToArray(); var unresolvedProject = items[0].Snapshot!.Project;
        unresolvedProject.IconPath = "%UNRESOLVED%/icon.ico";
        unresolvedItems[0] = items[0] with { Snapshot = new ProjectSnapshot(root, unresolvedProject), Planning = new(null, [new("InvalidProject", BuildDiagnosticSeverity.Error, "invalid")]) };
        var unresolvedBatch = new PreparedMultiProjectBuild(manifest, unresolvedItems);
        check("Unresolved invalid-item input boundary blocks every build", !unresolvedBatch.CanExecute && unresolvedBatch.GlobalDiagnostics.Any(d => d.Code == "BatchInputBoundaryUnresolved"));
        var unresolvedCalls = 0;
        _ = await MultiProjectBatchService.ExecutePreparedAsync(unresolvedBatch, NoApprovals(), (plan, _, _, _) =>
        { unresolvedCalls++; return Task.FromResult<IReadOnlyList<BuildResult>>(Results(plan)); });
        check("Unresolved input boundary never reaches executor", unresolvedCalls == 0);
        var scratchCollision = items.ToArray(); scratchCollision[1] = Prepared(manifest.Items[1], 1, Path.Combine(root, "scratch", "installer.exe"));
        check("Outputs cannot overlap another item's scratch", new PreparedMultiProjectBuild(manifest, scratchCollision).GlobalDiagnostics.Any(d => d.Code == "BatchScratchOutputOverlap"));
        var calls = new List<string>();
        var continued = await MultiProjectBatchService.ExecutePreparedAsync(valid, NoApprovals(), (plan, _, _, _) =>
        {
            calls.Add(plan.Snapshot.Project.Name);
            if (calls.Count == 2) throw new IOException("deliberate middle failure");
            return Task.FromResult<IReadOnlyList<BuildResult>>(Results(plan));
        });
        check("Continuation preserves deterministic order and successful outputs", calls.SequenceEqual(new[] { "first", "second", "third" })
            && continued.Items.Select(i => i.Status).SequenceEqual(new[] { MultiProjectBuildStatus.Succeeded, MultiProjectBuildStatus.Failed, MultiProjectBuildStatus.Succeeded })
            && continued.Items[0].Outputs.Count == 1 && continued.Items[1].Failure is IOException);
        var stopManifest = new MultiProjectBuildManifest(manifestPath, selections);
        var stopped = await MultiProjectBatchService.ExecutePreparedAsync(new(stopManifest, items), NoApprovals(), (plan, _, _, _) =>
        {
            if (plan.Snapshot.Project.Name == "second") throw new IOException("stop here");
            return Task.FromResult<IReadOnlyList<BuildResult>>(Results(plan));
        });
        check("Default stops later items without rolling back completed projects", stopped.Items[0].Status == MultiProjectBuildStatus.Succeeded && stopped.Items[2].Status == MultiProjectBuildStatus.NotRun);
        using var cancellation = new CancellationTokenSource();
        var cancelled = await MultiProjectBatchService.ExecutePreparedAsync(valid, NoApprovals(), (plan, _, token, _) =>
        {
            if (plan.Snapshot.Project.Name == "second") { cancellation.Cancel(); throw new OperationCanceledException(token); }
            return Task.FromResult<IReadOnlyList<BuildResult>>(Results(plan));
        }, cancellation.Token);
        check("Cancellation stops all future projects with original cancellation", cancelled.Items[0].Status == MultiProjectBuildStatus.Succeeded && cancelled.Items[1].Status == MultiProjectBuildStatus.Cancelled
            && cancelled.Items[1].Failure is OperationCanceledException && cancelled.Items[2].Status == MultiProjectBuildStatus.NotRun);
        var collidedCalls = 0;
        _ = await MultiProjectBatchService.ExecutePreparedAsync(collided, NoApprovals(), (plan, _, _, _) => { collidedCalls++; return Task.FromResult<IReadOnlyList<BuildResult>>(Results(plan)); });
        check("Global overlap never invokes execution adapter", collidedCalls == 0);
        var wrongApproval = new Dictionary<string, MultiProjectOutputApproval> { ["first"] = new("unreviewed-plan", items[0].Planning.Plan!.Outputs) };
        var approvalRefused = false;
        try { _ = await MultiProjectBatchService.ExecutePreparedAsync(valid, wrongApproval, (plan, _, _, _) => Task.FromResult<IReadOnlyList<BuildResult>>(Results(plan))); }
        catch (UserInputException) { approvalRefused = true; }
        check("Replacement consent cannot rebind to a different plan", approvalRefused);
        var retained = new IOException("retain original primary");
        OperationCleanup.RecordOwnedTreeCleanup(retained, root, new("Retained", [Path.Combine(root, "owned-retained")], ["cleanup incomplete"]));
        var cleanupResult = await MultiProjectBatchService.ExecutePreparedAsync(valid, NoApprovals(), (plan, _, _, _) =>
        {
            if (plan.Snapshot.Project.Name == "second") throw retained;
            return Task.FromResult<IReadOnlyList<BuildResult>>(Results(plan));
        });
        check("Batch keeps original primary and aggregate retained cleanup", ReferenceEquals(cleanupResult.Items[1].Failure, retained)
            && cleanupResult.RetainedPaths.Contains(Path.Combine(root, "owned-retained")) && cleanupResult.CleanupWarnings.Contains("cleanup incomplete"));
        using var preCancelled = new CancellationTokenSource(); preCancelled.Cancel();
        var preparedCancelled = await new MultiProjectBatchService(root, Path.Combine(root, "state")).PrepareAsync(manifest,
            (_, _) => throw new InvalidOperationException("Pre-cancelled preparation must not call the provider."), preCancelled.Token);
        check("Preflight cancellation returns ordered cancellation evidence without preparing future projects", preparedCancelled.WasCancelled && !preparedCancelled.CanExecute
            && preparedCancelled.Items[0].PreparationFailure is OperationCanceledException && preparedCancelled.Items.Skip(1).All(i => i.PreparationNotRun));

        PreparedMultiProjectItem Prepared(MultiProjectBuildItem item, int index, string? output = null, bool folder = false)
        {
            var source = Path.Combine(root, "source" + index); var scratch = Path.Combine(root, "scratch");
            var mode = folder ? OutputMode.PafPackage : OutputMode.Standard;
            var authoring = new ProjectAuthoring { SourceFolder = source, Targets = [mode], OutputPaths = new() { [mode] = output ?? Path.Combine(root, "out" + index + ".exe") } };
            var snapshot = new ProjectSnapshot(root, new PafProject { Name = item.Id, Authoring = authoring });
            var plan = new BuildPlan(snapshot, [], [], [new(authoring.OutputPaths[mode], false, folder, null, 0)], [], "plan-" + item.Id, scratch);
            return new(item, snapshot, new(plan, []), DeclaredScratchRoot: scratch);
        }
        static IReadOnlyList<BuildResult> Results(BuildPlan plan) => [new(plan.Outputs[0].Path, new string('A', 64), 1)];
        static IReadOnlyDictionary<string, MultiProjectOutputApproval> NoApprovals() => new Dictionary<string, MultiProjectOutputApproval>();
    }
}
