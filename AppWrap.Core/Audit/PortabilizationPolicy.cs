using System.Collections.Immutable;
using System.Text.Json;
using AppWrap.Core.PortableProfiles;

namespace AppWrap.Core.Audit;

/// <summary>Stage-attributed evidence, not an imported authorization flag.</summary>
public sealed record ObservedPortableSetting(string Path, bool IsRegistry, bool IsDirectory,
    PortabilizationStage Stage, bool PresentAfterBothLaunches, bool OwnedWriterObserved)
{
    public string? ValueName { get; init; }
    public string? ValueKind { get; init; }
    public string? View { get; init; }
    public PortabilizationValueDisposition? ValueDisposition { get; init; }
    public string? OwnershipEvidence { get; init; }
}
public sealed record IsolatedProfileSynthesis(PortableProfile Profile,
    ImmutableArray<PortabilizationDecision> Findings, ImmutableArray<string> RedirectedLocations);

/// <summary>Closed automatic policy. Installer integration is never promoted to portable settings.</summary>
public static class PortabilizationPolicy
{
    private static readonly HashSet<string> Shared = new(StringComparer.OrdinalIgnoreCase)
    { "Microsoft", "Windows", "Classes", "CLSID", "TypeLib", "Policies", "CurrentVersion", "Uninstall",
      "Run", "RunOnce", "Installer", "Services", "FileExts", "RegisteredApplications", "Shell", "Temp", "Cache" };

