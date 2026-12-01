using AppWrap.Core.PortableProfiles;
using AppWrap.Core.Projects;

namespace AppWrap.Core.Wizard;

public enum WorkflowIntent { Setup, MakePortable, PackageAlreadyPortable }
public enum WorkflowStep { Application, Details, Launch, PortableSettings, Shortcuts, FinishOptions, Branding, OutputReview }
public enum PortableReadiness { AlreadyPortable, Configure }

/// <summary>Pure presentation state over canonical targets. Loading and rendering never rewrite project choices.</summary>
public static class WorkflowStart
{
    public const string IntentKey = "Workflow.Intent";
    public const string VersionKey = "Workflow.Version";
    public const string AlsoPortableKey = "Workflow.AlsoPortableInstaller";
    public const string ReadinessKey = "Workflow.PortableReadiness";
    public const string StepKey = "Workflow.Step";
    public static WorkflowIntent Intent(ProjectAuthoring state)
    {
        var inferred = state.Targets.Contains(OutputMode.Standard) ? WorkflowIntent.Setup
            : state.Targets.Contains(OutputMode.PafPackage) ? WorkflowIntent.MakePortable : WorkflowIntent.PackageAlreadyPortable;
        if (!state.RawFields.TryGetValue(IntentKey, out var saved) || !Enum.TryParse<WorkflowIntent>(saved, false, out var intent) || !Enum.IsDefined(intent)) return inferred;
        return Matches(intent, state.Targets) ? intent : inferred;
    }
    public static bool Matches(WorkflowIntent intent, IReadOnlyCollection<OutputMode> targets) => intent switch
    {
        WorkflowIntent.Setup => targets.Contains(OutputMode.Standard) && targets.All(t => t is OutputMode.Standard or OutputMode.PortableApps) && targets.Distinct().Count() == targets.Count,
        WorkflowIntent.MakePortable => targets.Count == 1 && targets.Contains(OutputMode.PafPackage),
        _ => targets.Count == 1 && targets.Contains(OutputMode.PortableApps)
    };
    public static bool HasSavedMismatch(ProjectAuthoring state) => !Matches(Intent(state), state.Targets)
        || state.RawFields.TryGetValue(IntentKey, out var value) && value != Intent(state).ToString()
        || Intent(state) == WorkflowIntent.Setup && state.RawFields.TryGetValue(AlsoPortableKey, out var also) && (!bool.TryParse(also, out var flag) || flag != state.Targets.Contains(OutputMode.PortableApps));
    public static PortableReadiness? Readiness(ProjectAuthoring state)
    {
        if (state.RawFields.TryGetValue(ReadinessKey, out var saved) && saved == "Unanswered") return null;
        if (saved == null && !state.Targets.Any(t => t != OutputMode.Standard)) return null;
        // Effective execution kind wins over stale/unknown presentation hints in saved projects.
        return state.PortableExecutionKind == PortableExecutionKind.Pal ? PortableReadiness.Configure : PortableReadiness.AlreadyPortable;
    }
    public static void Select(ProjectAuthoring state, WorkflowIntent intent, bool fresh)
        => Select(state, intent, fresh, forceTargetSelection: false);
    public static void Select(ProjectAuthoring state, WorkflowIntent intent, bool fresh, bool forceTargetSelection)
    {
        if (!Enum.IsDefined(intent)) throw new ArgumentOutOfRangeException(nameof(intent));
        if (!fresh && !forceTargetSelection && Intent(state) == intent)
        {
            // Resume the authoritative saved choices, including conflicting or future presentation hints.
            state.RawFields[StepKey] = WorkflowStep.Application.ToString(); return;
        }
        state.RawFields[VersionKey] = "1"; state.RawFields[IntentKey] = intent.ToString();
        state.Targets = intent switch { WorkflowIntent.Setup => [OutputMode.Standard], WorkflowIntent.MakePortable => [OutputMode.PafPackage], _ => [OutputMode.PortableApps] };
        state.SelectedOutput = state.Targets[0]; state.RawFields[AlsoPortableKey] = "false";
        if (intent != WorkflowIntent.Setup) SetReadiness(state, intent == WorkflowIntent.MakePortable ? PortableReadiness.Configure : PortableReadiness.AlreadyPortable);
        else if (fresh) { state.RawFields[ReadinessKey] = "Unanswered"; state.PortableExecutionKind = PortableExecutionKind.PackagingOnly; }
        state.RawFields[StepKey] = WorkflowStep.Application.ToString();
    }
    public static void ToggleAlsoPortable(ProjectAuthoring state, bool selected)
    {
        if (!state.RawFields.ContainsKey(ReadinessKey))
        {
            // Existing active portable targets establish legacy behavior; a Standard-only default enum does not.
            state.RawFields[ReadinessKey] = state.Targets.Any(t => t != OutputMode.Standard)
                ? (state.PortableExecutionKind == PortableExecutionKind.Pal ? PortableReadiness.Configure : PortableReadiness.AlreadyPortable).ToString()
                : "Unanswered";
        }
        if (selected && !state.Targets.Contains(OutputMode.PortableApps)) state.Targets.Add(OutputMode.PortableApps);
        if (!selected) state.Targets.RemoveAll(t => t == OutputMode.PortableApps);
        state.RawFields[AlsoPortableKey] = selected ? "true" : "false"; state.RawFields[VersionKey] = "1";
    }
    public static void SetReadiness(ProjectAuthoring state, PortableReadiness value)
    {
        if (!Enum.IsDefined(value)) throw new ArgumentOutOfRangeException(nameof(value));
        state.RawFields[ReadinessKey] = value.ToString();
        state.PortableExecutionKind = value == PortableReadiness.Configure ? PortableExecutionKind.Pal : PortableExecutionKind.PackagingOnly;
    }
    public static IReadOnlyList<WorkflowStep> Steps(ProjectAuthoring state)
    {
        var result = new List<WorkflowStep> { WorkflowStep.Application, WorkflowStep.Details };
        if (state.LaunchKind == ProjectLaunchKind.Application) result.Add(WorkflowStep.Launch);
        if (state.Targets.Any(t => t != OutputMode.Standard)) result.Add(WorkflowStep.PortableSettings);
        if (state.Targets.Contains(OutputMode.Standard))
        {
            if (state.LaunchKind == ProjectLaunchKind.Application) result.Add(WorkflowStep.Shortcuts);
            result.Add(WorkflowStep.FinishOptions);
        }
        result.Add(WorkflowStep.Branding); result.Add(WorkflowStep.OutputReview); return result.AsReadOnly();
    }
    public static WorkflowStep CurrentStep(ProjectAuthoring state)
    {
        var steps = Steps(state);
        return state.RawFields.TryGetValue(StepKey, out var saved) && Enum.TryParse<WorkflowStep>(saved, false, out var parsed) && steps.Contains(parsed) ? parsed : WorkflowStep.Application;
    }
    public static void CarryPending(ProjectAuthoring pending, ProjectAuthoring inferred)
    {
        inferred.Targets = pending.Targets.ToList(); inferred.SelectedOutput = pending.SelectedOutput; inferred.PortableExecutionKind = pending.PortableExecutionKind; inferred.Complexity = pending.Complexity;
        foreach (var key in new[] { VersionKey, IntentKey, AlsoPortableKey, ReadinessKey, StepKey })
            if (pending.RawFields.TryGetValue(key, out var value)) inferred.RawFields[key] = value;
    }
    public static string TargetLabel(OutputMode mode) => mode switch
    { OutputMode.Standard => "Windows setup", OutputMode.PortableApps => "PortableApps.com installer", OutputMode.PafPackage => "Portable app folder", _ => mode.ToString() };
    public static string Summary(ProjectAuthoring state) => string.Join(" · ", state.Targets.Select(TargetLabel));
    public static string StepTitle(WorkflowStep step) => step switch
    { WorkflowStep.Details => "App details", WorkflowStep.Launch => "Launch file", WorkflowStep.PortableSettings => "Portable settings", WorkflowStep.FinishOptions => "Finish options", WorkflowStep.OutputReview => "Save and review", _ => step.ToString() };
    /// <summary>Host-neutral acceptance boundary. Keep the caller's context for its UI/session commit; never commit on refusal/failure.</summary>
    public static async Task<bool> RunAfterSourceAcceptedAsync(Func<Task<bool>> acceptSource, Action commit)
    {
        ArgumentNullException.ThrowIfNull(acceptSource); ArgumentNullException.ThrowIfNull(commit);
        if (!await acceptSource()) return false;
        commit(); return true;
    }
}
