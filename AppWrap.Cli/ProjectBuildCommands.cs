using System.Text.Json;
using System.Text.Json.Nodes;
using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.Projects;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.PortableProfiles;
using AppWrap.Generators;

namespace AppWrap.Cli;

public static partial class CommandRouter
{
    private static CliResult ExportProjectSources(CliInvocation invocation, CancellationToken token)
    {
        var output = invocation.Value("output") ?? throw new CliUsageException("Source export requires --output naming a new folder.", invocation.CommandKey);
        if (invocation.DryRun) throw new CliUsageException("Source export is an explicit write operation; no dry-run mode is provided.", invocation.CommandKey);
        OpenProjectTarget(invocation.Positionals[0]).ExportAuthoringSources(output, token);
        var result = new CliResult { Command = invocation.CommandKey, Data = new JsonObject { ["output"] = Path.GetFullPath(output), ["applicationCopied"] = false, ["compilerExecuted"] = false } };
        result.Lines.Add("Exported exact authoring drafts: " + Path.GetFullPath(output)); return result;
    }
    private static ProjectSession OpenProjectTarget(string target) => File.Exists(target) ? ProjectSession.OpenFile(Path.GetFullPath(target)) : ProjectSession.Open(Path.GetFullPath(target));
    private static JsonObject? FailureEvidence(Exception error)
    {
        var cleanup = OperationCleanup.GetOutcome(error); var retainedProject = error.Data["AppWrap.ProjectSaveRetained"] as string[];
        var compilerSources = error.Data["AppWrap.CompilerSources"]; var exportRetained = error.Data["AppWrap.AuthoringExportRetained"] as string;
        return cleanup == null && retainedProject == null && compilerSources == null && exportRetained == null ? null : new JsonObject
        { ["cleanup"] = JsonSerializer.SerializeToNode(cleanup), ["retainedProjectSaveFiles"] = JsonSerializer.SerializeToNode(retainedProject), ["compilerSources"] = JsonSerializer.SerializeToNode(compilerSources), ["retainedAuthoringExport"] = exportRetained };
    }
    private static async Task<CliResult> BuildCanonicalAsync(CliInvocation invocation, CliEnvironment environment, CancellationToken token)
    {
        var result = new CliResult { Command = "build" }; var options = BuildCommandOptions.FromInvocation(invocation);
        if (invocation.Has("project") && invocation.Has("preset")) throw new CliUsageException("Choose either --project or --preset.", "build");
        var savedProject = invocation.Value("project") ?? invocation.Value("preset");
        ProjectSession session;
        if (savedProject != null)
        {
            session = Directory.Exists(savedProject) ? ProjectSession.Open(savedProject) : ProjectSession.OpenFile(savedProject);
            if (invocation.Has("preset") && options.Source == null) throw new CliUsageException("--preset requires an explicit --source folder.", "build");
            if (options.Source != null) session.Authoring.SourceFolder = Path.GetFullPath(options.Source);
        }
        else
        {
            if (options.Source == null) throw new CliUsageException("Build requires --source or a complete saved --project.", "build");
            session = ProjectSession.Open(Path.GetFullPath(options.Source));
        }
        var authoring = session.Authoring; var source = session.SourceRoot;
        if (invocation.Value("name") is { } name) session.Project.Name = name;
        if (invocation.Value("version") is { } version) authoring.AppVersion = version;
        if (invocation.Value("source-kind") is { } sourceKind) authoring.SourceKind = ParseEnum<ProjectSourceKind>(sourceKind, "source-kind");
        if (invocation.Value("launch-kind") is { } launchKind) authoring.LaunchKind = ParseEnum<ProjectLaunchKind>(launchKind, "launch-kind");
        if (invocation.Value("package-kind") is { } packageKind) authoring.PackageKind = ParseEnum<PortablePackageKind>(packageKind, "package-kind");
        if (invocation.Value("launch") is { } launch) authoring.MainExecutable = launch;
        if (authoring.LaunchKind == ProjectLaunchKind.Application && string.IsNullOrWhiteSpace(authoring.MainExecutable))
        {
            var executables = InputRules.Executables(source);
            if (authoring.SourceKind == ProjectSourceKind.ExistingPafProject) executables = executables.Where(e => InputRules.IsWithin(Path.Combine(source, e), Path.Combine(source, "App"))).ToArray();
            authoring.MainExecutable = executables.Count == 1 ? executables[0] : throw new UserInputException("Select the exact application target with --launch, or declare a profile-defined/data-only launch kind. Found " + executables.Count + " source executables.");
        }
        if (invocation.Value("scratch") is { } scratch) authoring.ScratchRoot = Path.GetFullPath(scratch);
        if (invocation.Value("policy") is { } policy) authoring.PolicyPath = Path.GetFullPath(policy);
        if (invocation.Value("icon") is { } icon) session.Project.IconPath = Path.GetFullPath(icon);
        if (invocation.Value("setup-icon") is { } setupIcon) authoring.SetupIconPath = Path.GetFullPath(setupIcon);
        if (invocation.Value("sidebar") is { } sidebar) session.Project.SidebarImagePath = Path.GetFullPath(sidebar);
        if (invocation.Value("standard-script") is { } script) authoring.StandardSetup.ScriptText = ReadAuthoringFile(script);
        authoring.CreateStartMenuShortcut = invocation.TriState("start-menu") ?? (authoring.LaunchKind == ProjectLaunchKind.Application && authoring.CreateStartMenuShortcut);
        authoring.CreateDesktopShortcut = invocation.TriState("desktop") ?? (authoring.LaunchKind == ProjectLaunchKind.Application && authoring.CreateDesktopShortcut);
        var completion = authoring.StandardOptions;
        authoring.StandardOptions = StandardInstallerOptions.Normalize(completion with
        {
            OfferLaunchAfterInstall = invocation.TriState("run-after") ?? (authoring.LaunchKind == ProjectLaunchKind.Application && completion.OfferLaunchAfterInstall),
            OfferStartWithWindows = invocation.Has("startup") || (authoring.LaunchKind == ProjectLaunchKind.Application && completion.OfferStartWithWindows),
            OfferDeveloperWebsite = invocation.Has("website") || completion.OfferDeveloperWebsite,
            DeveloperWebsite = invocation.Value("website") ?? completion.DeveloperWebsite
        });
        if (options.Profile != null && options.AuditDraft != null) throw new CliUsageException("Choose either --profile or --audit-draft.", "build");
        if (options.Profile != null || options.AuditDraft != null)
        {
            var (profile, _) = LoadProfileFile(options.Profile ?? options.AuditDraft!);
            var workspace = new ProfileWorkspaceState(); workspace.LoadProfile(profile);
            authoring.PortableProfileJson = workspace.ExportProfileText(); authoring.PortableExecutionKind = profile.ExecutionKind;
        }
        if (invocation.Has("mode")) authoring.Targets = options.Mode switch
        {
            "both" => [OutputMode.Standard, OutputMode.PortableApps], "portable" => [OutputMode.PortableApps], "paf" => [OutputMode.PafPackage], _ => [OutputMode.Standard]
        };
        var style = invocation.Value("filename-style") is { } styleWord ? BuildCommandOptions.ParseStyle(styleWord)
            : BuildCommandOptions.IsStyleWord(authoring.NamingStyle) ? BuildCommandOptions.ParseStyle(authoring.NamingStyle) : PackageNamingStyle.NameVersionSetup;
        authoring.NamingStyle = style.ToString();
        var desktop = DefaultOutputFolder();
        foreach (var mode in authoring.Targets)
        {
            if (invocation.Value("output") is { } selected)
                authoring.OutputPaths[mode] = authoring.Targets.Count > 1 ? Path.Combine(Path.GetFullPath(selected), PackageNaming.GetFileName(session.Project.Name, authoring.AppVersion, mode, style))
                    : mode == OutputMode.PafPackage ? Path.Combine(Path.GetFullPath(selected), PackageNaming.GetFolderName(session.Project.Name)) : Path.GetFullPath(selected);
            else if (!authoring.OutputPaths.ContainsKey(mode)) authoring.OutputPaths[mode] = mode == OutputMode.PafPackage
                ? Path.Combine(desktop, PackageNaming.GetFolderName(session.Project.Name)) : Path.Combine(desktop, PackageNaming.GetFileName(session.Project.Name, authoring.AppVersion, mode, style));
        }
        session.DiscoverSourceIncludes();
        if (invocation.Has("acknowledge-force-cleanup") && authoring.PortableProfileJson != null)
            session.ApproveDocumentReview(new("profile", "profile", "json", authoring.PortableProfileJson), "ForceCleanup");
        ApplySourceApprovals(session, invocation.Value("approve-sources"));
        var snapshot = session.CreateSnapshot();
        var planned = await new BuildPlanningService(environment.BaseDirectory, environment.StateDirectory).CreatePlanAsync(snapshot, token).ConfigureAwait(false);
        result.Diagnostics.AddRange(planned.Diagnostics.Select(d => new CliDiagnostic(d.Severity.ToString().ToLowerInvariant(), d.Code, d.Path, null, null, d.Message, d.Hint)));
        result.Data = new JsonObject
        {
            ["mode"] = authoring.Targets.Count == 1 ? ModeWord(authoring.Targets[0]) : "both", ["name"] = session.Project.Name, ["version"] = authoring.AppVersion, ["launch"] = authoring.MainExecutable,
            ["dryRun"] = invocation.DryRun, ["source"] = source, ["sourceKind"] = authoring.SourceKind.ToString(), ["launchKind"] = authoring.LaunchKind.ToString(),
            ["snapshotRevision"] = snapshot.Revision, ["planHash"] = planned.Plan?.PlanHash,
            ["outputs"] = JsonSerializer.SerializeToNode(authoring.Targets.Select(t => new { mode = ModeWord(t), path = authoring.OutputPaths[t] })),
            ["reviewRequests"] = JsonSerializer.SerializeToNode(SourceReviewRequests(snapshot))
        };
        if (!planned.CanBuild)
        { result.ExitCode = 3; result.Error = "Preflight found blocking diagnostics; nothing was built."; AddDiagnosticLines(result); return result; }
        if (invocation.Has("preview")) result.Data["preview"] = JsonSerializer.SerializeToNode(PreviewSources(planned.Plan!));
        if (invocation.DryRun)
        { result.Lines.Add("Dry run: shared complete preflight passed; nothing was written or executed."); AddDiagnosticLines(result); return result; }
        if (invocation.Value("save-project") is { } saveProject) session.SaveAs(Path.GetFullPath(saveProject), overwriteExisting: options.Overwrite);
        var replacements = options.Overwrite ? planned.Plan!.Outputs.Where(o => o.Exists).Select(o => o.Path).ToArray() : [];
        var built = await new BuildService(environment.BaseDirectory, environment.StateDirectory).ExecutePlanAsync(planned.Plan!, replacements, token,
            environment.Verbose == null ? null : new SynchronousProgress<BatchBuildPhase>(p => environment.Verbose("build: " + p))).ConfigureAwait(false);
        result.Data["outputs"] = JsonSerializer.SerializeToNode(built.Select((r, index) => new { mode = ModeWord(authoring.Targets[index]), path = r.OutputPath, sha256 = r.Sha256, bytes = r.Bytes, cleanupWarning = r.CleanupWarning, buildRecord = r.BuildRecordPath }));
        foreach (var build in built)
        { result.Lines.Add("Built " + build.OutputPath + " (sha256 " + build.Sha256 + ")"); if (!string.IsNullOrWhiteSpace(build.CleanupWarning)) result.Lines.Add("Warning: " + build.CleanupWarning); }
        if (invocation.Has("project") || invocation.Has("save-project"))
        {
            foreach (var target in authoring.Targets) session.Project.BuildModeHistory.Add(new(target.ToString(), DateTimeOffset.UtcNow));
            var identity = planned.Plan!.InputIdentities.Single(i => i.Purpose == "SourceTree"); session.Project.SourceSnapshotHash = identity.Sha256;
            try { session.Save(); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException or UserInputException) { result.Lines.Add("Builds completed; project history could not be saved: " + error.Message); }
        }
        AddDiagnosticLines(result); return result;
    }

