using System.Text.Json;
using AppWrap.Core;
using AppWrap.Core.PortableProfiles;
using AppWrap.Core.Projects;
using AppWrap.Core.Wizard;

/// <summary>Pure canonical workflow state regressions; no window, filesystem or process is created.</summary>
internal static class WorkflowStartChecks
{
    public static void Run(Action<string, bool> check)
    {
        var state = new ProjectAuthoring();
        WorkflowStart.Select(state, WorkflowIntent.Setup, fresh: true);
        check("Fresh Setup has one Standard output", state.Targets.SequenceEqual(new[] { OutputMode.Standard }));
        WorkflowStart.ToggleAlsoPortable(state, true);
        check("Fresh combined setup requires explicit portable readiness", state.Targets.SequenceEqual(new[] { OutputMode.Standard, OutputMode.PortableApps }) && WorkflowStart.Readiness(state) == null);
        state.PortableProfileJson = "preserved profile draft";
        state.OutputPaths[OutputMode.PortableApps] = "C:/owned/custom-portable.exe";
        state.RawFields["Invalid:Profile:entry:Value"] = "unfinished value";
        state.RawFields["OutputLocationDraft:Portable"] = "C:/unfinished";
        WorkflowStart.SetReadiness(state, PortableReadiness.Configure);
        WorkflowStart.ToggleAlsoPortable(state, false); WorkflowStart.ToggleAlsoPortable(state, true);
        WorkflowStart.Select(state, WorkflowIntent.Setup, fresh: false);
        check("Combined off/on retains explicit readiness, profile and invalid inactive drafts", WorkflowStart.Readiness(state) == PortableReadiness.Configure
            && state.PortableProfileJson == "preserved profile draft" && state.RawFields["Invalid:Profile:entry:Value"] == "unfinished value"
            && state.OutputPaths[OutputMode.PortableApps] == "C:/owned/custom-portable.exe" && state.RawFields["OutputLocationDraft:Portable"] == "C:/unfinished");
        var inferred = new ProjectAuthoring { SourceKind = ProjectSourceKind.RawApplicationFolder };
        WorkflowStart.CarryPending(state, inferred);
        check("Pending pre-source Setup checkbox survives inference", inferred.Targets.SequenceEqual(state.Targets) && WorkflowStart.Readiness(inferred) == PortableReadiness.Configure
            && inferred.SourceKind == ProjectSourceKind.RawApplicationFolder);
        WorkflowStart.Select(state, WorkflowIntent.MakePortable, fresh: true);
        check("Fresh MakePortable is PAF folder with explicit PAL configuration", state.Targets.SequenceEqual(new[] { OutputMode.PafPackage }) && state.PortableExecutionKind == PortableExecutionKind.Pal);
        WorkflowStart.Select(state, WorkflowIntent.PackageAlreadyPortable, fresh: true);
        check("Fresh already-portable intent is compiled installer keeping existing behavior", state.Targets.SequenceEqual(new[] { OutputMode.PortableApps }) && state.PortableExecutionKind == PortableExecutionKind.PackagingOnly);
        check("Fresh already-portable has no Setup-only checkbox mismatch", !WorkflowStart.HasSavedMismatch(state));
        state.RawFields[WorkflowStart.AlsoPortableKey] = "future inactive checkbox hint";
        check("Non-Setup ignores retained Setup-only checkbox hints", !WorkflowStart.HasSavedMismatch(state));
        WorkflowStart.Select(state, WorkflowIntent.MakePortable, fresh: true);
        check("Fresh MakePortable has no Setup-only checkbox mismatch", !WorkflowStart.HasSavedMismatch(state));
        state.RawFields[WorkflowStart.IntentKey] = "UnrecognizedFutureIntent";
        check("Non-Setup still reports unknown saved intent", WorkflowStart.HasSavedMismatch(state));
        check("Explicit cards keep inactive paths/profile/drafts", state.PortableProfileJson == "preserved profile draft" && state.OutputPaths.ContainsKey(OutputMode.PortableApps)
            && state.RawFields.ContainsKey("Invalid:Profile:entry:Value"));

        foreach (var first in Enum.GetValues<OutputMode>())
        foreach (var second in Enum.GetValues<OutputMode>().Where(t => t != first))
        foreach (var fourParameter in new[] { false, true })
        {
            var ordered = new[] { first, second, Enum.GetValues<OutputMode>().Single(t => t != first && t != second) };
            var resumed = SavedWorkflow(ordered);
            var expected = JsonSerializer.Deserialize<ProjectAuthoring>(JsonSerializer.Serialize(resumed))!;
            expected.RawFields[WorkflowStart.StepKey] = WorkflowStep.Application.ToString();
            if (fourParameter) WorkflowStart.Select(resumed, WorkflowIntent.Setup, fresh: false, forceTargetSelection: false);
            else WorkflowStart.Select(resumed, WorkflowIntent.Setup, fresh: false);
            check("Same Setup resume preserves entire saved authoring except page: " + string.Join(",", ordered) + "/" + (fourParameter ? "four" : "three") + " parameters",
                JsonSerializer.Serialize(resumed) == JsonSerializer.Serialize(expected));
            check("Same Setup resume leaves saved mismatch visible", WorkflowStart.HasSavedMismatch(resumed));
        }
        var forced = SavedWorkflow(Enum.GetValues<OutputMode>());
        var inactivePaths = JsonSerializer.Serialize(forced.OutputPaths);
        var inactiveDocuments = JsonSerializer.Serialize(forced.Documents);
        WorkflowStart.Select(forced, WorkflowIntent.Setup, fresh: false, forceTargetSelection: true);
        check("Explicit force applies Setup guided targets even for inferred same intent", forced.Targets.SequenceEqual(new[] { OutputMode.Standard }) && forced.SelectedOutput == OutputMode.Standard);
        check("Explicit force preserves inactive paths profile documents and unknown drafts", JsonSerializer.Serialize(forced.OutputPaths) == inactivePaths
            && JsonSerializer.Serialize(forced.Documents) == inactiveDocuments && forced.PortableExecutionKind == PortableExecutionKind.Pal
            && forced.PortableProfileJson == "invalid retained profile draft" && forced.StandardSetup.ScriptText == "invalid retained setup draft"
            && forced.RawFields["UnknownFutureField"] == "exact unknown draft" && forced.RawFields["Invalid:Profile:entry:Value"] == "unfinished value");
        var changed = SavedWorkflow(Enum.GetValues<OutputMode>());
        WorkflowStart.Select(changed, WorkflowIntent.MakePortable, fresh: false, forceTargetSelection: false);
        check("Different workflow intentionally changes guided targets while preserving inactive data", changed.Targets.SequenceEqual(new[] { OutputMode.PafPackage })
            && changed.SelectedOutput == OutputMode.PafPackage && changed.PortableExecutionKind == PortableExecutionKind.Pal
            && changed.PortableProfileJson == "invalid retained profile draft" && JsonSerializer.Serialize(changed.Documents) == inactiveDocuments
            && JsonSerializer.Serialize(changed.OutputPaths) == inactivePaths && changed.RawFields["UnknownFutureField"] == "exact unknown draft");
        foreach (var also in new[] { "true", "invalid saved checkbox" })
        {
            var contradiction = new ProjectAuthoring { Targets = [OutputMode.Standard] };
            contradiction.RawFields[WorkflowStart.AlsoPortableKey] = also;
            check("Setup still reports a real checkbox contradiction: " + also, WorkflowStart.HasSavedMismatch(contradiction));
        }
        var combinedContradiction = new ProjectAuthoring { Targets = [OutputMode.Standard, OutputMode.PortableApps] };
        combinedContradiction.RawFields[WorkflowStart.AlsoPortableKey] = "false";
        check("Setup still reports saved false checkbox with active installer", WorkflowStart.HasSavedMismatch(combinedContradiction));

        foreach (var targets in new[]
        {
            new[] { OutputMode.Standard }, new[] { OutputMode.Standard, OutputMode.PortableApps }, new[] { OutputMode.PafPackage },
            new[] { OutputMode.PortableApps }, new[] { OutputMode.Standard, OutputMode.PafPackage }, Enum.GetValues<OutputMode>()
        })
        {
            var legacy = new ProjectAuthoring { Targets = targets.ToList(), PortableExecutionKind = PortableExecutionKind.Pal };
            legacy.OutputPaths = targets.ToDictionary(t => t, t => "C:/owned/custom-" + t);
            var before = JsonSerializer.Serialize(legacy);
            _ = WorkflowStart.Intent(legacy); _ = WorkflowStart.Readiness(legacy); _ = WorkflowStart.CurrentStep(legacy); _ = WorkflowStart.Summary(legacy); _ = WorkflowStart.HasSavedMismatch(legacy);
            check("Legacy restoration/derivation preserves every target and PAL mode: " + string.Join(",", targets), before == JsonSerializer.Serialize(legacy));
        }
        var uncommon = new ProjectAuthoring { Targets = [OutputMode.Standard, OutputMode.PafPackage], PortableExecutionKind = PortableExecutionKind.Pal };
        uncommon.RawFields[WorkflowStart.IntentKey] = "UnrecognizedFutureIntent";
        uncommon.RawFields[WorkflowStart.AlsoPortableKey] = "true";
        uncommon.OutputPaths[OutputMode.Standard] = "C:/one/custom.exe"; uncommon.OutputPaths[OutputMode.PafPackage] = "D:/two/custom-folder";
        WorkflowStart.ToggleAlsoPortable(uncommon, true); WorkflowStart.ToggleAlsoPortable(uncommon, false);
        check("Setup optional checkbox toggles only PortableApps and preserves uncommon Standard+PAF", uncommon.Targets.SequenceEqual(new[] { OutputMode.Standard, OutputMode.PafPackage })
            && uncommon.OutputPaths[OutputMode.Standard] == "C:/one/custom.exe" && uncommon.OutputPaths[OutputMode.PafPackage] == "D:/two/custom-folder"
            && uncommon.RawFields[WorkflowStart.IntentKey] == "UnrecognizedFutureIntent" && WorkflowStart.HasSavedMismatch(uncommon));
        check("Uncommon output summary names every saved active output", WorkflowStart.Summary(uncommon).Contains("Windows setup") && WorkflowStart.Summary(uncommon).Contains("Portable app folder"));
        uncommon.RawFields[WorkflowStart.StepKey] = WorkflowStep.Branding.ToString();
        var saved = new PafProject { Name = "Workflow Fixture", Authoring = uncommon };
        var reopened = PafProject.FromJson(saved.ToJson()).Authoring!;
        check("Save/reopen preserves raw intent, stable step and exact outputs", reopened.RawFields[WorkflowStart.IntentKey] == "UnrecognizedFutureIntent"
            && WorkflowStart.CurrentStep(reopened) == WorkflowStep.Branding && reopened.OutputPaths[OutputMode.PafPackage] == "D:/two/custom-folder");
        foreach (var launch in Enum.GetValues<ProjectLaunchKind>())
        {
            var all = new ProjectAuthoring { Targets = Enum.GetValues<OutputMode>().ToList(), LaunchKind = launch };
            var steps = WorkflowStart.Steps(all);
            check("Stable applicable steps have one branding and correct component applicability: " + launch,
                steps[0] == WorkflowStep.Application && steps[^1] == WorkflowStep.OutputReview && steps.Count(s => s == WorkflowStep.Branding) == 1
                && steps.Contains(WorkflowStep.PortableSettings) && steps.Contains(WorkflowStep.FinishOptions)
                && steps.Contains(WorkflowStep.Launch) == (launch == ProjectLaunchKind.Application) && steps.Contains(WorkflowStep.Shortcuts) == (launch == ProjectLaunchKind.Application));
        }
        var savedPal = new ProjectAuthoring { Targets = [OutputMode.PortableApps], PortableExecutionKind = PortableExecutionKind.Pal };
        savedPal.RawFields[WorkflowStart.ReadinessKey] = "FuturePresentationHint";
        check("Saved PAL already-portable project restores actual configure behavior without defaults", WorkflowStart.Intent(savedPal) == WorkflowIntent.PackageAlreadyPortable && WorkflowStart.Readiness(savedPal) == PortableReadiness.Configure);
        var legacySetup = new ProjectAuthoring { Targets = [OutputMode.Standard] };
        WorkflowStart.ToggleAlsoPortable(legacySetup, true);
        check("Legacy Standard-only project's inactive default enum is not portable confirmation", WorkflowStart.Readiness(legacySetup) == null);
        var unfinished = new PafProject { Name = "Unfinished Combined", Authoring = legacySetup };
        var unfinishedRestored = PafProject.FromJson(unfinished.ToJson()).Authoring!;
        WorkflowStart.Select(unfinishedRestored, WorkflowIntent.Setup, fresh: false);
        check("Saved unfinished combined Setup remains explicitly unanswered after reopen and Home resume", WorkflowStart.Readiness(unfinishedRestored) == null && unfinishedRestored.Targets.Contains(OutputMode.PortableApps));
        var legacyCombined = new ProjectAuthoring { Targets = [OutputMode.Standard, OutputMode.PortableApps], PortableExecutionKind = PortableExecutionKind.Pal };
        WorkflowStart.ToggleAlsoPortable(legacyCombined, false); WorkflowStart.ToggleAlsoPortable(legacyCombined, true);
        check("Legacy active portable behavior survives first uncheck and recheck", WorkflowStart.Readiness(legacyCombined) == PortableReadiness.Configure);
        var stable = new ProjectAuthoring { Targets = [OutputMode.Standard] }; stable.RawFields[WorkflowStart.StepKey] = WorkflowStep.Launch.ToString();
        stable.LaunchKind = ProjectLaunchKind.DataOnly;
        check("Inapplicable saved step safely falls back without destroying its stable draft", WorkflowStart.CurrentStep(stable) == WorkflowStep.Application && stable.RawFields[WorkflowStart.StepKey] == "Launch");
        var commits = 0;
        var refused = WorkflowStart.RunAfterSourceAcceptedAsync(() => Task.FromResult(false), () => commits++).GetAwaiter().GetResult();
        check("Source acceptance refusal/cancel cannot commit audit profile or documents", !refused && commits == 0);
        var failed = false;
        try { WorkflowStart.RunAfterSourceAcceptedAsync(() => Task.FromException<bool>(new InvalidOperationException("acceptance failed")), () => commits++).GetAwaiter().GetResult(); }
        catch (InvalidOperationException) { failed = true; }
        check("Source acceptance failure cannot commit audit profile or documents", failed && commits == 0);
        var accepted = WorkflowStart.RunAfterSourceAcceptedAsync(() => Task.FromResult(true), () => commits++).GetAwaiter().GetResult();
        check("Successful source acceptance commits exactly once", accepted && commits == 1);
    }

