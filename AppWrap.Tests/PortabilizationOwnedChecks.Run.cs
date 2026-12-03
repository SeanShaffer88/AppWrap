using System.Diagnostics;
using System.Globalization;
using System.Text;
using System.Text.Json;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.PortableProfiles;

internal static partial class PortabilizationOwnedChecks
{
    internal static async Task RunAsync(string preparedPath, string reviewedSha256, bool trustedOwned, CancellationToken token = default)
    {
        var prepared = ReadReviewed<PreparedOwned>(preparedPath, reviewedSha256, trustedOwned);
        var cfg = prepared.Configuration; ValidateConfiguration(cfg); VerifyAssemblies(cfg); VerifySystemTools(cfg);
        if (prepared.SchemaVersion != 1 || prepared.Cases.Length != 31 || Path.GetFullPath(preparedPath) != Path.Combine(cfg.PreparedRoot, "prepared.json"))
            throw new UserInputException("Use the exact complete reviewed owned preparation manifest.");
        foreach (var member in prepared.Files)
        {
            var bytes = ReadBounded(Within(cfg.PreparedRoot, member.Path), 64 * 1024 * 1024);
            if (bytes.LongLength != member.Bytes || Hash(bytes) != member.Sha256) throw new IOException("Prepared qualification input changed before execution.");
        }
        var actualMembers = Enumerate(cfg.PreparedRoot).Select(path => Path.GetRelativePath(cfg.PreparedRoot, path).Replace('\\', '/'))
            .Where(path => path != "prepared.json").ToHashSet(StringComparer.OrdinalIgnoreCase);
        if (!actualMembers.SetEquals(prepared.Files.Select(file => file.Path))) throw new IOException("Prepared owned tree membership changed.");
        RequireCompleteCases(prepared);
        WriteNew(Path.Combine(cfg.PreparedRoot, "execution.claim"), cfg.Owner + "\n" + reviewedSha256);
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(token); deadline.CancelAfter(TimeSpan.FromMinutes(60));
        var results = new List<object>(); int failures = 0;
        foreach (var scenario in prepared.Cases)
        {
            deadline.Token.ThrowIfCancellationRequested();
            try { results.Add(await RunCase(cfg, scenario, deadline.Token).ConfigureAwait(false)); }
            catch (Exception error)
            {
                failures++; results.Add(new { scenario.Id, scenario.Variant, scenario.Fault, status = "FailedOrIncomplete", error = error.ToString() });
                Console.WriteLine("FAIL owned recovery " + scenario.Id + " " + scenario.Fault);
            }
        }
        WriteNew(Path.Combine(cfg.PreparedRoot, "owned-results.private.json"), JsonSerializer.Serialize(new { schemaVersion = 1, status = failures == 0 ? "PassedDeclaredOwnedScenarios" : "Incomplete", failures, cases = results, limitations = "Only original fixtures, exact registry leaves, owned boxes and declared interruption phases; no host installation or universal recovery proof." }, OwnedJson));
        if (failures != 0) throw new BuildFailureException("Owned registry recovery qualification is incomplete.", "Private results: " + Path.Combine(cfg.PreparedRoot, "owned-results.private.json"));
    }
    private static void RequireCompleteCases(PreparedOwned prepared)
    {
        var expected = Variants.SelectMany(variant => DurablePhases.Select(phase => variant + "\0" + phase))
            .Concat(Refusals.Select(fault => "StringPresent\0" + fault)).Concat(new[] { "Parents\0ParentsAbsent", "Parents\0ParentsPresent" }).ToHashSet(StringComparer.Ordinal);
        if (prepared.Cases.Select(c => c.Id).Distinct(StringComparer.Ordinal).Count() != 31
            || !expected.SetEquals(prepared.Cases.Select(c => c.Variant + "\0" + c.Fault))) throw new UserInputException("Owned scenarios cannot be skipped or replaced.");
        foreach (var c in prepared.Cases)
        {
            if (c.Owner != prepared.Configuration.Owner || c.Id.Length != 3 || c.Id[0] != 'c' || !c.Id[1..].All(char.IsAsciiDigit)
                || c.PackageRelativePath != c.Id + "/package" || c.NormalRelativePath != c.Id + "/normal-launcher.bin"
                || c.LauncherFile.IndexOfAny(['/', '\\', ':']) >= 0 || !c.LauncherFile.EndsWith(".exe", StringComparison.Ordinal)) throw new UserInputException("Owned case paths or identity changed.");
            RequireHash(c.NormalSha256); RequireHash(c.FaultSha256); RequireHash(c.GeneratedSourceSha256); RequireHash(c.InstrumentedSourceSha256);
        }
    }
    private static void AssertHostNamespaceAbsent(OwnedConfiguration cfg)
    {
        using var hostKey = Microsoft.Win32.Registry.CurrentUser.OpenSubKey("Software\\" + cfg.AppName, writable: false);
        using var hostParent = Microsoft.Win32.Registry.CurrentUser.OpenSubKey("Software\\" + cfg.AppName + "Parents", writable: false);
        var roaming = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
        var local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        var hostFiles = new[] { Path.Combine(roaming, cfg.AppName), Path.Combine(roaming, cfg.AppName + "Parents"),
            Path.Combine(local, cfg.AppName), Path.Combine(Path.GetTempPath(), cfg.AppName + ".receipt.txt"), Path.Combine(Path.GetTempPath(), cfg.AppName + ".child.receipt.txt") };
        bool Present(string path)
        {
            try { _ = File.GetAttributes(path); return true; }
            catch (FileNotFoundException) { return false; }
            catch (DirectoryNotFoundException) { return false; }
        }
        if (hostKey != null || hostParent != null || hostFiles.Any(Present))
            throw new IOException("Unique original fixture host namespace is occupied; no host state was removed or overwritten.");
    }
    private static async Task<object> RunCase(OwnedConfiguration cfg, OwnedCase scenario, CancellationToken token)
    {
        var root = Within(cfg.PreparedRoot, scenario.Id); var package = Within(cfg.PreparedRoot, scenario.PackageRelativePath);
        var image = Within(package, scenario.LauncherFile); var normal = Within(cfg.PreparedRoot, scenario.NormalRelativePath);
        var faultBytes = ReadBounded(image, 16 * 1024 * 1024);
        if (Hash(faultBytes) != scenario.FaultSha256) throw new IOException("Private phase artifact changed.");
        var evidence = Path.Combine(root, "evidence"); Directory.CreateDirectory(evidence);
        AssertHostNamespaceAbsent(cfg);
        var provider = new SandboxieProvider();
        var readiness = provider.InspectCapture();
        if (!readiness.Available) throw new UserInputException("Owned recovery qualification requires the exact supported installed isolated provider: " + readiness.Summary);
        // Only the two parent cases use stock RegistryKeys/delete-recreate behavior.
        // The remaining29 exact-value cases and all product legacy defaults are unchanged.
        var spec = scenario.Variant == "Parents"
            ? SandboxieBoxSpec.PackagedValidation(Path.Combine(root, "box"), ["HKCU\\Software\\" + cfg.AppName + "Parents"])
            : SandboxieBoxSpec.LeakTest(Path.Combine(root, "box"));
        var limits = new PortabilizationLimits(InstallerTimeoutSeconds: 30, ExerciseTimeoutSeconds: 80, TotalTimeoutSeconds: 180,
            MaxCaptureBytes: 256 * 1024 * 1024, MaxFiles: 10000, MaxRegistryKeys: 5000, MaxRegistryValues: 10000);
        using var caseDeadline = CancellationTokenSource.CreateLinkedTokenSource(token);
        var caseToken = caseDeadline.Token;
        var expectedNative = cfg.NativeTools.Select(pin => Path.GetFullPath(pin.Path) + "\0" + pin.Sha256.ToUpperInvariant()).ToHashSet(StringComparer.OrdinalIgnoreCase);
        if (!expectedNative.SetEquals(readiness.Tools.Select(tool => Path.GetFullPath(tool.Path) + "\0" + tool.Sha256.ToUpperInvariant())))
            throw new IOException("Native capture readiness differs from the reviewed complete tool closure.");
        var lease = await provider.OpenCaptureAsync(spec, limits, caseToken).ConfigureAwait(false);
        // Declared overrides belong to the issued file root; initialization is inside the cleanup boundary.
        var temporary = Path.Combine(spec.FileRootPath, "owned-temporary");
        var environment = new Dictionary<string, string> { ["TEMP"] = temporary, ["TMP"] = temporary };
        Task<SandboxRunOutcome>? activeRun = null;
        var events = new List<object>(); Exception? primary = null;
        var key = "HKCU\\Software\\" + cfg.AppName + "\\Shared";
        string hostOriginal = scenario.Variant.StartsWith("Dword", StringComparison.Ordinal) || scenario.Variant == "StringOverDword" ? "7" : "host-original-" + cfg.Owner;
        string hostKind = scenario.Variant.StartsWith("Dword", StringComparison.Ordinal) || scenario.Variant == "StringOverDword" ? "REG_DWORD" : "REG_SZ";
        bool present = !scenario.Variant.EndsWith("Absent", StringComparison.Ordinal);
        async Task<SandboxRunOutcome> Tool(string name, params string[] args)
        {
            if (!cfg.SystemTools.TryGetValue(name, out var pinnedTool)) throw new IOException("Unreviewed fixture system tool refused.");
            VerifyPin(pinnedTool); var executable = pinnedTool.Path;
            var outcome = await provider.RunCapturedAsync(lease, executable, args, environment, TimeSpan.FromSeconds(15), caseToken, SandboxCaptureRunPurpose.Extraction).ConfigureAwait(false);
            if (outcome.TimedOut || !outcome.LifetimeComplete || outcome.ForcedTermination) throw new IOException("Owned boxed setup/query did not complete normally.");
            return outcome;
        }
        async Task Reg(params string[] args)
        { var result = await Tool("reg.exe", args).ConfigureAwait(false); if (result.ExitCode != 0) throw new IOException("Owned boxed registry fixture setup failed."); }
        async Task<SandboxCaptureCheckpoint> Snapshot(string name)
        {
            var state = await provider.CaptureAsync(lease, PortabilizationStage.Validating, caseToken).ConfigureAwait(false);
            if (!state.Quiescent || state.CoverageIssues.Any(issue => issue.Area.StartsWith("Registry", StringComparison.Ordinal) || issue.Area == "Files")) throw new IOException("Owned retained-state checkpoint is incomplete.");
            WriteNew(Path.Combine(evidence, name + ".private.json"), JsonSerializer.Serialize(state, OwnedJson)); return state;
        }
        async Task NormalRun(string name)
        {
            var result = await provider.RunCapturedAsync(lease, image, [], environment, TimeSpan.FromSeconds(20), caseToken, SandboxCaptureRunPurpose.Exercise).ConfigureAwait(false);
            events.Add(new { name, result.ExitCode, result.LifetimeComplete, result.ForcedTermination, result.TimedOut });
            if (result.ExitCode != 0 || result.TimedOut || !result.LifetimeComplete || result.ForcedTermination) throw new IOException("Owned normal PAL recovery did not complete normally.");
        }
        try
        {
            InputRules.SafePath(temporary);
            if (!InputRules.IsWithin(temporary, spec.FileRootPath)) throw new IOException("Fixture temporary path escaped the issued box root.");
            Directory.CreateDirectory(temporary);
            if (scenario.Variant == "Parents")
                return await RunParents(cfg, scenario, provider, lease, image, temporary, environment, Tool, Reg, Snapshot, NormalRun, events, caseToken).ConfigureAwait(false);
            if (scenario.Fault != "MissingKey")
            {
                await Reg("ADD", key, "/v", "Neighbor", "/t", "REG_SZ", "/d", "neighbor-" + cfg.Owner, "/f", "/reg:64").ConfigureAwait(false);
                if (scenario.Fault == "UnsupportedOriginalType") await Reg("ADD", key, "/v", "SharedSetting", "/t", "REG_BINARY", "/d", "01020304", "/f", "/reg:64").ConfigureAwait(false);
                else if (present) await Reg("ADD", key, "/v", "SharedSetting", "/t", hostKind, "/d", hostOriginal, "/f", "/reg:64").ConfigureAwait(false);
            }
            var baseline = await Snapshot("before").ConfigureAwait(false);
            if (scenario.Fault == "UnsupportedOriginalType")
            {
                ReplacePrivateImage(image, normal, scenario.NormalSha256);
                var refused = await provider.RunCapturedAsync(lease, image, [], environment, TimeSpan.FromSeconds(15), caseToken, SandboxCaptureRunPurpose.Exercise).ConfigureAwait(false);
                var after = await Snapshot("unsupported-original-type-refusal").ConfigureAwait(false);
                if (refused.ExitCode == 0 || refused.TimedOut || refused.ForcedTermination || !refused.LifetimeComplete
                    || JsonSerializer.Serialize(KeyValues(after, key), OwnedJson) != JsonSerializer.Serialize(KeyValues(baseline, key), OwnedJson)
                    || after.Files.Any(file => file.LogicalPath != null && file.LogicalPath.EndsWith(scenario.JournalRelativePath.Replace('/', '\\'), StringComparison.OrdinalIgnoreCase)))
                    throw new IOException("Unsupported original registry type was not refused before mutation.");
                return new { scenario.Id, scenario.Fault, status = "UnsupportedOriginalTypeRefusedUnchanged", refused.ExitCode };
            }
            if (scenario.Fault == "MissingKey")
            {
                var absentBefore = await Tool("reg.exe", "QUERY", key, "/reg:64").ConfigureAwait(false);
                if (absentBefore.ExitCode != 1) throw new IOException("Missing-key refusal requires an actually absent boxed key.");
                ReplacePrivateImage(image, normal, scenario.NormalSha256);
                var refused = await provider.RunCapturedAsync(lease, image, [], environment, TimeSpan.FromSeconds(15), caseToken, SandboxCaptureRunPurpose.Exercise).ConfigureAwait(false);
                var after = await Snapshot("missing-key-refusal").ConfigureAwait(false);
                var absentAfter = await Tool("reg.exe", "QUERY", key, "/reg:64").ConfigureAwait(false);
                if (refused.ExitCode == 0 || refused.TimedOut || refused.ForcedTermination || !refused.LifetimeComplete || absentAfter.ExitCode != 1 || KeyValues(after, key).Length != 0) throw new IOException("Missing target key did not refuse before mutation.");
                return new { scenario.Id, scenario.Fault, status = "DeclaredRefusalObserved", refused.ExitCode };
            }
            ReplacePrivateImage(image, normal, scenario.NormalSha256);
            await NormalRun("warmup").ConfigureAwait(false);
            var warm = await Snapshot("warmup").ConfigureAwait(false);
            AssertTarget(warm, key, present, hostKind, hostOriginal, cfg.Owner);
            var currentBefore = Captured(warm, Path.Combine(package, scenario.CurrentRelativePath));
            if (currentBefore == null) throw new IOException("Normal first run did not commit portable value data.");
            AssertPortableFrame(currentBefore, scenario, "first");
            // A new original app value is intentional and pinned by the test protocol, not arbitrary mutation.
            var modePath = Path.Combine(package, Path.GetDirectoryName(cfg.MainExecutable)!, "owned-value-mode.ini");
            File.WriteAllText(modePath, "[OwnedValue]\nRun=" + cfg.FixtureRunId + "\nKind=" + (scenario.Variant.StartsWith("Dword", StringComparison.Ordinal) ? "REG_DWORD" : "REG_SZ") + "\nValue=" + (scenario.Variant.StartsWith("Dword", StringComparison.Ordinal) ? "42" : "portable-two") + "\nParents=false\n", new UTF8Encoding(false));
            ReplacePrivateImage(image, faultBytes, scenario.FaultSha256);
            var run = activeRun = provider.RunCapturedAsync(lease, image, [], environment, TimeSpan.FromSeconds(80), caseToken, SandboxCaptureRunPurpose.Exercise);
            var marker = await WaitForPause(spec.FileRootPath, scenario, run, caseToken).ConfigureAwait(false);
            using var observer = new OwnedProcessProbe(cfg.NativeInstallationDirectory, lease, cfg.Owner);
            var identity = observer.Observe(marker.Pid, image, scenario.FaultSha256);
            bool reuseRefused = false;
            try { observer.TerminateExact(lease, cfg.Owner, identity.Pid, identity.Created + 1, image, scenario.FaultSha256); }
            catch (IOException) { reuseRefused = observer.TerminationCalls == 0; }
            if (!reuseRefused) throw new IOException("Wrong creation identity was not refused before process action.");
            observer.TerminateExact(lease, cfg.Owner, identity.Pid, identity.Created, image, scenario.FaultSha256);
            var interrupted = await run.WaitAsync(TimeSpan.FromSeconds(15), caseToken).ConfigureAwait(false);
            if (observer.TerminationCalls != 1 || interrupted.TimedOut || !interrupted.LifetimeComplete || interrupted.ExitCode == 0) throw new IOException("Declared exact PAL interruption was not observed.");
            var paused = await Snapshot("interrupted").ConfigureAwait(false);
            var journalFile = Captured(paused, Path.Combine(package, scenario.JournalRelativePath)) ?? throw new IOException("Durable interrupted journal is missing.");
            var originalJournal = ReadCaptured(journalFile, 32768);
            var frame = ParseFrame(originalJournal); var phase = DurablePhases.Contains(scenario.Fault) ? scenario.Fault : "Prepared";
            if (frame["Phase"] != phase || frame["Rule"] != scenario.RuleId || !frame["Digest"].Equals(FrameDigest(frame, false), StringComparison.OrdinalIgnoreCase))
                throw new IOException("Interrupted durable phase, rule or digest differs from the requested boundary.");
            // Observe the actual boxed value at the pause; a fixture that blindly writes later cannot establish application.
            bool dwordRule = scenario.Variant.StartsWith("Dword", StringComparison.Ordinal);
            bool originalPhase = phase is "Prepared" or "Restored";
            string portableKind = dwordRule ? "REG_DWORD" : "REG_SZ";
            string portableValue = phase == "Applied" ? (dwordRule ? "23" : "portable-one") : (dwordRule ? "42" : "portable-two");
            AssertTarget(paused, key, originalPhase ? present : true, originalPhase ? hostKind : portableKind,
                originalPhase ? hostOriginal : portableValue, cfg.Owner);
            var phaseCurrent = Captured(paused, Path.Combine(package, scenario.CurrentRelativePath))
                ?? throw new IOException("The paused durable phase lost its portable current frame.");
            AssertPortableFrame(phaseCurrent, scenario, phase is "Prepared" or "Applied" ? "first" : "second");
            events.Add(new { observedDurablePhase = phase, originalTargetRestored = originalPhase,
                actualTargetKind = originalPhase ? hostKind : portableKind, portableGeneration = phase is "Prepared" or "Applied" ? "first" : "second", neighborUnchanged = true });
            WriteNew(Path.Combine(evidence, "interrupted-journal.private.json"), JsonSerializer.Serialize(new { journalFile.Sha256, journalFile.Bytes, contentBase64 = Convert.ToBase64String(originalJournal) }, OwnedJson));
            events.Add(new { marker.Phase, identity.Pid, identity.Created, exactImageSha256 = scenario.FaultSha256, allRoots = lease.Roots, wrongCreationRefused = reuseRefused });
            ReplacePrivateImage(image, normal, scenario.NormalSha256);
            if (Refusals.Contains(scenario.Fault))
            {
                await RunRefusal(scenario, cfg, provider, lease, key, frame, journalFile, originalJournal, paused, image, environment, Reg, Snapshot, events, caseToken).ConfigureAwait(false);
                return new { scenario.Id, scenario.Fault, status = "DeclaredRefusalAndRetainedRecoveryObserved", events };
            }
            await NormalRun("recover").ConfigureAwait(false);
            var recovered = await Snapshot("recovered").ConfigureAwait(false);
            AssertTarget(recovered, key, present, hostKind, hostOriginal, cfg.Owner);
            var current = Captured(recovered, Path.Combine(package, scenario.CurrentRelativePath)) ?? throw new IOException("Recovered portable current data missing.");
            AssertPortableFrame(current, scenario, "second");
            RetainKnownFrames(recovered, package, scenario, evidence);
            return new { scenario.Id, scenario.Variant, scenario.Fault, status = "ExactPhaseRecoveryObserved", events };
        }
        catch (Exception error)
        {
            primary = error;
            if (activeRun is { IsCompleted: false })
            {
                caseDeadline.Cancel();
                try { await activeRun.WaitAsync(TimeSpan.FromSeconds(30)).ConfigureAwait(false); }
                catch (Exception stopped) { error.Data["OwnedQualification.ActiveRunStop"] = stopped.ToString(); }
            }
            throw;
        }
        finally
        {
            using var cleanupDeadline = new CancellationTokenSource(TimeSpan.FromSeconds(30));
            try
            {
                var cleanup = await provider.CloseCaptureAsync(lease, cleanupDeadline.Token).ConfigureAwait(false);
                WriteNew(Path.Combine(evidence, "cleanup.json"), JsonSerializer.Serialize(cleanup, OwnedJson));
                AssertHostNamespaceAbsent(cfg);
                if (cleanup.Status != "Removed")
                {
                    if (primary != null) primary.Data["OwnedQualification.Cleanup"] = cleanup;
                    else throw new IOException("Owned box cleanup is incomplete; reported roots and evidence retained.");
                }
            }
            catch (Exception cleanupError) when (primary != null)
            { primary.Data["OwnedQualification.CleanupError"] = cleanupError.ToString(); }
        }
    }
}
