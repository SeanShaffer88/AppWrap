using System.Collections.Immutable;
using AppWrap.Core;
using AppWrap.Core.Audit;

namespace AppWrap.Build.Audit;

public sealed partial class PortabilizationService
{
    private static NativePortabilityCandidate? FreezeNative(NativePortabilityCandidate? candidate, CancellationToken token)
    {
        if (candidate == null) return null;
        if (string.IsNullOrWhiteSpace(candidate.Id) || candidate.Id.Length > 80 || string.IsNullOrWhiteSpace(candidate.ProductName)
            || candidate.ProductName.Length > 120 || string.IsNullOrWhiteSpace(candidate.ProductVersion)
            || candidate.Environment.IsDefault || candidate.Arguments.IsDefault || candidate.ExpectedConfigPaths.IsDefault
            || candidate.Environment.Length > 8 || candidate.ExpectedConfigPaths.Length is < 1 or > 16)
            throw new UserInputException("Use a bounded native candidate with exact product, version and initialized config/environment vectors.");
        _ = InputRules.PackageVersion(candidate.ProductVersion);
        ValidateArguments(candidate.Arguments);
        if (candidate.Arguments.Length > 0 && (!candidate.Arguments[0].StartsWith('-') && !candidate.Arguments[0].StartsWith('/')))
            throw new UserInputException("Use documented native switches before their separate Data-relative arguments.");
        var documentation = Path.GetFullPath(candidate.DocumentationReference);
        var hash = PortabilizationFiles.Hash(documentation, 1024 * 1024, token);
        if (!hash.Equals(candidate.DocumentationSha256, StringComparison.OrdinalIgnoreCase))
            throw new UserInputException("The native recipe documentation differs from its declared local SHA-256.");
        var names = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var blocked = new HashSet<string>(["APPDATA", "LOCALAPPDATA", "USERPROFILE", "TEMP", "TMP", "PATH", "PATHEXT", "SYSTEMROOT", "WINDIR", "COMSPEC", "__COMPAT_LAYER"], StringComparer.OrdinalIgnoreCase);
        foreach (var entry in candidate.Environment)
        {
            if (entry == null || string.IsNullOrWhiteSpace(entry.Name) || entry.Name.Length > 64 || !names.Add(entry.Name)
                || !char.IsAsciiLetter(entry.Name[0]) || entry.Name.Any(c => !char.IsAsciiLetterOrDigit(c) && c != '_')
                || (!entry.Name.EndsWith("_CONFIG", StringComparison.OrdinalIgnoreCase) && !entry.Name.EndsWith("_CONFIG_LOCAL", StringComparison.OrdinalIgnoreCase))
                || blocked.Contains(entry.Name) || new[] { "COR_", "CORECLR_", "DOTNET_", "COMPLUS_", "SBIE_" }.Any(prefix => entry.Name.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)))
                throw new UserInputException("Only bounded application-specific environment names are supported; profile, loader, OS and Sandboxie overrides are refused.");
            ValidateNativeDataReference(entry.Value);
        }
        foreach (var argument in candidate.Arguments.Where(value => value.Contains('%'))) ValidateNativeDataReference(argument);
        foreach (var path in candidate.ExpectedConfigPaths) ValidateDataRelative(path);
        return candidate with { DocumentationReference = documentation, DocumentationSha256 = hash,
            Environment = candidate.Environment.Select(entry => entry with { }).ToImmutableArray(),
            Arguments = candidate.Arguments.ToArray().ToImmutableArray(), ExpectedConfigPaths = candidate.ExpectedConfigPaths.Select(path => path.Replace('/', Path.DirectorySeparatorChar)).ToImmutableArray() };
    }
    private static void ValidateNativeDataReference(string value)
    {
        const string prefix = "%PAL:DataDir%\\";
        if (value == null || !value.StartsWith(prefix, StringComparison.Ordinal) || value.Length > 512)
            throw new UserInputException("Native config paths must use an exact portable Data-relative reference.");
        ValidateDataRelative(value[prefix.Length..]);
    }
    private static void ValidateDataRelative(string path)
    {
        var segments = path?.Replace('\\', '/').Split('/') ?? [];
        if (segments.Length >= 2 && segments[0].Equals("AppWrap", StringComparison.OrdinalIgnoreCase) && segments[1].Equals("RegistryValues", StringComparison.OrdinalIgnoreCase))
            throw new UserInputException("Native application configuration cannot overlap AppWrap's private exact-value recovery namespace.");
        if (string.IsNullOrWhiteSpace(path) || path.Length > 240 || Path.IsPathRooted(path)
            || path.Replace('\\', '/').Split('/').Any(part => part is "" or "." or ".." || part.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not (' ' or '.' or '_' or '-'))))
            throw new UserInputException("Use normalized bounded application config paths under portable Data.");
    }
    private static (IReadOnlyList<ObservedPortableSetting> Observations, ImmutableArray<PortabilizationValueRule> Rules) ApplyValueEvidence(
        IReadOnlyList<ObservedPortableSetting> observations, ImmutableArray<PortabilizationValueRule> requested, PortabilizationMetadata metadata, string selected)
    {
        var app = PortabilizationPolicy.Identity(metadata.AppName);
        var exe = PortabilizationPolicy.Identity(Path.GetFileNameWithoutExtension(selected));
        var verified = ImmutableArray.CreateBuilder<PortabilizationValueRule>();
        foreach (var rule in requested)
        {
            var value = PortabilizationPolicy.Identity(rule.ValueName);
            if (!((app.Length >= 3 && value.StartsWith(app, StringComparison.Ordinal)) || (exe.Length >= 3 && value.StartsWith(exe, StringComparison.Ordinal)))
                || !observations.Any(observation => observation.IsRegistry && observation.Stage == PortabilizationStage.CapturingRuntime
                    && observation.PresentAfterBothLaunches && observation.OwnedWriterObserved && observation.Path.Equals(rule.LogicalKeyPath, StringComparison.OrdinalIgnoreCase)
                    && observation.ValueName?.Equals(rule.ValueName, StringComparison.OrdinalIgnoreCase) == true
                    && observation.ValueKind == rule.Kind && observation.View == rule.View))
                throw new NeedsInput("ValueOwnershipUnproven", "An exact-value rule lacks persistent app-specific runtime evidence. Its shared branch was not mapped or changed; retain it for explicit Advanced review.");
            verified.Add(rule);
        }
        var result = observations.Select(observation =>
        {
            var rule = verified.FirstOrDefault(candidate => observation.IsRegistry && observation.Path.Equals(candidate.LogicalKeyPath, StringComparison.OrdinalIgnoreCase)
                && observation.ValueName?.Equals(candidate.ValueName, StringComparison.OrdinalIgnoreCase) == true && observation.ValueKind == candidate.Kind && observation.View == candidate.View);
            return rule == null ? observation : observation with { ValueDisposition = rule.Disposition, OwnershipEvidence = rule.OwnershipEvidence };
        }).ToArray();
        return (result, verified.ToImmutable());
    }

    private static ImmutableArray<PortabilizationValueRule> FreezeValueRules(ImmutableArray<PortabilizationValueRule> rules)
    {
        if (rules.IsDefault || rules.Length > 16) throw new UserInputException("Use an initialized bounded exact-value rule list.");
        var identities = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var rule in rules)
        {
            if (rule == null || rule.LogicalKeyPath == null || !rule.LogicalKeyPath.StartsWith(@"HKCU\Software\", StringComparison.OrdinalIgnoreCase)
                || rule.LogicalKeyPath.Length > 512 || rule.LogicalKeyPath.Split('\\').Any(part => part.Length == 0 || part.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not (' ' or '.' or '_' or '-')))
                || string.IsNullOrWhiteSpace(rule.ValueName) || rule.ValueName.Length > 120 || rule.ValueName.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not (' ' or '.' or '_' or '-'))
                || rule.Kind is not ("REG_SZ" or "REG_DWORD") || rule.View != "Shared" || !Enum.IsDefined(rule.Disposition)
                || string.IsNullOrWhiteSpace(rule.OwnershipEvidence) || rule.OwnershipEvidence.Length > 512 || rule.OwnershipEvidence.Any(char.IsControl)
                || !identities.Add(rule.LogicalKeyPath + "\\" + rule.ValueName)
                || rule.LogicalKeyPath.Split('\\').Any(part => new[] { "Microsoft", "Windows", "Classes", "CLSID", "Uninstall", "Run", "RunOnce", "Policies", "Services" }.Contains(part, StringComparer.OrdinalIgnoreCase)))
                throw new UserInputException("Use exact application-owned string/DWORD values in a non-system shared HKCU key; ambiguous kinds, views and namespaces require Expert review.");
        }
        return rules.Select(rule => rule with { }).ToImmutableArray();
    }
}
