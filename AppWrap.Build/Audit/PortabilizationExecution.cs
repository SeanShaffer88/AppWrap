using System.Collections.Immutable;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.Projects;
using AppWrap.Core.TestHarness;
using AppWrap.Build.Pipeline;
using AppWrap.Generators;

namespace AppWrap.Build.Audit;

public sealed partial class PortabilizationService
{
    public async Task<PortabilizationResult> ExecuteAsync(PortabilizationPlan plan,
        IProgress<PortabilizationProgress>? progress = null, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(plan);
        PreparedPlan prepared;
        lock (plans)
        {
            if (!plans.TryGetValue(plan.Id, out prepared!) || !ReferenceEquals(prepared.Plan, plan))
                throw new UserInputException("Plan this input again in the current session before executing it.");
            if (!plan.CanExecute) throw new UserInputException("Resolve the blocking plan decisions before executing.");
            plans.Remove(plan.Id); // Single use, including failed and cancelled operations.
        }
        try { await execution.WaitAsync(cancellationToken).ConfigureAwait(false); }
        catch (OperationCanceledException) { return new(PortabilizationStage.Cancelled); }
        var limits = plan.Request.Limits!;
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        deadline.CancelAfter(TimeSpan.FromSeconds(limits.TotalTimeoutSeconds));
        var token = deadline.Token;
        var capture = (ISandboxCaptureProvider)provider;
        SandboxCaptureLease? firstLease = null, validationLease = null;
        MsiExtractorCohort.MsiExtractorPin? msiExtractor = null;
        var cleanup = new List<CleanupOutcome>();
        var coverage = ImmutableArray.CreateBuilder<PortabilizationCoverage>();
        var decisions = ImmutableArray.CreateBuilder<PortabilizationDecision>();
        var nativeEvidence = ImmutableArray.CreateBuilder<NativePortabilityEvidence>();
        var strategy = PortabilizationStrategy.None;
        string? work = null, evidence = null, durablePayload = null, projectFile = null;
        var publishedArtifacts = ImmutableArray<PortabilizationArtifact>.Empty;
        bool validationStarted = false;
        PortabilizationResult result = new(PortabilizationStage.Failed);
        var unexpectedCleanup = false;
        void Report(PortabilizationStage stage, string message, int percent) => progress?.Report(new(stage, message, percent));
        try
        {
            Report(PortabilizationStage.Preparing, "Rechecking the isolated plan and new destination.", 2);
            token.ThrowIfCancellationRequested();
            if (PortabilizationFiles.Hash(plan.Request.SourcePath, limits.MaxSourceBytes, token) != plan.SourceSha256
                || !Directory.Exists(prepared.Parent) || Directory.GetCreationTimeUtc(prepared.Parent) != prepared.ParentCreatedUtc)
                throw new UserInputException("The input or destination parent changed. Review a new plan.");
            InputRules.SafePath(plan.Request.DestinationFolder);
            if (File.Exists(plan.Request.DestinationFolder) || Directory.Exists(plan.Request.DestinationFolder)) throw new UserInputException("The destination is no longer new.");
            _ = ReadRecipe(plan.Request.RecipePath, out var currentRecipeHash);
            if (currentRecipeHash != prepared.RecipeHash) throw new UserInputException("The local recipe changed. Plan again.");
            foreach (var tool in prepared.Tools)
                if (!PortabilizationFiles.Hash(tool.Path, 256L * 1024 * 1024, token).Equals(tool.Sha256, StringComparison.OrdinalIgnoreCase)) throw new UserInputException("A planned tool changed. Plan again.");
            msiExtractor = plan.InputFamily == PortabilizationInputFamily.Msi
                ? MsiExtractorCohort.Hold(prepared.MsiExtractor ?? throw new UserInputException("The complete MSI extractor cohort was not planned."), token) : null;
            if (!capture.InspectCapture().Available) throw new UserInputException("Supported offline isolation is no longer available.");
            PortabilizationFiles.CreateNewDirectory(plan.Request.DestinationFolder);
            evidence = Path.Combine(plan.Request.DestinationFolder, "private-evidence"); Directory.CreateDirectory(evidence);
            WritePrivate(Path.Combine(evidence, "operation.json"), new { plan.Id, plan.SourceSha256, Scope = "Explicit new isolated conversion", RawCapturesArePrivate = true });
            var runReceipts = new PrivateRunContext(evidence);
            var scratchParent = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Temp");
            InputRules.SafePath(scratchParent);
            if (!Directory.Exists(scratchParent)) throw new UserInputException("The existing local temporary folder is unavailable.");
            if (Directory.Exists(prepared.WorkRoot) || File.Exists(prepared.WorkRoot)) throw new UserInputException("The planned private scratch name is occupied. Plan again.");
            PortabilizationFiles.CreateNewDirectory(prepared.WorkRoot);
            work = prepared.WorkRoot; // Owned immediately after successful exclusive creation, before any copy.
            WritePrivate(Path.Combine(work, "ownership.json"), new { plan.Id, Purpose = "Owned portabilization scratch" });
            var source = Path.Combine(work, "input" + Path.GetExtension(plan.Request.SourcePath));
            CopyVerified(plan.Request.SourcePath, source, plan.SourceSha256, limits.MaxSourceBytes, token);
            var profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            var install = prepared.VirtualInstall;
            firstLease = await capture.OpenCaptureAsync(SandboxieBoxSpec.Profiling(Path.Combine(work, "box")), limits, token).ConfigureAwait(false);
            var environment = OwnedTemporaryEnvironment(OwnedFileRoot(firstLease));
            var pristine = await Checkpoint(capture, firstLease, PortabilizationStage.Preparing, evidence, "pristine", token).ConfigureAwait(false);
            coverage.AddRange(Coverage(pristine));
            var recipe = prepared.Recipe;
            SandboxRunOutcome? installOutcome = null;
            if (plan.InputFamily == PortabilizationInputFamily.PortableArchive)
            {
                Report(PortabilizationStage.Extracting, "Inspecting and extracting the archive inside the owned box.", 10);
                if (Path.GetExtension(source).Equals(".zip", StringComparison.OrdinalIgnoreCase)) InspectZip(source, limits);
                var engine = plan.Tools.First(t => t.Role == ExtractionEngineKind.SevenZip.ToString());
                var listingReceipt = runReceipts.Next(PortabilizationStage.Extracting, PrivateRunAction.ArchiveInspection);
                var listing = await listingReceipt.RunAsync(runToken => capture.RunCapturedAsync(firstLease, engine.Path, ["l", "-slt", "-bd", source], environment,
                    TimeSpan.FromSeconds(limits.InstallerTimeoutSeconds), runToken, SandboxCaptureRunPurpose.Extraction), token).ConfigureAwait(false);
                listingReceipt.Require(listing, "archive inspection");
                if (Path.GetExtension(source).Equals(".7z", StringComparison.OrdinalIgnoreCase)) InspectSevenZipListing(listing.CapturedOutput, limits);
                if (listing.CapturedOutput.Contains("Encrypted = +", StringComparison.OrdinalIgnoreCase)
                    || listing.CapturedOutput.Contains("Symbolic Link =", StringComparison.OrdinalIgnoreCase)
                    || listing.CapturedOutput.Contains("Hard Link =", StringComparison.OrdinalIgnoreCase))
                    throw new NeedsInput("UnsupportedArchive", "Supply an unencrypted, single-volume archive without links.");
                var extractionReceipt = runReceipts.Next(PortabilizationStage.Extracting, PrivateRunAction.ArchiveExtraction);
                installOutcome = await extractionReceipt.RunAsync(runToken => capture.RunCapturedAsync(firstLease, engine.Path, ["x", "-y", "-bd", "-o" + install, source], environment,
                    TimeSpan.FromSeconds(limits.InstallerTimeoutSeconds), runToken, SandboxCaptureRunPurpose.Extraction), token).ConfigureAwait(false);
                extractionReceipt.Require(installOutcome, "archive extraction");
            }
            else if (plan.InputFamily == PortabilizationInputFamily.Msi)
            {
                Report(PortabilizationStage.Extracting, "Extracting MSI payload files inside the owned box without running Windows Installer or custom actions.", 10);
                decisions.Add(new("MsiPayloadExtractionOnly", "Only MSI payload extraction was performed; installer custom actions, services, shortcuts and installer-created configuration were not executed.", false));
                var engine = plan.Tools.Single(tool => tool.Role == ExtractionEngineKind.LessMsi.ToString());
                installOutcome = await ExtractMsiPayloadAsync(capture, firstLease, engine, source, install, environment, limits, runReceipts, msiExtractor!, token).ConfigureAwait(false);
                coverage.Add(new(PortabilizationStage.Extracting, "MsiPayloadExtraction", PortabilizationCoverageState.Observed,
                    "The pinned lessMSI cohort extracted payload files in the owned box; this is not proof of Windows Installer, custom actions or setup-state behavior."));
            }
            else
            {
                if (plan.InputFamily == PortabilizationInputFamily.Unknown && recipe.InstallerArguments.Length == 0)
                {
                    var engine = plan.Tools.First(t => t.Role == ExtractionEngineKind.SevenZip.ToString());
                    var attemptReceipt = runReceipts.Next(PortabilizationStage.Extracting, PrivateRunAction.UnknownExtraction);
                    var attempt = await attemptReceipt.RunAsync(runToken => capture.RunCapturedAsync(firstLease, engine.Path, ["x", "-y", "-bd", "-o" + install, source], environment,
                        TimeSpan.FromSeconds(limits.InstallerTimeoutSeconds), runToken, SandboxCaptureRunPurpose.Extraction), token).ConfigureAwait(false);
                    var attemptCapture = await Checkpoint(capture, firstLease, PortabilizationStage.CapturingInstall, evidence, "static-extraction-attempt", token).ConfigureAwait(false);
                    if (attempt.ExitCode == 0 && attempt.LifetimeComplete && attemptCapture.Files.Any(f => IsBelow(f.LogicalPath, install))) installOutcome = attempt;
                    else if (recipe.HelpArgument != null)
                    {
                        cleanup.Add(await capture.CloseCaptureAsync(firstLease, CancellationToken.None).ConfigureAwait(false));
                        if (cleanup[^1].Status != "Removed") throw new IncompleteCapture("The extraction box could not be closed safely; no help probe was started.");
                        firstLease = null;
                        firstLease = await capture.OpenCaptureAsync(SandboxieBoxSpec.Profiling(Path.Combine(work, "help-box")), limits, token).ConfigureAwait(false);
                        environment = OwnedTemporaryEnvironment(OwnedFileRoot(firstLease));
                        Report(PortabilizationStage.DiscoveringHelp, "Checking the single explicitly planned help request in a disposable box.", 10);
                        var helpReceipt = runReceipts.Next(PortabilizationStage.DiscoveringHelp, PrivateRunAction.InstallerHelp);
                        var help = await helpReceipt.RunAsync(runToken => capture.RunCapturedAsync(firstLease, source, [recipe.HelpArgument], environment,
                            TimeSpan.FromSeconds(Math.Min(30, limits.InstallerTimeoutSeconds)), runToken, SandboxCaptureRunPurpose.Help), token).ConfigureAwait(false);
                        // The canonical bounded private receipt precedes help discovery.
                        var helpCapture = await Checkpoint(capture, firstLease, PortabilizationStage.DiscoveringHelp, evidence, "help", token).ConfigureAwait(false);
                        coverage.AddRange(Coverage(helpCapture));
                        coverage.Add(new(PortabilizationStage.DiscoveringHelp, "ExplicitBoxedHelp", PortabilizationCoverageState.Observed,
                            "The exact planned help argument ran with its declared finite limit in a disposable owned box; the raw response is private evidence."));
                        var switches = DiscoverUnattendedHelp(help, helpCapture);
                        cleanup.Add(await capture.CloseCaptureAsync(firstLease, CancellationToken.None).ConfigureAwait(false));
                        if (cleanup[^1].Status != "Removed") throw new IncompleteCapture("The help box could not be closed safely; no installer was started.");
                        firstLease = null;
                        if (switches.Length == 0) throw new NeedsInput("InstallerArgumentsRequired", "Supply documented unattended arguments or use an explicitly isolated interactive installation.");
                        recipe = recipe with { InstallerArguments = switches };
                        firstLease = await capture.OpenCaptureAsync(SandboxieBoxSpec.Profiling(Path.Combine(work, "install-box")), limits, token).ConfigureAwait(false);
                        environment = OwnedTemporaryEnvironment(OwnedFileRoot(firstLease));
                    }
                    else throw new NeedsInput("InstallerArgumentsRequired", "No usable static payload or documented unattended arguments were found. Supply a local recipe or documented argument vector.");
                }
                if (installOutcome == null)
                {
                    Report(PortabilizationStage.Installing, "Running the exact unattended installer inside the owned offline box.", 15);
                    var command = InstallerCommand(plan.InputFamily, recipe.InstallerArguments, source, install);
                    var installationReceipt = runReceipts.Next(PortabilizationStage.Installing, PrivateRunAction.Installation);
                    installOutcome = await installationReceipt.RunAsync(runToken => capture.RunCapturedAsync(firstLease!, command.Executable, command.Arguments, environment,
                        TimeSpan.FromSeconds(limits.InstallerTimeoutSeconds), runToken, SandboxCaptureRunPurpose.Installer), token).ConfigureAwait(false);
                    installationReceipt.Require(installOutcome, "installation");
                }
            }
            Report(PortabilizationStage.CapturingInstall, plan.InputFamily == PortabilizationInputFamily.Msi
                ? "Saving the extracted MSI payload checkpoint and durable application files." : "Saving the install checkpoint and durable application payload.", 30);
            var installed = await Checkpoint(capture, firstLease!, PortabilizationStage.CapturingInstall, evidence, "installed", token).ConfigureAwait(false);
            RequireCapture(installed); coverage.AddRange(Coverage(installed));
            if (plan.InputFamily == PortabilizationInputFamily.Msi && !installed.Files.Any(file => file.DeletionState == "Present" && IsBelow(file.LogicalPath, install)))
                throw new NeedsInput("PayloadUnavailable", "The isolated MSI extraction produced no captured payload in its planned destination.");
            var logicalRoot = DiscoverPayloadRoot(installed, install, plan.Metadata,
                plan.InputFamily == PortabilizationInputFamily.Msi ? recipe.LaunchExecutable : null);
            var recovered = Path.Combine(plan.Request.DestinationFolder, "recovered-payload");
            ExportPayload(firstLease!, installed, logicalRoot, recovered, limits, token);
            durablePayload = recovered; // Export is durable BEFORE any possible cleanup/NeedsInput.
            var candidates = PortabilizationMetadataInference.Candidates(recovered, plan.Metadata,
                installOutcome!.AutoLaunchedApplications, token);
            var selected = recipe.LaunchExecutable;
            if (selected == null)
            {
                if (candidates.Length == 0) throw new NeedsInput("LaunchChoiceRequired", "No application executable could be identified in the captured payload.");
                if (candidates.Length > 1 && candidates[0].Score == candidates[1].Score)
                    throw new NeedsInput("LaunchChoiceRequired", "Choose the application executable once; multiple equally supported candidates remain.", candidates.Where(c => c.Score == candidates[0].Score).Select(c => c.RelativePath));
                selected = candidates[0].RelativePath;
            }
            ValidateRelativeExecutable(selected);
            if (!File.Exists(Path.Combine(recovered, selected))) throw new NeedsInput("LaunchChoiceRequired", "The selected relative application executable is absent from the captured payload.");
            var metadata = PortabilizationMetadataInference.Infer(plan.Request,
                plan.InputFamily == PortabilizationInputFamily.Msi ? new WindowsMsiReader().ReadProperties(source) : null, Path.Combine(recovered, selected));
            var logicalExe = Path.Combine(logicalRoot, selected);
            Report(PortabilizationStage.Exercising, "Exercising the application and closing only its owned windows normally.", 40);
            var firstReceipt = runReceipts.Next(PortabilizationStage.Exercising, PrivateRunAction.FirstExercise);
            var firstRun = await firstReceipt.RunAsync(runToken => capture.RunCapturedAsync(firstLease!, logicalExe, recipe.ExerciseArguments, environment,
                TimeSpan.FromSeconds(limits.ExerciseTimeoutSeconds), runToken, SandboxCaptureRunPurpose.Exercise), token).ConfigureAwait(false);
            firstReceipt.Require(firstRun, "first application exercise");
            var first = await Checkpoint(capture, firstLease!, PortabilizationStage.CapturingRuntime, evidence, "first-launch", token).ConfigureAwait(false);
            var secondReceipt = runReceipts.Next(PortabilizationStage.Exercising, PrivateRunAction.SecondExercise);
            var secondRun = await secondReceipt.RunAsync(runToken => capture.RunCapturedAsync(firstLease!, logicalExe, recipe.ExerciseArguments, environment,
                TimeSpan.FromSeconds(limits.ExerciseTimeoutSeconds), runToken, SandboxCaptureRunPurpose.Exercise), token).ConfigureAwait(false);
            secondReceipt.Require(secondRun, "second application exercise");
            var second = await Checkpoint(capture, firstLease!, PortabilizationStage.CapturingRuntime, evidence, "second-launch", token).ConfigureAwait(false);
            RequireCapture(first); RequireCapture(second); coverage.AddRange(Coverage(first)); coverage.AddRange(Coverage(second));
            var context = PathContext(profile, recovered);
            var observations = ObserveSettings(installed, first, second, context);
            var valueEvidence = ApplyValueEvidence(observations, recipe.ValueRules, metadata, selected);
            var synthesis = AuditProfileSynthesizer.SynthesizeIsolated(selected, metadata.AppName, valueEvidence.Observations);
            synthesis = PortabilizationPolicy.WithLegacyQtCaches(synthesis, ObservedLegacyQtCaches(installed, first, second, logicalRoot));
            var restorationSynthesis = synthesis;
            var nativeSelection = await TryNativeCandidate(capture, recipe.NativeCandidate, recovered, selected, recipe.ExerciseArguments,
                work, evidence, limits, coverage, decisions, nativeEvidence, cleanup, runReceipts, token, valueEvidence.Rules, prepared.Tools).ConfigureAwait(false);
            if (nativeSelection != null) synthesis = NativeProfile(selected, nativeSelection.Candidate, synthesis);
            strategy = nativeSelection == null ? PortabilizationStrategy.DeclarativePal : PortabilizationStrategy.NativeConfiguration;
            decisions.AddRange(synthesis.Findings);
            Report(PortabilizationStage.Synthesizing, "Saving the canonical project, safe rules and approved default preferences.", 55);
            var packageSource = Path.Combine(plan.Request.DestinationFolder, "application-source");
            var appPayload = Path.Combine(packageSource, "App", "Payload"); CopyTree(recovered, appPayload, limits, token);
            durablePayload = appPayload;
            string? iconPath = null;
            try { iconPath = await PortabilizationIcon.CaptureAsync(recovered, selected, packageSource, token).ConfigureAwait(false); }
            catch (Exception iconError) when (iconError is BadImageFormatException or NotSupportedException or IOException or ArgumentException or OverflowException or FormatException or System.Runtime.InteropServices.COMException)
            { decisions.Add(new("ApplicationIconUnsupported", "The captured application icon could not be decoded within the bounded inert resource policy; the existing generic icon remains available.", false)); }
            if (iconPath == null) decisions.Add(new("ApplicationIconFallback", "No usable application icon was captured; the saved project can select artwork explicitly.", false));
            else metadata = metadata with { Evidence = metadata.Evidence.Add(new("ApplicationIcon", "App/AppInfo/appicon-source.ico", AuditConfidence.High,
                "Selected application's captured RT_GROUP_ICON and RT_ICON data; inert read and existing bounded image decoder", PortabilizationStage.Synthesizing)) };
            var appInput = new AppWrapInput(packageSource, metadata.AppName, metadata.AppVersion, "App/Payload/" + selected,
                false, false, "", OutputMode.PafPackage, LauncherIconPath: iconPath, Profile: synthesis.Profile, SourceKind: ProjectSourceKind.ExistingPafProject);
            var info = Core.PortableProfiles.IniDocument.Parse(PortableAppsGenerator.Generate(appInput));
            info.SetValue("Details", "Publisher", metadata.Publisher); info.SetValue("Details", "Description", metadata.Description);
            info.SetValue("Details", "Homepage", metadata.Website);
            if (valueEvidence.Rules.Any(rule => rule.Disposition == PortabilizationValueDisposition.Persistent))
            {
                info.SetValue("Dependencies", "MinOSVersion", "10");
                decisions.Add(new("ClosedValueWindows10", "The exact-value recovery recipe requires Windows 10 or later; unsupported runtime APIs refuse before target mutation.", false));
            }
            foreach (var entry in info.Entries("License").ToArray()) info.RemoveEntry(entry);
            WriteText(Path.Combine(packageSource, PafLayout.AppInfoPath), info.Serialize());
            var id = info.GetValue("Details", "AppID")!;
            WriteText(Path.Combine(packageSource, PafLayout.LauncherIniPath(id)), synthesis.Profile.Launcher.Serialize());
            if (nativeSelection == null) SeedSafePreferences(firstLease!, second, synthesis, context, packageSource, decisions, token);
            else SeedNativePreferences(nativeSelection, packageSource, token);
            var projectRoot = Path.Combine(plan.Request.DestinationFolder, "project"); Directory.CreateDirectory(projectRoot);
            var session = ProjectSession.Open(packageSource, token);
            session.Project.Name = metadata.AppName; session.Project.IconPath = iconPath; session.Authoring.SourceFolder = packageSource;
            session.Authoring.SourceKind = ProjectSourceKind.ExistingPafProject;
            session.Authoring.AppVersion = metadata.AppVersion; session.Authoring.MainExecutable = "App/Payload/" + selected;
            session.Authoring.PortableExecutionKind = Core.PortableProfiles.PortableExecutionKind.Pal;
            var workspace = new Core.PortableProfiles.ProfileWorkspaceState(); workspace.LoadProfile(synthesis.Profile);
            session.Authoring.PortableProfileJson = workspace.ExportProfileText();
            session.Authoring.Targets = [plan.Request.Target]; session.Authoring.SelectedOutput = plan.Request.Target;
            session.Authoring.CreateStartMenuShortcut = false; session.Authoring.CreateDesktopShortcut = false;
            var artifactsRoot = Path.Combine(plan.Request.DestinationFolder, "artifacts"); Directory.CreateDirectory(artifactsRoot);
            var folderOutput = Path.Combine(artifactsRoot, id);
            var requestedOutput = plan.Request.Target == OutputMode.PafPackage ? folderOutput : Path.Combine(artifactsRoot, id + ".paf.exe");
            session.Authoring.OutputPaths[plan.Request.Target] = requestedOutput;
            var runtimeRecipe = PortabilizationRuntimeRecipe.Install(session, synthesis, valueEvidence.Rules, id);
            if (valueEvidence.Rules.Any(rule => rule.Disposition == PortabilizationValueDisposition.Persistent)) strategy = PortabilizationStrategy.ClosedValueRecipe;
            if (runtimeRecipe.GuardedParents.Count > 0 || runtimeRecipe.ValueDataPaths.Count > 0)
                decisions.Add(new("ClosedRuntimeRecipe", "Exact generated runtime rules use per-launch ownership checks and private recovery; source identity " + runtimeRecipe.Identity[..16] + ".", false));
            projectFile = Path.Combine(projectRoot, ProjectStore.FileName); session.SaveAs(projectFile);
            // Nothing below application-source contains capture hives, raw values, input installers or private evidence.
            cleanup.Add(await capture.CloseCaptureAsync(firstLease!, CancellationToken.None).ConfigureAwait(false));
            if (cleanup[^1].Status != "Removed") throw new IncompleteCapture("Capture cleanup was incomplete; the exported project remains available and no second box was started.");
            firstLease = null;
            Report(PortabilizationStage.Building, "Compiling the saved project through the existing offline build plan.", 65);
            var snapshot = session.CreateSnapshot();
            if (plan.Request.Target != OutputMode.PafPackage)
            {
                var clone = snapshot.Project;
                clone.Authoring!.Targets.Add(OutputMode.PafPackage); clone.Authoring.OutputPaths[OutputMode.PafPackage] = Path.Combine(evidence, "validation-package");
                snapshot = new ProjectSnapshot(snapshot.Root, clone, snapshot.Documents, snapshot.Approvals);
            }
            var buildPlan = await new BuildPlanningService(baseDirectory, stateDirectory).CreatePlanAsync(snapshot, token).ConfigureAwait(false);
            if (!buildPlan.CanBuild) throw new NeedsInput("BuildPlanBlocked", string.Join(" ", buildPlan.Diagnostics.Where(d => d.Severity == Core.BuildPlanning.BuildDiagnosticSeverity.Error).Select(d => d.Message)));
            var builds = await new BuildService(baseDirectory, stateDirectory).ExecutePlanAsync(buildPlan.Plan!, [], token).ConfigureAwait(false);
            publishedArtifacts = RequestedPublishedArtifacts(builds, requestedOutput, plan.Request.Target);
            var package = builds.First(b => Directory.Exists(b.OutputPath)).OutputPath;
            validationStarted = true;
            Report(PortabilizationStage.Validating, "Validating settings restoration, relaunch and relocation in a fresh owned box.", 80);
            var validationProfile = profile;
            var compiledProfile = buildPlan.Plan!.Inputs.Single(input => input.Mode == OutputMode.PafPackage).Profile
                ?? throw new IncompleteCapture("The compiled validation profile is absent from the canonical build plan.");
            var validationSynthesis = synthesis with { Profile = compiledProfile };
            validationLease = await capture.OpenCaptureAsync(ValidationRegistryMetadata.Box(Path.Combine(work, "validation-box"),
                validationSynthesis, nativeSelection == null ? null : restorationSynthesis, valueEvidence.Rules), limits, token).ConfigureAwait(false);
            var validationEnvironment = OwnedTemporaryEnvironment(OwnedFileRoot(validationLease));
            var validation = await ValidatePackage(capture, validationLease, package, validationSynthesis, metadata, validationProfile,
                validationEnvironment, recipe.ExerciseArguments, work, evidence, limits, runReceipts, plan.Tools, token, nativeSelection == null ? null : restorationSynthesis,
                valueEvidence.Rules, runtimeRecipe.ValueStorage, buildPlan.Plan!.InputIdentities.ToImmutableArray()).ConfigureAwait(false);
            coverage.AddRange(validation.Coverage);
            result = new(validation.Status == PortabilizationValidationStatus.Failed ? PortabilizationStage.Failed :
                validation.Status == PortabilizationValidationStatus.Incomplete ? PortabilizationStage.Incomplete : PortabilizationStage.Completed)
            { ProjectPath = projectFile, PayloadFolder = durablePayload, EvidenceFolder = evidence, Artifacts = publishedArtifacts,
                Metadata = metadata, Decisions = decisions.ToImmutable(), Coverage = coverage.ToImmutable(), Validation = validation.Status };
        }
        catch (NeedsInput error)
        {
            decisions.Add(new(error.Code, error.Message) { Choices = error.Choices });
            result = new(PortabilizationStage.NeedsInput) { Decisions = decisions.ToImmutable(), Error = error.Message };
        }
        catch (OperationCanceledException error)
        {
            if (OperationCleanup.GetOutcome(error) is { } attached) cleanup.Add(attached);
            var message = cancellationToken.IsCancellationRequested ? "The operation was cancelled; valid exported data and recovery evidence were retained." : "The total operation deadline expired; recovery evidence was retained.";
            result = new(cancellationToken.IsCancellationRequested ? PortabilizationStage.Cancelled : PortabilizationStage.Incomplete) { Error = message };
        }
        catch (IncompleteCapture error)
        {
            result = new(PortabilizationStage.Incomplete) { Error = error.Message, Decisions = [new("IncompleteCapture", error.Message)] };
        }
        catch (Exception error)
        {
            if (OperationCleanup.GetOutcome(error) is { } attached) cleanup.Add(attached);
            if (evidence != null)
            {
                if (error is Pipeline.PolicyRefusalException refusal) PersistPolicyRefusal(evidence, refusal);
                try { WritePrivate(Path.Combine(evidence, "failure.private.json"), FailureEvidence(error)); } catch { }
            }
            result = new(PortabilizationStage.Failed) { Error = "The isolated operation could not complete. Review the retained local recovery evidence.",
                Decisions = [new("OperationFailed", error is UserInputException ? error.Message : "An isolated stage failed; no host fallback was attempted.")] };
        }
        finally
        {
            if (msiExtractor != null)
                cleanup.AddRange(await CloseMsiExtractionResourcesAsync(capture, validationLease, firstLease, msiExtractor).ConfigureAwait(false));
            else
            {
                if (validationLease != null) cleanup.Add(await CloseCapture(capture, validationLease).ConfigureAwait(false));
                if (firstLease != null) cleanup.Add(await CloseCapture(capture, firstLease).ConfigureAwait(false));
            }
            unexpectedCleanup = cleanup.Any(c => c.Status != "Removed");
            if (work != null)
                cleanup.Add(result.Stage != PortabilizationStage.Completed || plan.Request.KeepScratch || cleanup.Any(c => c.Status != "Removed")
                    ? new("Retained", [work], [result.Stage != PortabilizationStage.Completed
                        ? "Owned scratch and bounded captures were retained for non-success recovery; box shutdown does not establish complete durable export."
                        : "Owned scratch was retained by policy or because sandbox cleanup was incomplete."])
                    : OperationCleanup.DeleteOwnedTree(work));
            if (!plan.Request.KeepScratch && cleanup.LastOrDefault()?.Status != "Removed" && work != null) unexpectedCleanup = true;
            execution.Release();
        }
        var outcome = cleanup.Count == 0 ? new CleanupOutcome("NotStarted", [], []) : cleanup.Aggregate(OperationCleanup.Merge);
        result = PreservePublishedArtifacts(result, publishedArtifacts, validationStarted);
        result = result with { ProjectPath = result.ProjectPath ?? projectFile, PayloadFolder = result.PayloadFolder ?? durablePayload,
            EvidenceFolder = evidence, Strategy = strategy, NativeEvidence = nativeEvidence.ToImmutable(), Coverage = result.Coverage.Length == 0 ? coverage.ToImmutable() : result.Coverage, Cleanup = outcome };
        if (result.Stage == PortabilizationStage.Completed && unexpectedCleanup)
            result = result with { Stage = PortabilizationStage.Incomplete };
        if (evidence != null)
        {
            try { WritePrivate(Path.Combine(evidence, "result.json"), result); }
            catch { result = result with { Stage = PortabilizationStage.Incomplete, Error = "The result could not be saved; retained paths are available in this response." }; }
        }
        Report(result.Stage, result.Error ?? "The declared workflow finished; coverage and validation limits are included in the result.", 100);
        return result;
    }

