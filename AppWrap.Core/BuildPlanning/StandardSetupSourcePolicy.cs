using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using AppWrap.Core.Projects;

namespace AppWrap.Core.BuildPlanning;

public sealed record StandardSourceSection(string Name, IReadOnlyList<string> Lines, IReadOnlyList<SourceLineOrigin?>? Origins = null);
public sealed record CompilerInputReference(string RelativePath, bool Recursive = false, bool Optional = false);

/// <summary>Closed ISS compiler-input policy. Runtime Pascal is reviewed; ISPP and uncaptured compiler inputs are refused.</summary>
public static class StandardSetupSourcePolicy
{
    public const string ReviewPath = "Other/Source/AppWrapSetup.iss";
    private static readonly HashSet<string> Sections = new(StringComparer.OrdinalIgnoreCase)
        { "Setup", "Files", "Dirs", "Icons", "Tasks", "Components", "Types", "Registry", "Run", "UninstallRun", "InstallDelete", "UninstallDelete", "Languages", "Messages", "CustomMessages", "Code", "INI" };
    private static readonly HashSet<string> SetupKeys = new(StringComparer.OrdinalIgnoreCase)
    {
        "AppId", "AppName", "AppVersion", "AppVerName", "AppPublisher", "AppPublisherURL", "AppSupportURL", "AppUpdatesURL", "AppCopyright", "AppComments", "AppContact", "AppModifyPath", "AppMutex", "SetupMutex",
        "DefaultDirName", "DefaultGroupName", "DefaultUserInfoName", "DefaultUserInfoOrg", "DefaultUserInfoSerial", "PrivilegesRequired", "PrivilegesRequiredOverridesAllowed",
        "OutputDir", "OutputBaseFilename", "Output", "SourceDir", "Compression", "SolidCompression", "CompressionThreads", "LZMAUseSeparateProcess", "LZMADictionarySize", "LZMAMatchFinder", "LZMABlockSize", "LZMANumBlockThreads", "LZMAAlgorithm", "LZMANumFastBytes", "LZMAInternalCompressLevel",
        "CloseApplications", "CloseApplicationsFilter", "RestartApplications", "RestartIfNeededByRun", "AlwaysRestart", "RestartSetup", "AllowCancelDuringInstall",
        "Uninstallable", "UninstallDisplayIcon", "UninstallDisplayName", "UninstallFilesDir", "UninstallLogging", "UninstallLogMode", "UninstallRestartComputer", "CreateUninstallRegKey", "UpdateUninstallLogAppName",
        "WizardStyle", "WizardSizePercent", "WizardResizable", "WizardImageFile", "WizardSmallImageFile", "WizardImageStretch", "WizardImageBackColor", "WizardSmallImageBackColor", "SetupIconFile", "LicenseFile", "InfoBeforeFile", "InfoAfterFile",
        "DisableWelcomePage", "DisableDirPage", "DisableProgramGroupPage", "DisableReadyPage", "DisableReadyMemo", "DisableFinishedPage", "DisableStartupPrompt", "EnableDirDoesntExistWarning", "DirExistsWarning", "DisableAppendDir", "DisableAppendGroup", "AllowNoIcons", "AlwaysShowComponentsList", "ShowComponentSizes", "ShowLanguageDialog", "LanguageDetectionMethod", "ShowTasksTreeLines", "FlatComponentsList", "UsePreviousAppDir", "UsePreviousGroup", "UsePreviousLanguage", "UsePreviousPrivileges", "UsePreviousSetupType", "UsePreviousTasks", "UsePreviousUserInfo",
        "ArchitecturesAllowed", "ArchitecturesInstallIn64BitMode", "MinVersion", "OnlyBelowVersion", "ShowUndisplayableLanguages", "UserInfoPage", "Password", "Encryption", "AllowUNCPath", "AllowRootDirectory", "AllowNetworkDrive", "AllowReadOnlyFilesDir", "AppendDefaultDirName", "AppendDefaultGroupName", "BackColor", "BackColor2", "BackColorDirection", "BackSolid", "WindowResizable", "WindowShowCaption", "WindowStartMaximized", "WindowVisible", "SetupLogging", "ChangesAssociations", "ChangesEnvironment", "TimeStampsInUTC", "TouchDate", "TouchTime", "VersionInfoVersion", "VersionInfoCompany", "VersionInfoDescription", "VersionInfoCopyright", "VersionInfoProductName", "VersionInfoProductVersion", "ExtraDiskSpaceRequired"
    };
    public static readonly IReadOnlySet<string> OwnedSetupKeys = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        { "AppId", "AppName", "AppVersion", "OutputDir", "OutputBaseFilename", "Output", "SourceDir" };
    public static readonly IReadOnlySet<string> AssetSetupKeys = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        { "SetupIconFile", "WizardImageFile", "WizardSmallImageFile", "LicenseFile", "InfoBeforeFile", "InfoAfterFile" };

