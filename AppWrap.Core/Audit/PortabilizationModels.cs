using System.Collections.Immutable;
using AppWrap.Core.TestHarness;

namespace AppWrap.Core.Audit;

public enum PortabilizationStage
{
    Planned, Preparing, DiscoveringHelp, Extracting, Installing, CapturingInstall, Exercising,
    CapturingRuntime, Synthesizing, Building, Validating, Completed, NeedsInput, Incomplete, Failed, Cancelled
}
public enum PortabilizationStrategy { None, DeclarativePal, NativeConfiguration, ClosedValueRecipe, ExpertUnmapped }
public enum PortabilizationValueDisposition { Disposable, Persistent }
public sealed record NativeEnvironmentEntry(string Name, string Value);
/// <summary>Untrusted proposal until exact product/version/document identity and owned A/B behavior are checked.</summary>
public sealed record NativePortabilityCandidate(string Id, string ProductName, string ProductVersion,
    string DocumentationReference, string DocumentationSha256)
{
    public ImmutableArray<NativeEnvironmentEntry> Environment { get; init; } = [];
    public ImmutableArray<string> Arguments { get; init; } = [];
    public ImmutableArray<string> ExpectedConfigPaths { get; init; } = [];
}
public sealed record NativePortabilityEvidence(string CandidateId, PortabilizationCoverageState State, string Summary);
/// <summary>Exact value scope only. No captured secret bytes or imported trust flag.</summary>
public sealed record PortabilizationValueRule(string LogicalKeyPath, string ValueName, string Kind, string View,
    PortabilizationValueDisposition Disposition, string OwnershipEvidence);
public enum PortabilizationInputFamily { Unknown, PortableArchive, Msi, InnoSetup, Nsis }
public enum PortabilizationCoverageState { Planned, Observed, Verified, Incomplete, Unavailable }
public enum PortabilizationValidationStatus { NotRun, ObservedWithLimits, PassedDeclaredScenarios, Incomplete, Failed }

/// <summary>Finite operation budgets; validation occurs at the service boundary.</summary>
public sealed record PortabilizationLimits(
    int InstallerTimeoutSeconds = 300, int ExerciseTimeoutSeconds = 30, int TotalTimeoutSeconds = 1200,
    long MaxSourceBytes = 4L * 1024 * 1024 * 1024, long MaxCaptureBytes = 8L * 1024 * 1024 * 1024,
    int MaxFiles = 50000, int MaxRegistryKeys = 10000, int MaxRegistryValues = 100000, int MaxDepth = 32);

/// <summary>One explicitly isolated conversion. A recipe is local inert JSON, never a script.</summary>
public sealed record PortabilizationRequest(
    string SourcePath, string DestinationFolder, OutputMode Target = OutputMode.PafPackage,
    string? LaunchExecutable = null, string? RecipePath = null, PortabilizationLimits? Limits = null,
    bool KeepScratch = false, bool Offline = true, string? AppName = null, string? AppVersion = null,
    string? Publisher = null, string? SourceSha256 = null)
{
    /// <summary>Explicit installer argument vector, passed only to the captured source inside the owned box.</summary>
    public ImmutableArray<string> InstallerArguments { get; init; } = [];
    public NativePortabilityCandidate? NativeOverride { get; init; }
    public ImmutableArray<PortabilizationValueRule> ValueRules { get; init; } = [];
}

public sealed record PortabilizationDecision(string Code, string Message, bool Blocking = true)
{
    public ImmutableArray<string> Choices { get; init; } = [];
}
public sealed record PortabilizationLaunchCandidate(string RelativePath, int Score, string Reason);
public sealed record PortabilizationFieldEvidence(string Field, string Value, AuditConfidence Confidence,
    string Source, PortabilizationStage Stage);
public sealed record PortabilizationMetadata(string AppName, string AppVersion, string Publisher = "",
    string Description = "", string Website = "", string License = "")
{
    public ImmutableArray<PortabilizationFieldEvidence> Evidence { get; init; } = [];
}
public sealed record PortabilizationCoverage(PortabilizationStage Stage, string Scope,
    PortabilizationCoverageState State, string Detail);
public sealed record PortabilizationAction(PortabilizationStage Stage, string Description)
{
    public string? Executable { get; init; }
    public ImmutableArray<string> Arguments { get; init; } = [];
    public int? TimeoutSeconds { get; init; }
    public string? Reason { get; init; }
}
public sealed record PortabilizationToolIdentity(string Role, string Path, string Sha256, string Version);

/// <summary>
/// Read-only preview. The creating service binds this exact instance to an in-session identity;
/// deserialization, copying with changed members, or constructing a record grants no execution authority.
/// Metadata/readiness here describe inspection, never a successful isolated run.
/// </summary>
public sealed record PortabilizationPlan(
    Guid Id, PortabilizationRequest Request, string SourceSha256, PortabilizationInputFamily InputFamily,
    bool IsolatedExecutionAvailable, string PrerequisiteSummary, PortabilizationMetadata Metadata)
{
    public ImmutableArray<PortabilizationDecision> Decisions { get; init; } = [];
    public ImmutableArray<PortabilizationLaunchCandidate> LaunchCandidates { get; init; } = [];
    public ImmutableArray<PortabilizationAction> Actions { get; init; } = [];
    public ImmutableArray<PortabilizationToolIdentity> Tools { get; init; } = [];
    public string? SelectedLaunchExecutable { get; init; }
    public NativePortabilityCandidate? NativeCandidate { get; init; }
    public bool CanExecute => IsolatedExecutionAvailable && !Decisions.Any(item => item.Blocking);
}

public sealed record PortabilizationProgress(PortabilizationStage Stage, string Message, int? Percent = null);
public sealed record PortabilizationArtifact(string Path, string Sha256, long Bytes, string Kind);

/// <summary>Durable outputs and honest terminal state. Raw registry data is not included in UI/log DTOs.</summary>
public sealed record PortabilizationResult(PortabilizationStage Stage)
{
    public string? ProjectPath { get; init; }
    public string? PayloadFolder { get; init; }
    public string? EvidenceFolder { get; init; }
    public PortabilizationMetadata? Metadata { get; init; }
    public PortabilizationStrategy Strategy { get; init; } = PortabilizationStrategy.None;
    public ImmutableArray<NativePortabilityEvidence> NativeEvidence { get; init; } = [];
    public ImmutableArray<PortabilizationArtifact> Artifacts { get; init; } = [];
    public ImmutableArray<PortabilizationCoverage> Coverage { get; init; } = [];
    public ImmutableArray<PortabilizationDecision> Decisions { get; init; } = [];
    public PortabilizationValidationStatus Validation { get; init; } = PortabilizationValidationStatus.NotRun;
    public CleanupOutcome Cleanup { get; init; } = new("NotStarted", [], []);
    public string? Error { get; init; }
}

public interface IPortabilizationService
{
    /// <summary>Bounded inspection only: no extraction process, output creation, state save or sandbox change.</summary>
    Task<PortabilizationPlan> PlanAsync(PortabilizationRequest request, CancellationToken cancellationToken = default);
    /// <summary>
    /// Executes only this service's original plan. Operational failure/cancellation returns a terminal
    /// result with retained paths/cleanup; a fabricated, stale or already used plan is rejected.
    /// </summary>
    Task<PortabilizationResult> ExecuteAsync(PortabilizationPlan plan,
        IProgress<PortabilizationProgress>? progress = null, CancellationToken cancellationToken = default);
}
