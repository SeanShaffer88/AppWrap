using System.Security.Cryptography;
using System.Text;
using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Projects;

internal static class CompilerEvidenceChecks
{
    public static void Run(string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "compiler-evidence-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var include = new ProjectDocumentDraft("include", "Other/Source/part.nsh", "nsh", "DetailPrint included");
        var source = new ProjectDocumentDraft("root", "Other/Source/Custom.nsh", "nsh", "!include \"part.nsh\"\nDetailPrint root");
        var grant = new TrustApproval(include.RelativePath, Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(include.Text))), "source-include");
        var expanded = CapturedSourceClosure.ExpandWithOrigins(source, [source, include], [grant], false);
        var includedLine = expanded.Origins.Single(o => o.DocumentPath == include.RelativePath && o.OriginalLine == 1);
        check("Captured include carries deterministic original line", CapturedSourceClosure.NormalizeLines(expanded.Text).Split('\n')[includedLine.EffectiveLine - 1] == "DetailPrint included");
        var effective = Path.Combine(root, "package.iss"); File.WriteAllText(effective, "copied\ngenerated");
        CompilerFailureEvidence.Register(root, effective, effective, [new(1, "Other/Source/AppWrapSetup.iss", 3)], [new("setup", "Other/Source/AppWrapSetup.iss", "iss", "one\ntwo\ncopied")]);
        var error = new BuildFailureException("fixture compiler failure", "package.iss: line 1\npackage.iss: line 2\nC:\\unrelated\\secret.iss: line 99");
        var state = Path.Combine(root, "state"); CompilerFailureEvidence.Preserve(state, root, error);
        check("Compiler failure reports exact copied line and generated fallback", error.Details.Contains("Exact copied authoring/include line:") && error.Details.Contains("generated/transformed; no original-line claim"));
        var retained = Directory.GetDirectories(Path.Combine(state, "CompilerFailures")).Single();
        check("Failure evidence copies only declared effective and authoring sources", Directory.GetFiles(retained).Length == 3 && !Directory.GetFiles(retained).Any(p => p.Contains("secret")));
        var oversized = Path.Combine(root, "oversized.iss"); using (var file = File.Create(oversized)) file.SetLength(16 * 1024 * 1024 + 1);
        var refused = false; try { CompilerFailureEvidence.Register(root, oversized, oversized); } catch (UserInputException) { refused = true; }
        check("Compiler evidence rejects oversized source before copying", refused);
        foreach (var invalid in new[] { "{\"allowedOutputs\":null}", "{\"allowedSourceRoots\":null}", "{\"allowedOutputRoots\":[null]}" })
        { var invalidRefused = false; try { OrganizationBuildPolicy.Parse(invalid); } catch (UserInputException) { invalidRefused = true; } check("Null organization policy shape is actionable validation", invalidRefused); }
        var projectSource = Path.Combine(root, "app"); Directory.CreateDirectory(projectSource);
        var session = ProjectSession.Open(projectSource); session.Authoring.PolicyPath = "policy.json";
        var originalRoot = session.Root; var originalPath = session.ProjectFilePath; var originalSource = session.Authoring.SourceFolder;
        var blockedParent = Path.Combine(root, "file-not-directory"); File.WriteAllText(blockedParent, "inert");
        var saveRefused = false; try { session.SaveAs(Path.Combine(blockedParent, "project.json")); } catch (IOException) { saveRefused = true; }
        check("Failed SaveAs preserves session identity and relative configuration", saveRefused && session.Root == originalRoot && session.ProjectFilePath == originalPath && session.Authoring.PolicyPath == "policy.json" && session.Authoring.SourceFolder == originalSource);
        var snapshot = session.CreateSnapshot();
        var policyInput = new AppWrapInput(projectSource, "Fixture", "1", "app.exe", false, false, Path.Combine(root, "out.exe"), StandardSetup: new() { RuntimePascal = "procedure Fetch; begin end;" });
        var policy = OrganizationBuildPolicy.Parse("{\"allowRuntimeDownloads\":false,\"allowRuntimeCustomSource\":true}");
        check("Download prohibition cannot be bypassed by reviewed custom runtime source", policy.Validate(snapshot, [policyInput], 0).Any(d => d.Severity == BuildDiagnosticSeverity.Error));
    }
}
