using System.Text;
using System.Text.RegularExpressions;
using AppWrap.Core;
using AppWrap.Core.BuildPlanning;

namespace AppWrap.Generators;

/// <summary>Combines reviewed expert inputs with generated publication identities and runtime startup handlers.</summary>
public static class StandardSetupResolver
{
    public static string Resolve(AppWrapInput input, string generatedBaseline, string capturedPayload, string outputFolder, ICollection<SourceLineOrigin>? sourceMap = null)
    {
        var profile = input.StandardSetup;
        if (profile is null || !StandardSetupSourcePolicy.HasContent(profile)) return generatedBaseline;
        var diagnostics = StandardSetupSourcePolicy.Validate(input);
        if (diagnostics.Any(d => d.Severity == BuildDiagnosticSeverity.Error))
            throw new UserInputException(string.Join("\n", diagnostics.Where(d => d.Severity == BuildDiagnosticSeverity.Error).Select(d => d.Code + ": " + d.Message)));
        var baseline = StandardSetupSourcePolicy.ParseSections(generatedBaseline).ToList();
        var authored = StandardSetupSourcePolicy.ComposeSections(input);
        var result = new StringBuilder();
        var effectiveLine = 1;
        void Append(string line, SourceLineOrigin? origin = null)
        {
            if (origin != null) sourceMap?.Add(origin with { EffectiveLine = effectiveLine });
            result.AppendLine(line); effectiveLine += CapturedSourceClosure.NormalizeLines(line).Count(c => c == '\n') + 1;
        }
        var baselineSetup = baseline.Single(s => s.Name.Equals("Setup", StringComparison.OrdinalIgnoreCase));
        var setup = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var line in baselineSetup.Lines) ReadSetup(line, setup);
        foreach (var section in authored.Where(s => s.Name.Equals("Setup", StringComparison.OrdinalIgnoreCase)))
            foreach (var line in section.Lines)
            {
                var split = line.IndexOf('='); if (split < 1 || line.TrimStart().StartsWith(';')) continue;
                var key = line[..split].Trim(); var value = line[(split + 1)..].Trim();
                if (StandardSetupSourcePolicy.OwnedSetupKeys.Contains(key)) continue;
                if (StandardSetupSourcePolicy.AssetSetupKeys.Contains(key))
                    value = key.Equals("SetupIconFile", StringComparison.OrdinalIgnoreCase) && input.SetupIconPath is { Length: > 0 } icon
                        ? InnoSetupGenerator.Literal(icon) : CapturedPath(capturedPayload, value);
                setup[key] = value;
            }
        setup["SourceDir"] = InnoSetupGenerator.Literal(capturedPayload);
        setup["OutputDir"] = InnoSetupGenerator.Literal(outputFolder);
        setup["OutputBaseFilename"] = "package";
        setup["Output"] = "yes";
        if (input.SetupIconPath is { Length: > 0 } setupIcon) setup["SetupIconFile"] = InnoSetupGenerator.Literal(setupIcon);
        Append("[Setup]");
        foreach (var (key, value) in setup) Append(key + "=" + value); // Merged/guarded fields use generated-source fallback.
        var names = baseline.Where(s => !s.Name.Equals("Setup", StringComparison.OrdinalIgnoreCase) && !s.Name.Equals("Code", StringComparison.OrdinalIgnoreCase)).Select(s => s.Name)
            .Concat(authored.Where(s => !s.Name.Equals("Setup", StringComparison.OrdinalIgnoreCase) && !s.Name.Equals("Code", StringComparison.OrdinalIgnoreCase)).Select(s => s.Name))
            .Distinct(StringComparer.OrdinalIgnoreCase);
        foreach (var name in names)
        {
            // Expert sections replace their guided counterpart explicitly; absent sections keep guided defaults.
            var selected = authored.Where(s => s.Name.Equals(name, StringComparison.OrdinalIgnoreCase)).ToArray();
            var own = selected.Length != 0;
            if (!own) selected = baseline.Where(s => s.Name.Equals(name, StringComparison.OrdinalIgnoreCase)).ToArray();
            Append("[" + name + "]");
            foreach (var section in selected)
                for (var index = 0; index < section.Lines.Count; index++)
                {
                    var line = section.Lines[index]; var rewritten = own ? RewriteEntry(name, line, capturedPayload) : line;
                    Append(rewritten, own && rewritten == line && section.Origins is { } origins && index < origins.Count ? origins[index] : null);
                }
        }
        Append("[Code]");
        var code = string.Join("\n", baseline.Where(s => s.Name.Equals("Code", StringComparison.OrdinalIgnoreCase)).SelectMany(s => s.Lines));
        // Trusted generated event handlers run alongside user event implementations via official Inno event attributes.
        var events = "InitializeWizard|CurPageChanged|NextButtonClick|CurStepChanged|RegisterPreviousData|InitializeUninstall|CurUninstallStepChanged";
        code = Regex.Replace(code, @"(?m)^([ \t]*)(procedure|function) (" + events + @")(?=[(;:])", match =>
            match.Groups[1].Value + "<event('" + match.Groups[3].Value + "')>\n" + match.Groups[1].Value + match.Groups[2].Value + " AWBase" + match.Groups[3].Value,
            RegexOptions.CultureInvariant);
        Append(code);
        foreach (var section in authored.Where(s => s.Name.Equals("Code", StringComparison.OrdinalIgnoreCase)))
            for (var index = 0; index < section.Lines.Count; index++) Append(section.Lines[index], section.Origins is { } origins && index < origins.Count ? origins[index] : null);
        return result.ToString();
    }

    private static void ReadSetup(string line, Dictionary<string, string> setup)
    {
        var split = line.IndexOf('=');
        if (split > 0 && !line.TrimStart().StartsWith(';')) setup[line[..split].Trim()] = line[(split + 1)..].Trim();
    }
    private static string CapturedPath(string payload, string value)
    {
        value = StandardSetupSourcePolicy.Unquote(value.Trim());
        if (!StandardSetupSourcePolicy.IsCapturedRelative(value)) throw new UserInputException("Compiler input is outside the captured payload: " + value);
        var full = Path.GetFullPath(Path.Combine(payload, value.Replace('\\', Path.DirectorySeparatorChar)));
        if (!InputRules.IsWithin(full, payload)) throw new UserInputException("Compiler input escaped the captured payload.");
        return InnoSetupGenerator.Literal(full);
    }
    private static string RewriteEntry(string section, string line, string payload)
    {
        if (line.Trim().Length == 0 || line.TrimStart().StartsWith(';')) return line;
        if (!section.Equals("Files", StringComparison.OrdinalIgnoreCase) && !section.Equals("Languages", StringComparison.OrdinalIgnoreCase)) return line;
        var fields = StandardSetupSourcePolicy.ParseFields(line).ToDictionary(pair => pair.Key, pair => pair.Value, StringComparer.OrdinalIgnoreCase);
        foreach (var key in section.Equals("Files", StringComparison.OrdinalIgnoreCase) ? new[] { "Source" } : new[] { "MessagesFile", "LicenseFile", "InfoBeforeFile", "InfoAfterFile" })
            if (fields.TryGetValue(key, out var value)) fields[key] = CapturedPath(payload, value);
        return string.Join("; ", fields.Select(pair => pair.Key + ": \"" + pair.Value.Replace("\"", "\"\"", StringComparison.Ordinal) + "\""));
    }
}
