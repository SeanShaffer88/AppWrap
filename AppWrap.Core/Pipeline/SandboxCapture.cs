using AppWrap.Core.Audit;
using AppWrap.Core.TestHarness;
using System.Collections.Immutable;

namespace AppWrap.Core.Pipeline;

/// <summary>Read-only prerequisite information, never proof of a successful isolated operation.</summary>
public sealed record SandboxCaptureReadiness(bool Available, string Summary, IReadOnlyList<CoverageIssue> CoverageIssues)
{
    public IReadOnlyList<PortabilizationToolIdentity> Tools { get; init; } = [];
}
public sealed record SandboxCaptureRoots(string FileRoot, string KeyRoot, string IpcRoot);
public enum SandboxCaptureRunPurpose { Installer, Extraction, Exercise, Help }
/// <summary>Descriptive receipt only. The issuing provider also requires this exact in-session object.</summary>
public sealed record SandboxCaptureLease(Guid LeaseId, string BoxName, SandboxCaptureRoots Roots);
public sealed record SandboxCapturedFile(string PhysicalPath, string BoxRelativePath, string? LogicalPath,
    string Sha256, long Bytes, string DeletionState = "Present");
/// <summary>Private capture data. Do not serialize registry contents into ordinary logs or UI results.</summary>
public sealed record SandboxCapturedRegistryValue(string LogicalKeyPath, string Name, string Kind,
    object? Data, string View, string DeletionState = "Present");
public enum SandboxRegistryDeletionScope { AppBranch, BackupKey, BackupAncestor, EngineBootstrap }
/// <summary>PRIVATE V2 HOST-FALLBACK suppression, never absence of a current physical copy value/key.</summary>
public sealed record SandboxRegistryDeletionRecord(string LogicalKeyPath, string? ValueName, string View, SandboxRegistryDeletionScope Scope);
/// <summary>PRIVATE bounded engine journal evidence; never serialize into ordinary results, logs or portable payload.</summary>
public sealed record SandboxRegistryDeletionJournal(string Status, string? Sha256, long Bytes, ImmutableArray<SandboxRegistryDeletionRecord> Records)
{
    public int Version { get; init; } = 1;
    public RegistryDeletionMode Mode { get; init; } = RegistryDeletionMode.PackagedValidationV2;
    public ImmutableArray<byte> RawBytes { get; init; } = [];
    public int ObservedKeyRecords { get; init; }
    public int ObservedValueRecords { get; init; }
}
/// <summary>PRIVATE provider-issued pre-PAL observation of the fixed pinned-engine initialization masks.
/// Descriptive evidence only: imported records do not grant provider ownership or application proof.</summary>
public sealed record SandboxRegistryEngineBootstrapBaseline(Guid LeaseId, string BoxName, SandboxCaptureRoots Roots,
    string EngineIdentity, string SourceIdentity, string JournalSha256, Guid CheckpointId, DateTimeOffset CapturedAt,
    ImmutableArray<SandboxRegistryDeletionRecord> Records);
/// <summary>PRIVATE checkpoint diagnostics. Never project into ordinary logs, UI/CLI results, audit or project files.</summary>
public sealed record SandboxCapturePrivateDiagnostic(string Area, string Code, string Operation, string OwnedNativeRoot,
    string RelativeOwnedKeyContext, string? ExceptionType, string? Message, int? HResult, int? NativeErrorCode, string? StackTrace)
{
    public string? RegistryValueName { get; init; }
    public uint? RegistryType { get; init; }
    public long? CheckedDataLength { get; init; }
    public IReadOnlyDictionary<string, int> OriginalStringUnits { get; init; } = ImmutableDictionary<string, int>.Empty;
    public bool Truncated { get; init; }
    public int? OriginalDiagnosticCount { get; init; }
    public int? CapturedDiagnosticCount { get; init; }
    public bool DiagnosticsTruncated { get; init; }
}
/// <summary>A PRIVATE bounded retained-state checkpoint, not an all-writes journal. Do not serialize into ordinary logs, UI/CLI results, audit or project files.</summary>
public sealed record SandboxCaptureCheckpoint(Guid LeaseId, string BoxName, SandboxCaptureRoots Roots,
    PortabilizationStage Stage, DateTimeOffset CapturedAt, IReadOnlyList<SandboxCapturedFile> Files,
    IReadOnlyList<SandboxCapturedRegistryValue> Registry, IReadOnlyList<CoverageIssue> CoverageIssues, bool Quiescent)
{
    public IReadOnlyList<SandboxCapturePrivateDiagnostic> PrivateDiagnostics { get; init; } = [];
    public SandboxRegistryDeletionJournal? RegistryDeletionJournal { get; init; }
    public Guid CheckpointId { get; init; }
    public SandboxRegistryEngineBootstrapBaseline? RegistryEngineBootstrapBaseline { get; init; }
}

/// <summary>Additive isolated capture contract; legacy provider consumers remain source compatible.</summary>
public interface ISandboxCaptureProvider : ISandboxProvider
{
    SandboxCaptureReadiness InspectCapture();
    Task<SandboxCaptureLease> OpenCaptureAsync(SandboxieBoxSpec spec, PortabilizationLimits limits, CancellationToken token);
    Task<SandboxRunOutcome> RunCapturedAsync(SandboxCaptureLease lease, string executable,
        IReadOnlyList<string> arguments, IReadOnlyDictionary<string, string> environment, TimeSpan timeout, CancellationToken token,
        SandboxCaptureRunPurpose purpose = SandboxCaptureRunPurpose.Installer);
    Task<SandboxCaptureCheckpoint> CaptureAsync(SandboxCaptureLease lease, PortabilizationStage stage, CancellationToken token);
    Task<CleanupOutcome> CloseCaptureAsync(SandboxCaptureLease lease, CancellationToken token);
}

/// <summary>Optional application-only overrides parsed by an already boxed, identity-checked Start.exe.
/// The unboxed launcher retains the provider's closed OS and owned temporary environment.</summary>
public interface ISandboxNativeLaunchProvider : ISandboxCaptureProvider
{
    Task<SandboxRunOutcome> RunApplicationWithEnvironmentAsync(SandboxCaptureLease lease, string executable,
        IReadOnlyList<string> arguments, IReadOnlyDictionary<string, string> applicationEnvironment,
        IReadOnlyDictionary<string, string> temporaryEnvironment, TimeSpan timeout, CancellationToken token);
}
