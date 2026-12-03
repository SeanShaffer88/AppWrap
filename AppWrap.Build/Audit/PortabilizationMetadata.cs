using System.Collections.Immutable;
using System.Diagnostics;
using AppWrap.Core;
using AppWrap.Core.Audit;

namespace AppWrap.Build.Audit;

internal static class PortabilizationMetadataInference
{
    internal static PortabilizationMetadata Infer(PortabilizationRequest request,
        IReadOnlyDictionary<string, string>? properties = null, string? mainExecutable = null)
    {
        var evidence = ImmutableArray.CreateBuilder<PortabilizationFieldEvidence>();
        FileVersionInfo? pe = mainExecutable == null ? null : FileVersionInfo.GetVersionInfo(mainExecutable);
        string Pick(string field, string? explicitValue, string? packageValue, string? peValue, string fallback)
        {
            var value = explicitValue; var source = "explicit project field"; var confidence = AuditConfidence.High;
            if (string.IsNullOrWhiteSpace(value)) { value = packageValue; source = "MSI Property table"; }
            if (string.IsNullOrWhiteSpace(value)) { value = peValue; source = "selected application's PE version resource"; }
            if (string.IsNullOrWhiteSpace(value)) { value = fallback; source = "source filename fallback"; confidence = AuditConfidence.Low; }
            value = Clean(value ?? "", 120);
            evidence.Add(new(field, value, confidence, source, mainExecutable == null ? PortabilizationStage.Planned : PortabilizationStage.Synthesizing));
            return value;
        }
        string? Property(string key) => properties?.TryGetValue(key, out var value) == true ? value : null;
        var fallback = Path.GetFileNameWithoutExtension(request.SourcePath);
        var name = Pick("AppName", request.AppName, Property("ProductName"), pe?.ProductName, fallback);
        if (name.Length == 0) name = "Application";
        var rawVersion = Pick("AppVersion", request.AppVersion, Property("ProductVersion"), pe?.ProductVersion ?? pe?.FileVersion, "1.0");
        string version;
        try { version = InputRules.PackageVersion(rawVersion); }
        catch (UserInputException) { version = "1.0.0.0"; evidence.Add(new("AppVersion", version, AuditConfidence.Low, "unsupported source version; explicit fallback", PortabilizationStage.Synthesizing)); }
        return new(name, version, Pick("Publisher", request.Publisher, Property("Manufacturer"), pe?.CompanyName, ""),
            Pick("Description", null, Property("ARPCOMMENTS"), pe?.FileDescription, "")) { Evidence = evidence.ToImmutable() };
    }

    internal static ImmutableArray<PortabilizationLaunchCandidate> Candidates(string payload, PortabilizationMetadata metadata,
        IEnumerable<string>? shortcutTargets = null, CancellationToken token = default)
    {
        var targets = (shortcutTargets ?? []).Select(Path.GetFileName).ToHashSet(StringComparer.OrdinalIgnoreCase);
        var candidates = ImmutableArray.CreateBuilder<PortabilizationLaunchCandidate>();
        foreach (var relative in InputRules.Executables(payload))
        {
            token.ThrowIfCancellationRequested();
            var leaf = Path.GetFileNameWithoutExtension(relative);
            if (leaf.Contains("unins", StringComparison.OrdinalIgnoreCase) || leaf.Contains("updat", StringComparison.OrdinalIgnoreCase)
                || leaf.Contains("crash", StringComparison.OrdinalIgnoreCase) || leaf.Contains("helper", StringComparison.OrdinalIgnoreCase)
                || leaf.Contains("redist", StringComparison.OrdinalIgnoreCase) || leaf.Equals("setup", StringComparison.OrdinalIgnoreCase)) continue;
            var info = FileVersionInfo.GetVersionInfo(Path.Combine(payload, relative));
            int score = 10; var reasons = new List<string> { "application executable" };
            if (targets.Contains(Path.GetFileName(relative))) { score += 200; reasons.Add("captured install shortcut/entrypoint"); }
            if (PortabilizationPolicy.Identity(leaf) == PortabilizationPolicy.Identity(metadata.AppName)) { score += 100; reasons.Add("application name agrees"); }
            if (!string.IsNullOrWhiteSpace(info.ProductName) && PortabilizationPolicy.Identity(info.ProductName) == PortabilizationPolicy.Identity(metadata.AppName)) { score += 80; reasons.Add("PE product name agrees"); }
            candidates.Add(new(relative.Replace('\\', '/'), score, string.Join("; ", reasons)));
        }
        return candidates.OrderByDescending(item => item.Score).ThenBy(item => item.RelativePath, StringComparer.Ordinal).ToImmutableArray();
    }

    private static string Clean(string value, int maximum) => new(value.Where(c => !char.IsControl(c) && c is not '{' and not '}' and not '[' and not ']').Take(maximum).ToArray());
}
