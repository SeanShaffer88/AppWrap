using System.Security.Cryptography;
using AppWrap.Core;
using AppWrap.Core.Projects;
using AppWrap.Core.BuildPlanning;
using AppWrap.Generators;

namespace AppWrap.Build;

/// <summary>Recognizes only this release's exact first-party guard paired with its embedded helper.</summary>
internal static class OwnedGuardSource
{
    internal static (ProjectDocumentDraft Source, IReadOnlyList<TrustApproval> Approvals, int OriginalLineOffset) UserSource(AppWrapInput input, ProjectDocumentDraft document)
    {
        if (!document.RelativePath.Equals(RuntimeSourcePolicy.InstallerPath, StringComparison.OrdinalIgnoreCase) && !document.RelativePath.Equals(RuntimeSourcePolicy.PluginInstallerPath, StringComparison.OrdinalIgnoreCase)) return (document, input.RuntimeApprovals ?? [], 0);
        var candidates = new List<AppWrapInput> { input };
        var main = input.MainExecutable.Replace('/', '\\');
        if (input.SourceKind == ProjectSourceKind.ExistingPafProject && main.StartsWith("App\\Payload\\", StringComparison.OrdinalIgnoreCase))
            candidates.Add(input with { SourceKind = ProjectSourceKind.RawApplicationFolder, MainExecutable = main[12..] });
        foreach (var candidate in candidates)
        {
            var prefix = UpgradeGuardGenerator.Generate(candidate, PortableBuild.PafGuardHelperPath) + "\n";
            var consumed = document.Text.StartsWith(prefix, StringComparison.Ordinal) ? prefix.Length : MatchOwnedEnvelope(prefix, document.Text);
            if (consumed == 0) continue;
            var helper = Path.Combine(input.SourceFolder, "Other", "Source", "AppWrap.UpgradeGuard.exe"); InputRules.SafePath(helper);
            if (!File.Exists(helper)) throw new UserInputException("The owned guard source has no matching embedded helper in the captured project.");
            using var embedded = typeof(OwnedGuardSource).Assembly.GetManifestResourceStream("AppWrap.UpgradeGuard.exe") ?? throw new UserInputException("The embedded guard helper is missing.");
            using var supplied = File.OpenRead(helper);
            if (!SHA256.HashData(embedded).SequenceEqual(SHA256.HashData(supplied))) throw new UserInputException("The existing PAF guard helper does not match this AppWrap release.");
            var source = document with { Text = document.Text[consumed..] };
            var wholeHash = BuildPlanningService.Hash(document.Text);
            var approvals = (input.RuntimeApprovals ?? []).Select(a => a.RelativePath.Equals(document.RelativePath, StringComparison.OrdinalIgnoreCase) && a.Sha256.Equals(wholeHash, StringComparison.OrdinalIgnoreCase) ? a with { Sha256 = BuildPlanningService.Hash(source.Text) } : a).ToArray();
            return (source, approvals, CapturedSourceClosure.NormalizeLines(document.Text[..consumed]).Count(c => c == '\n'));
        }
        return (document, input.RuntimeApprovals ?? [], 0);
    }
    internal static string Resolve(AppWrapInput input, ProjectDocumentDraft document)
        => ResolveWithOrigins(input, document).Text;
    internal static CapturedSourceText ResolveWithOrigins(AppWrapInput input, ProjectDocumentDraft document)
    {
        var user = UserSource(input, document);
        var expanded = RuntimeSourcePolicy.ResolveWithOrigins(user.Source, user.Approvals, input.AuthoredDocuments ?? []);
        return expanded with { Origins = expanded.Origins.Select(o => o.DocumentPath.Equals(CapturedSourceClosure.Normalize(document.RelativePath), StringComparison.OrdinalIgnoreCase) ? o with { OriginalLine = o.OriginalLine + user.OriginalLineOffset } : o).ToArray() };
    }
    internal static IEnumerable<BuildDiagnostic> Validate(AppWrapInput input, ProjectDocumentDraft document)
    {
        var user = UserSource(input, document);
        var diagnostics = RuntimeSourcePolicy.Validate(user.Source, user.Approvals, input.AuthoredDocuments ?? []).ToList();
        if (user.Source.Text.Length != document.Text.Length) diagnostics.Insert(0, new("OwnedGuardRegenerated", BuildDiagnosticSeverity.Information, "The recognized first-party guard envelope is replaced by a fresh guard for this exact plan. Only the separately reviewed user suffix is imported.", document.RelativePath, Effect: BuildDiagnosticEffect.Overridden));
        return diagnostics;
    }
    private static int MatchOwnedEnvelope(string expected, string original)
    {
        // No imported guard command is executed: every static envelope line must match,
        // the sole helper invocation is discarded, and generation emits the current plan's command.
        var expectedLines = expected.Replace("\r\n", "\n", StringComparison.Ordinal).TrimEnd('\n').Split('\n'); int offset = 0;
        for (var index = 0; index < expectedLines.Length; index++)
        {
            var expectedLine = expectedLines[index]; var end = original.IndexOf('\n', offset);
            if (end < 0) { if (index != expectedLines.Length - 1) return 0; end = original.Length; }
            var actual = original[offset..end].TrimEnd('\r');
            if (expectedLine.StartsWith("  ExecWait ", StringComparison.Ordinal))
            {
                if (!actual.StartsWith("  ExecWait \"$\\\"$PLUGINSDIR\\AppWrap.UpgradeGuard.exe$\\\" $\\\"$INSTDIR$\\\" ", StringComparison.Ordinal) || !actual.EndsWith("\" $R1", StringComparison.Ordinal)) return 0;
            }
            else if (actual != expectedLine) return 0;
            offset = end == original.Length ? end : end + 1;
        }
        return offset;
    }
}