    private static T ParseEnum<T>(string value, string option) where T : struct, Enum => Enum.TryParse<T>(value, true, out var result) && Enum.IsDefined(result) ? result : throw new CliUsageException("--" + option + " must be one of: " + string.Join(", ", Enum.GetNames<T>()), "build");
    private static string ReadAuthoringFile(string path)
    { InputRules.SafePath(path); if (!File.Exists(path) || new FileInfo(path).Length > 1_000_000) throw new UserInputException("Authoring input is missing or exceeds 1 MB: " + path); return File.ReadAllText(path); }
    private static IReadOnlyList<TrustApproval> ReadApprovalArguments(string? json)
    {
        if (json == null) return [];
        if (json.Length > 1_000_000) throw new CliUsageException("Source approval arguments exceed the supported size.");
        try
        {
            var approvals = JsonSerializer.Deserialize<TrustApproval[]>(json, new JsonSerializerOptions { PropertyNameCaseInsensitive = true, UnmappedMemberHandling = System.Text.Json.Serialization.JsonUnmappedMemberHandling.Disallow }) ?? [];
            if (approvals.Length > 128 || approvals.Any(a => a == null || string.IsNullOrWhiteSpace(a.RelativePath) || a.Sha256 is not { Length: 64 } || !a.Sha256.All(Uri.IsHexDigit) || string.IsNullOrWhiteSpace(a.Purpose) || a.Scope != "RuntimeSource")) throw new JsonException("Every approval needs an exact relative path, SHA-256, purpose and RuntimeSource scope; up to 128 per invocation.");
            return approvals;
        }
        catch (JsonException error) { throw new CliUsageException("--approve-sources must be an explicit JSON array: " + error.Message); }
    }
    private static void ApplySourceApprovals(ProjectSession session, string? json)
    {
        foreach (var approval in ReadApprovalArguments(json))
        {
            if (approval.Scope != "RuntimeSource") throw new UserInputException("Unknown source approval scope.");
            var document = approval.Purpose.Equals("standard-setup", StringComparison.OrdinalIgnoreCase) ? StandardSetupSourcePolicy.ReviewDocument(session.Authoring.StandardSetup)
                : session.Documents.FirstOrDefault(d => d.RelativePath.Equals(approval.RelativePath, StringComparison.OrdinalIgnoreCase)) is { } state ? new ProjectDocumentDraft(state.Id, state.RelativePath, state.Language, state.Text) : throw new UserInputException("Source review names an unknown captured document: " + approval.RelativePath);
            var hash = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(document.Text)));
            if (!document.RelativePath.Equals(approval.RelativePath, StringComparison.OrdinalIgnoreCase) || !hash.Equals(approval.Sha256, StringComparison.OrdinalIgnoreCase)) throw new UserInputException("The source differs from its explicit reviewed hash: " + approval.RelativePath);
            session.ApproveDocumentReview(document, approval.Purpose);
        }
    }
    private static object[] SourceReviewRequests(ProjectSnapshot snapshot)
    {
        var documents = snapshot.Documents.Where(d => d.RelativePath.EndsWith(".nsh", StringComparison.OrdinalIgnoreCase) || d.RelativePath.EndsWith(".nsi", StringComparison.OrdinalIgnoreCase) || d.RelativePath.EndsWith(".iss", StringComparison.OrdinalIgnoreCase)).ToList();
        if (StandardSetupSourcePolicy.HasContent(snapshot.Authoring.StandardSetup)) documents.Add(StandardSetupSourcePolicy.ReviewDocument(snapshot.Authoring.StandardSetup));
        return documents.Select(d => (object)new
        {
            relativePath = d.RelativePath, sha256 = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(d.Text))),
            purpose = d.RelativePath.Equals(PafLayout.LauncherCustomPath, StringComparison.OrdinalIgnoreCase) ? "launcher" : d.RelativePath.Equals(PafLayout.InstallerCustomPath, StringComparison.OrdinalIgnoreCase) || d.RelativePath.Equals(RuntimeSourcePolicy.PluginInstallerPath, StringComparison.OrdinalIgnoreCase) ? "installer" : d.Id == "standard-setup" ? "standard-setup" : "source-include", scope = "RuntimeSource"
        }).ToArray();
    }
    private static IReadOnlyDictionary<string, string> PreviewSources(BuildPlan plan)
    {
        var result = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var input in plan.Inputs)
            if (input.Mode == OutputMode.Standard) result["Standard/package.iss"] = InnoSetupGenerator.Generate(input, "CAPTURED_PAYLOAD", "OWNED_OUTPUT");
            else
            {
                result["Portable/appinfo.ini"] = PortableAppsGenerator.Generate(input);
                if (input.Profile?.ExecutionKind == PortableExecutionKind.Pal) result["Portable/launcher.ini"] = PortableLauncherGenerator.Generate(input, input.Profile);
                result["Portable/installer.ini"] = input.Profile == null ? UpgradeGuardGenerator.InstallerSettings : InstallerDocumentMerger.Merge(UpgradeGuardGenerator.InstallerSettings, input.Profile.Installer);
            }
        return result;
    }
    private static async Task<CliResult> BuildRecipeAsync(CliInvocation invocation, CliEnvironment environment, CancellationToken token)
    {
        var hash = invocation.Value("sha256") ?? throw new CliUsageException("Recipe compilation requires --sha256 for the exact reviewed recipe.", "recipe build");
        var output = invocation.Value("output") ?? throw new CliUsageException("Recipe compilation requires --output.", "recipe build");
        if (!output.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) throw new UserInputException("Choose an .exe output file.");
        if (invocation.DryRun) throw new CliUsageException("Use build --project --dry-run for authoring preflight. Recipe compilation requires captured-source validation and has no write-free dry-run command.", "recipe build");
        var approvals = ReadApprovalArguments(invocation.Value("approve-sources"));
        var built = await new RecipeBuildService(environment.BaseDirectory, environment.StateDirectory).ExecuteAsync(invocation.Positionals[0], hash, output, invocation.Has("overwrite"), approvals, token, scratchRoot: invocation.Value("scratch")).ConfigureAwait(false);
        var result = new CliResult { Command = invocation.CommandKey, Data = new JsonObject { ["output"] = built.OutputPath, ["sha256"] = built.Sha256, ["bytes"] = built.Bytes, ["cleanupWarning"] = built.CleanupWarning, ["buildRecord"] = built.BuildRecordPath } };
        result.Lines.Add("Built offline recipe: " + built.OutputPath); return result;
    }
    private static CliResult InspectRecovery(CliInvocation invocation)
    {
        var report = PublicationRecovery.Read(invocation.Positionals[0]);
        var result = new CliResult { Command = invocation.CommandKey, Data = JsonSerializer.SerializeToNode(report) as JsonObject };
        result.Lines.Add(report.Guidance);
        foreach (var entry in report.Entries) result.Lines.Add("Destination: " + entry.Destination + "; pending: " + entry.Pending + "; backup: " + (entry.Backup ?? "none"));
        return result;
    }
}
