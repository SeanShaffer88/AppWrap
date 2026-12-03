using System.Collections.Immutable;
using System.IO.Compression;
using System.Text;
using System.Text.Json;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;

internal static class PortabilizationBackendChecks
{
    public static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        MsiPayloadRootChecks.Run(check);
        await NativeBaselineInitializationChecks.RunAsync(evidence, check);
        NativeIdentityRecoveryChecks.Run(evidence, check);
        NativeEnvironmentRefusalChecks.Run(evidence, check);
        OwnedTemporaryMappingChecks.Run(evidence, check);
        await OwnedRecoveryRunBoundaryChecks.RunAsync(check);
        await OwnedRegistryScopeChecks.RunAsync(check);
        await OwnedRunOutcomeChecks.RunAsync(check);
        await OwnedRefusalTraceChecks.RunAsync(evidence, check);
        await OwnedPauseEnumerationChecks.RunAsync(evidence, check);
        await OwnedParentDirectoryChecks.RunAsync(evidence, check);
        OwnedSystemAbiChecks.Run(evidence, check);
        OwnedCompileCaptureChecks.Run(evidence, check);
        await MsiExtractionRouteCases(evidence, check);
        var observations = new[]
        {
            new ObservedPortableSetting(@"HKCU\Software\Fixture", true, true, PortabilizationStage.CapturingRuntime, true, true),
            new ObservedPortableSetting(@"%APPDATA%\Vendor\Fixture", false, true, PortabilizationStage.CapturingRuntime, true, true),
            new ObservedPortableSetting(@"HKCU\Software\Vendor", true, true, PortabilizationStage.CapturingRuntime, true, true),
            new ObservedPortableSetting(@"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", true, true, PortabilizationStage.CapturingRuntime, true, true),
            new ObservedPortableSetting(@"HKCU\Software\Classes\Fixture", true, true, PortabilizationStage.CapturingRuntime, true, true),
            new ObservedPortableSetting(@"HKLM\Software\Fixture", true, true, PortabilizationStage.CapturingRuntime, true, true),
            new ObservedPortableSetting(@"%USERPROFILE%\Documents", false, true, PortabilizationStage.CapturingRuntime, true, true),
            new ObservedPortableSetting(@"%APPDATA%\Fixture", false, true, PortabilizationStage.CapturingInstall, true, true),
            new ObservedPortableSetting(@"%LOCALAPPDATA%\Fixture", false, true, PortabilizationStage.CapturingRuntime, true, false),
            new ObservedPortableSetting(@"HKCU\Software\%Fixture%", true, true, PortabilizationStage.CapturingRuntime, true, true),
        };
        var synthesis = AuditProfileSynthesizer.SynthesizeIsolated("Fixture.exe", "Fixture", observations);
        check("isolated synthesis maps only runtime persistent exact application leaves", synthesis.Profile.Launcher.Entries("RegistryKeys").Count() == 1
            && synthesis.Profile.Launcher.Entries("DirectoriesMove").Count() == 1);
        check("generated nested executable working directory matches the exercised application folder", AuditProfileSynthesizer.SynthesizeIsolated("bin/Fixture.exe", "Fixture", []).Profile.Launcher.GetValue("Launch", "WorkingDirectory") == @"%PAL:AppDir%\Payload\bin");
        check("new automatic launcher synthesis explicitly permits an unattended relocation attempt",
            synthesis.Profile.Launcher.GetValue("Launch", "DirectoryMoveOK") == "yes"
            && AppWrap.Core.PortableProfiles.PortableProfile.PackagingOnly().Launcher.GetValue("Launch", "DirectoryMoveOK") == null);
        var nativeProfileMethod = typeof(PortabilizationService).GetMethod("NativeProfile", System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic)!;
        var inertNative = new NativePortabilityCandidate("inert", "Fixture", "1.0", "original fixture", new string('A',64));
        IsolatedProfileSynthesis NativeFrom(IsolatedProfileSynthesis baselinePolicy) => (IsolatedProfileSynthesis)nativeProfileMethod.Invoke(null, ["Fixture.exe", inertNative, baselinePolicy])!;
        check("automatically composed native profile retains the explicit baseline relocation policy",
            NativeFrom(synthesis).Profile.Launcher.GetValue("Launch", "DirectoryMoveOK") == "yes");
        var policyProvider = new FakeCapture();
        var absentPolicyPackage = Path.Combine(evidence, "absent-relocation-package-" + Guid.NewGuid().ToString("N"));
        var absentPolicyWork = Path.Combine(evidence, "absent-relocation-work-" + Guid.NewGuid().ToString("N"));
        var policyLease = new SandboxCaptureLease(Guid.NewGuid(), "AW_" + new string('a',29), new(absentPolicyWork, @"\Registry\User\OriginalFixture", @"\Sandbox\OriginalFixture"));
        Task PolicyValidation(IsolatedProfileSynthesis actual, CancellationToken policyToken = default) => PortabilizationService.ValidatePackage(policyProvider, policyLease,
            absentPolicyPackage, actual, new("Fixture", "1.0"), evidence, new Dictionary<string,string>(), [], absentPolicyWork, evidence,
            new PortabilizationLimits(), new PortabilizationService.PrivateRunContext(evidence), [], policyToken, restorationProfile: synthesis);
        foreach (var (policy, code) in new (string? Policy, string Code)[] { (null, "RelocationPolicyRequired"), ("warn", "RelocationPolicyRequired"),
            ("no", "RelocationUnsupported"), ("invalid", "InvalidRelocationPolicy") })
        {
            var launcher = AppWrap.Core.PortableProfiles.IniDocument.Parse("[Launch]\r\nProgramExecutable=Payload\\Fixture.exe\r\n"
                + (policy == null ? "" : "DirectoryMoveOK=" + policy + "\r\n"));
            var actual = synthesis with { Profile = synthesis.Profile with { Launcher = launcher } };
            var original = launcher.Serialize();
            string? observedCode = null;
            try { await PolicyValidation(actual); }
            catch (Exception error) when (error.GetType().Name == "NeedsInput")
            { observedCode = (string?)error.GetType().GetProperty("Code", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic)!.GetValue(error); }
            check("authored relocation policy refuses before boxed operations and remains unchanged: " + (policy ?? "missing"),
                observedCode == code && launcher.Serialize() == original && policyProvider.RunCalls == 0 && policyProvider.OpenCalls == 0
                && !Directory.Exists(absentPolicyWork) && NativeFrom(actual).Profile.Launcher.GetValue("Launch", "DirectoryMoveOK") == policy);
        }
        using (var policyCancellation = new CancellationTokenSource())
        {
            policyCancellation.Cancel(); bool preservedCancellation = false;
            try { await PolicyValidation(synthesis, policyCancellation.Token); }
            catch (OperationCanceledException error) when (error.CancellationToken == policyCancellation.Token) { preservedCancellation = true; }
            check("relocation preflight preserves caller cancellation before validation side effects", preservedCancellation && !Directory.Exists(absentPolicyWork));
        }
        bool reachedRequiredPackageChecks = false;
        try { await PolicyValidation(synthesis); }
        catch (DirectoryNotFoundException) { reachedRequiredPackageChecks = true; }
        check("explicit yes continues into existing package checks instead of granting validation success",
            reachedRequiredPackageChecks && policyProvider.RunCalls == 0 && policyProvider.OpenCalls == 0);
        check("isolated synthesis never seeds arbitrary observed registry strings", !synthesis.Profile.Launcher.Entries("RegistryValueWrite").Any());
        check("isolated synthesis reports excluded shared installer document and unattributed writes", synthesis.Findings.Any(f => f.Code == "UnmappedSettings")
            && synthesis.Findings.Any(f => f.Code == "SeedDataExcluded"));
        check("safe preference seed accepts only positive known scalar schema", PortabilizationPolicy.IsSafePreferenceSeed(".ini", "[General]\nTheme=dark\nShowTips=true\n")
            && PortabilizationPolicy.IsSafePreferenceSeed(".json", "{\"theme\":\"dark\",\"fontSize\":12}"));
        check("safe seed rejects credentials comments unknown sections and duplicate fields", new[]
        {
            (".ini", ";password=secret\n[General]\nTheme=dark"), (".ini", "[Account]\nTheme=dark"),
            (".ini", "[General]\nTheme=dark\nTheme=light"), (".json", "{\"theme\":\"dark\",\"token\":\"secret\"}"),
            (".json", "{\"theme\":\"dark\",\"Theme\":\"light\"}"), (".json", "{\"theme\":{\"password\":\"secret\"}}")
        }.All(item => !PortabilizationPolicy.IsSafePreferenceSeed(item.Item1, item.Item2)));

