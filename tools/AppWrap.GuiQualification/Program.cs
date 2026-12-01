using System.Reflection;
using System.Runtime.Loader;
using System.Text.Json;
using System.Windows;
using System.Windows.Threading;

namespace AppWrap.GuiQualification;
internal static class Program
{
    [STAThread]
    public static int Main(string[] args)
    {
        try { var options = Options.Parse(args); return options.Child ? Child(options) : options.SupervisorChild ? Supervisor(options) : WatchSupervisor(options, args); }
        catch (Exception error) { Console.Error.WriteLine(error); return 125; }
    }
    private static int WatchSupervisor(Options options, string[] originalArguments)
    {
        // Copy only the small verified harness before supervising ALL candidate capture/case work.
        // The supported clean caller timeout also bounds this <=16MiB preparation phase.
        var clock = System.Diagnostics.Stopwatch.StartNew(); string run = Trust.PathCheck(options["--run"]); Trust.NewDirectory(run);
        foreach (string owned in new[] { "bootstrap-temp", "bootstrap-profile", "bootstrap-profile/AppData/Roaming", "bootstrap-profile/AppData/Local" }) Directory.CreateDirectory(Path.Combine(run, owned));
        string source = Trust.PathCheck(options["--harness"]); if (Trust.Inside(run, source) || Trust.Inside(source, run)) throw new IOException("Harness/run overlap.");
        var manifest = Trust.ReadManifest(options["--harness-manifest"], options["--harness-manifest-sha256"]);
        if (manifest.Files.Sum(file => file.Bytes) > 16 * 1024 * 1024 || manifest.Files.Length > 100) throw new IOException("Supervisor harness closure exceeds16MiB/100files.");
        string host = Path.Combine(run, "supervisor-host"), output = Path.Combine(run, "supervisor-output"); Directory.CreateDirectory(host); Directory.CreateDirectory(output);
        var locks = Trust.Verify(source, manifest, true, host); locks.AddRange(Trust.Verify(host, manifest, false));
        try
        {
            object outcome = OwnedChild.Run(Path.Combine(host, "AppWrap.GuiQualification.exe"), [.. originalArguments, "--supervisor-child"], output, Math.Clamp((int)(120 - clock.Elapsed.TotalSeconds), 1, 120), 32);
            var report = JsonSerializer.SerializeToElement(outcome, Json.Options); int code = report.GetProperty("exitCode").GetInt32();
            bool summaryPresent = File.Exists(Path.Combine(run, "summary.json"));
            if (summaryPresent) { var summary = Json.Read<JsonElement>(Path.Combine(run, "summary.json")); summaryPresent = summary.GetProperty("status").GetString() == "DeclaredAssertionsPassed" && summary.GetProperty("candidateManifestSha256").GetString() == options["--manifest-sha256"] && summary.GetProperty("casesSha256").GetString() == options["--cases-sha256"]; }
            Json.Write(Path.Combine(run, "watch-result.json"), new { outcome, summaryPresent, sourceRevision = options["--source-revision"], ownedRun = run, wholeSupervisedPhaseSeconds = 120, outerPreparationBudget = "16MiB/100files; clean caller timeout150s required", passed = code == 0 && summaryPresent });
            return code == 0 && summaryPresent ? 0 : 3;
        }
        finally { foreach (var item in locks.AsEnumerable().Reverse()) item.Dispose(); }
    }
    private static int Supervisor(Options options)
    {
        if (Environment.GetEnvironmentVariable("APPWRAP_QUALIFICATION_LEASE") != options["--lease"]) throw new IOException("Supervisor worker requires its owned parent lease.");
        string run = Trust.PathCheck(options["--run"]);
        if (!AppContext.BaseDirectory.TrimEnd('\\').Equals(Path.Combine(run, "supervisor-host"), StringComparison.OrdinalIgnoreCase)) throw new IOException("Supervisor escaped copied host.");
        var wholeRun = System.Diagnostics.Stopwatch.StartNew(); var locks = new List<IDisposable>(); var results = new List<object>();
        try
        {
            string candidate = Trust.PathCheck(options["--candidate"]), fixtures = Trust.PathCheck(options["--fixtures"]), harness = Trust.PathCheck(options["--harness"]);
            foreach (string input in new[] { candidate, fixtures, harness }) if (Trust.Inside(run, input) || Trust.Inside(input, run)) throw new IOException("New run and input roots must not overlap.");
            var candidateManifest = Trust.ReadManifest(options["--manifest"], options["--manifest-sha256"]);
            var fixtureManifest = Trust.ReadManifest(options["--fixture-manifest"], options["--fixture-manifest-sha256"]);
            var harnessManifest = Trust.ReadManifest(options["--harness-manifest"], options["--harness-manifest-sha256"]);
            if (!candidateManifest.Files.Any(f => f.Path.Equals("AppWrap.dll", StringComparison.OrdinalIgnoreCase)) || !harnessManifest.Files.Any(f => f.Path.Equals("AppWrap.GuiQualification.exe", StringComparison.OrdinalIgnoreCase))) throw new IOException("Required exact managed target/apphost is absent.");
            var caseBytes = Trust.ReadExpected(options["--cases"], options["--cases-sha256"]); var cases = JsonSerializer.Deserialize<CaseSet>(caseBytes, Json.Options) ?? throw new IOException("Missing case set.");
            CaseDriver.Validate(cases);
            string candidateCapture = Path.Combine(run, "candidate"); Directory.CreateDirectory(candidateCapture);
            locks.AddRange(Trust.Verify(candidate, candidateManifest, true, candidateCapture)); locks.AddRange(Trust.Verify(candidateCapture, candidateManifest, false));
            string candidateManifestCopy = Path.Combine(run, "candidate-manifest.json"); Trust.WriteNewBytes(candidateManifestCopy, Trust.ReadExpected(options["--manifest"], options["--manifest-sha256"]));
            string caseCopy = Path.Combine(run, "cases.json"); Trust.WriteNewBytes(caseCopy, caseBytes);
            foreach (var spec in cases.Cases)
            {
                if (wholeRun.Elapsed.TotalSeconds >= 120) { results.Add(new { spec.Id, spec.Required, outcome = new { exitCode = 124, status = "NotRunWholeRunBudget" } }); continue; }
                string root = Path.Combine(run, spec.Id); Directory.CreateDirectory(root);
                string host = Path.Combine(root, "host"), fixtureCopy = Path.Combine(root, "fixtures"), output = Path.Combine(root, "output"); Directory.CreateDirectory(host); Directory.CreateDirectory(fixtureCopy); Directory.CreateDirectory(output);
                var caseLocks = new List<IDisposable>();
                try
                {
                    caseLocks.AddRange(Trust.Verify(harness, harnessManifest, true, host)); caseLocks.AddRange(Trust.Verify(host, harnessManifest, false));
                    caseLocks.AddRange(Trust.Verify(fixtures, fixtureManifest, true, fixtureCopy)); caseLocks.AddRange(Trust.Verify(fixtureCopy, fixtureManifest, false));
                    string fixtureManifestCopy = Path.Combine(root, "fixture-manifest.json"); Trust.WriteNewBytes(fixtureManifestCopy, Trust.ReadExpected(options["--fixture-manifest"], options["--fixture-manifest-sha256"]));
                    var request = new ChildRequest(candidateCapture, candidateManifestCopy, options["--manifest-sha256"], fixtureCopy, fixtureManifestCopy, options["--fixture-manifest-sha256"], caseCopy, options["--cases-sha256"], spec.Id, output, options["--source-revision"]);
                    string requestFile = Path.Combine(root, "request.json"); Json.Write(requestFile, request); string requestHash = Trust.Hash(Trust.ReadBytes(requestFile, 1024 * 1024));
                    var outcome = OwnedChild.Run(Path.Combine(host, "AppWrap.GuiQualification.exe"), ["--case-child", "--trusted-owned", "--request", requestFile, "--request-sha256", requestHash], output, Math.Clamp((int)(120 - wholeRun.Elapsed.TotalSeconds), 1, 45));
                    var rawOutcome = JsonSerializer.SerializeToElement(outcome, Json.Options);
                    bool startupPresent = File.Exists(Path.Combine(output, "startup-abort-proof.json")) && File.Exists(Path.Combine(output, "startup-constructor-capture.json")) && File.Exists(Path.Combine(output, "startup-checkpoint.json")) && File.Exists(Path.Combine(output, "resource-preflight.json")) && File.Exists(Path.Combine(output, "actual-product-resources.json"));
                    bool caseResultPresent = File.Exists(Path.Combine(output, "case-result.json")), cleanupPresent = File.Exists(Path.Combine(output, "owned-tasks-cleanup.json")), teardownPresent = File.Exists(Path.Combine(output, "teardown-attempt.json"));
                    bool evidenceValid = false;
                    if (startupPresent && caseResultPresent && cleanupPresent && teardownPresent)
                    {
                        var startupResult = Json.Read<JsonElement>(Path.Combine(output, "startup-checkpoint.json"));
                        var childResult = Json.Read<JsonElement>(Path.Combine(output, "case-result.json")); var cleanup = Json.Read<JsonElement>(Path.Combine(output, "owned-tasks-cleanup.json"));
                        evidenceValid = StartupSuppression.ValidateProof(startupResult, candidateCapture, output) && JsonSerializer.Serialize(startupResult.GetProperty("proof")) == JsonSerializer.Serialize(Json.Read<JsonElement>(Path.Combine(output, "startup-abort-proof.json"))) && Json.Read<JsonElement>(Path.Combine(output,"resource-preflight.json")).GetProperty("status").GetString() == "ExplicitProductComponentsPresent" && Json.Read<JsonElement>(Path.Combine(output,"actual-product-resources.json")).GetProperty("status").GetString() == "InheritedProductInitializeComponentResourcesPresent" && childResult.GetProperty("startup").GetProperty("status").GetString() == "Aborted" && childResult.GetProperty("startup").GetProperty("runtimeType").GetString() == "AppWrap.Gui.App" && childResult.GetProperty("startup").GetProperty("windowCount").GetInt32() == 1 && childResult.GetProperty("startup").GetProperty("nativePresentationSourceCount").GetInt32() == 0 && childResult.GetProperty("status").GetString() == "DeclaredAssertionsPassed" && childResult.GetProperty("id").GetString() == spec.Id && childResult.GetProperty("captures").GetInt32() == spec.Actions.Count(a => a.Kind == "capture") && cleanup.GetProperty("status").GetString() == "OwnedPreviewActivityTasksQuiescent";
                        foreach (var capture in spec.Actions.Where(a => a.Kind == "capture")) evidenceValid &= File.Exists(Path.Combine(output, capture.Id + ".png")) && File.Exists(Path.Combine(output, capture.Id + ".tree.json"));
                    }
                    if (rawOutcome.GetProperty("exitCode").GetInt32() == 0 && !evidenceValid) outcome = new { exitCode = 3, status = "IncompleteMissingOrInvalidChildEvidence", original = rawOutcome };
                    results.Add(new { spec.Id, spec.Required, outcome }); Json.Write(Path.Combine(root, "supervisor-result.json"), results[^1]);
                }
                finally { foreach (var item in caseLocks.AsEnumerable().Reverse()) item.Dispose(); }
            }
            bool passed = results.All(result => JsonSerializer.SerializeToElement(result, Json.Options).GetProperty("outcome").GetProperty("exitCode").GetInt32() == 0);
            Json.Write(Path.Combine(run, "summary.json"), new { status = passed ? "DeclaredAssertionsPassed" : "FailedOrIncomplete", cases = results, runtime = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription,
                sourceRevision = options["--source-revision"], candidateManifestSha256 = options["--manifest-sha256"], harnessManifestSha256 = options["--harness-manifest-sha256"], fixtureManifestSha256 = options["--fixture-manifest-sha256"], casesSha256 = options["--cases-sha256"],
                retained = run, limitations = CaseDriver.Limitations, manualImageAndClippingReviewRequired = true, automaticCleanup = "NotAttempted; positively owned evidence retained" });
            return passed ? 0 : 3;
        }
        catch (Exception error) { Json.Write(Path.Combine(run, "supervisor-failure.json"), new { status = "Incomplete", error = error.ToString(), retained = run, results }); throw; }
        finally { foreach (var item in locks.AsEnumerable().Reverse()) item.Dispose(); }
    }
    private static int Child(Options options)
    {
        if (Environment.GetEnvironmentVariable("APPWRAP_QUALIFICATION_LEASE") != options["--lease"] || options["--lease"].Length != 32) throw new IOException("Child must be created by the owned supervisor.");
        var request = JsonSerializer.Deserialize<ChildRequest>(Trust.ReadExpected(options["--request"], options["--request-sha256"]), Json.Options) ?? throw new IOException("Missing child request.");
        string requestRoot = Path.GetDirectoryName(Trust.PathCheck(options["--request"]))!, host = Trust.PathCheck(AppContext.BaseDirectory.TrimEnd('\\'));
        string runRoot = Path.GetDirectoryName(requestRoot)!;
        if (!host.Equals(Path.Combine(requestRoot, "host"), StringComparison.OrdinalIgnoreCase) || !request.Output.Equals(Path.Combine(requestRoot, "output"), StringComparison.OrdinalIgnoreCase)
            || !request.Fixtures.Equals(Path.Combine(requestRoot, "fixtures"), StringComparison.OrdinalIgnoreCase) || !request.FixtureManifest.Equals(Path.Combine(requestRoot, "fixture-manifest.json"), StringComparison.OrdinalIgnoreCase)
            || !request.Candidate.Equals(Path.Combine(runRoot, "candidate"), StringComparison.OrdinalIgnoreCase) || !request.Manifest.Equals(Path.Combine(runRoot, "candidate-manifest.json"), StringComparison.OrdinalIgnoreCase)
            || !request.CaseFile.Equals(Path.Combine(runRoot, "cases.json"), StringComparison.OrdinalIgnoreCase)) throw new IOException("Child request escaped the exact owned layout.");
        var locks = Trust.Verify(request.Candidate, Trust.ReadManifest(request.Manifest, request.ManifestSha256), false);
        locks.AddRange(Trust.Verify(request.Fixtures, Trust.ReadManifest(request.FixtureManifest, request.FixtureManifestSha256), false));
        try
        {
            var set = JsonSerializer.Deserialize<CaseSet>(Trust.ReadExpected(request.CaseFile, request.CaseFileSha256), Json.Options) ?? throw new IOException("Missing case set."); CaseDriver.Validate(set);
            var spec = set.Cases.Single(c => c.Id == request.CaseId);
            using var resolver = new TargetResolver(request.Candidate, Trust.ReadManifest(request.Manifest, request.ManifestSha256));
            Assembly target = AssemblyLoadContext.Default.LoadFromAssemblyPath(Path.Combine(request.Candidate, "AppWrap.dll"));
            int exit = 3; var dispatcher = Dispatcher.CurrentDispatcher;
            StartupSuppression suppressed;
            try { suppressed = StartupSuppression.Create(target, request.Output); }
            catch (Exception error) { Json.Write(Path.Combine(request.Output, "child-failure.json"), new { status = "Incomplete", error = error.ToString(), dispatcherNeverPumped = true, shutdownNotRequested = true }); return 3; }
            // No queued harness work existed during exact synchronous constructor capture/abort.
            dispatcher.BeginInvoke(new Action(async () =>
            {
                Application app = suppressed.Application;
                try
                {
                    // Exact App was constructed and startup operation aborted before any queued harness work.
                    suppressed.DrainStartup(request.Output); // sentinel proves canceled startup stays Aborted with no Window
                    var window = (Window)(Activator.CreateInstance(target.GetType("AppWrap.Gui.MainWindow", true)!) ?? throw new IOException("Window construction failed.")); app.MainWindow = window;
                    suppressed.RequireWindow(window);
                    if (window.Icon == null) throw new IOException("Actual product Window icon did not resolve from its component BAML base.");
                    exit = await CaseDriver.Run(window, spec, request, suppressed);
                }
                catch (Exception error) { Json.Write(Path.Combine(request.Output, "child-failure.json"), new { status = "Incomplete", error = error.ToString(), normalProductCloseProof = false }); exit = 3; }
                finally
                {
                    // Approved development teardown: never invoke product Closing/dirty modal paths.
                    // Preview/activity tasks were bounded-drained in CaseDriver; parent supervises process exit.
                    Json.Write(Path.Combine(request.Output, "teardown-attempt.json"), new { normalProductCloseProof = false, applicationShutdownAttempted = false, dispatcherOnlyShutdown = true, reason = "Avoid product dirty close/modal paths; no normal closing/cleanup proof", separateWindowPopups = "NotExamined", retained = requestRoot });
                    dispatcher.BeginInvokeShutdown(DispatcherPriority.Send);
                }
            }));
            Dispatcher.Run(); return exit;
        }
        finally { foreach (var item in locks.AsEnumerable().Reverse()) item.Dispose(); }
    }
}
internal sealed class TargetResolver : IDisposable
{
    private readonly Dictionary<string, string> managed = new(StringComparer.OrdinalIgnoreCase);
    public TargetResolver(string root, ClosureManifest manifest)
    {
        foreach (var file in manifest.Files.Where(f => f.Path.EndsWith(".dll", StringComparison.OrdinalIgnoreCase)))
        {
            string path = Trust.Within(root, file.Path);
            try { var identity = AssemblyName.GetAssemblyName(path); if (identity.Name is null || !managed.TryAdd(identity.FullName, path)) throw new IOException("Duplicate managed identity in closure."); }
            catch (BadImageFormatException) { } // native dependencies remain pinned, but are not loaded by this render-only harness
        }
        AssemblyLoadContext.Default.Resolving += Resolve;
        AssemblyLoadContext.Default.ResolvingUnmanagedDll += RefuseNative;
    }
    private Assembly Resolve(AssemblyLoadContext context, AssemblyName identity) => managed.TryGetValue(identity.FullName, out var path) ? context.LoadFromAssemblyPath(path) : throw new IOException("Undeclared application assembly resolution: " + identity.FullName);
    private static nint RefuseNative(Assembly assembly, string name) => throw new IOException("Application native plugin loading is unsupported in controlled rendering: " + name);
    public void Dispose() { AssemblyLoadContext.Default.Resolving -= Resolve; AssemblyLoadContext.Default.ResolvingUnmanagedDll -= RefuseNative; }
}
