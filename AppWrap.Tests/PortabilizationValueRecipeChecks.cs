using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Projects;

/// <summary>Deferred source/frame regressions. Runtime phase faults use the separate explicitly owned SDK fixture;
/// these checks do not assert that generated NSIS executed or restored a live host value.</summary>
internal static class PortabilizationValueRecipeChecks
{
    public static void Run(Action<string, bool> check)
    {
        var rule = new PortabilizationValueRule(@"HKCU\Software\OriginalFixture\Shared", "SharedSetting", "REG_SZ", "Shared",
            PortabilizationValueDisposition.Persistent, "Explicit original fixture persistent value review.");
        var artifact = PortabilizationValueRecipe.Generate([rule], "OriginalFixture");
        var again = PortabilizationValueRecipe.Generate([rule with { }], "OriginalFixture");
        check("persistent recipe generation is deterministic and returns exact private storage metadata",
            artifact.Identity == again.Identity && artifact.PreExecPrimaryBody == again.PreExecPrimaryBody && artifact.PostPrimaryBody == again.PostPrimaryBody
            && artifact.Storage.Count == 1 && artifact.RuntimeDataRelativePaths.Count == 3 && artifact.Storage[0].CurrentRelativePath.EndsWith("/current.ini", StringComparison.Ordinal));
        var empty = PortabilizationValueRecipe.Generate([], "OriginalFixture");
        check("empty persistent rule list yields a stable identity and empty composable fragments",
            empty.Identity == PortabilizationValueRecipe.Generate([], "OriginalFixture").Identity && empty.PreExecPrimaryBody == "" && empty.PostPrimaryBody == "" && empty.Storage.Count == 0);
        check("empty persistent rules retain the readonly early removed-rule recovery guard",
            empty.PrePrimaryGuardBody.Contains("journal.ini", StringComparison.Ordinal) && empty.PrePrimaryGuardBody.Contains("pending.ini", StringComparison.Ordinal)
            && !empty.PrePrimaryGuardBody.Contains("SetEnvironmentVariable", StringComparison.Ordinal) && !empty.PrePrimaryGuardBody.Contains("Crypt", StringComparison.Ordinal)
            && !empty.PrePrimaryGuardBody.Contains("CreateDirectory", StringComparison.Ordinal) && !empty.PrePrimaryGuardBody.Contains("RegSetValue", StringComparison.Ordinal));
        check("long canonical application identities remain accepted for parent-only composition", PortabilizationValueRecipe.Generate([], new string('A', 100)).Identity.Length == 64);
        check("active-rule pending frame refuses in the early barrier before the active-ID journal allowance",
            artifact.PrePrimaryGuardBody.IndexOf("pending.ini", StringComparison.Ordinal) < artifact.PrePrimaryGuardBody.IndexOf("StrCmp $0 " + artifact.Storage[0].RuleId, StringComparison.Ordinal));
        var disposable = PortabilizationValueRecipe.Generate([rule with { Disposition = PortabilizationValueDisposition.Disposable }], "OriginalFixture");
        check("persistent generator never duplicates built-in disposable actions", disposable.PreExecPrimaryBody == "" && disposable.PostPrimaryBody == "");
        bool RejectRule(params PortabilizationValueRule[] rules)
        {
            try { _ = PortabilizationValueRecipe.Generate(rules, "OriginalFixture"); return false; }
            catch (UserInputException) { return true; }
        }
        check("overlap with another persistent/disposable exact value is refused", RejectRule(rule, rule with { Disposition = PortabilizationValueDisposition.Disposable }));
        check("unknown types, views, system paths and whole-key identities are refused before source generation",
            RejectRule(rule with { Kind = "REG_BINARY" }) && RejectRule(rule with { View = "Registry64" })
            && RejectRule(rule with { LogicalKeyPath = @"HKLM\Software\Example" }) && RejectRule(rule with { ValueName = "" })
            && RejectRule(rule with { LogicalKeyPath = @"HKCU\Software\Classes\Example" }));
        check("runtime source never creates/deletes shared registry key containers",
            !artifact.PreExecPrimaryBody.Contains("RegCreateKey", StringComparison.Ordinal) && !artifact.PostPrimaryBody.Contains("RegDeleteKey", StringComparison.Ordinal)
            && artifact.PreExecPrimaryBody.Contains("RegOpenKeyExW", StringComparison.Ordinal));
        check("only the exact value is deleted when restoring original absence and neighbors are not enumerated",
            artifact.PostPrimaryBody.Contains("RegDeleteValueW(p R7,w \"SharedSetting\"", StringComparison.Ordinal)
            && !artifact.PostPrimaryBody.Contains("EnumRegValue", StringComparison.Ordinal) && !artifact.PostPrimaryBody.Contains("RegEnumValue", StringComparison.Ordinal));
        var combined = artifact.PreExecPrimaryBody + artifact.PostPrimaryBody;
        foreach (var phase in new[] { "Prepared", "Applied", "PortableSaved", "Restored" })
        {
            var marker = "; AppWrapValuePhase:v1:" + artifact.Storage[0].RuleId + ":" + phase + ":AfterDurableWrite";
            var position = combined.IndexOf(marker, StringComparison.Ordinal);
            check("normal " + phase + " fault marker follows a checked durable journal commit",
                position >= 0 && combined.IndexOf(marker, position + marker.Length, StringComparison.Ordinal) == -1
                && combined.LastIndexOf("MoveFileExW", position, StringComparison.Ordinal) >= 0
                && combined.LastIndexOf("FlushFileBuffers", position, StringComparison.Ordinal) >= 0);
        }
        check("recovery never writes a new portable snapshot before original-state restoration",
            artifact.PostPrimaryBody.Contains("post_recovery", StringComparison.Ordinal) && artifact.PostPrimaryBody.Contains("AppWrapValueRecoveryRestored:v1:", StringComparison.Ordinal));
        check("live owners and PID reuse require native ownership checks and retained refusal",
            combined.Contains("OpenProcess(i 0x101000", StringComparison.Ordinal) && combined.Contains("GetProcessTimes", StringComparison.Ordinal)
            && combined.Contains("owner_reused", StringComparison.Ordinal) && combined.Contains("WaitForSingleObject", StringComparison.Ordinal)
            && combined.Contains("CompareObjectHandles", StringComparison.Ordinal) && combined.Contains("for recovery", StringComparison.Ordinal));
        check("journal machine user path view and rule are compared before replay",
            combined.Contains("MachineGuid", StringComparison.Ordinal) && combined.Contains("ConvertSidToStringSidW", StringComparison.Ordinal)
            && combined.Contains("StrCmpS $0 $EXEDIR", StringComparison.Ordinal) && combined.Contains("Shared", StringComparison.Ordinal));
        check("uncertain target state is compared against exact present kind and HEX state before restore",
            combined.Contains("StrCmpS $0 $9", StringComparison.Ordinal) && combined.Contains("StrCmpS $0 $R0", StringComparison.Ordinal) && combined.Contains("StrCmpS $0 $R1", StringComparison.Ordinal));
        check("stale rebuilt-rule journal guard is bounded to immediate private children",
            combined.Contains("AppWrapValueJournalGuard:v1:ImmediateChildren:64", StringComparison.Ordinal)
            && combined.Contains("FindFirstFileW", StringComparison.Ordinal) && combined.Contains("FindNextFileW", StringComparison.Ordinal)
            && combined.Contains("IntOp $5 $7 & 0x400", StringComparison.Ordinal));
        var changedKind = PortabilizationValueRecipe.Generate([rule with { Kind = "REG_DWORD" }], "OriginalFixture");
        check("changing a recipe kind changes its rule identity and old journal is not in the new allowlist",
            changedKind.Storage[0].RuleId != artifact.Storage[0].RuleId && !changedKind.PreExecPrimaryBody.Contains("StrCmp $1 " + artifact.Storage[0].RuleId, StringComparison.Ordinal));
        var text = "${SegmentFile}\n${SegmentPrePrimary}\n" + artifact.PrePrimaryGuardBody + artifact.PreExecPrimaryBody + "!macroend\n${SegmentPostPrimary}\n" + artifact.PostPrimaryBody + "!macroend\n";
        check("all persistent preparation executes before PAL PrePrimary mutations with no late PreExec refusal path",
            text.Contains("AppWrapValuePreparation:v1:RequiresFirstCustomPrePrimary", StringComparison.Ordinal)
            && !text.Contains("${SegmentPreExecPrimary}", StringComparison.Ordinal)
            && text.IndexOf("ReadonlyPrePrimaryGuard", StringComparison.Ordinal) < text.IndexOf("RegOpenKeyExW", StringComparison.Ordinal));
        check("every refusal returns nonzero through PAL failure-unload rather than bypassing its runtime marker cleanup",
            new[] { artifact.PrePrimaryGuardBody, artifact.PreExecPrimaryBody, artifact.PostPrimaryBody }.All(body =>
                body.Contains("SetErrorLevel 4", StringComparison.Ordinal) && body.Split('\n').Any(line => line.Trim() == "Abort")
                && !body.Split('\n').Any(line => line.Trim() == "Quit")));
        var refusalMessages = new[] { artifact.PrePrimaryGuardBody, artifact.PreExecPrimaryBody, artifact.PostPrimaryBody }
            .SelectMany(body => body.Split('\n')).Where(line => line.StartsWith("MessageBox ", StringComparison.Ordinal)).ToArray();
        check("refusal diagnostics use NSIS symbolic stop flags and an unattended safe OK default",
            refusalMessages.Length == 3 && refusalMessages.All(line => line.StartsWith("MessageBox MB_OK|MB_ICONSTOP \"", StringComparison.Ordinal)
                && line.TrimEnd('\r').EndsWith("/SD IDOK", StringComparison.Ordinal) && line.Length < 700)
            && artifact.PrePrimaryGuardBody.Contains("No application or shared-value change was started.", StringComparison.Ordinal)
            && artifact.PreExecPrimaryBody.Contains("No neighboring values were removed.", StringComparison.Ordinal)
            && artifact.PostPrimaryBody.Contains("No neighboring values were removed.", StringComparison.Ordinal)
            && artifact.PostPrimaryBody.Contains("StrCpy $0 $0 80", StringComparison.Ordinal));
        var document = new ProjectDocumentDraft("launcher", RuntimeSourcePolicy.LauncherPath, "nsh", text);
        var approval = new TrustApproval(document.RelativePath, Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text))), "launcher");
        check("closed inline hooks remain within the existing captured runtime grammar",
            !RuntimeSourcePolicy.Validate(document, [approval]).Any(diagnostic => diagnostic.Severity == BuildDiagnosticSeverity.Error));
        check("generated hooks contain no Function Call helper service or compiler directive expansion",
            !combined.Split('\n').Any(line => line.StartsWith("Function ", StringComparison.Ordinal) || line.StartsWith("Call ", StringComparison.Ordinal)
                || line.StartsWith('!') || line.Contains("${", StringComparison.Ordinal)));
        FrameCases(artifact.Storage[0].RuleId, check);
    }

    private static void FrameCases(string ruleId, Action<string, bool> check)
    {
        var digest = typeof(PortabilizationValueRecipe).GetMethod("ComputeFrameDigest", BindingFlags.NonPublic | BindingFlags.Static)!;
        Dictionary<string, string> Frame(string present, string kind, string hex)
        {
            var fields = new Dictionary<string, string>(StringComparer.Ordinal) { ["Schema"] = "1", ["Rule"] = ruleId, ["View"] = "Shared", ["Present"] = present, ["Kind"] = kind, ["Hex"] = hex };
            Sign(fields); return fields;
        }
        void Sign(Dictionary<string, string> fields) => fields["Digest"] = (string)digest.Invoke(null, [fields, true])!;
        bool Rejected(Dictionary<string, string> fields, string expectedKind = "REG_SZ")
        {
            try { _ = PortabilizationValueRecipe.ParseCurrent(fields, ruleId, expectedKind); return false; }
            catch (UserInputException) { return true; }
        }
        var absent = PortabilizationValueRecipe.ParseCurrent(Frame("0", "0", "X"), ruleId, "REG_SZ");
        var empty = PortabilizationValueRecipe.ParseCurrent(Frame("1", "1", "X0000"), ruleId, "REG_SZ");
        var noBytes = PortabilizationValueRecipe.ParseCurrent(Frame("1", "1", "X"), ruleId, "REG_SZ");
        check("portable absent value differs from present empty UTF16 and present zero-byte REG_SZ", !absent.Present && empty.Present && empty.Data.Length == 2 && noBytes.Present && noBytes.Data.Length == 0);
        var data = Encoding.Unicode.GetBytes("counter=2\0");
        var parsed = PortabilizationValueRecipe.ParseCurrent(Frame("1", "1", "X" + Convert.ToHexString(data)), ruleId, "REG_SZ");
        check("private REG_SZ frame preserves exact UTF16 bytes including terminator", parsed.Data.AsSpan().SequenceEqual(data));
        var integer = PortabilizationValueRecipe.ParseCurrent(Frame("1", "4", "XFFFFFFFF"), ruleId, "REG_DWORD");
        check("private DWORD frame preserves all 32 unsigned bits", BitConverter.ToUInt32(integer.Data.AsSpan()) == uint.MaxValue);
        check("private frame rejects unsupported type malformed HEX and odd UTF16", Rejected(Frame("1", "3", "X0000")) && Rejected(Frame("1", "1", "XGG"))
            && Rejected(Frame("1", "1", "XFF")) && Rejected(Frame("1", "4", "X00"), "REG_DWORD"));
        var oversized = Frame("1", "1", "X0000"); oversized["Hex"] = "X" + new string('0', 962);
        using (var unboundedDigest = IncrementalHash.CreateHash(HashAlgorithmName.SHA256))
        {
            foreach (var field in new[] { "Schema", "Rule", "View", "Present", "Kind", "Hex" }) unboundedDigest.AppendData(Encoding.Unicode.GetBytes(oversized[field] + "\0"));
            oversized["Digest"] = Convert.ToHexString(unboundedDigest.GetHashAndReset());
        }
        check("480-byte HEX frame boundary is accepted and larger frames refuse despite valid checksum", !Rejected(Frame("1", "1", "X" + new string('0', 960))) && Rejected(oversized));
        var changed = Frame("1", "1", "X0000"); changed["Digest"] = new string('0', 64);
        check("private corruption cannot become a successful current-state parse", Rejected(changed));
        changed = Frame("1", "1", "X0000"); changed["Rule"] = new string('A', 64); Sign(changed);
        check("foreign rule identity refuses even with a valid digest", Rejected(changed));
        changed = Frame("1", "1", "X0000"); changed["View"] = "Registry64"; Sign(changed);
        check("foreign view refuses even with a valid digest", Rejected(changed));
        changed = Frame("1", "1", "X0000"); changed["Schema"] = "2"; Sign(changed);
        check("unknown schema refuses even with a valid digest", Rejected(changed));
        changed = Frame("0", "0", "X0000");
        check("absent value cannot smuggle data bytes", Rejected(changed));
        changed = Frame("1", "1", "X0000"); changed.Remove("Hex");
        check("missing private frame fields refuse", Rejected(changed));
    }
}