        check("actual counter-bearing fixture preferences are an explicitly bounded safe seed", PortabilizationPolicy.IsSafePreferenceSeed(".ini",
            "[General]\nTheme=dark\nShowTips=true\nLaunchCount=2\n") && !PortabilizationPolicy.IsSafePreferenceSeed(".ini", "[General]\nTheme=dark\nLaunchCount=1000001\n")
            && !PortabilizationPolicy.IsSafePreferenceSeed(".ini", "[General]\nTheme=dark\nLaunchCount=secret\n"));
        var compare = typeof(PortabilizationService).GetMethod("HasUnmappedValidationChanges", System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic)!;
        var roots = new SandboxCaptureRoots(@"C:\owned-box", @"\Registry\owned", @"\Sandbox\owned");
        var baseline = new SandboxCaptureCheckpoint(Guid.NewGuid(), "AW_fixture", roots, PortabilizationStage.Validating,
            DateTimeOffset.UtcNow, [], [new(@"HKCU\Software\Fixture", "Theme", "REG_SZ", "Dark", "Shared")], [], true);
        bool Unmapped(SandboxCaptureCheckpoint candidate) => (bool)compare.Invoke(null, [baseline, candidate, @"C:\owned-work"])!;
        check("validation compares registry content with exact case while normalizing names", !Unmapped(baseline with
            { Registry = [new(@"hkcu\software\fixture", "theme", "REG_SZ", "Dark", "Shared")] })
            && Unmapped(baseline with { Registry = [new(@"HKCU\Software\Fixture", "Theme", "REG_SZ", "dark", "Shared")] }));
        check("unknown shared launcher namespace is never a blanket validation exemption", Unmapped(baseline with
            { Registry = [.. baseline.Registry, new(@"HKCU\Software\PortableApps.com\Foreign", "X", "REG_SZ", "changed", "Shared")] }));
        check("persistent document writes are incomplete but private work receipts are excluded", Unmapped(baseline with
            { Files = [new(@"C:\owned-box\a", "a", Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Documents", "unexpected.txt"), "AA", 1)] })
            && !Unmapped(baseline with { Files = [new(@"C:\owned-box\b", "b", @"C:\owned-work\Temp\receipt.txt", "AA", 1)] }));

        var nativeDelta = typeof(PortabilizationService).GetMethod("HasNativeFileChanges", System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic)!;
        bool Escapes(SandboxCaptureCheckpoint previous, SandboxCaptureCheckpoint current) => (bool)nativeDelta.Invoke(null,
            [previous, current, @"C:\native\Data", @"C:\native\Temp"])!;
        var deleted = new SandboxCapturedFile(@"C:\owned-box\gone", "gone", @"C:\unrelated\old.ini", "", 0, "Deleted");
        check("native A/B rejects new outside deletion and unexplained disappearance", Escapes(baseline, baseline with { Files = [deleted] })
            && Escapes(baseline with { Files = [deleted with { Sha256 = "AA", Bytes = 1, DeletionState = "Present" }] }, baseline));
        check("native A/B unchanged prior tombstone is not a new effect", !Escapes(baseline with { Files = [deleted] }, baseline with { Files = [deleted] }));
        check("native A/B Data and private TEMP deletion remains in its declared scope", !Escapes(baseline, baseline with { Files =
            [deleted with { LogicalPath = @"C:\native\Data\settings.ini" }, deleted with { BoxRelativePath = "temp", LogicalPath = @"C:\native\Temp\old.tmp" }] }));

        var fineGrained = AuditProfileSynthesizer.SynthesizeIsolated("Fixture.exe", "Fixture",
        [new(@"HKCU\Software\FixtureShared", true, true, PortabilizationStage.CapturingRuntime, true, true)
            { ValueName = "FixtureDisposable", ValueKind = "REG_DWORD", View = "Shared", ValueDisposition = PortabilizationValueDisposition.Disposable, OwnershipEvidence = "Original exact fixture" },
         new(@"HKCU\Software\FixtureShared", true, true, PortabilizationStage.CapturingRuntime, true, true)
            { ValueName = "FixturePersistent", ValueKind = "REG_SZ", View = "Shared", ValueDisposition = PortabilizationValueDisposition.Persistent, OwnershipEvidence = "Original exact fixture" }]);
        check("fine-grained disposable value uses backup-delete without mapping shared branch", fineGrained.Profile.Launcher.Entries("RegistryValueBackupDelete").Single().Value == @"HKCU\Software\FixtureShared\FixtureDisposable"
            && !fineGrained.Profile.Launcher.Entries("RegistryKeys").Any() && fineGrained.Findings.Any(finding => finding.Code == "PersistentValueRecipe"));
        var legacy = PortabilizationPolicy.WithLegacyQtCaches(synthesis, ["Qt Plugin Cache 4.6.false", "Qt6 Settings", @"HKCU\Software\Other"]);
        check("legacy Qt cleanup accepts only exact pinned cache pattern", legacy.Profile.Launcher.Entries("QtKeysCleanup").Single().Value == "Qt Plugin Cache 4.6.false");
        var guarded = PortabilizationParentCleanup.Generate(AuditProfileSynthesizer.SynthesizeIsolated("Fixture.exe", "Fixture",
            [new(@"HKCU\Software\Vendor\Fixture", true, true, PortabilizationStage.CapturingRuntime, true, true),
             new(@"%APPDATA%\Vendor\Fixture", false, true, PortabilizationStage.CapturingRuntime, true, true)]));
        check("auto parent cleanup derives only bounded leaf/vendor targets deepest first", guarded.Targets.Count == 4
            && guarded.Targets.All(target => target.Path is not (@"HKCU\Software" or "%APPDATA%"))
            && guarded.Targets.Where(target => target.Registry).Select(target => target.Path.Count(c => c == '\\')).SequenceEqual([3, 2]));
        var parentSource = "${SegmentFile}\n${SegmentPrePrimary}\n" + guarded.PrePrimaryBody + "!macroend\n${SegmentPostPrimary}\n" + guarded.PostPrimaryBody + "!macroend\n";
        var parentDocument = new AppWrap.Core.Projects.ProjectDocumentDraft("parent-guard", RuntimeSourcePolicy.LauncherPath, "nsh", parentSource);
        var parentHash = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(parentSource)));
        check("generated parent proof source stays within existing closed compiler policy", !RuntimeSourcePolicy.Validate(parentDocument,
            [new(RuntimeSourcePolicy.LauncherPath, parentHash, "launcher")]).Any(diagnostic => diagnostic.Severity == AppWrap.Core.BuildPlanning.BuildDiagnosticSeverity.Error)
            && guarded.PostPrimaryBody.Contains("DeleteRegKey /ifempty", StringComparison.Ordinal) && !guarded.PostPrimaryBody.Contains("RMDir /r", StringComparison.Ordinal));

        var root = Path.Combine(evidence, "portabilization-backend-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var compilerFailure = new BuildFailureException("Compiler failed", "Exit code 2\nPRIVATE compiler stdout\noriginal compiler log");
        var compilerCleanup = new CleanupOutcome("Retained", ["owned-stage"], ["original cleanup"]);
        compilerFailure.Data[OperationCleanup.DataKey] = compilerCleanup;
        using (var failureJson = JsonDocument.Parse(JsonSerializer.Serialize(PortabilizationService.FailureEvidence(compilerFailure))))
        {
            var savedFailure = failureJson.RootElement;
            check("known compiler failure private evidence retains exact Details and original Type/Detail", savedFailure.GetProperty("BuildFailureDetails").GetString() == compilerFailure.Details
                && savedFailure.GetProperty("Type").GetString() == typeof(BuildFailureException).FullName
                && savedFailure.GetProperty("Detail").GetString() == compilerFailure.ToString()
                && savedFailure.GetProperty("BuildFailureDetailsOriginalLength").GetInt32() == compilerFailure.Details.Length
                && savedFailure.GetProperty("BuildFailureDetailsRetainedLength").GetInt32() == compilerFailure.Details.Length
                && !savedFailure.GetProperty("BuildFailureDetailsTruncated").GetBoolean());
        }
        check("private compiler evidence formatting preserves the primary object and cleanup attachment", ReferenceEquals(compilerFailure.Data[OperationCleanup.DataKey], compilerCleanup)
            && compilerFailure.Message == "Compiler failed" && compilerFailure.Details.EndsWith("original compiler log", StringComparison.Ordinal));
        var boundedCompilerFailure = new BuildFailureException("bounded", "BEGIN\n" + new string('x', 65273) + "\U0001F600" + new string('m', 90000) + "FATAL_AT_EOF");
        using (var boundedFailureJson = JsonDocument.Parse(JsonSerializer.Serialize(PortabilizationService.FailureEvidence(boundedCompilerFailure))))
        {
            var savedFailure = boundedFailureJson.RootElement;
            var retainedDetails = savedFailure.GetProperty("BuildFailureDetails").GetString()!;
            int head = savedFailure.GetProperty("BuildFailureDetailsHeadLength").GetInt32();
            int tailStart = savedFailure.GetProperty("BuildFailureDetailsTailStart").GetInt32();
            int tail = savedFailure.GetProperty("BuildFailureDetailsTailLength").GetInt32();
            check("private compiler Details keep the beginning and fatal footer within a total UTF16 bound", retainedDetails.Length <= 131072
                && retainedDetails.StartsWith("BEGIN\n", StringComparison.Ordinal) && retainedDetails.EndsWith("FATAL_AT_EOF", StringComparison.Ordinal)
                && savedFailure.GetProperty("BuildFailureDetailsTruncated").GetBoolean()
                && savedFailure.GetProperty("BuildFailureDetailsOriginalLength").GetInt32() == boundedCompilerFailure.Details.Length
                && savedFailure.GetProperty("BuildFailureDetailsRetainedLength").GetInt32() == head + tail
                && savedFailure.GetProperty("BuildFailureDetailsRenderedLength").GetInt32() == retainedDetails.Length
                && savedFailure.GetProperty("BuildFailureDetailsOmittedLength").GetInt32() == boundedCompilerFailure.Details.Length - head - tail
                && retainedDetails.StartsWith(boundedCompilerFailure.Details[..head], StringComparison.Ordinal)
                && retainedDetails.EndsWith(boundedCompilerFailure.Details[tailStart..], StringComparison.Ordinal)
                && head == 65279 && tailStart + tail == boundedCompilerFailure.Details.Length);
            check("private compiler text window never splits a valid surrogate at its head boundary", new UTF8Encoding(false, true).GetByteCount(retainedDetails) > 0);
        }
        using (var exactFailureJson = JsonDocument.Parse(JsonSerializer.Serialize(PortabilizationService.FailureEvidence(new BuildFailureException("exact", new string('z', 131072))))))
            check("private compiler detail exact limit is retained without a false truncation claim", exactFailureJson.RootElement.GetProperty("BuildFailureDetails").GetString()!.Length == 131072
                && !exactFailureJson.RootElement.GetProperty("BuildFailureDetailsTruncated").GetBoolean());
        var ordinaryFailure = new IOException("ordinary failure"); ordinaryFailure.Data["Details"] = "PRIVATE arbitrary Data is not a compiler contract";
        using (var ordinaryFailureJson = JsonDocument.Parse(JsonSerializer.Serialize(PortabilizationService.FailureEvidence(ordinaryFailure))))
            check("ordinary failure evidence preserves its old shape and never imports arbitrary Data as compiler Details", ordinaryFailureJson.RootElement.EnumerateObject().Count() == 2
                && !ordinaryFailureJson.RootElement.TryGetProperty("BuildFailureDetails", out _) && !ordinaryFailureJson.RootElement.ToString().Contains("PRIVATE arbitrary", StringComparison.Ordinal));
        var privateFailurePath = Path.Combine(root, "failure.private.json");
        typeof(PortabilizationService).GetMethod("WritePrivate", System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic,
            null, [typeof(string), typeof(object)], null)!.Invoke(null, [privateFailurePath, PortabilizationService.FailureEvidence(compilerFailure)]);
        check("existing private writer actually persists known compiler Details without projecting them into public results", File.ReadAllText(privateFailurePath).Contains("PRIVATE compiler stdout", StringComparison.Ordinal)
            && !JsonSerializer.Serialize(new PortabilizationResult(PortabilizationStage.Failed) { Error = "The isolated operation could not complete." }).Contains("BuildFailureDetails", StringComparison.Ordinal));
        var requestedOutput = Path.Combine(root, "published", "FixturePortable");
        var validationOnly = Path.Combine(root, "private-validation-package");
        var published = PortabilizationService.RequestedPublishedArtifacts(
            new[] { new BuildResult(requestedOutput, new string('A', 64), 3210), new BuildResult(validationOnly, new string('B', 64), 900) }, requestedOutput, OutputMode.PafPackage);
        check("only authoritative returned requested outputs become retained artifacts with their exact identity", published.Length == 1
            && published[0].Path == requestedOutput && published[0].Sha256 == new string('A', 64) && published[0].Bytes == 3210
            && published[0].Kind == "PortableFolder" && !Directory.Exists(requestedOutput));
        foreach (var stage in new[] { PortabilizationStage.NeedsInput, PortabilizationStage.Incomplete, PortabilizationStage.Failed, PortabilizationStage.Cancelled })
        {
            var failedResult = new PortabilizationResult(stage) { Error = "original failure", ProjectPath = "original-project", PayloadFolder = "original-payload",
                EvidenceFolder = "original-evidence", Cleanup = compilerCleanup, Decisions = [new("OriginalDecision", "original reason", false)] };
            var retainedResult = PortabilizationService.PreservePublishedArtifacts(failedResult, published, true);
            check("published bytes survive later " + stage + " without promoting runtime validation", retainedResult.Stage == stage && retainedResult.Error == failedResult.Error
                && retainedResult.ProjectPath == failedResult.ProjectPath && retainedResult.PayloadFolder == failedResult.PayloadFolder
                && retainedResult.EvidenceFolder == failedResult.EvidenceFolder && ReferenceEquals(retainedResult.Cleanup, compilerCleanup)
                && retainedResult.Artifacts.SequenceEqual(published) && retainedResult.Validation == PortabilizationValidationStatus.Incomplete
                && retainedResult.Decisions[0] == failedResult.Decisions[0] && retainedResult.Decisions.Any(d => d.Code == "PublishedArtifactsUnvalidated" && !d.Blocking));
        }
        var completedResult = new PortabilizationResult(PortabilizationStage.Completed) { Artifacts = published, Validation = PortabilizationValidationStatus.PassedDeclaredScenarios };
        check("completed validation and an existing more specific artifact collection remain unchanged",
            PortabilizationService.PreservePublishedArtifacts(completedResult, [], true) == completedResult);
        var arbitraryDiskFile = Path.Combine(root, "unreturned-output.bin"); File.WriteAllText(arbitraryDiskFile, "not an authoritative build result");
        var nonePublished = PortabilizationService.RequestedPublishedArtifacts([], arbitraryDiskFile, OutputMode.PortableApps);
        var buildFailed = PortabilizationService.PreservePublishedArtifacts(new(PortabilizationStage.Failed), nonePublished, false);
        check("build failure without returned results never invents artifacts from files or claims validation started", nonePublished.IsEmpty
            && buildFailed.Artifacts.IsEmpty && buildFailed.Validation == PortabilizationValidationStatus.NotRun && buildFailed.Decisions.IsEmpty);
        var iconInput = Path.Combine(root, "inert-icon-resource.exe"); File.WriteAllBytes(iconInput, IconPeFixture());
        var iconReader = typeof(PortabilizationService).Assembly.GetType("AppWrap.Build.Audit.PortabilizationIcon")!
            .GetMethod("ReadApplicationIcon", System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic)!;
        var extractedIcon = (byte[])iconReader.Invoke(null, [iconInput])!;
        check("application icon capture reads inert bounded PE resources without loading code", extractedIcon.Length == 70
            && extractedIcon[2] == 1 && extractedIcon[4] == 1 && extractedIcon[6] == 1 && extractedIcon[7] == 1);
        var malformedIcon = IconPeFixture(); malformedIcon[512 + 164] = 65; File.WriteAllBytes(iconInput, malformedIcon);
        bool iconRejected = false;
        try { _ = iconReader.Invoke(null, [iconInput]); }
        catch (System.Reflection.TargetInvocationException error) when (error.InnerException is InvalidDataException) { iconRejected = true; }
        check("excessive group icon frame counts fail the inert resource boundary", iconRejected);
        var compositionRoot = Path.Combine(root, "composition"); Directory.CreateDirectory(compositionRoot);
        File.WriteAllText(Path.Combine(compositionRoot, "Fixture.exe"), "Original inert composition input; never executed.");
        var compositionSession = AppWrap.Core.Projects.ProjectSession.Open(compositionRoot);
        var compositionSynthesis = AuditProfileSynthesizer.SynthesizeIsolated("Fixture.exe", "Fixture",
            [new(@"HKCU\Software\Vendor\Fixture", true, true, PortabilizationStage.CapturingRuntime, true, true),
             new(@"%APPDATA%\Vendor\Fixture", false, true, PortabilizationStage.CapturingRuntime, true, true)]);
        var compositionRule = new PortabilizationValueRule(@"HKCU\Software\FixtureShared", "FixturePersistent", "REG_DWORD", "Shared", PortabilizationValueDisposition.Persistent, "Original composition source fixture");
        var valueFragment = PortabilizationValueRecipe.Generate([compositionRule], "FixturePortable");
        var parentFragment = PortabilizationParentCleanup.Generate(compositionSynthesis);
        PortabilizationRuntimeRecipe.Install(compositionSession, compositionSynthesis, [compositionRule], "FixturePortable");
        var composed = compositionSession.Documents.Single(document => document.RelativePath == RuntimeSourcePolicy.LauncherPath).Text;
        check("persistent preparation is entirely before parent proof and PAL host moves", composed.Contains("${SegmentPrePrimary}", StringComparison.Ordinal)
            && !composed.Contains("${SegmentPreExecPrimary}", StringComparison.Ordinal)
            && composed.IndexOf(valueFragment.PrePrimaryGuardBody, StringComparison.Ordinal) < composed.IndexOf(valueFragment.PreExecPrimaryBody, StringComparison.Ordinal)
            && composed.IndexOf(valueFragment.PreExecPrimaryBody, StringComparison.Ordinal) < composed.IndexOf(parentFragment.PrePrimaryBody, StringComparison.Ordinal)
            && composed.IndexOf(valueFragment.PostPrimaryBody, StringComparison.Ordinal) < composed.IndexOf(parentFragment.PostPrimaryBody, StringComparison.Ordinal));
        bool collisionRefused = false;
        try { PortabilizationRuntimeRecipe.Install(compositionSession, compositionSynthesis, [compositionRule], "FixturePortable"); }
        catch (UserInputException) { collisionRefused = true; }
        check("runtime hook collision preserves existing independently reviewed source", collisionRefused
            && compositionSession.Documents.Single(document => document.RelativePath == RuntimeSourcePolicy.LauncherPath).Text == composed);

        var currentFile = Path.Combine(root, "private-current.ini"); var currentId = new string('A', 64);
        var currentRule = new PortabilizationValueRule(@"HKCU\Software\FixtureShared", "FixturePersistent", "REG_DWORD", "Shared", PortabilizationValueDisposition.Persistent, "Owned source fixture");
        var currentStorage = new[] { new GeneratedValueStorage(currentId, "Data/AppWrap/RegistryValues/" + currentId + "/current.ini", "Data/AppWrap/RegistryValues/" + currentId + "/journal.ini", currentRule) };
        var observeValue = typeof(PortabilizationService).GetMethod("ObservedValueCounters", System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic)!;
        var valuePackage = Path.Combine(root, "value-package");
        object Current(uint number)
        {
            var fields = new Dictionary<string, string>(StringComparer.Ordinal) { ["Schema"] = "1", ["Rule"] = currentId, ["View"] = "Shared", ["Present"] = "1", ["Kind"] = "4", ["Hex"] = "X" + Convert.ToHexString(BitConverter.GetBytes(number)) };
            var material = string.Concat(new[] { "Schema", "Rule", "View", "Present", "Kind", "Hex" }.Select(key => fields[key] + "\0"));
            fields["Digest"] = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.Unicode.GetBytes(material)));
            File.WriteAllText(currentFile, "[AppWrapValue]\n" + string.Join("\n", fields.Select(field => field.Key + "=" + field.Value)));
            var bytes = File.ReadAllBytes(currentFile);
            var captured = baseline with { Files = [new(currentFile, "current", Path.Combine(valuePackage, currentStorage[0].CurrentRelativePath.Replace('/', Path.DirectorySeparatorChar)), Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(bytes)), bytes.Length)] };
            return observeValue.Invoke(null, [captured, valuePackage, currentStorage])!;
        }
        var currentOne = Current(1); var currentTwo = Current(2);
        Dictionary<string, long> Values(object value) => (Dictionary<string, long>)value.GetType().GetProperty("Counters")!.GetValue(value)!;
        bool Valid(object value) => (bool)value.GetType().GetProperty("Valid")!.GetValue(value)!;
        check("persistent proof consumes exact captured checksummed frame data rather than ordinary INI marker", Valid(currentOne) && Valid(currentTwo)
            && Values(currentOne)[currentId] == 1 && Values(currentTwo)[currentId] == 2);
        var staleBytes = File.ReadAllBytes(currentFile); File.AppendAllText(currentFile, "changed");
        var staleFrame = baseline with { Files = [new(currentFile, "current", Path.Combine(valuePackage, currentStorage[0].CurrentRelativePath.Replace('/', Path.DirectorySeparatorChar)), Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(staleBytes)), staleBytes.Length)] };
        check("persistent proof rejects changed physical frame and missing storage", !Valid(observeValue.Invoke(null, [staleFrame, valuePackage, currentStorage])!)
            && !Valid(observeValue.Invoke(null, [baseline, valuePackage, currentStorage])!));

        var preferences = Path.Combine(root, "preferences.ini");
        var package = Path.Combine(root, "package");
        var observe = typeof(PortabilizationService).GetMethod("ObservedPreferenceCounters", System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic)!;
        var advance = typeof(PortabilizationService).GetMethod("CounterAdvanced", System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic)!;
        object Counter(int value, string theme)
        {
            File.WriteAllText(preferences, "[General]\nTheme=" + theme + "\nLaunchCount=" + value + "\n");
            var checkpoint = baseline with { Files = [new(preferences, "counter", Path.Combine(package, "Data", "settings1", "settings.ini"), "fixture", new FileInfo(preferences).Length)] };
            return observe.Invoke(null, [checkpoint, package])!;
        }
        var one = Counter(1, "dark"); var two = Counter(2, "dark");
        check("settings persistence requires advancing actual preference data with unchanged companion values", (bool)advance.Invoke(null, [one, two])!
            && !(bool)advance.Invoke(null, [one, one])! && !(bool)advance.Invoke(null, [two, Counter(3, "light")])!);
        var source = Path.Combine(root, "fixture.zip");
        using (var zip = ZipFile.Open(source, ZipArchiveMode.Create))
        using (var writer = new StreamWriter(zip.CreateEntry("Fixture.exe").Open())) writer.Write("Inert fixture; never executed");
        var auditInput = Path.Combine(root, "audit-input.exe"); File.WriteAllText(auditInput, "MZ inert owned source fixture");
        var auditAdapter = new ObservationOnlyAudit();
        var audit = await RuntimeAuditor.RunSandboxedAsync(new(auditInput, SilentArguments: ["/S"]), auditAdapter, new WindowsMsiReader(), default);
        check("observation-only audit never returns a deleted scratch payload as reusable", audit.Report.PayloadFolder == null
            && audit.Report.Findings.Any(f => f.Subject == "Temporary payload") && audit.Cleanup?.Status == "Removed"
            && !Directory.Exists(audit.InstallDirectory) && auditAdapter.Calls == 1);
        // Trusted test substitution: existing assembly bytes stand in for tool metadata, never executed as an extractor.
        var toolAssembly = typeof(PortabilizationService).Assembly.Location;
        foreach (var relative in new[] { "third_party/engines/7zip/7za.exe", "third_party/pal/App/NSIS/makensis.exe", "third_party/portableapps/AppWrapPackagingBuilder.exe" })
        {
            var target = Path.Combine(root, relative); Directory.CreateDirectory(Path.GetDirectoryName(target)!); File.Copy(toolAssembly, target);
        }
        var fake = new FakeCapture(); var service = new PortabilizationService(root, Path.Combine(root, "state"), fake);
        var output = Path.Combine(root, "output");
        var request = new PortabilizationRequest(source, output);
        var before = Inventory(root);
        var plan = await service.PlanAsync(request);
        static string Fact(string? text) => text == null ? "" : text.Length <= 512 ? text : text[..512];
        var planFacts = JsonSerializer.Serialize(new { plan.IsolatedExecutionAvailable, Summary = Fact(plan.PrerequisiteSummary),
            Decisions = plan.Decisions.Take(16).Select(decision => new { Code = Fact(decision.Code), decision.Blocking, Message = Fact(decision.Message) }) });
        if (planFacts.Length > 8000) planFacts = planFacts[..8000] + " [bounded diagnostic truncated]";
        check("real autonomous Plan is read only even with an available injected capture adapter; facts=" + planFacts, Inventory(root) == before && fake.OpenCalls == 0
            && !Directory.Exists(output) && !Directory.Exists(Path.Combine(root, "state")) && plan.CanExecute);
        bool cloneRejected = false;
        try { await service.ExecuteAsync(plan with { Metadata = new("Tampered", "1.0") }); }
        catch (UserInputException) { cloneRejected = true; }
        check("record copying never grants autonomous execution authority", cloneRejected && fake.OpenCalls == 0 && !Directory.Exists(output));
        File.AppendAllText(source, "source drift");
        var drift = await service.ExecuteAsync(plan);
        check("source drift is refused before destination creation or isolated execution", drift.Stage == PortabilizationStage.Failed && fake.OpenCalls == 0 && !Directory.Exists(output));
        bool reused = false;
        try { await service.ExecuteAsync(plan); } catch (UserInputException) { reused = true; }
        check("autonomous plans are single use after failure", reused && fake.OpenCalls == 0);

        var invalidRecipe = Path.Combine(root, "invalid-recipe.json"); File.WriteAllText(invalidRecipe, "{\"schemaVersion\":1,\"trusted\":true}");
        bool recipeRejected = false;
        try { await service.PlanAsync(request with { RecipePath = invalidRecipe }); } catch (UserInputException) { recipeRejected = true; }
        check("recipe import has a closed schema and cannot grant trust", recipeRejected && fake.OpenCalls == 0 && !Directory.Exists(output));
        var helpRecipe = Path.Combine(root, "help-recipe.json"); File.WriteAllText(helpRecipe, "{\"schemaVersion\":1,\"helpArgument\":\"--help\",\"helpReason\":\"Owned fixture help evidence\"}");
        var helpPlan = await service.PlanAsync(request with { RecipePath = helpRecipe });
        var helpAction = helpPlan.Actions.Single(action => action.Stage == PortabilizationStage.DiscoveringHelp);
        check("optional help is an exact reviewable inert plan action", helpAction.Arguments.SequenceEqual(["--help"])
            && helpAction.TimeoutSeconds == 30 && helpAction.Reason == "Owned fixture help evidence" && fake.OpenCalls == 0 && !Directory.Exists(output));
        bool vectorRejected = false;
        try { await service.PlanAsync(request with { InstallerArguments = ["/S", "https://example.invalid/setup"] }); } catch (UserInputException) { vectorRejected = true; }
        check("autonomous argument vectors reject network fetch syntax", vectorRejected && !Directory.Exists(output));
        bool defaultRejected = false;
        try { await service.PlanAsync(request with { InstallerArguments = default }); } catch (UserInputException) { defaultRejected = true; }
        check("default immutable arrays fail at the public autonomous boundary", defaultRejected);

        using var cancelled = new CancellationTokenSource();
        var cancellationFake = new FakeCapture { CancelOnOpen = cancelled.Cancel };
        var cancelledService = new PortabilizationService(root, Path.Combine(root, "state"), cancellationFake);
        var cancelledPlan = await cancelledService.PlanAsync(request with { DestinationFolder = Path.Combine(root, "cancelled-output") });
        var cancelledResult = await cancelledService.ExecuteAsync(cancelledPlan, cancellationToken: cancelled.Token);
        check("cancel retains primary state and attached setup recovery without running a payload", cancelledResult.Stage == PortabilizationStage.Cancelled
            && cancelledResult.Cleanup.Status == "Incomplete" && cancelledResult.Cleanup.RetainedPaths.Count > 0 && cancellationFake.RunCalls == 0);
        foreach (var retained in cancelledResult.Cleanup.RetainedPaths.Where(p => File.Exists(Path.Combine(p, "ownership.json"))).ToArray())
        {
            using var owner = JsonDocument.Parse(File.ReadAllText(Path.Combine(retained, "ownership.json")));
            if (owner.RootElement.GetProperty("Id").GetGuid() != cancelledPlan.Id
                || !InputRules.IsWithin(retained, Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Temp")))
                throw new Exception("Owned cancellation fixture cleanup identity differs.");
            Directory.Delete(retained, true); // Only this exact newly created unit fixture scratch, after retained-state assertions.
        }
    }
    private static async Task MsiExtractionRouteCases(string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "msi-route-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var tools = Path.Combine(root, "tools"); Directory.CreateDirectory(tools);
        var executable = Path.Combine(tools, "lessmsi.exe"); File.WriteAllText(executable, "Original inert tool bytes; fake adapter never executes them.");
        var snapshot = MsiExtractorCohort.Capture(tools);
        var engine = new PortabilizationToolIdentity("LessMsi", executable, snapshot.Files.Single().Sha256, "inert fixture");
        using var cohort = MsiExtractorCohort.Hold(snapshot);
        var lease = new SandboxCaptureLease(Guid.NewGuid(), "AW_" + new string('a',29), new(Path.Combine(root,"box"), "owned-key", "owned-ipc"));
        var environment = new Dictionary<string,string> { ["TEMP"] = Path.Combine(root,"temp") };
        var limits = new PortabilizationLimits(InstallerTimeoutSeconds: 17);
        var fake = new FakeCapture(); bool exactInvocation = false;
        var returned = new SandboxRunOutcome(0, false, TimeSpan.FromMilliseconds(1));
        fake.RunOverride = (actualLease, path, arguments, actualEnvironment, timeout, token, purpose) =>
        {
            exactInvocation = ReferenceEquals(actualLease,lease) && path == executable && ReferenceEquals(actualEnvironment,environment)
                && arguments.SequenceEqual(new[] { "x", @"C:\owned\input.msi", "C:\\AppWrapCapture\\fixture\\" })
                && timeout == TimeSpan.FromSeconds(17) && purpose == SandboxCaptureRunPurpose.Extraction;
            return Task.FromResult(returned);
        };
        string Receipts(string name) { var path = Path.Combine(root,name); Directory.CreateDirectory(path); return path; }
        Task<SandboxRunOutcome> Run(string path, CancellationToken token = default, PortabilizationToolIdentity? tool = null) =>
            PortabilizationService.ExtractMsiPayloadAsync(fake, lease, tool ?? engine, @"C:\owned\input.msi", @"C:\AppWrapCapture\fixture", environment,
                limits, new PortabilizationService.PrivateRunContext(path), cohort, token);
        var success = Receipts("success"); var outcome = await Run(success);
        using (var receipt = JsonDocument.Parse(File.ReadAllText(Directory.GetFiles(success,"*.outcome.private.json").Single())))
            check("MSI canonical helper uses exact owned lease, extractor argv and extraction receipt only", exactInvocation && ReferenceEquals(returned,outcome)
                && receipt.RootElement.GetProperty("Action").GetString() == "ArchiveExtraction"
                && receipt.RootElement.GetProperty("Phase").GetString() == "Extracting" && fake.RunCalls == 1 && fake.OpenCalls == 0);
        foreach (var rejected in new[] { new SandboxRunOutcome(1601,false,TimeSpan.Zero), new SandboxRunOutcome(0,false,TimeSpan.Zero,LifetimeComplete:false),
            new SandboxRunOutcome(null,true,TimeSpan.Zero,LifetimeComplete:false) })
        {
            fake.RunOverride = (_,_,_,_,_,_,_) => Task.FromResult(rejected);
            bool refused = false; var path = Receipts("rejected-" + Guid.NewGuid().ToString("N"));
            try { await Run(path); } catch (Exception error) when (error.GetType().Name is "NeedsInput" or "IncompleteCapture") { refused = true; }
            check("MSI extraction preserves nonzero, incomplete lifetime and timeout refusals", refused && Directory.GetFiles(path,"*.outcome.private.json").Length == 1);
        }
        var accepted = new SandboxRunOutcome(0,false,TimeSpan.Zero);
        foreach (var partial in new[] {
            accepted with { CapturedOutput = new string('x',16385) },
            accepted with { CoverageIssues = Enumerable.Range(0,129).Select(_ => new CoverageIssue("Other","fixture","bounded")).ToArray() },
            accepted with { AutoLaunchedApplications = Enumerable.Range(0,129).Select(i => "fixture-"+i).ToArray() },
            accepted with { CoverageIssues = Enumerable.Range(0,128).Select(_ => new CoverageIssue(new string('a',128),new string('p',1024),new string('r',1024))).ToArray() },
            accepted with { CoverageIssues = [new("Other","fixture",new string('r',1025))] },
            accepted with { AutoLaunchedApplications = [new string('p',1025)] },
            accepted with { CoverageIssues = [new("Files","fixture","mandatory file capture incomplete")] },
            accepted with { CoverageIssues = [new("Registry","fixture","mandatory registry capture incomplete")] } })
        {
            fake.RunOverride = (_,_,_,_,_,_,_) => Task.FromResult(partial);
            bool incomplete = false;
            try { await Run(Receipts("partial-"+Guid.NewGuid().ToString("N"))); }
            catch (Exception error) when (error.GetType().Name == "IncompleteCapture") { incomplete = true; }
            check("MSI extraction refuses truncated or budget-exhausted evidence and mandatory run issues", incomplete);
        }
        fake.RunOverride = (_,_,_,_,_,_,_) => Task.FromResult(accepted with { ExitCode = 1601, CapturedOutput = new string('x',16385) });
        bool primaryExit = false;
        try { await Run(Receipts("primary-exit")); } catch (Exception error) when (error.GetType().Name == "NeedsInput") { primaryExit = true; }
        check("MSI nonzero exit remains primary before extraction completeness refusal", primaryExit);
        var originalFault = new IOException("Original fake extraction fault");
        fake.RunOverride = (_,_,_,_,_,_,_) => Task.FromException<SandboxRunOutcome>(originalFault);
        bool sameFault = false; try { await Run(Receipts("fault")); } catch (IOException error) when (ReferenceEquals(error,originalFault)) { sameFault = true; }
        check("MSI extraction provider fault stays primary without fallback", sameFault);
        using var cancellation = new CancellationTokenSource();
        var originalCancel = new OperationCanceledException(cancellation.Token);
        fake.RunOverride = (_,_,_,_,_,_,_) => Task.FromException<SandboxRunOutcome>(originalCancel);
        bool sameCancel = false; try { await Run(Receipts("cancel"), cancellation.Token); }
        catch (OperationCanceledException error) when (ReferenceEquals(error,originalCancel) && error.CancellationToken == cancellation.Token) { sameCancel = true; }
        check("MSI extraction preserves provider cancellation identity and token", sameCancel);
        cancellation.Cancel(); int calls = fake.RunCalls; var precancel = Receipts("precancel"); bool preCancelled = false;
        try { await Run(precancel,cancellation.Token); } catch (OperationCanceledException error) when (error.CancellationToken == cancellation.Token) { preCancelled = true; }
        check("MSI pre-cancellation refuses before provider invocation or receipt", preCancelled && fake.RunCalls == calls && Directory.GetFiles(precancel).Length == 0);
        var mismatch = Receipts("mismatched-tool"); bool mismatchRefused = false;
        try { await Run(mismatch,tool:engine with { Path = Path.Combine(root,"outside.exe") }); } catch (UserInputException) { mismatchRefused = true; }
        check("MSI command cannot substitute a tool outside its retained cohort", mismatchRefused && fake.RunCalls == calls && Directory.GetFiles(mismatch).Length == 0);
        cohort.Dispose();
        foreach (string ending in new[] { "success", "failure", "cancellation" })
        {
            using var held = MsiExtractorCohort.Hold(snapshot);
            bool lockObservedInClose = false, exactCloseLease = false;
            fake.CloseOverride = (closedLease, closeToken) =>
            {
                exactCloseLease = ReferenceEquals(closedLease,lease) && !closeToken.CanBeCanceled;
                try { using var writer = File.Open(executable,FileMode.Open,FileAccess.Write,FileShare.ReadWrite|FileShare.Delete); }
                catch (IOException) { lockObservedInClose = true; }
                return Task.FromResult(new CleanupOutcome("Removed",[],[]));
            };
            fake.RunOverride = (_,_,_,_,_,_,_) => ending == "cancellation" ? Task.FromException<SandboxRunOutcome>(originalCancel)
                : Task.FromResult(ending == "failure" ? accepted with { LifetimeComplete = false } : accepted);
            bool expectedEnding = false;
            try
            {
                await PortabilizationService.ExtractMsiPayloadAsync(fake,lease,engine,@"C:\owned\input.msi",@"C:\AppWrapCapture\fixture",environment,limits,
                    new PortabilizationService.PrivateRunContext(Receipts("close-"+ending)),held,default);
                expectedEnding = ending == "success";
            }
            catch (OperationCanceledException error) when (ending == "cancellation" && ReferenceEquals(error,originalCancel)) { expectedEnding = true; }
            catch (Exception error) when (ending == "failure" && error.GetType().Name == "IncompleteCapture") { expectedEnding = true; }
            var close = await PortabilizationService.CloseMsiExtractionResourcesAsync(fake,null,lease,held);
            using (var releasedWriter = File.Open(executable,FileMode.Open,FileAccess.Write,FileShare.ReadWrite|FileShare.Delete))
                check("MSI cohort stays pinned through canonical Close then releases after " + ending,
                    expectedEnding && lockObservedInClose && exactCloseLease && close.Count == 1 && close[0].Status == "Removed");
        }
        // Inert orchestration only; real extractor/capture/payload behavior remains a separately gated runtime.
    }

    private static byte[] IconPeFixture()
    {
        // Original inert PE metadata and one 1x1 icon. No entry point or executable instructions.
        var bytes = new byte[1024];
        void W16(int offset, ushort value) => System.Buffers.Binary.BinaryPrimitives.WriteUInt16LittleEndian(bytes.AsSpan(offset, 2), value);
        void W32(int offset, uint value) => System.Buffers.Binary.BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(offset, 4), value);
        bytes[0] = (byte)'M'; bytes[1] = (byte)'Z'; W32(60, 128); bytes[128] = (byte)'P'; bytes[129] = (byte)'E';
        W16(132, 0x14c); W16(134, 1); W16(148, 224); W16(150, 0x102);
        const int optional = 152; W16(optional, 0x10b); W32(optional + 28, 0x400000); W32(optional + 32, 4096); W32(optional + 36, 512);
        W16(optional + 40, 4); W32(optional + 56, 8192); W32(optional + 60, 512); W16(optional + 68, 3); W32(optional + 92, 16);
        W32(optional + 112, 4096); W32(optional + 116, 228);
        const int section = 376; System.Text.Encoding.ASCII.GetBytes(".rsrc").CopyTo(bytes, section);
        W32(section + 8, 512); W32(section + 12, 4096); W32(section + 16, 512); W32(section + 20, 512); W32(section + 36, 0x40000040);
        const int resource = 512; W16(resource + 14, 2); W32(resource + 16, 3); W32(resource + 20, 0x80000020);
        W32(resource + 24, 14); W32(resource + 28, 0x80000038);
        W16(resource + 32 + 14, 1); W32(resource + 48, 1); W32(resource + 52, 0x80000050);
        W16(resource + 56 + 14, 1); W32(resource + 72, 1); W32(resource + 76, 0x80000068);
        W16(resource + 80 + 14, 1); W32(resource + 96, 1033); W32(resource + 100, 128);
        W16(resource + 104 + 14, 1); W32(resource + 120, 1033); W32(resource + 124, 144);
        W32(resource + 128, 4096 + 180); W32(resource + 132, 48); W32(resource + 144, 4096 + 160); W32(resource + 148, 20);
        W16(resource + 162, 1); W16(resource + 164, 1); bytes[resource + 166] = 1; bytes[resource + 167] = 1;
        W16(resource + 170, 1); W16(resource + 172, 32); W32(resource + 174, 48); W16(resource + 178, 1);
        W32(resource + 180, 40); W32(resource + 184, 1); W32(resource + 188, 2); W16(resource + 192, 1); W16(resource + 194, 32);
        bytes[resource + 220] = 200; bytes[resource + 223] = 255;
        return bytes;
    }
    private static string Inventory(string root) => string.Join("|", Directory.EnumerateFileSystemEntries(root, "*", SearchOption.AllDirectories)
        .Order(StringComparer.Ordinal).Select(path => Path.GetRelativePath(root, path) + ":" + (File.Exists(path) ? new FileInfo(path).Length : -1)));
    private sealed class ObservationOnlyAudit : ISandboxProvider
    {
        public bool IsAvailable => true;
        public int Calls;
        public Task<SandboxRunOutcome> RunAsync(SandboxieBoxSpec spec, string executable, IReadOnlyList<string> arguments, TimeSpan timeout, CancellationToken token)
        { Calls++; return Task.FromResult(new SandboxRunOutcome(0, false, TimeSpan.Zero)); }
        // This inert adapter creates no external configuration; explicit cleanup acknowledgement permits owned scratch removal.
        public Task<CleanupOutcome> ReleaseAsync(SandboxieBoxSpec spec, CancellationToken token) => Task.FromResult(new CleanupOutcome("Removed", [], []));
        public IReadOnlyList<string> HarvestFiles(SandboxieBoxSpec spec) => [];
        public RegistrySnapshot CaptureBoxRegistry(SandboxieBoxSpec spec, CancellationToken token) => RegistrySnapshot.Empty;
    }
    private sealed class FakeCapture : ISandboxCaptureProvider
    {
        public bool IsAvailable => true;
        public int OpenCalls, RunCalls;
        public Action? CancelOnOpen;
        public Func<SandboxCaptureLease, string, IReadOnlyList<string>, IReadOnlyDictionary<string,string>, TimeSpan, CancellationToken, SandboxCaptureRunPurpose, Task<SandboxRunOutcome>>? RunOverride;
        public Func<SandboxCaptureLease, CancellationToken, Task<CleanupOutcome>>? CloseOverride;
        public SandboxCaptureReadiness InspectCapture() => new(true, "Explicit test adapter; not real isolation proof", []);
        public Task<SandboxCaptureLease> OpenCaptureAsync(SandboxieBoxSpec spec, PortabilizationLimits limits, CancellationToken token)
        {
            OpenCalls++; CancelOnOpen?.Invoke();
            var failure = new OperationCanceledException(token);
            failure.Data[AppWrap.Build.OperationCleanup.DataKey] = new CleanupOutcome("Retained", [spec.FileRootPath], ["Owned source fixture setup recovery limitation"]);
            throw failure;
        }
        public Task<SandboxRunOutcome> RunCapturedAsync(SandboxCaptureLease lease, string executable, IReadOnlyList<string> arguments,
            IReadOnlyDictionary<string, string> environment, TimeSpan timeout, CancellationToken token, SandboxCaptureRunPurpose purpose = SandboxCaptureRunPurpose.Installer)
        { RunCalls++; return RunOverride != null ? RunOverride(lease,executable,arguments,environment,timeout,token,purpose)
                : throw new Exception("This contract fixture must never execute a payload."); }
        public Task<SandboxCaptureCheckpoint> CaptureAsync(SandboxCaptureLease lease, PortabilizationStage stage, CancellationToken token) => throw new NotSupportedException();
        public Task<CleanupOutcome> CloseCaptureAsync(SandboxCaptureLease lease, CancellationToken token) => CloseOverride != null ? CloseOverride(lease,token) : Task.FromResult(new CleanupOutcome("Removed", [], []));
        public Task<SandboxRunOutcome> RunAsync(SandboxieBoxSpec spec, string executable, IReadOnlyList<string> arguments, TimeSpan timeout, CancellationToken token) => throw new Exception("Host/legacy execution forbidden in autonomous fixture.");
        public IReadOnlyList<string> HarvestFiles(SandboxieBoxSpec spec) => [];
        public RegistrySnapshot CaptureBoxRegistry(SandboxieBoxSpec spec, CancellationToken token) => throw new Exception("Host registry observation forbidden.");
    }
}