    internal static async Task<IReadOnlyList<CleanupOutcome>> CloseMsiExtractionResourcesAsync(ISandboxCaptureProvider capture,
        SandboxCaptureLease? validationLease, SandboxCaptureLease? firstLease, MsiExtractorCohort.MsiExtractorPin cohort)
    {
        var outcomes = new List<CleanupOutcome>();
        try
        {
            if (validationLease != null) outcomes.Add(await CloseCapture(capture, validationLease).ConfigureAwait(false));
            if (firstLease != null) outcomes.Add(await CloseCapture(capture, firstLease).ConfigureAwait(false));
        }
        finally
        {
            try { cohort.Dispose(); }
            catch (Exception error) { outcomes.Add(new("Retained", [cohort.Root], ["MSI extractor read-handle cleanup was incomplete: " + error.GetType().Name])); }
        }
        return outcomes;
    }

    internal static async Task<SandboxRunOutcome> ExtractMsiPayloadAsync(ISandboxCaptureProvider capture, SandboxCaptureLease lease,
        PortabilizationToolIdentity engine, string source, string destination, IReadOnlyDictionary<string, string> environment,
        PortabilizationLimits limits, PrivateRunContext receipts, MsiExtractorCohort.MsiExtractorPin cohort, CancellationToken token)
    {
        token.ThrowIfCancellationRequested(); cohort.VerifyExecutable(engine, token);
        var receipt = receipts.Next(PortabilizationStage.Extracting, PrivateRunAction.ArchiveExtraction);
        var outcome = await receipt.RunAsync(runToken => capture.RunCapturedAsync(lease, engine.Path, EngineBackend.LessMsiArguments(source, destination), environment,
            TimeSpan.FromSeconds(limits.InstallerTimeoutSeconds), runToken, SandboxCaptureRunPurpose.Extraction), token).ConfigureAwait(false);
        receipt.Require(outcome, "MSI payload extraction");
        receipt.RequireCompleteExtractionEvidence(outcome);
        return outcome;
    }

