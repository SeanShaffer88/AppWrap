using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.Projects;
using AppWrap.Core.BuildPlanning;

internal static class ProjectPlanningRemediationChecks
{
    public static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "project-session-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var source = Path.Combine(root, "source"); Directory.CreateDirectory(source); File.WriteAllText(Path.Combine(source, "app.exe"), "inert fixture");
        var session = ProjectSession.Open(source);
        session.Authoring.MainExecutable = "app.exe";
        session.Authoring.RawFields["inactive-invalid-number"] = "unfinished {{ raw text";
        var draft = session.AddDocument("launcher", PafLayout.LauncherCustomPath, "nsh", "; initial\n");
        draft.Text = "!macro InvalidDraft\n";
        var snapshot = session.CreateSnapshot(); draft.Text = "; later edit\n"; session.Authoring.AppVersion = "99";
        check("Snapshot freezes unsaved exact document text", snapshot.Documents.Single(d => d.Id == "launcher").Text == "!macro InvalidDraft\n");
        snapshot.Project.Name = "external mutation";
        check("Snapshot project access cannot mutate canonical state", snapshot.Project.Name != "external mutation");
        session.Authoring.Complexity = ComplexityMode.Advanced; session.Authoring.Complexity = ComplexityMode.Standard;
        check("Switching complexity keeps invalid inactive drafts", session.Authoring.RawFields["inactive-invalid-number"] == "unfinished {{ raw text" && draft.Text == "; later edit\n");
        var destination = Path.Combine(root, "saved-project.json"); session.SaveAs(destination);
        check("External project saving never writes source project or custom-code files", !File.Exists(ProjectStore.PathFor(source)) && !File.Exists(Path.Combine(source, PafLayout.LauncherCustomPath)));
        var reopened = ProjectSession.OpenFile(destination);
        check("Project roundtrip restores linked source and exact draft", reopened.SourceRoot == source && reopened.Documents.Single(d => d.Id == "launcher").Text == "; later edit\n" && reopened.Authoring.RawFields.ContainsKey("inactive-invalid-number"));
        var view = ProjectConfigWorkspace.Open(reopened); view.AdvancedMode = true;
        view.WriteCustomCode(CustomCodeKind.Launcher, "!macro unfinished");
        check("Custom editor writes canonical in-memory draft", reopened.Documents.Single(d => d.Id == "launcher").Text == "!macro unfinished" && !File.Exists(Path.Combine(source, PafLayout.LauncherCustomPath)));
        reopened.ApproveRuntimeSource(PafLayout.LauncherCustomPath, "launcher");
        reopened.Documents.Single(d => d.Id == "launcher").Text += " changed";
        check("Editing invalidates exact source approval", reopened.CreateSnapshot().Approvals.Count == 0);
        reopened.Documents.Single(d => d.Id == "launcher").Text = "!macro unfinished";
        check("Reverting text never restores a revoked source approval", reopened.CreateSnapshot().Approvals.Count == 0);
        File.AppendAllText(destination, " ");
        var refused = false; try { reopened.Save(); } catch (UserInputException) { refused = true; }
        check("Project saving preserves concurrent editor changes", refused && File.ReadAllText(destination).EndsWith(' '));
        var legacy = PafProject.FromJson("{\"schemaVersion\":3,\"name\":\"Legacy\",\"futureField\":{\"keep\":true}}");
        check("Schema4 migration retains unknown data", legacy.SchemaVersion == 4 && legacy.ToJson().Contains("futureField"));
        foreach (var field in new[] { "sourceKind", "complexity", "launchKind", "packageKind", "selectedOutput", "portableExecutionKind" })
        {
            var invalidTyped = false;
            try { PafProject.FromJson("{\"schemaVersion\":4,\"authoring\":{\"" + field + "\":99}}"); }
            catch (UserInputException error) { invalidTyped = error.Message.Contains(field, StringComparison.OrdinalIgnoreCase); }
            check("Undefined typed authoring enum is actionable: " + field, invalidTyped);
        }
        foreach (var collection in new[] { "\"targets\":[99]", "\"outputPaths\":{\"99\":\"unfinished.exe\"}" })
        {
            var invalidTyped = false; try { PafProject.FromJson("{\"schemaVersion\":4,\"authoring\":{" + collection + "}}"); } catch (UserInputException) { invalidTyped = true; }
            check("Undefined output enum collection is rejected", invalidTyped);
        }
        var numeric = PafProject.FromJson("{\"schemaVersion\":4,\"authoring\":{\"sourceKind\":1,\"complexity\":1,\"launchKind\":2,\"packageKind\":2,\"selectedOutput\":1,\"portableExecutionKind\":1,\"targets\":[0,1,2],\"outputPaths\":{\"1\":\"legacy.exe\"},\"rawFields\":{\"unfinishedEnum\":\"99 {{ invalid draft\"}}}");
        var numericReloaded = PafProject.FromJson(numeric.ToJson()).Authoring!;
        check("Valid legacy numeric enums and exact invalid raw drafts survive roundtrip", numericReloaded.SourceKind == ProjectSourceKind.ExistingPafProject && numericReloaded.Complexity == ComplexityMode.Advanced
            && numericReloaded.LaunchKind == ProjectLaunchKind.DataOnly && numericReloaded.PackageKind == PortablePackageKind.CommonFilesPlugin && numericReloaded.SelectedOutput == OutputMode.PortableApps
            && numericReloaded.PortableExecutionKind == AppWrap.Core.PortableProfiles.PortableExecutionKind.Pal && numericReloaded.Targets.Count == 3 && numericReloaded.OutputPaths[OutputMode.PortableApps] == "legacy.exe"
            && numericReloaded.RawFields["unfinishedEnum"] == "99 {{ invalid draft");
        var invalidFile = Path.Combine(root, "invalid-enum-project.json"); var invalidJson = "{\"schemaVersion\":4,\"authoring\":{\"complexity\":99}}"; File.WriteAllText(invalidFile, invalidJson);
        var invalidLoad = false; try { ProjectSession.OpenFile(invalidFile); } catch (UserInputException) { invalidLoad = true; }
        check("Invalid typed JSON load preserves original file bytes", invalidLoad && File.ReadAllText(invalidFile) == invalidJson);
        var input = new AppWrapInput(source, "Fixture", "1", "app.exe", false, false, Path.Combine(root, "result.exe"));
        var planning = new BuildPlanningService(Path.Combine(root, "missing-backends"), Path.Combine(root, "state"));
        var result = await planning.CreatePlanAsync(BuildPlanningService.SnapshotFromInputs(input));
        check("Shared dry preflight refuses missing compiler without mutation", !result.CanBuild && !Directory.Exists(Path.Combine(root, "state")) && !File.Exists(input.OutputPath));
        var deepScratch = Path.Combine(root, new string('s', 90), new string('t', 70)); Directory.CreateDirectory(deepScratch);
        var longPortable = input with { Mode = OutputMode.PortableApps, ScratchRoot = deepScratch };
        var longPlan = await planning.CreatePlanAsync(BuildPlanningService.SnapshotFromInputs(longPortable));
        check("NSIS planned private paths reject actual deep scratch before writes", !longPlan.CanBuild && longPlan.Diagnostics.Any(d => d.Code == "CompilerPathLimit" && d.Hint!.Contains("short", StringComparison.OrdinalIgnoreCase))
            && !Directory.EnumerateFileSystemEntries(deepScratch).Any() && !Directory.Exists(Path.Combine(root, "state")) && !File.Exists(input.OutputPath));
        check("NSIS path budget accepts explicit short local scratch without changing identity", CompilerPathBudget.Validate(longPortable, Path.Combine(Path.GetTempPath(), "aw-scratch"), 0) == null && longPortable.AppName == input.AppName);
        var runtimeLimit = false; try { CompilerPathBudget.RequireActual([Path.Combine(deepScratch, new string('p', 100), "launcher.exe")]); } catch (UserInputException error) { runtimeLimit = error.Message.Contains("shorter local scratch", StringComparison.Ordinal); }
        check("NSIS direct compiler path boundary refuses long actual output before execution", runtimeLimit && !Directory.EnumerateFileSystemEntries(deepScratch).Any());
        var authoredFilename = CompilerPathBudget.InstallerArtifactPath(longPortable, root, "[Details]\nAppID=RealPortable\nLanguage=German\n[Version]\nDisplayVersion=9+2\n");
        check("NSIS artifact forecast uses effective authored AppID version language and pinned transformations", Path.GetFileName(authoredFilename) == "RealPortable_9Plus2_German.paf.exe");
        var pluginFilename = CompilerPathBudget.InstallerArtifactPath(longPortable with { PackageKind = PortablePackageKind.CommonFilesPlugin }, root, "[Details]\nAppID=HostPortable\nPluginName=Component+A\nLanguage=French\n[Version]\nDisplayVersion=7\n");
        check("NSIS plugin artifact forecast uses authored PluginName", Path.GetFileName(pluginFilename) == "ComponentPlusA_7_French.paf.exe");
        foreach (var languageLine in new[] { "", "Language=\n" })
        {
            var metadataText = "[Details]\nAppID=" + new string('A', 100) + "\n" + languageLine + "[Version]\nDisplayVersion=" + new string('1', 50) + "\n";
            var minimumScratch = Path.Combine(Path.GetPathRoot(root)!, "s");
            var minimumTarget = Path.Combine(minimumScratch, "appwrap-build-" + new string('0', 32), "target-0");
            var predicted = CompilerPathBudget.InstallerArtifactPath(longPortable, minimumTarget, metadataText);
            var boundaryScratch = Path.Combine(Path.GetPathRoot(root)!, new string('s', 1 + CompilerPathBudget.MaximumPathCharacters - predicted.Length));
            check("NSIS missing/empty language defaults English at exact boundary", predicted.EndsWith("_English.paf.exe", StringComparison.Ordinal)
                && CompilerPathBudget.Validate(longPortable, boundaryScratch, 0, metadataText) == null
                && CompilerPathBudget.Validate(longPortable, boundaryScratch + "x", 0, metadataText)?.Code == "CompilerPathLimit");
        }
        foreach (var language in new[] { "Multilingual", "multilingual", "MULTILINGUAL" })
            check("NSIS multilingual comparison follows case-insensitive wizard semantics", Path.GetFileName(CompilerPathBudget.InstallerArtifactPath(longPortable, root, "[Details]\nAppID=RealPortable\nLanguage=" + language + "\n[Version]\nDisplayVersion=1\n")) == "RealPortable_1.paf.exe");
        var inactivePal = AppWrap.Core.PortableProfiles.PortableProfile.PackagingOnly() with { ExecutionKind = AppWrap.Core.PortableProfiles.PortableExecutionKind.Pal,
            Launcher = AppWrap.Core.PortableProfiles.IniDocument.Parse("[Launch]\nProgramExecutable=retained inactive draft\n") };
        var component = longPortable with { Mode = OutputMode.PafPackage, LaunchKind = ProjectLaunchKind.DataOnly, PackageKind = PortablePackageKind.CommonFilesPlugin, Profile = inactivePal };
        check("NSIS path forecast excludes inactive DataOnly PAL compiler route", CompilerPathBudget.Validate(component, deepScratch, 0) == null
            && component.Profile!.Launcher.GetValue("Launch", "ProgramExecutable") == "retained inactive draft");
    }
}