    private static ProjectAuthoring SavedWorkflow(IEnumerable<OutputMode> targets)
    {
        var saved = new ProjectAuthoring
        {
            Targets = targets.ToList(), SelectedOutput = OutputMode.PafPackage, Complexity = ComplexityMode.Standard,
            PortableExecutionKind = PortableExecutionKind.Pal, PortableProfileJson = "invalid retained profile draft",
            StandardSetup = new() { ScriptText = "invalid retained setup draft" },
            OutputPaths = Enum.GetValues<OutputMode>().ToDictionary(t => t, t => "C:/owned/custom-" + t),
            Documents = [new("invalid", "Other/Source/Custom.nsh", "nsh", "invalid unsaved document draft")],
            ExtensionData = new() { ["futureAuthoring"] = JsonSerializer.SerializeToElement(new[] { "unknown", "retained" }) }
        };
        saved.RawFields[WorkflowStart.IntentKey] = "UnrecognizedFutureIntent";
        saved.RawFields[WorkflowStart.VersionKey] = "future version";
        saved.RawFields[WorkflowStart.AlsoPortableKey] = "unknown checkbox hint";
        saved.RawFields[WorkflowStart.ReadinessKey] = "unknown readiness hint";
        saved.RawFields[WorkflowStart.StepKey] = WorkflowStep.Branding.ToString();
        saved.RawFields["UnknownFutureField"] = "exact unknown draft";
        saved.RawFields["Invalid:Profile:entry:Value"] = "unfinished value";
        return saved;
    }
}