    internal static ImmutableArray<PortabilizationArtifact> RequestedPublishedArtifacts(IReadOnlyList<BuildResult> builds,
        string requestedOutput, OutputMode target) => builds.Where(build => BuildPlanningService.Same(build.OutputPath, requestedOutput))
            .Select(build => new PortabilizationArtifact(build.OutputPath, build.Sha256, build.Bytes,
                target == OutputMode.PafPackage ? "PortableFolder" : "PortableInstaller")).ToImmutableArray();

    internal static PortabilizationResult PreservePublishedArtifacts(PortabilizationResult result,
        ImmutableArray<PortabilizationArtifact> published, bool validationStarted)
    {
        var artifacts = result.Artifacts.IsDefaultOrEmpty ? published : result.Artifacts;
        bool unfinished = validationStarted && result.Validation == PortabilizationValidationStatus.NotRun;
        return result with { Artifacts = artifacts, Validation = unfinished ? PortabilizationValidationStatus.Incomplete : result.Validation,
            Decisions = unfinished && artifacts.Length > 0 ? result.Decisions.Add(new("PublishedArtifactsUnvalidated",
                "Published output bytes were retained; runtime validation did not complete.", false)) : result.Decisions };
    }

    // Only this sealed compiler exception has an explicitly disclosed Details contract.
    internal static object FailureEvidence(Exception error)
    {
        if (error is not BuildFailureException build)
            return new { Type = error.GetType().FullName, Detail = error.ToString() };
        var details = build.Details ?? "";
        var retained = BackendLog.CaptureText(details); // UTF16 units including markers; not an escaped-JSON file-size claim.
        return new { Type = error.GetType().FullName, Detail = error.ToString(),
            BuildFailureDetails = retained.Text, BuildFailureDetailsOriginalLength = retained.OriginalLength,
            BuildFailureDetailsRetainedLength = retained.RetainedLength, BuildFailureDetailsTruncated = retained.Truncated,
            BuildFailureDetailsHeadStart = 0, BuildFailureDetailsHeadLength = retained.HeadLength,
            BuildFailureDetailsTailStart = retained.TailStart, BuildFailureDetailsTailLength = retained.TailLength,
            BuildFailureDetailsOmittedLength = retained.OmittedLength, BuildFailureDetailsRenderedLength = retained.Text.Length };
    }

    private sealed class NeedsInput(string code, string message, IEnumerable<string>? choices = null) : Exception(message)
    { internal string Code { get; } = code; internal ImmutableArray<string> Choices { get; } = (choices ?? []).ToImmutableArray(); }
}
