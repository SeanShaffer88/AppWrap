namespace AppWrap.Core.Projects;

/// <summary>The exact local toolchain versions reported by the PAF compatibility contract.</summary>
public sealed record PafToolchainVersions(string PafSpecVersion, string InstallerVersion, string LauncherVersion);

/// <summary>One read-only, static PAF inspection result. Contract version is independent of project schema versions.</summary>
public sealed record PafCompatibilityReport(
    int ContractVersion,
    string AssessmentScope,
    string Status,
    string Root,
    bool ProjectFilePresent,
    string ProjectName,
    string TargetPafSpecVersion,
    PafToolchainVersions Toolchain,
    string RuntimeQualification,
    IReadOnlyList<PafDiagnostic> Diagnostics);

/// <summary>Versioned local adapter for documented PAF metadata and AppWrap's pinned toolchain.</summary>
public static class PafCompatibilityAdapter
{
    public const int CurrentContractVersion = 1;
    public const string StaticAssessmentScope = "static-only";
    public const string RuntimeQualificationNotAssessed = "not-assessed";
    public const string StatusCompatible = "compatible";
    public const string StatusReviewRequired = "review-required";
    public const string StatusBlocked = "blocked";

    /// <summary>
    /// Inspects local project/PAF metadata without saving a project, downloading tools,
    /// executing installers or asserting runtime qualification.
    /// </summary>
    public static PafCompatibilityReport Inspect(string root)
    {
        if (string.IsNullOrWhiteSpace(root)) throw new UserInputException("Choose a PAF project folder that still exists.");
        var fullRoot = Path.GetFullPath(root);
        InputRules.SafePath(fullRoot);
        if (!Directory.Exists(fullRoot)) throw new UserInputException("Choose a PAF project folder that still exists.");

        var projectFilePresent = File.Exists(ProjectStore.PathFor(fullRoot));
        var project = ProjectStore.Load(fullRoot) ?? ProjectStore.Infer(fullRoot, captureSnapshot: false);
        var diagnostics = PafValidator.Validate(fullRoot, project);
        var status = diagnostics.Any(d => d.Severity == PafDiagnosticSeverity.Error)
            ? StatusBlocked
            : diagnostics.Any(d => d.Severity == PafDiagnosticSeverity.Warning)
                ? StatusReviewRequired
                : StatusCompatible;

        return new PafCompatibilityReport(
            CurrentContractVersion, StaticAssessmentScope, status, fullRoot, projectFilePresent,
            project.Name, project.PafSpecVersion,
            new PafToolchainVersions(
                PafLayout.DefaultPafSpecVersion,
                PafLayout.PinnedPortableAppsInstallerVersion,
                PafLayout.PinnedPortableAppsLauncherVersion),
            RuntimeQualificationNotAssessed, Array.AsReadOnly(diagnostics.ToArray()));
    }
}
