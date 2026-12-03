using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.Projects;

internal static class OwnedCompileCaptureChecks
{
    internal static void Run(string evidence, Action<string, bool> check)
    {
        var package = Path.Combine(evidence, "owned-compile-capture"); Directory.CreateDirectory(package);
        static TrustApproval Approval(ProjectDocumentDraft doc, string purpose) => new(doc.RelativePath,
            Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(doc.Text))), purpose);
        var included = new ProjectDocumentDraft("include", "App/AppInfo/Launcher/reviewed.nsh", "nsh", "DetailPrint \"inert captured include\"\r\n");
        var root = new ProjectDocumentDraft("custom", RuntimeSourcePolicy.LauncherPath, "nsh",
            "${SegmentFile}\r\n!include <LogicLib.nsh>\n${SegmentPrePrimary}\r\n!include \"reviewed.nsh\"\n!macroend\r\n");
        var input = new AppWrapInput(package, "Inert", "1", "App/bin/inert.exe", false, false, Path.Combine(package, "unused"),
            AuthoredDocuments: [root, included], RuntimeApprovals: [Approval(root, "launcher"), Approval(included, "source-include")]);
        var path = Path.Combine(package, PafLayout.LauncherCustomPath);
        foreach (var variant in new[] { "normal", "Prepared", "Applied", "PortableSaved", "Restored" })
        {
            var current = root with { Text = root.Text + "; inert compile variant " + variant + "\n" };
            var capturedInput = input with { AuthoredDocuments = new[] { current, included }, RuntimeApprovals = new[] { Approval(current, "launcher"), Approval(included, "source-include") } };
            var before = JsonSerializer.Serialize(capturedInput); int captures = 0;
            var captured = PortabilizationOwnedChecks.MaterializeOwnedCompileInput(() => { captures++; return capturedInput; });
            var expected = RuntimeSourcePolicy.Resolve(current, capturedInput.RuntimeApprovals!, capturedInput.AuthoredDocuments!);
            check("owned compile " + variant + " materializes exactly one reviewed capture without altering raw source or approvals",
                captures == 1 && ReferenceEquals(captured.Input, capturedInput) && captured.RawSource == current.Text
                && captured.EffectiveSource == expected && File.ReadAllText(path) == expected && JsonSerializer.Serialize(capturedInput) == before
                && !expected.Contains("!include", StringComparison.Ordinal) && expected.Contains("inert captured include", StringComparison.Ordinal)
                && !File.ReadAllBytes(path).AsSpan().StartsWith(Encoding.UTF8.Preamble));
        }
        foreach (var invalid in new[]
        {
            input with { AuthoredDocuments = new[] { root with { Text = root.Text + "; changed raw\n" }, included } },
            input with { AuthoredDocuments = new[] { root, included with { Text = included.Text + "; changed include\n" } } },
            input with { RuntimeApprovals = new[] { Approval(root, "launcher") } },
            input with { RuntimeApprovals = Array.Empty<TrustApproval>() }
        })
        {
            File.WriteAllText(path, "inert preexisting effective bytes"); bool refused = false;
            try { PortabilizationOwnedChecks.MaterializeOwnedCompileInput(() => invalid); }
            catch (UserInputException) { refused = true; }
            check("owned compile changed raw include or missing approval refuses before materialization",
                refused && File.ReadAllText(path) == "inert preexisting effective bytes");
        }
    }
}
