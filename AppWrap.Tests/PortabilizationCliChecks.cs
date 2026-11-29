using System.Collections.Immutable;
using System.Text.Json;
using AppWrap.Cli;
using AppWrap.Core;
using AppWrap.Core.Audit;

internal static class PortabilizationCliChecks
{
    public static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "portabilization-cli-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var input = Path.Combine(root, "inert-source.exe"); File.WriteAllText(input, "Owned route fixture; never executed");
        var destination = Path.Combine(root, "new-portable"); var state = Path.Combine(root, "state");
        var service = new FakeService(); var factories = 0; var verbose = new List<string>();
        var environment = new CliEnvironment(root, state, "test", verbose.Add) { PortabilizationServiceFactory = () => { factories++; return service; } };
        async Task<CliResult> Run(params string[] arguments) => await CommandRouter.ExecuteAsync(CliArguments.Parse(arguments), environment, CancellationToken.None);
        var args = new[] { "portabilize", input, "--output", destination };
        var before = Inventory(root);
        var preview = await Run([.. args, "--dry-run", "--execute-isolated", "--json"]);
        check("portabilize dry-run calls only shared Plan even when consent is present", preview.ExitCode == 0 && service.Plans == 1 && service.Executions == 0 && factories == 1 && Inventory(root) == before
            && !Directory.Exists(destination) && !Directory.Exists(state) && preview.Data!["dryRun"]!.GetValue<bool>());
        check("portabilize defaults to a portable app folder and offline request", service.LastRequest!.Target == OutputMode.PafPackage && service.LastRequest.Offline);
        service = new FakeService(); factories = 0;
        var refused = await Run(args);
        check("portabilize requires initial execution consent before service creation", refused.ExitCode == 2 && factories == 0 && service.Plans == 0 && Inventory(root) == before);
        service = new FakeService { Available = false };
        var unavailable = await Run([.. args, "--execute-isolated", "--json"]);
        check("portabilize refuses unavailable isolation without host fallback or execution", unavailable.ExitCode == 3 && service.Plans == 1 && service.Executions == 0 && unavailable.Diagnostics.Any(d => d.Code == "SandboxUnavailable") && Inventory(root) == before);
        service = new FakeService { BlockingDecision = new("InstallerArgumentsRequired", "Supply one documented recipe.") };
        var needsRecipe = await Run([.. args, "--dry-run"]);
        check("portabilize preview reports unresolved execution discovery instead of guessing switches", needsRecipe.ExitCode == 3 && service.Executions == 0 && needsRecipe.Diagnostics.Any(d => d.Code == "InstallerArgumentsRequired") && Inventory(root) == before);
        service = new FakeService();
        var completed = await Run([.. args, "--execute-isolated", "--target", "portable", "--launch", "App/Main.exe", "--installer-arguments", "[\"/S\",\"literal value\"]", "--install-timeout", "60", "--exercise-timeout", "10", "--total-timeout", "300", "--max-capture-mb", "64", "--max-source-mb", "1", "--max-files", "17", "--max-registry-keys", "4", "--max-registry-values", "8", "--max-depth", "6", "--source-sha256", new string('A', 64), "--recipe", "explicit-recipe.json", "--name", "Explicit App", "--app-version", "4.0", "--publisher", "Explicit Publisher", "--keep-scratch", "--json"]);
        check("portabilize execution uses the same original plan and one shared coordinator", completed.ExitCode == 0 && service.Plans == 1 && service.Executions == 1 && service.SamePlan);
        check("portabilize advanced overrides map to the typed bounded request without shell parsing", service.LastRequest is { Target: OutputMode.PortableApps, LaunchExecutable: "App/Main.exe", AppName: "Explicit App", AppVersion: "4.0", Publisher: "Explicit Publisher", KeepScratch: true, RecipePath: "explicit-recipe.json" }
            && service.LastRequest.InstallerArguments.SequenceEqual(new[] { "/S", "literal value" }) && service.LastRequest.Limits is { InstallerTimeoutSeconds: 60, ExerciseTimeoutSeconds: 10, TotalTimeoutSeconds: 300, MaxCaptureBytes: 64 * 1024 * 1024, MaxSourceBytes: 1024 * 1024, MaxFiles: 17, MaxRegistryKeys: 4, MaxRegistryValues: 8, MaxDepth: 6 } && service.LastRequest.SourceSha256 == new string('A', 64));
        check("portabilize terminal payload keeps validation coverage and cleanup separate", completed.Data!["result"]!["Validation"]!.GetValue<int>() == (int)PortabilizationValidationStatus.ObservedWithLimits
            && completed.Data["result"]!["Cleanup"]!["Status"]!.GetValue<string>() == "Removed" && verbose.Count > 0 && Inventory(root) == before);
        foreach (var terminal in new[] { PortabilizationStage.NeedsInput, PortabilizationStage.Incomplete, PortabilizationStage.Failed, PortabilizationStage.Cancelled })
        {
            service = new FakeService { Terminal = terminal };
            var result = await Run([.. args, "--execute-isolated", "--json"]);
            check("portabilize returns honest terminal exit and retained recovery for " + terminal, result.ExitCode == (terminal == PortabilizationStage.NeedsInput ? 3 : 4)
                && result.Data!["result"]!["Cleanup"]!["Status"]!.GetValue<string>() == "Retained" && Inventory(root) == before);
        }
        foreach (var invalid in new[] { new[] { "--target", "host" }, new[] { "--install-timeout", "-1" }, new[] { "--installer-arguments", "cmd.exe /c run" }, new[] { "--installer-arguments", "[null]" } })
        {
            service = new FakeService(); factories = 0;
            var result = await Run([.. args, "--execute-isolated", .. invalid]);
            check("portabilize invalid override refuses before shared service creation", result.ExitCode == 2 && factories == 0 && service.Plans == 0 && Inventory(root) == before);
        }
        var help = await Run("portabilize", "--help", "--json");
        check("portabilize structured help and closed dry-run catalog agree", CliArguments.SupportsDryRun("portabilize") && help.Data!["commands"]!.AsArray().Single()!["supportsDryRun"]!.GetValue<bool>()
            && help.Data["commands"]!.AsArray().Single()!["options"]!.AsArray().Any(o => o!["name"]!.GetValue<string>() == "--execute-isolated"));
    }

    private static string Inventory(string root) => string.Join("\n", Directory.EnumerateFileSystemEntries(root, "*", SearchOption.AllDirectories).Order(StringComparer.Ordinal).Select(path => Path.GetRelativePath(root, path) + (File.Exists(path) ? ":" + Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(File.ReadAllBytes(path))) : ":directory")));

    private sealed class FakeService : IPortabilizationService
    {
        public int Plans, Executions;
        public bool Available = true, SamePlan;
        public PortabilizationDecision? BlockingDecision;
        public PortabilizationStage Terminal = PortabilizationStage.Completed;
        public PortabilizationRequest? LastRequest;
        private PortabilizationPlan? original;
        public Task<PortabilizationPlan> PlanAsync(PortabilizationRequest request, CancellationToken cancellationToken = default)
        {
            cancellationToken.ThrowIfCancellationRequested(); Plans++; LastRequest = request;
            original = new(Guid.NewGuid(), request, new string('A', 64), PortabilizationInputFamily.InnoSetup, Available, "Owned fake coordinator; no isolation operation executed", new("Observed App", "1.0"))
            { Decisions = !Available ? [new("SandboxUnavailable", "Existing isolation is unavailable.")] : BlockingDecision != null ? [BlockingDecision] : [], Actions = [new(PortabilizationStage.Installing, "Planned isolated install; not executed by preview")] };
            return Task.FromResult(original!);
        }
        public Task<PortabilizationResult> ExecuteAsync(PortabilizationPlan plan, IProgress<PortabilizationProgress>? progress = null, CancellationToken cancellationToken = default)
        {
            Executions++; SamePlan = ReferenceEquals(plan, original); progress?.Report(new(PortabilizationStage.CapturingRuntime, "Owned route exercise", 50));
            return Task.FromResult(new PortabilizationResult(Terminal)
            {
                Validation = Terminal == PortabilizationStage.Completed ? PortabilizationValidationStatus.ObservedWithLimits : PortabilizationValidationStatus.Incomplete,
                Coverage = [new(PortabilizationStage.Exercising, "Declared fixture route", PortabilizationCoverageState.Observed, "No real application or box was executed by this fake")],
                Cleanup = Terminal == PortabilizationStage.Completed ? new("Removed", [], []) : new("Retained", ["owned-recovery-fixture"], []),
                Decisions = Terminal == PortabilizationStage.NeedsInput ? [new("LaunchChoiceRequired", "Choose one genuine launch candidate.")] : []
            });
        }
    }
}
