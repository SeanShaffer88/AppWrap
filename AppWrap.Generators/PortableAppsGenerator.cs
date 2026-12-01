using AppWrap.Core;
using System.Text;

namespace AppWrap.Generators;

public static class PortableAppsGenerator
{
    public static string LauncherFileName(AppWrapInput input)
    {
        var authored = input.AuthoredDocuments?.FirstOrDefault(d => d.RelativePath.Equals(AppWrap.Core.Projects.PafLayout.AppInfoPath, StringComparison.OrdinalIgnoreCase))?.Text;
        var start = authored == null ? input.Profile?.Metadata?.GetValue("Control", "Start") : AppWrap.Core.PortableProfiles.IniDocument.Parse(authored).GetValue("Control", "Start");
        var value = string.IsNullOrWhiteSpace(start) ? PackageId(input) + ".exe" : start;
        if (value.Length > 120 || value.IndexOfAny(['/', '\\', ':', '$', '`', '"']) >= 0 || !value.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) throw new UserInputException("Control.Start must be a plain root launcher .exe filename.");
        PackageNaming.ValidateName(value); return value;
    }
    public static string PackageId(AppWrapInput input)
    {
        var authored = input.AuthoredDocuments?.FirstOrDefault(d => d.RelativePath.Equals(input.PackageKind == AppWrap.Core.Projects.PortablePackageKind.Application ? AppWrap.Core.Projects.PafLayout.AppInfoPath : "App/AppInfo/plugininstaller.ini", StringComparison.OrdinalIgnoreCase))?.Text;
        var id = authored == null ? input.Profile?.Metadata?.GetValue("Details", "AppID") : AppWrap.Core.PortableProfiles.IniDocument.Parse(authored).GetValue("Details", "AppID");
        if (string.IsNullOrWhiteSpace(id)) return InputRules.SafeId(input.AppName).Replace("-", "", StringComparison.Ordinal) + "Portable";
        if (id.Length > 100 || !id.All(c => char.IsAsciiLetterOrDigit(c) || c is '_' or '-')) throw new UserInputException("AppID must contain only letters, numbers, underscores or hyphens.");
        return id;
    }
    public static string Generate(AppWrapInput input, string? previousMetadata = null)
    {
        var authored = input.AuthoredDocuments?.FirstOrDefault(d => d.RelativePath.Equals(input.PackageKind == AppWrap.Core.Projects.PortablePackageKind.Application ? AppWrap.Core.Projects.PafLayout.AppInfoPath : "App/AppInfo/plugininstaller.ini", StringComparison.OrdinalIgnoreCase))?.Text;
        if (authored != null || input.Profile?.Metadata != null || (input.SourceKind == AppWrap.Core.Projects.ProjectSourceKind.ExistingPafProject && previousMetadata != null))
        {
            var document = AppWrap.Core.PortableProfiles.IniDocument.Parse(authored ?? input.Profile?.Metadata?.Serialize() ?? previousMetadata!);
            _ = PackageId(input);
            if (document.GetValue("Details", "AppID") == null) document.SetValue("Details", "AppID", PackageId(input));
            if (input.LaunchKind != AppWrap.Core.Projects.ProjectLaunchKind.DataOnly && document.GetValue("Control", "Start") == null) document.SetValue("Control", "Start", PackageId(input) + ".exe");
            return document.Serialize();
        }
        static string Safe(string value)
        {
            if (value.Any(char.IsControl) || value.IndexOfAny(['$', '`', '"']) >= 0 || value.Contains("{#", StringComparison.Ordinal))
                throw new UserInputException("For a portable package, choose a name and launch file without quote, dollar, or backtick symbols.");
            return value;
        }
        var old = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        string section = "";
        if (previousMetadata is { Length: > 65536 }) throw new UserInputException("The app's existing package details are too large.");
        foreach (var line in (previousMetadata ?? "").Split('\n'))
        {
            var text = line.Trim();
            if (text.StartsWith('[') && text.EndsWith(']')) section = text[1..^1];
            else if (!text.StartsWith(';') && text.IndexOf('=') is > 0 and var index)
                old[section + "/" + text[..index].Trim()] = text[(index + 1)..].Trim();
        }
        string Keep(string key, string fallback) => old.TryGetValue(key, out var value) && !string.IsNullOrWhiteSpace(value) ? Safe(value) : fallback;
        string License(string key) => old.TryGetValue("License/" + key, out var value) && (value == "true" || value == "false") ? value : "false";
        var categories = new[] { "Accessibility", "Development", "Education", "Games", "Graphics & Pictures", "Internet", "Music & Video", "Office", "Security", "Utilities" };
        var category = Keep("Details/Category", "Utilities"); if (!categories.Contains(category)) category = "Utilities";
        return $"""
            [Format]
            Type=PortableApps.comFormat
            Version=3.9
            [Details]
            Name={Safe(input.AppName)} Portable
            AppID={PackageId(input)}
            Publisher={Keep("Details/Publisher", "Publisher not supplied")}
            Homepage={Keep("Details/Homepage", "https://example.invalid/")}
            Category={category}
            Description={Keep("Details/Description", "Application packaged with AppWrap")}
            Language={Keep("Details/Language", "English")}
            [License]
            Shareable={License("Shareable")}
            OpenSource={License("OpenSource")}
            Freeware={License("Freeware")}
            CommercialUse={License("CommercialUse")}
            [Version]
            PackageVersion={InputRules.PackageVersion(input.AppVersion)}
            DisplayVersion={Safe(input.AppVersion)}
            [Control]
            Icons=1
            Start={PackageId(input)}.exe
            BaseAppID=NOT-NEEDED

            """;
    }
}
