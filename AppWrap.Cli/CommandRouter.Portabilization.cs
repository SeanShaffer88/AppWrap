using System.Collections.Immutable;
using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;
using AppWrap.Build.Audit;
using AppWrap.Core;
using AppWrap.Core.Audit;

namespace AppWrap.Cli;

public static partial class CommandRouter
{
    private static async Task<CliResult> PortabilizeAsync(CliInvocation invocation, CliEnvironment environment, CancellationToken token)
    {
        if (!invocation.DryRun && !invocation.Has("execute-isolated"))
            throw new CliUsageException("Use --dry-run for read-only inspection, or --execute-isolated to authorize this bounded isolated workflow.", "portabilize");
        var destination = invocation.Value("output") ?? throw new CliUsageException("Portabilization requires --output with a new folder.", "portabilize");
        var target = invocation.Value("target") switch
        {
            null or "paf" => OutputMode.PafPackage, "portable" => OutputMode.PortableApps,
            _ => throw new CliUsageException("--target must be paf or portable.", "portabilize")
        };
        var limits = new PortabilizationLimits(
            InstallerTimeoutSeconds: PortabilizationInteger(invocation, "install-timeout", 300),
            ExerciseTimeoutSeconds: PortabilizationInteger(invocation, "exercise-timeout", 30),
            TotalTimeoutSeconds: PortabilizationInteger(invocation, "total-timeout", 1200),
            MaxSourceBytes: checked((long)PortabilizationInteger(invocation, "max-source-mb", 4096) * 1024 * 1024),
            MaxCaptureBytes: checked((long)PortabilizationInteger(invocation, "max-capture-mb", 8192) * 1024 * 1024),
            MaxFiles: PortabilizationInteger(invocation, "max-files", 50000), MaxRegistryKeys: PortabilizationInteger(invocation, "max-registry-keys", 10000),
            MaxRegistryValues: PortabilizationInteger(invocation, "max-registry-values", 100000), MaxDepth: PortabilizationInteger(invocation, "max-depth", 32));
        ImmutableArray<string> arguments = [];
        if (invocation.Value("installer-arguments") is { } raw)
        {
            if (raw.Length > 32768) throw new CliUsageException("Installer arguments exceed 32 KiB.", "portabilize");
            try
            {
                var values = JsonSerializer.Deserialize<string[]>(raw) ?? throw new JsonException("Expected an array.");
                if (values.Length > 64 || values.Any(value => value == null || value.Length > 4096 || value.Any(char.IsControl)))
                    throw new JsonException("Use up to 64 printable argument strings, each at most 4096 characters.");
                arguments = values.ToImmutableArray();
            }
            catch (JsonException) { throw new CliUsageException("--installer-arguments must be a bounded JSON string array, never a shell command.", "portabilize"); }
        }
        var request = new PortabilizationRequest(invocation.Positionals[0], destination, target,
            invocation.Value("launch"), invocation.Value("recipe"), limits, invocation.Has("keep-scratch"),
            AppName: invocation.Value("name"), AppVersion: invocation.Value("app-version"), Publisher: invocation.Value("publisher"), SourceSha256: invocation.Value("source-sha256"))
        { InstallerArguments = arguments };
        var service = environment.PortabilizationServiceFactory?.Invoke() ?? new PortabilizationService(environment.BaseDirectory, environment.StateDirectory);
        var plan = await service.PlanAsync(request, token).ConfigureAwait(false);
        var result = new CliResult { Command = "portabilize" };
        result.Data = new JsonObject { ["dryRun"] = invocation.DryRun, ["plan"] = JsonSerializer.SerializeToNode(plan) };
        foreach (var decision in plan.Decisions)
            result.Diagnostics.Add(new(decision.Blocking ? "error" : "warning", decision.Code, null, null, null, decision.Message, null));
        if (invocation.DryRun || !plan.CanExecute)
        {
            result.ExitCode = plan.CanExecute ? 0 : 3;
            result.Lines.Add(plan.CanExecute ? "Read-only isolated workflow plan ready; nothing was executed or written." : "The plan requires input or a compatible isolation prerequisite; nothing was executed.");
            AddDiagnosticLines(result); return result;
        }
        var progress = environment.Verbose == null ? null : new SynchronousProgress<PortabilizationProgress>(p => environment.Verbose(p.Stage + ": " + p.Message));
        var completed = await service.ExecuteAsync(plan, progress, token).ConfigureAwait(false);
        result.Data["result"] = JsonSerializer.SerializeToNode(completed);
        result.ExitCode = completed.Stage switch { PortabilizationStage.Completed => 0, PortabilizationStage.NeedsInput => 3, _ => 4 };
        foreach (var decision in completed.Decisions)
            result.Diagnostics.Add(new(decision.Blocking ? "error" : "warning", decision.Code, null, null, null, decision.Message, null));
        result.Lines.Add("Workflow: " + completed.Stage + ". Portability validation: " + completed.Validation + ". Cleanup: " + completed.Cleanup.Status + ".");
        if (completed.ProjectPath != null) result.Lines.Add("Project: " + completed.ProjectPath);
        if (completed.Error != null) result.Error = completed.Error;
        AddDiagnosticLines(result); return result;
    }

    private static int PortabilizationInteger(CliInvocation invocation, string key, int fallback)
    {
        if (invocation.Value(key) is not { } raw) return fallback;
        if (!int.TryParse(raw, NumberStyles.None, CultureInfo.InvariantCulture, out var value) || value <= 0)
            throw new CliUsageException("--" + key + " requires a positive whole number within the service's limits.", "portabilize");
        return value;
    }
}