    public static ProjectDocumentDraft ReviewDocument(StandardSetupProfile profile)
    {
        var text = JsonSerializer.Serialize(new
        {
            profile.ScriptText, profile.RuntimePascal,
            Setup = profile.Setup.OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase).ToArray(),
            Sections = profile.Sections.OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase).ToArray()
        });
        return new("standard-setup", ReviewPath, "iss-review", text);
    }

    public static IReadOnlyList<BuildDiagnostic> Validate(AppWrapInput input)
    {
        var diagnostics = new List<BuildDiagnostic>();
        var profile = input.StandardSetup;
        if (profile is null || !HasContent(profile)) return diagnostics;
        var review = ReviewDocument(profile);
        if (Encoding.UTF8.GetByteCount(review.Text) > 1_000_000)
            return [Error("StandardSourceSize", "Standard setup source exceeds the 1 MB review limit.")];
        var hash = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(review.Text)));
        if (!(input.RuntimeApprovals ?? []).Any(a => a.RelativePath.Replace('\\', '/').Equals(ReviewPath, StringComparison.OrdinalIgnoreCase)
            && a.Sha256.Equals(hash, StringComparison.OrdinalIgnoreCase) && a.Purpose.Equals("standard-setup", StringComparison.OrdinalIgnoreCase) && a.Scope == "RuntimeSource"))
            diagnostics.Add(new("StandardSourceReviewRequired", BuildDiagnosticSeverity.Error, "Review the exact complete standard setup profile before compilation.", ReviewPath,
                Hint: "ReviewDocument returns the exact material to hash; purpose standard-setup, scope RuntimeSource.", Effect: BuildDiagnosticEffect.ReviewRequired));
        IReadOnlyList<StandardSourceSection> sections;
        try { sections = ComposeSections(input); }
        catch (UserInputException error) { diagnostics.Add(Error("StandardSourceStructure", error.Message)); return diagnostics; }
        var lineNumber = 0;
        var setupSeen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var section in sections)
        {
            if (!Sections.Contains(section.Name)) { diagnostics.Add(Error("StandardSourceSection", "Unsupported section [" + section.Name + "] is preserved for export.")); continue; }
            foreach (var raw in section.Lines)
            {
                lineNumber++;
                var line = raw.Trim();
                if (line.Length == 0 || line.StartsWith(';')) continue;
                if (line.StartsWith('#') || line.Contains("{#", StringComparison.Ordinal) || line.Contains("{$", StringComparison.Ordinal) || line.Contains("(*$", StringComparison.Ordinal) || line.Any(c => char.IsControl(c) && c != '\t')
                    || line.EndsWith('\\') || line.StartsWith('['))
                { diagnostics.Add(Error("StandardSourcePreprocessor", "ISPP, multiline continuations and indirect section injection are export-only.", lineNumber)); continue; }
                if (section.Name.Equals("Code", StringComparison.OrdinalIgnoreCase))
                {
                    if (Regex.IsMatch(line, @"\bAWBase\w*\b", RegexOptions.IgnoreCase | RegexOptions.CultureInvariant))
                        diagnostics.Add(Error("StandardReservedCode", "AWBase names are reserved for required generated runtime handlers.", lineNumber));
                    continue; // Pascal is compiled for installer runtime; every ISPP entry point above is closed.
                }
                if (section.Name.Equals("Setup", StringComparison.OrdinalIgnoreCase))
                {
                    var split = line.IndexOf('=');
                    if (split < 1) { diagnostics.Add(Error("StandardSetupSyntax", "Use SetupKey=value.", lineNumber)); continue; }
                    var key = line[..split].Trim(); var value = line[(split + 1)..].Trim();
                    if (!SetupKeys.Contains(key)) diagnostics.Add(Error("StandardSetupDirective", "Unsupported compiler directive: " + key + ". Signing and compiler process hooks are not permitted.", lineNumber));
                    if (!setupSeen.Add(key)) diagnostics.Add(Error("StandardSetupConflict", "Resolve duplicate Setup directive: " + key, lineNumber));
                    if (OwnedSetupKeys.Contains(key)) diagnostics.Add(new("StandardSetupOwnedOverride", BuildDiagnosticSeverity.Information,
                        key + " is resolved from the reviewed project and owned publication path.", ReviewPath, lineNumber, Effect: BuildDiagnosticEffect.Overridden));
                    if (AssetSetupKeys.Contains(key) && !(key.Equals("SetupIconFile", StringComparison.OrdinalIgnoreCase) && input.SetupIconPath is { Length: > 0 }))
                        ValidateRelative(value, diagnostics, lineNumber);
                    continue;
                }
                if (section.Name.Equals("Files", StringComparison.OrdinalIgnoreCase) || section.Name.Equals("Languages", StringComparison.OrdinalIgnoreCase))
                {
                    IReadOnlyDictionary<string, string> fields;
                    try { fields = ParseFields(line); }
                    catch (UserInputException error) { diagnostics.Add(Error("StandardEntrySyntax", error.Message, lineNumber)); continue; }
                    var key = section.Name.Equals("Files", StringComparison.OrdinalIgnoreCase) ? "Source" : "MessagesFile";
                    if (!fields.TryGetValue(key, out var source)) diagnostics.Add(Error("StandardCapturedSourceMissing", key + " is required.", lineNumber));
                    else ValidateRelative(source, diagnostics, lineNumber);
                    foreach (var asset in new[] { "LicenseFile", "InfoBeforeFile", "InfoAfterFile" })
                        if (fields.TryGetValue(asset, out var assetPath)) ValidateRelative(assetPath, diagnostics, lineNumber);
                    if (fields.TryGetValue("Flags", out var flags) && flags.Split([' ', '\t'], StringSplitOptions.RemoveEmptyEntries).Any(flag => flag.Equals("issigverify", StringComparison.OrdinalIgnoreCase) || flag.Equals("external", StringComparison.OrdinalIgnoreCase) || flag.StartsWith("sign", StringComparison.OrdinalIgnoreCase)))
                        diagnostics.Add(Error("StandardCompileSigning", "External file sources, signing and uncaptured signature verification are export-only; runtime downloads may be authored in reviewed Pascal.", lineNumber));
                }
            }
        }
        return diagnostics;
    }

    public static IReadOnlyList<string> CompilerInputs(AppWrapInput input) => CompilerInputReferences(input).Select(p => p.RelativePath).Distinct(StringComparer.OrdinalIgnoreCase).ToArray();
    public static IReadOnlyList<CompilerInputReference> CompilerInputReferences(AppWrapInput input)
    {
        var paths = new List<CompilerInputReference>();
        foreach (var section in ComposeSections(input))
        {
            foreach (var raw in section.Lines)
            {
                var line = raw.Trim(); if (line.Length == 0 || line.StartsWith(';')) continue;
                if (section.Name.Equals("Setup", StringComparison.OrdinalIgnoreCase))
                {
                    var split = line.IndexOf('='); if (split < 1) continue;
                    var key = line[..split].Trim();
                    if (AssetSetupKeys.Contains(key) && !(key.Equals("SetupIconFile", StringComparison.OrdinalIgnoreCase) && input.SetupIconPath is { Length: > 0 }))
                        paths.Add(new(Unquote(line[(split + 1)..].Trim())));
                }
                else if (section.Name.Equals("Files", StringComparison.OrdinalIgnoreCase) || section.Name.Equals("Languages", StringComparison.OrdinalIgnoreCase))
                {
                    var fields = ParseFields(line);
                    var flags = fields.GetValueOrDefault("Flags", "").Split([' ', '\t'], StringSplitOptions.RemoveEmptyEntries);
                    foreach (var key in section.Name.Equals("Files", StringComparison.OrdinalIgnoreCase) ? new[] { "Source" } : new[] { "MessagesFile", "LicenseFile", "InfoBeforeFile", "InfoAfterFile" })
                        if (fields.TryGetValue(key, out var path)) paths.Add(new(path, flags.Contains("recursesubdirs", StringComparer.OrdinalIgnoreCase), flags.Contains("skipifsourcedoesntexist", StringComparer.OrdinalIgnoreCase)));
                }
            }
        }
        return paths.Distinct().ToArray();
    }

    public static bool HasContent(StandardSetupProfile profile) => !string.IsNullOrWhiteSpace(profile.ScriptText)
        || !string.IsNullOrWhiteSpace(profile.RuntimePascal) || profile.Setup.Count != 0 || profile.Sections.Count != 0;

    public static IReadOnlyList<StandardSourceSection> ComposeSections(AppWrapInput input)
    {
        var expanded = CapturedSourceClosure.ExpandWithOrigins(ComposeSource(input), input.AuthoredDocuments ?? [], input.RuntimeApprovals ?? [], true);
        var effective = new StandardSetupProfile { ScriptText = expanded.Text, Setup = (input.StandardSetup ?? new()).Setup };
        return ComposeSections(effective, expanded.Origins);
    }
    public static ProjectDocumentDraft ComposeSource(AppWrapInput input)
    {
        var profile = input.StandardSetup ?? new StandardSetupProfile();
        var combined = new StringBuilder(profile.ScriptText);
        foreach (var (name, lines) in profile.Sections)
        {
            if (name.Any(char.IsControl) || name.IndexOfAny(['[', ']']) >= 0 || lines.Any(line => line.Contains('\r') || line.Contains('\n')))
                throw new UserInputException("Section names and entries must be single lines.");
            combined.AppendLine().Append('[').Append(name).AppendLine("]").AppendLine(string.Join("\n", lines));
        }
        if (!string.IsNullOrWhiteSpace(profile.RuntimePascal)) combined.AppendLine().AppendLine("[Code]").AppendLine(profile.RuntimePascal);
        return new("standard-setup-composed", ReviewPath, "iss", combined.ToString());
    }

    public static IReadOnlyList<StandardSourceSection> ComposeSections(StandardSetupProfile profile, IReadOnlyList<SourceLineOrigin>? origins = null)
    {
        var sections = ParseSections(profile.ScriptText, origins).ToList();
        foreach (var (key, value) in profile.Setup)
        {
            if (key.Any(char.IsControl) || value.Any(char.IsControl)) throw new UserInputException("Setup fields must be single lines.");
            var setup = sections.FirstOrDefault(s => s.Name.Equals("Setup", StringComparison.OrdinalIgnoreCase));
            if (setup is null) sections.Add(new("Setup", [key + "=" + value]));
            else
            {
                var existing = setup.Lines.FirstOrDefault(line => line.Split('=', 2)[0].Trim().Equals(key, StringComparison.OrdinalIgnoreCase));
                if (existing is not null && existing[(existing.IndexOf('=') + 1)..].Trim() != value.Trim()) throw new UserInputException("Resolve the structured/text Setup conflict for " + key + ".");
                if (existing is null) sections[sections.IndexOf(setup)] = setup with { Lines = setup.Lines.Append(key + "=" + value).ToArray(), Origins = setup.Origins?.Append(null).ToArray() };
            }
        }
        foreach (var (name, lines) in profile.Sections)
        {
            if (name.Any(char.IsControl) || name.IndexOfAny(['[', ']']) >= 0 || lines.Any(line => line.Contains('\r') || line.Contains('\n'))) throw new UserInputException("Section names and entries must be single lines.");
            sections.Add(new(name, lines));
        }
        if (!string.IsNullOrWhiteSpace(profile.RuntimePascal)) sections.Add(new("Code", CapturedSourceClosure.NormalizeLines(profile.RuntimePascal).Split('\n')));
        return sections;
    }

    public static IReadOnlyList<StandardSourceSection> ParseSections(string script, IReadOnlyList<SourceLineOrigin>? sourceOrigins = null)
    {
        var sections = new List<StandardSourceSection>(); string? section = null; var lines = new List<string>();
        var origins = new List<SourceLineOrigin?>(); var byLine = sourceOrigins?.ToDictionary(o => o.EffectiveLine); int number = 0;
        foreach (var raw in CapturedSourceClosure.NormalizeLines(script).Split('\n'))
        {
            number++;
            var trimmed = raw.Trim();
            if (Regex.IsMatch(trimmed, @"^\[[A-Za-z][A-Za-z0-9]*\]$", RegexOptions.CultureInvariant))
            {
                if (section is not null) sections.Add(new(section, lines.ToArray(), origins.ToArray()));
                section = trimmed[1..^1]; lines.Clear(); origins.Clear();
            }
            else if (section is null)
            { if (trimmed.Length > 0 && !trimmed.StartsWith(';')) throw new UserInputException("Standard source must begin with a supported section; preprocessing outside sections is export-only."); }
            else { lines.Add(raw); origins.Add(byLine != null && byLine.TryGetValue(number, out var origin) ? origin : null); }
        }
        if (section is not null) sections.Add(new(section, lines.ToArray(), origins.ToArray()));
        return sections;
    }

    public static IReadOnlyDictionary<string, string> ParseFields(string line)
    {
        var fields = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase); var pieces = new List<string>(); var start = 0; var quoted = false;
        for (var i = 0; i < line.Length; i++)
        {
            if (line[i] == '"') { if (quoted && i + 1 < line.Length && line[i + 1] == '"') { i++; continue; } quoted = !quoted; }
            if (line[i] == ';' && !quoted) { pieces.Add(line[start..i]); start = i + 1; }
        }
        if (quoted) throw new UserInputException("Close the entry's quoted string.");
        pieces.Add(line[start..]);
        foreach (var piece in pieces.Where(p => p.Trim().Length > 0))
        {
            var split = piece.IndexOf(':'); if (split < 1) throw new UserInputException("Use Field: value entries.");
            var key = piece[..split].Trim(); var value = piece[(split + 1)..].Trim();
            if (!Regex.IsMatch(key, @"^[A-Za-z][A-Za-z0-9]*$", RegexOptions.CultureInvariant) || !fields.TryAdd(key, Unquote(value))) throw new UserInputException("Entry fields must be unique supported identifiers.");
        }
        return fields;
    }
    public static string Unquote(string value) => value.Length >= 2 && value[0] == '"' && value[^1] == '"' ? value[1..^1].Replace("\"\"", "\"", StringComparison.Ordinal) : value;
    public static bool IsCapturedRelative(string value)
    {
        value = Unquote(value.Trim()).Replace('\\', '/');
        return value.Length > 0 && !Path.IsPathRooted(value) && !value.StartsWith('/') && !value.Any(char.IsControl)
            && value.IndexOfAny([':', '{', '}', '%', '"', ';']) < 0 && value.Split('/').All(part => part.Length > 0 && part is not "." and not "..");
    }
    private static void ValidateRelative(string value, List<BuildDiagnostic> diagnostics, int line)
    { if (!IsCapturedRelative(value)) diagnostics.Add(Error("StandardUncapturedInput", "Compiler-read files must use relative captured payload paths without constants, network paths or parent traversal.", line)); }
    private static BuildDiagnostic Error(string code, string message, int? line = null) => new(code, BuildDiagnosticSeverity.Error, message, ReviewPath, line,
        "Use the supported offline runtime subset; preserve/export unrestricted source separately.", BuildDiagnosticEffect.UnsupportedForTarget);
}
