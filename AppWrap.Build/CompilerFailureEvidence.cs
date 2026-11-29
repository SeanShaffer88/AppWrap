using System.Text.Json;
using System.Text.RegularExpressions;
using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Projects;

namespace AppWrap.Build;

internal sealed record CompilerSourceEntry(string EffectivePath, string CapturedName, IReadOnlyList<SourceLineOrigin> Origins);
internal sealed record CompilerAuthoringEntry(string DocumentPath, string CapturedName);
internal sealed record CompilerSourceRegistry(IReadOnlyList<CompilerSourceEntry> Sources, IReadOnlyList<CompilerAuthoringEntry> Documents);

/// <summary>Deterministic copied-line origins plus inspectable effective-source fallback. No text matching heuristics.</summary>
internal static class CompilerFailureEvidence
{
    private const string RegistryName = "compiler-sources.json";
    internal const long MaximumBytes = 32 * 1024 * 1024;
    internal const int MaximumFiles = 128;
    internal static void Register(string stage, string effectivePath, string sourceBytesPath, IReadOnlyList<SourceLineOrigin>? origins = null, IEnumerable<ProjectDocumentDraft>? documents = null)
    {
        InputRules.SafePath(stage); InputRules.SafePath(sourceBytesPath);
        if (new FileInfo(sourceBytesPath).Length > 16 * 1024 * 1024) throw new UserInputException("Compiler diagnostic source exceeds its bounded capture limit.");
        var directory = Path.Combine(stage, "compiler-evidence"); Directory.CreateDirectory(directory);
        var registryPath = Path.Combine(directory, RegistryName);
        var registry = File.Exists(registryPath) ? ReadRegistry(registryPath) : new([], []);
        var sources = registry.Sources.ToList(); var capturedDocuments = registry.Documents.ToList();
        CheckBudget(directory, new FileInfo(sourceBytesPath).Length);
        var name = "effective-" + sources.Count + "-" + Path.GetFileName(effectivePath);
        File.Copy(sourceBytesPath, Path.Combine(directory, name), overwrite: false);
        sources.Add(new(Path.GetFullPath(effectivePath), name, origins ?? []));
        var needed = (origins ?? []).Select(o => o.DocumentPath).ToHashSet(StringComparer.OrdinalIgnoreCase);
        foreach (var document in (documents ?? []).Where(d => needed.Contains(d.RelativePath.Replace('\\', '/'))))
        {
            var index = capturedDocuments.FindIndex(d => d.DocumentPath.Equals(document.RelativePath, StringComparison.OrdinalIgnoreCase));
            if (index >= 0 && File.ReadAllText(Path.Combine(directory, SafeName(capturedDocuments[index].CapturedName))) == document.Text) continue;
            var extension = Path.GetExtension(document.RelativePath); if (!Regex.IsMatch(extension, @"^[.][A-Za-z0-9]{1,8}$", RegexOptions.CultureInvariant)) extension = ".txt";
            var file = "authored-" + Guid.NewGuid().ToString("N") + extension;
            if (System.Text.Encoding.UTF8.GetByteCount(document.Text) > CapturedSourceClosure.MaximumBytes) throw new UserInputException("Compiler authoring diagnostic exceeds 4 MiB.");
            CheckBudget(directory, System.Text.Encoding.UTF8.GetByteCount(document.Text));
            using (var output = new FileStream(Path.Combine(directory, file), FileMode.CreateNew, FileAccess.Write, FileShare.None)) { var bytes = System.Text.Encoding.UTF8.GetBytes(document.Text); output.Write(bytes); }
            if (index < 0) capturedDocuments.Add(new(document.RelativePath, file)); else capturedDocuments[index] = new(document.RelativePath, file);
        }
        var json = JsonSerializer.SerializeToUtf8Bytes(new CompilerSourceRegistry(sources, capturedDocuments), new JsonSerializerOptions { WriteIndented = true });
        if (json.Length > 8 * 1024 * 1024) throw new UserInputException("Compiler source map exceeds 8 MiB.");
        CheckBudget(directory, json.Length); var pending = Path.Combine(directory, "registry-" + Guid.NewGuid().ToString("N") + ".tmp");
        using (var stream = new FileStream(pending, FileMode.CreateNew, FileAccess.Write, FileShare.None)) { stream.Write(json); stream.Flush(true); }
        File.Move(pending, registryPath, overwrite: true);
    }
    internal static void Preserve(string stateDirectory, string stage, BuildFailureException error)
    {
        var directory = Path.Combine(stage, "compiler-evidence"); var registryPath = Path.Combine(directory, RegistryName);
        if (!File.Exists(registryPath)) return;
        string? destination = null;
        try
        {
            var registry = ReadRegistry(registryPath);
            CheckBudget(directory, 0);
            destination = Path.Combine(stateDirectory, "CompilerFailures", Guid.NewGuid().ToString("N")); InputRules.SafePath(destination); Directory.CreateDirectory(destination);
            foreach (var source in registry.Sources) File.Copy(Path.Combine(directory, SafeName(source.CapturedName)), Path.Combine(destination, SafeName(source.CapturedName)), overwrite: false);
            foreach (var document in registry.Documents) File.Copy(Path.Combine(directory, SafeName(document.CapturedName)), Path.Combine(destination, SafeName(document.CapturedName)), overwrite: false);
            File.Copy(registryPath, Path.Combine(destination, RegistryName));
            var locations = new List<object>(); var details = new List<string> { "Effective compiler sources and deterministic copy maps retained at: " + destination };
            foreach (var source in registry.Sources)
            {
                var basename = Path.GetFileName(source.EffectivePath);
                foreach (Match match in Regex.Matches(error.Details, @"(?im)^.*(?:line[ :]+(?<before>[0-9]+).*|on line[ :]+(?<after>[0-9]+).*)$", RegexOptions.CultureInvariant))
                {
                    if (!match.Value.Contains(source.EffectivePath, StringComparison.OrdinalIgnoreCase) && (!match.Value.Contains(basename, StringComparison.OrdinalIgnoreCase) || registry.Sources.Count(s => Path.GetFileName(s.EffectivePath).Equals(basename, StringComparison.OrdinalIgnoreCase)) != 1)) continue;
                    var number = match.Groups["before"].Success ? match.Groups["before"].Value : match.Groups["after"].Value;
                    if (!int.TryParse(number, out var line) || line < 1) continue;
                    var origin = source.Origins.SingleOrDefault(o => o.EffectiveLine == line);
                    var authored = origin == null ? null : registry.Documents.SingleOrDefault(d => d.DocumentPath.Equals(origin.DocumentPath, StringComparison.OrdinalIgnoreCase));
                    var effective = Path.Combine(destination, source.CapturedName);
                    var original = authored == null ? null : Path.Combine(destination, authored.CapturedName);
                    locations.Add(new { effectiveFile = effective, effectiveLine = line, originFile = original, originLine = origin?.OriginalLine, mapping = original == null ? "GeneratedOrTransformed" : "ExactCopiedLine" });
                    details.Add(original == null ? $"Effective source: {effective}:{line} (generated/transformed; no original-line claim)." : $"Exact copied authoring/include line: {original}:{origin!.OriginalLine}; effective source: {effective}:{line}.");
                }
            }
            error.Data["AppWrap.CompilerSources"] = new { directory = destination, locations };
            error.AppendDetails(string.Join("\n", details));
        }
        catch (Exception evidenceError) when (evidenceError is IOException or UnauthorizedAccessException or UserInputException or JsonException)
        {
            error.AppendDetails("Compiler source evidence could not be fully preserved: " + evidenceError.Message + (destination == null ? "" : "\nPartial owned diagnostic folder: " + destination));
            if (destination != null) { error.Data["AppWrap.CompilerSources"] = new { directory = destination, incomplete = true }; OperationCleanup.Attach(error, new("Incomplete", [destination], [evidenceError.Message])); }
        }
    }
    private static string SafeName(string name)
    {
        if (string.IsNullOrWhiteSpace(name) || Path.GetFileName(name) != name || name.IndexOfAny(['/', '\\', ':']) >= 0 || name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0 || name is "." or "..") throw new UserInputException("Compiler diagnostic registry has an unsafe captured filename.");
        PackageNaming.ValidateName(name);
        return name;
    }
    private static CompilerSourceRegistry ReadRegistry(string path)
    {
        InputRules.SafePath(path); using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
        if (stream.Length > 8 * 1024 * 1024) throw new UserInputException("Compiler source map exceeds 8 MiB.");
        var registry = JsonSerializer.Deserialize<CompilerSourceRegistry>(stream) ?? throw new UserInputException("Compiler source registry is empty.");
        if (registry.Sources == null || registry.Documents == null || registry.Sources.Count + registry.Documents.Count > MaximumFiles) throw new UserInputException("Compiler source registry exceeds its declared shape/count limit.");
        foreach (var source in registry.Sources)
        {
            if (source == null || string.IsNullOrWhiteSpace(source.EffectivePath) || source.Origins == null || source.Origins.Any(o => o == null || o.EffectiveLine < 1 || o.OriginalLine < 1 || string.IsNullOrWhiteSpace(o.DocumentPath)) || source.Origins.Select(o => o.EffectiveLine).Distinct().Count() != source.Origins.Count) throw new UserInputException("Compiler source mapping has an invalid source/line shape.");
            _ = SafeName(source.CapturedName);
        }
        foreach (var document in registry.Documents) { if (document == null || string.IsNullOrWhiteSpace(document.DocumentPath)) throw new UserInputException("Compiler authoring registry is invalid."); _ = SafeName(document.CapturedName); }
        return registry;
    }
    private static void CheckBudget(string directory, long addition)
    {
        long bytes = addition; int count = 0;
        foreach (var file in Directory.EnumerateFiles(directory))
        { InputRules.SafePath(file); if (++count > MaximumFiles || (bytes += new FileInfo(file).Length) > MaximumBytes) throw new UserInputException("Compiler diagnostics exceed their 128-file/32-MiB local limit."); }
        if (count >= MaximumFiles || bytes > MaximumBytes) throw new UserInputException("Compiler diagnostics exceed their local capture budget.");
    }
}
