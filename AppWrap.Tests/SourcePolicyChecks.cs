using System.Security.Cryptography;
using System.Text;
using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Projects;
using AppWrap.Generators;

/// <summary>Authored regression cases; invocation is deferred until all implementation is complete.</summary>
internal static class SourcePolicyChecks
{
    public static void Run(string evidence, Action<string, bool> check)
    {
        TrustApproval Approval(ProjectDocumentDraft doc, string purpose) => new(doc.RelativePath,
            Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(doc.Text))), purpose);
        bool Rejected(ProjectDocumentDraft doc) => RuntimeSourcePolicy.Validate(doc, [Approval(doc, "installer")]).Any(d => d.Severity == BuildDiagnosticSeverity.Error);
        var safe = new ProjectDocumentDraft("installer", RuntimeSourcePolicy.InstallerPath, "nsh", "!macro CustomCodePreInstall\nDetailPrint \"Runtime fixture\"\n!macroend\n");
        check("reviewed installer runtime hook is used", !Rejected(safe));
        check("empty source has no review friction", !RuntimeSourcePolicy.Validate(safe with { Text = " ; comment only\r\n" }, []).Any());
        foreach (var forbidden in new[] { "!system calc", "!execute calc", "!packhdr x y", "!finalize calc", "OutFile \"outside.exe\"", "File \"C:\\private\"", "Icon \"C:\\private.ico\"", "!define Indirect '!system calc'", "DetailPrint \"$%USERPROFILE%\"" })
            check("compile-time source is refused: " + forbidden.Split(' ')[0], Rejected(safe with { Text = "!macro CustomCodePreInstall\n" + forbidden + "\n!macroend" }));
        check("standalone CR cannot hide compiler directive", Rejected(safe with { Text = "; comment\r!system calc" }));
        check("reserved firstparty guard cannot be replaced", Rejected(safe with { Text = "!macro AppWrapPreMutation\n!macroend" }));
        var include = new ProjectDocumentDraft("include", "Other/Source/Includes/runtime.nsh", "nsh", "DetailPrint \"Captured runtime\"");
        var withInclude = safe with { Text = "!macro CustomCodePreInstall\n!include \"Includes/runtime.nsh\"\n!macroend" };
        var approved = new[] { Approval(withInclude, "installer"), Approval(include, "source-include") };
        var expanded = RuntimeSourcePolicy.Resolve(withInclude, approved, [withInclude, include]);
        check("captured include compiles only its expanded reviewed bytes", expanded.Contains("Captured runtime") && !expanded.Contains("!include"));
        check("changed transitive include invalidates review", RuntimeSourcePolicy.Validate(withInclude, approved, [withInclude, include with { Text = "!system calc" }]).Any(d => d.Code == "RuntimeIncludeClosure"));
        var cycle = include with { Text = "!include \"runtime.nsh\"" };
        check("include cycles are refused", RuntimeSourcePolicy.Validate(withInclude, [Approval(withInclude, "installer"), Approval(cycle, "source-include")], [withInclude, cycle]).Any(d => d.Code == "RuntimeIncludeClosure"));
        var launcher = new ProjectDocumentDraft("launcher", RuntimeSourcePolicy.LauncherPath, "nsh", "${SegmentFile}\n${SegmentPreExecPrimary}\nDetailPrint \"PAL runtime\"\n!macroend");
        check("pinned PAL segment consumer is supported", !RuntimeSourcePolicy.Validate(launcher, [Approval(launcher, "launcher")]).Any(d => d.Severity == BuildDiagnosticSeverity.Error));
        var logic = safe with { Text = "!include <LogicLib.nsh>\n!macro CustomCodePreInstall\n${If} ${Errors}\nClearErrors\n${EndIf}\n!macroend" };
        check("pinned LogicLib runtime syntax uses no compiler path search", !RuntimeSourcePolicy.Validate(logic, [Approval(logic, "installer")]).Any(d => d.Severity == BuildDiagnosticSeverity.Error)
            && !RuntimeSourcePolicy.Resolve(logic, [Approval(logic, "installer")], [logic]).Contains("!include"));
        foreach (var expression in new[] { "${If} \"\" Cmd '!appendfile \"C:\\outside.txt\"'", "${If} \"x\" _Cmd \"payload\"", "${IfThen} \"x\" == \"x\" !system", "${If} \"` !appendfile x `\" == \"x\"", "${If} $0 == \"${Cmd}\"", "${If} \"$%TEMP%\" == \"x\"" })
            check("LogicLib indirect emitter/operand escape is refused", Rejected(safe with { Text = "!macro CustomCodePreInstall\n" + expression + "\n${EndIf}\n!macroend" }));
        var comparison = safe with { Text = "!macro CustomCodePreInstall\n${If} $0 == \"safe literal\"\nDetailPrint \"safe comparison\"\n${EndIf}\n!macroend" };
        check("closed reviewed LogicLib comparison remains available", !Rejected(comparison));
        var work = Path.Combine(evidence, "source-policy");
        var profile = new StandardSetupProfile { ScriptText = "[Setup]\nAppPublisher=Fixture\nOutputDir=C:\\outside\n[Files]\nSource: \"bin\\*\"; DestDir: \"{app}\"; Flags: recursesubdirs\n[Code]\nprocedure InitializeWizard;\nbegin\nLog('Reviewed runtime');\nend;" };
        var review = StandardSetupSourcePolicy.ReviewDocument(profile);
        var input = new AppWrapInput(work, "Fixture", "1.0", "fixture.exe", true, false, Path.Combine(work, "output.exe"),
            StandardSetup: profile, RuntimeApprovals: [Approval(review, "standard-setup")]);
        check("standard reviewed profile permits captured sources/runtime Pascal", !StandardSetupSourcePolicy.Validate(input).Any(d => d.Severity == BuildDiagnosticSeverity.Error));
        var baseline = "[Setup]\nAppId=OwnedFixture\nAppName=Fixture\nAppVersion=1.0\nOutputDir=owned\nOutputBaseFilename=package\n[Files]\nSource: \"generated\"; DestDir: \"{app}\"\n[Code]\nprocedure InitializeWizard;\nbegin\nend;";
        var resolved = StandardSetupResolver.Resolve(input, baseline, Path.Combine(work, "captured"), Path.Combine(work, "owned-output"));
        check("standard output cannot redirect publication", !resolved.Contains("OutputDir=C:\\outside") && resolved.Contains("OutputBaseFilename=package") && resolved.Contains("owned-output"));
        check("runtime events retain generated handlers", resolved.Contains("<event('InitializeWizard')>") && resolved.Contains("AWBaseInitializeWizard") && resolved.Contains("Reviewed runtime"));
        foreach (var script in new[] { "[Setup]\nSignTool=cmd /c calc", "[Code]\n#expr Exec('calc')", "[Files]\nSource: \"..\\private\"; DestDir: \"{app}\"", "[Code]\n; comment\r#expr Exec('calc')", "[Code]\n{$I private.pas}" })
        {
            var dangerous = new StandardSetupProfile { ScriptText = script };
            var unsafeInput = input with { StandardSetup = dangerous, RuntimeApprovals = [Approval(StandardSetupSourcePolicy.ReviewDocument(dangerous), "standard-setup")] };
            check("standard closed policy refuses compiler escape", StandardSetupSourcePolicy.Validate(unsafeInput).Any(d => d.Severity == BuildDiagnosticSeverity.Error));
        }
        foreach (var flag in new[] { "external", "issigverify", "sign", "signonce", "signcheck" })
        {
            var tabbed = new StandardSetupProfile { ScriptText = "[Files]\nSource: \"bin\\*\"; DestDir: \"{app}\"; Flags: ignoreversion\t" + flag };
            check("tab-separated compiler file effects are refused: " + flag, StandardSetupSourcePolicy.Validate(input with { StandardSetup = tabbed,
                RuntimeApprovals = [Approval(StandardSetupSourcePolicy.ReviewDocument(tabbed), "standard-setup")] }).Any(d => d.Code == "StandardCompileSigning"));
        }
        var includedSetup = new ProjectDocumentDraft("standard-include", "Other/Source/Includes/setup.iss", "iss", "[Setup]\nAppPublisher=Captured include");
        var includeProfile = new StandardSetupProfile { ScriptText = "#include \"Includes/setup.iss\"" };
        var includeInput = input with { StandardSetup = includeProfile, AuthoredDocuments = [includedSetup],
            RuntimeApprovals = [Approval(StandardSetupSourcePolicy.ReviewDocument(includeProfile), "standard-setup"), Approval(includedSetup, "source-include")] };
        check("standard local includes are expanded and independently reviewed", !StandardSetupSourcePolicy.Validate(includeInput).Any(d => d.Severity == BuildDiagnosticSeverity.Error)
            && StandardSetupResolver.Resolve(includeInput, baseline, Path.Combine(work, "captured"), Path.Combine(work, "owned-output")).Contains("AppPublisher=Captured include"));
        profile.RuntimePascal = "procedure ExtraRuntime; begin end;";
        check("structured/runtime profile edits invalidate standard review", StandardSetupSourcePolicy.Validate(input).Any(d => d.Code == "StandardSourceReviewRequired"));
    }
}
