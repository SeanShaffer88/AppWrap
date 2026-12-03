using System.Collections.Immutable;
using System.Security.Cryptography;
using System.Text;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Projects;

namespace AppWrap.Build.Audit;

public sealed record GeneratedPortabilityRuntime(string Identity, IReadOnlyList<string> ValueDataPaths,
    IReadOnlyList<GuardedParentTarget> GuardedParents)
{
    public IReadOnlyList<GeneratedValueStorage> ValueStorage { get; init; } = [];
}

/// <summary>Composes only closed producer fragments; imported source retains its independent exact review.</summary>
public static class PortabilizationRuntimeRecipe
{
    public static GeneratedPortabilityRuntime Install(ProjectSession session, IsolatedProfileSynthesis synthesis,
        IReadOnlyList<PortabilizationValueRule> valueRules, string appId)
    {
        var keys = synthesis.Profile.Launcher.Entries("RegistryKeys").Select(entry => entry.Value).ToArray();
        var backup = synthesis.Profile.Launcher.Entries("RegistryValueBackupDelete").Select(entry => entry.Value).ToArray();
        var persistent = valueRules.Where(rule => rule.Disposition == PortabilizationValueDisposition.Persistent).ToArray();
        foreach (var rule in valueRules)
        {
            if (keys.Any(key => rule.LogicalKeyPath.Equals(key, StringComparison.OrdinalIgnoreCase) || rule.LogicalKeyPath.StartsWith(key + "\\", StringComparison.OrdinalIgnoreCase))
                || rule.Disposition == PortabilizationValueDisposition.Persistent && backup.Contains(rule.LogicalKeyPath + "\\" + rule.ValueName, StringComparer.OrdinalIgnoreCase))
                throw new UserInputException("An exact-value rule overlaps a PAL whole-key backup, or a persistent value overlaps backup/delete. Choose one strategy for that value.");
        }
        var parents = PortabilizationParentCleanup.Generate(synthesis);
        var values = PortabilizationValueRecipe.Generate(persistent, appId);
        var bodies = new[] { (Hook: "PrePrimary", Body: values.PrePrimaryGuardBody + values.PreExecPrimaryBody + parents.PrePrimaryBody),
            (Hook: "PostPrimary", Body: values.PostPrimaryBody + parents.PostPrimaryBody) }.Where(item => item.Body.Length > 0).ToArray();
        var identity = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes("AppWrap runtime composition 1\0" + values.Identity
            + string.Join("\0", parents.Targets.Select(target => target.Identity)))));
        if (bodies.Length == 0) return new(identity, values.RuntimeDataRelativePaths, parents.Targets) { ValueStorage = values.Storage };
        var snapshot = session.CreateSnapshot();
        var previous = snapshot.Documents.SingleOrDefault(document => document.RelativePath.Equals(RuntimeSourcePolicy.LauncherPath, StringComparison.OrdinalIgnoreCase));
        var text = "${SegmentFile}\n";
        if (previous != null && !string.IsNullOrWhiteSpace(previous.Text))
        {
            var errors = RuntimeSourcePolicy.Validate(previous, snapshot.Approvals, snapshot.Documents)
                .Where(diagnostic => diagnostic.Severity == Core.BuildPlanning.BuildDiagnosticSeverity.Error).ToArray();
            if (errors.Length > 0) throw new UserInputException("Review the existing captured Custom.nsh before composing generated runtime rules; imported source is never automatically trusted.");
            text = RuntimeSourcePolicy.Resolve(previous, snapshot.Approvals, snapshot.Documents).TrimEnd() + "\n";
            foreach (var body in bodies)
                if (text.Contains("${Segment" + body.Hook + "}", StringComparison.Ordinal))
                    throw new UserInputException("Generated runtime rules conflict with the existing " + body.Hook + " hook. Existing custom source was preserved; compose it explicitly in Advanced mode.");
        }
        var source = new StringBuilder(text).AppendLine("; AppWrap deterministic runtime producer " + identity);
        foreach (var body in bodies) source.AppendLine("${Segment" + body.Hook + "}").Append(body.Body).AppendLine("!macroend");
        var original = session.Documents.SingleOrDefault(document => document.RelativePath.Equals(RuntimeSourcePolicy.LauncherPath, StringComparison.OrdinalIgnoreCase));
        if (original == null) session.AddDocument("appwrap-generated-runtime", RuntimeSourcePolicy.LauncherPath, "nsh", source.ToString());
        else original.Text = source.ToString();
        // This authority exists only for these exact internally produced bytes in the current session.
        // Project loading never reconstructs it from a saved producer comment or trust field.
        session.ApproveRuntimeSource(RuntimeSourcePolicy.LauncherPath, "launcher");
        var final = session.CreateSnapshot();
        var generated = final.Documents.Single(document => document.RelativePath.Equals(RuntimeSourcePolicy.LauncherPath, StringComparison.OrdinalIgnoreCase));
        var diagnostics = RuntimeSourcePolicy.Validate(generated, final.Approvals, final.Documents)
            .Where(diagnostic => diagnostic.Severity == Core.BuildPlanning.BuildDiagnosticSeverity.Error).ToArray();
        if (diagnostics.Length > 0) throw new UserInputException("The closed generated runtime recipe failed the existing offline source policy: " + string.Join(" ", diagnostics.Select(diagnostic => diagnostic.Code)));
        return new(identity, values.RuntimeDataRelativePaths, parents.Targets) { ValueStorage = values.Storage };
    }
}