    public static IsolatedProfileSynthesis Synthesize(string mainExecutable, string appName,
        IEnumerable<ObservedPortableSetting> observations)
    {
        var launcher = IniDocument.Empty;
        launcher.SetValue("Launch", "ProgramExecutable", "Payload\\" + mainExecutable.Replace('/', '\\'));
        launcher.SetValue("Launch", "DirectoryMoveOK", "yes");
        var executableParts = mainExecutable.Replace('\\', '/').Split('/');
        var executableParent = string.Join('\\', executableParts.Take(executableParts.Length - 1));
        launcher.SetValue("Launch", "WorkingDirectory", "%PAL:AppDir%\\Payload" + (string.IsNullOrEmpty(executableParent) ? "" : "\\" + executableParent));
        var accepted = new SortedSet<string>(StringComparer.OrdinalIgnoreCase);
        var findings = ImmutableArray.CreateBuilder<PortabilizationDecision>();
        var app = Identity(appName); var exe = Identity(System.IO.Path.GetFileNameWithoutExtension(mainExecutable));
        int registry = 0, directories = 0, excluded = 0;
        foreach (var item in observations)
        {
            var path = item.Path.Replace('/', '\\').TrimEnd('\\');
            var parts = path.Split('\\', StringSplitOptions.RemoveEmptyEntries);
            if (item.Stage != PortabilizationStage.CapturingRuntime || !item.PresentAfterBothLaunches || !item.OwnedWriterObserved
                || parts.Length < 2 || parts.Any(p => p is "." or ".." || p.Any(char.IsControl) || Shared.Contains(p))
                || parts.Skip(1).Any(p => p.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not (' ' or '-' or '_' or '.')))) { excluded++; continue; }
            if (item.IsRegistry && item.ValueDisposition != null)
            {
                var value = item.ValueName ?? ""; var valueIdentity = Identity(value);
                var owned = valueIdentity.Length >= 3 && ((app.Length >= 3 && valueIdentity.StartsWith(app, StringComparison.Ordinal))
                    || (exe.Length >= 3 && valueIdentity.StartsWith(exe, StringComparison.Ordinal)));
                if (!owned || parts.Length < 3 || !parts[0].Equals("HKCU", StringComparison.OrdinalIgnoreCase)
                    || !parts[1].Equals("Software", StringComparison.OrdinalIgnoreCase) || item.View != "Shared"
                    || item.ValueKind is not ("REG_SZ" or "REG_DWORD") || string.IsNullOrWhiteSpace(item.OwnershipEvidence)
                    || value.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not (' ' or '.' or '_' or '-')))
                { excluded++; continue; }
                if (!accepted.Add("value:" + path + "\\" + value)) continue;
                if (item.ValueDisposition == PortabilizationValueDisposition.Disposable)
                {
                    launcher.SetValue("Activate", "Registry", "true");
                    launcher.AppendEntry("RegistryValueBackupDelete", (launcher.Entries("RegistryValueBackupDelete").Count() + 1).ToString(System.Globalization.CultureInfo.InvariantCulture), path + "\\" + value);
                }
                else findings.Add(new("PersistentValueRecipe", "An explicitly documented exact owned value requires a closed checked recovery recipe; its neighboring shared values are not mapped as a whole key.", false));
                continue;
            }
            var leaf = Identity(parts[^1]);
            if (leaf.Length < 3 || (leaf != app && leaf != exe)) { excluded++; continue; }
            if (item.IsRegistry)
            {
                if (parts.Length is < 3 or > 4 || !parts[0].Equals("HKCU", StringComparison.OrdinalIgnoreCase)
                    || !parts[1].Equals("Software", StringComparison.OrdinalIgnoreCase)) { excluded++; continue; }
                if (!accepted.Add(path)) continue;
                launcher.SetValue("Activate", "Registry", "true");
                launcher.AppendEntry("RegistryKeys", "settings" + ++registry, path);
                // Values are saved/restored by PAL. Observed bytes are deliberately not written into RegistryValueWrite.
            }
            else
            {
                if (!item.IsDirectory || parts.Length is < 2 or > 3 || parts[0] is not ("%APPDATA%" or "%LOCALAPPDATA%")) { excluded++; continue; }
                if (!accepted.Add(path)) continue;
                launcher.AppendEntry("DirectoriesMove", "settings" + ++directories, path);
            }
        }
        if (excluded != 0) findings.Add(new("UnmappedSettings", "Some installation, shared, transient or unattributed locations were excluded from automatic data rules.", false));
        findings.Add(new("SeedDataExcluded", "Observed registry values and unrecognized file contents are not seeded into the package; application ownership alone does not establish that data is free of secrets.", false));
        return new(PortableProfileCodec.FromIniTexts(launcher.Serialize(), "", null, null, PortableExecutionKind.Pal),
            findings.ToImmutable(), accepted.ToImmutableArray());
    }

    public static IsolatedProfileSynthesis WithLegacyQtCaches(IsolatedProfileSynthesis synthesis, IEnumerable<string> prefixes)
    {
        var known = new[] { @"Qt Factory Cache 4.6\com.trolltech.Qt.QImageIOHandlerFactoryInterface:", "Qt Plugin Cache 4.6.false" };
        var selected = prefixes.Distinct(StringComparer.Ordinal).Where(prefix => known.Contains(prefix, StringComparer.Ordinal)).ToArray();
        if (selected.Length == 0) return synthesis;
        var launcher = IniDocument.Parse(synthesis.Profile.Launcher.Serialize());
        foreach (var prefix in selected) launcher.AppendEntry("QtKeysCleanup", (launcher.Entries("QtKeysCleanup").Count() + 1).ToString(System.Globalization.CultureInfo.InvariantCulture), prefix);
        return synthesis with { Profile = synthesis.Profile with { Launcher = launcher }, Findings = synthesis.Findings.Add(new("LegacyQtCache",
            "Only the exact observed Trolltech Qt4.6 package-path cache uses pinned PAL Qt cleanup; modern Qt or unrelated keys are not generalized into this rule.", false)) };
    }

    public static string Identity(string text) => new(text.Where(char.IsAsciiLetterOrDigit).Select(char.ToLowerInvariant).ToArray());

    /// <summary>Positive tiny preference schema, not a secret-name blacklist. Unknown keys or values reject the whole seed.</summary>
    public static bool IsSafePreferenceSeed(string extension, string text)
    {
        if (text.Length > 16384 || text.Any(c => c == '\0')) return false;
        if (extension.Equals(".ini", StringComparison.OrdinalIgnoreCase))
        {
            var document = IniDocument.Parse(text);
            var entries = document.AllEntries.ToArray();
            return document.ParseIssues.Count == 0 && document.Nodes.All(n => n is IniBlankLineNode or IniEntryNode
                    || n is IniSectionNode section && section.Name is "General" or "Appearance" or "Window")
                && entries.Length is > 0 and <= 32
                && entries.Select(e => e.Section + "\0" + e.Key).Distinct(StringComparer.OrdinalIgnoreCase).Count() == entries.Length
                && entries.All(e => e.Section is null or "General" or "Appearance" or "Window" && SafeValue(e.Key, e.Value));
        }
        if (extension.Equals(".json", StringComparison.OrdinalIgnoreCase))
        {
            try
            {
                using var document = JsonDocument.Parse(text, new JsonDocumentOptions { MaxDepth = 2 });
                if (document.RootElement.ValueKind != JsonValueKind.Object) return false;
                var properties = document.RootElement.EnumerateObject().ToArray();
                return properties.Length is > 0 and <= 32 && properties.Select(p => p.Name).Distinct(StringComparer.OrdinalIgnoreCase).Count() == properties.Length
                    && properties.All(p => p.Value.ValueKind is JsonValueKind.String or JsonValueKind.Number or JsonValueKind.True or JsonValueKind.False
                        && SafeValue(p.Name, p.Value.ValueKind == JsonValueKind.String ? p.Value.GetString()! : p.Value.GetRawText()));
            }
            catch (JsonException) { return false; }
        }
        return false;
    }

    private static bool SafeValue(string name, string value) => name.ToLowerInvariant() switch
    {
        "theme" => value is "light" or "dark" or "system",
        "language" => value is "en" or "en-US" or "system",
        "showtips" or "rememberwindowposition" => value is "true" or "false" or "0" or "1",
        "launchcount" => int.TryParse(value, System.Globalization.NumberStyles.None, System.Globalization.CultureInfo.InvariantCulture, out var count) && count is >= 0 and <= 1000000,
        "fontsize" => int.TryParse(value, out var font) && font is >= 8 and <= 72,
        "windowwidth" or "windowheight" => int.TryParse(value, out var size) && size is >= 100 and <= 16384,
        _ => false,
    };
}
