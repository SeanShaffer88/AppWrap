using AppWrap.Core.PortableProfiles;
using AppWrap.Core.Projects;

namespace AppWrap.Core.BuildPlanning;

/// <summary>The same closed literal/semantic boundary for every effective portable compiler input.</summary>
public static class PortableCompilerInputPolicy
{
    public static IReadOnlyList<BuildDiagnostic> Validate(string metadataText, string installerText, PortablePackageKind kind, string? expectedAppId = null)
    {
        var metadata = IniDocument.Parse(metadataText); var installer = IniDocument.Parse(installerText);
        var metadataPath = kind == PortablePackageKind.Application ? PafLayout.AppInfoPath : "App/AppInfo/plugininstaller.ini";
        var result = new List<BuildDiagnostic>();
        var appId = metadata.GetValue("Details", "AppID");
        if (appId != null && (appId.Length is < 1 or > 100 || !appId.All(c => char.IsAsciiLetterOrDigit(c) || c is '_' or '-')))
            result.Add(new("PortableCompilerAppId", BuildDiagnosticSeverity.Error, "AppID must be 1–100 ASCII letters, numbers, underscores or hyphens.", metadataPath));
        var start = metadata.GetValue("Control", "Start");
        if (kind == PortablePackageKind.Application && !string.IsNullOrWhiteSpace(start)
            && (start.Length > 120 || start.IndexOfAny(['/', '\\', ':', '$', '`', '"']) >= 0 || !start.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)))
            result.Add(new("PortableCompilerStart", BuildDiagnosticSeverity.Error, "Control.Start must be a plain root launcher .exe filename.", metadataPath));
        if (kind != PortablePackageKind.Application)
        {
            var pluginType = metadata.GetValue("Details", "PluginType") ?? "App";
            if (!pluginType.Equals(kind == PortablePackageKind.CommonFilesPlugin ? "CommonFiles" : "App", StringComparison.Ordinal))
                result.Add(new("PortableCompilerPluginKind", BuildDiagnosticSeverity.Error, "PluginType must match the selected App or CommonFiles component kind.", metadataPath));
        }
        foreach (var (path, document) in new[] { (metadataPath, metadata), (PafLayout.InstallerIniPath, installer) })
        {
            foreach (var issue in document.ParseIssues) result.Add(new("PortableCompilerParse", BuildDiagnosticSeverity.Error, issue.Message, path, issue.Line));
            foreach (var entry in document.AllEntries)
                if (entry.Value.IndexOfAny(['$', '`', '"']) >= 0 || entry.Value.Any(char.IsControl)) result.Add(new("PortableCompilerLiteral", BuildDiagnosticSeverity.Error, "This value is unsafe in the pinned installer's generated compiler configuration; runtime source approvals cannot waive this restriction.", path, entry.LineStart));
        }
        var profile = PortableProfile.PackagingOnly() with { Metadata = metadata, Installer = installer };
        foreach (var diagnostic in InstallerValidator.ValidateInstaller(profile, expectedAppId))
            result.Add(new(diagnostic.Code, (BuildDiagnosticSeverity)diagnostic.Severity, diagnostic.Message, diagnostic.DocumentPath, Effect: diagnostic.Code == "GuardSettingOverride" ? BuildDiagnosticEffect.Overridden : null));
        return result;
    }
    public static IReadOnlyList<BuildDiagnostic> ValidatePackage(string packageRoot, string metadataText, string installerText, PortablePackageKind kind, string? expectedAppId = null)
    {
        var result = Validate(metadataText, installerText, kind, expectedAppId).ToList();
        var project = new PafProject { Authoring = new ProjectAuthoring { PackageKind = kind } };
        var overlay = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase)
        { [kind == PortablePackageKind.Application ? PafLayout.AppInfoPath : "App/AppInfo/plugininstaller.ini"] = metadataText, [PafLayout.InstallerIniPath] = installerText };
        result.AddRange(PafValidator.Validate(packageRoot, project, overlay).Select(d => new BuildDiagnostic(d.Code, (BuildDiagnosticSeverity)d.Severity, d.Message, d.FilePath, Hint: d.Hint)));
        return result;
    }
    public static void RequireValidPackage(string packageRoot, string metadataText, string installerText, PortablePackageKind kind, string? expectedAppId = null)
    {
        var errors = ValidatePackage(packageRoot, metadataText, installerText, kind, expectedAppId).Where(d => d.Severity == BuildDiagnosticSeverity.Error).ToArray();
        if (errors.Length != 0) throw new UserInputException("Portable compiler inputs are invalid: " + string.Join(" ", errors.Take(8).Select(d => d.Path + ": " + d.Message)));
    }
}
