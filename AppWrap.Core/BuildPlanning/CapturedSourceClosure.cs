using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using AppWrap.Core.Projects;

namespace AppWrap.Core.BuildPlanning;

public sealed record SourceLineOrigin(int EffectiveLine, string DocumentPath, int OriginalLine);
public sealed record CapturedSourceText(string Text, IReadOnlyList<SourceLineOrigin> Origins);

/// <summary>Inlines finite, exact reviewed document captures. Compilers never resolve authored include paths.</summary>
public static class CapturedSourceClosure
{
    public const int MaximumDepth = 16;
    public const int MaximumDocuments = 128;
    public const int MaximumBytes = 4 * 1024 * 1024;
    public static string Expand(ProjectDocumentDraft root, IReadOnlyList<ProjectDocumentDraft> documents, IReadOnlyList<TrustApproval> approvals, bool inno)
        => ExpandWithOrigins(root, documents, approvals, inno).Text;
    public static CapturedSourceText ExpandWithOrigins(ProjectDocumentDraft root, IReadOnlyList<ProjectDocumentDraft> documents, IReadOnlyList<TrustApproval> approvals, bool inno)
    {
        if (documents.Count > 4096) throw new UserInputException("Too many captured authoring documents.");
        var byPath = new Dictionary<string, ProjectDocumentDraft>(StringComparer.OrdinalIgnoreCase);
        foreach (var document in documents)
        {
            var path = Normalize(document.RelativePath);
            if (!byPath.TryAdd(path, document)) throw new UserInputException("Duplicate captured include document: " + path);
        }
        var active = new HashSet<string>(StringComparer.OrdinalIgnoreCase); var count = 0; var bytes = 0;
        return Walk(root, 0);

        CapturedSourceText Walk(ProjectDocumentDraft document, int depth)
        {
            var path = Normalize(document.RelativePath);
            if (depth > MaximumDepth || ++count > MaximumDocuments) throw new UserInputException("Captured include closure exceeds its depth/document limit.");
            bytes = checked(bytes + Encoding.UTF8.GetByteCount(document.Text));
            if (bytes > MaximumBytes) throw new UserInputException("Captured include closure exceeds 4 MiB.");
            if (!active.Add(path)) throw new UserInputException("Captured include cycle: " + path);
            var result = new StringBuilder();
            var origins = new List<SourceLineOrigin>(); int effectiveLine = 1, originalLine = 0;
            try
            {
                foreach (var line in NormalizeLines(document.Text).Split('\n'))
                {
                    originalLine++;
                    var trimmed = line.Trim();
                    var prefix = inno ? "#include" : "!include";
                    if (!trimmed.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)) { result.AppendLine(line); origins.Add(new(effectiveLine++, path, originalLine)); continue; }
                    // Both pinned PAL and installer templates include this exact backend library before custom source.
                    // Omit the explicit backend import: no compiler search path or user override is consulted.
                    if (!inno && Regex.IsMatch(trimmed, @"^!include[ \t]+<LogicLib[.]nsh>[ \t]*(?:;.*)?$", RegexOptions.IgnoreCase | RegexOptions.CultureInvariant)) continue;
                    var match = Regex.Match(trimmed, inno ? "^#include[ \\t]+\"([^\"]+)\"[ \\t]*(?://.*)?$" : "^!include[ \\t]+\"([^\"]+)\"[ \\t]*(?:;.*)?$", RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);
                    if (!match.Success) throw new UserInputException("Includes must use a literal quoted captured relative document path: " + path);
                    var relative = match.Groups[1].Value.Replace('\\', '/');
                    if (relative.Contains(':') || relative.StartsWith('/') || relative.Any(char.IsControl) || relative.IndexOfAny(['$', '%', '*', '?', '{', '}']) >= 0)
                        throw new UserInputException("Dynamic, absolute and network includes are export-only: " + path);
                    var index = path.LastIndexOf('/');
                    var parent = index >= 0 ? path[..(index + 1)] : "";
                    var resolved = Normalize(parent + relative);
                    if (!byPath.TryGetValue(resolved, out var included)) throw new UserInputException("Include is not an explicit captured project document: " + resolved);
                    var hash = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(included.Text)));
                    if (!approvals.Any(a => Normalize(a.RelativePath).Equals(resolved, StringComparison.OrdinalIgnoreCase)
                        && a.Sha256.Equals(hash, StringComparison.OrdinalIgnoreCase) && a.Purpose == "source-include" && a.Scope == "RuntimeSource"))
                        throw new UserInputException("Review the exact captured include with purpose source-include and scope RuntimeSource: " + resolved);
                    var expanded = Walk(included, depth + 1);
                    foreach (var origin in expanded.Origins) origins.Add(origin with { EffectiveLine = origin.EffectiveLine + effectiveLine - 1 });
                    result.AppendLine(expanded.Text); effectiveLine += NormalizeLines(expanded.Text).Count(c => c == '\n') + 1;
                }
            }
            finally { active.Remove(path); }
            return new(result.ToString(), origins.AsReadOnly());
        }
    }
    public static string NormalizeLines(string text) => text.Replace("\r\n", "\n", StringComparison.Ordinal).Replace('\r', '\n');
    public static string Normalize(string path)
    {
        path = path.Replace('\\', '/');
        if (path.Length == 0 || path.Length > 1024 || path.StartsWith('/') || path.Contains(':') || path.Any(char.IsControl)) throw new UserInputException("Captured source paths must be project relative.");
        var parts = new List<string>();
        foreach (var part in path.Split('/'))
        {
            if (part.Length == 0 || part == ".") continue;
            if (part == "..") { if (parts.Count == 0) throw new UserInputException("Include escaped the captured project."); parts.RemoveAt(parts.Count - 1); }
            else
            {
                if (part.EndsWith(' ') || part.EndsWith('.') || part.IndexOfAny(['*', '?', '"', '<', '>', '|']) >= 0)
                    throw new UserInputException("Captured source paths must not use ambiguous Windows names.");
                parts.Add(part);
            }
        }
        if (parts.Count == 0) throw new UserInputException("Captured source must name a document.");
        return string.Join('/', parts);
    }
}
