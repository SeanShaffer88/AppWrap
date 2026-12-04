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
        foreach (var (input, destination) in new[] { ("$EXEDIR\\missing\\Ω漢字", "$R9"), ("$0\\..", "$2"), ("$R2\\..", "$R3") })
        {
            var lexical = RuntimeLexicalPath.Emit(input, destination, "inert_failure", "inert_lexical");
            check("native lexical source handles missing Unicode and ancestor expressions without a filesystem-existence builtin",
                lexical.Contains("GetFullPathNameW(w \"" + input + "\",i 512,w .", StringComparison.Ordinal)
                && !lexical.Contains("GetFullPathName ", StringComparison.Ordinal) && !lexical.Contains("GetFileAttributes", StringComparison.Ordinal)
                && lexical.Contains("IntCmp $6 0 inert_lexical_zero inert_lexical_bounds 0", StringComparison.Ordinal)
                && lexical.Contains("IntCmpU $6 512 inert_lexical_bounds 0 inert_lexical_bounds", StringComparison.Ordinal)
                && lexical.Contains("StrLen $7 " + destination, StringComparison.Ordinal)
                && lexical.Contains("IntCmp $7 $6 0 inert_lexical_mismatch inert_lexical_mismatch", StringComparison.Ordinal)
                && lexical.Contains("StrCpy " + destination + " \"\"", StringComparison.Ordinal));
            check("native lexical inline saves scratch registers incoming flag and balances both success and failure restore edges",
                lexical.StartsWith("; AppWrapLexicalPath:v1:512:Begin:inert_lexical", StringComparison.Ordinal)
                && lexical.Contains("Push $6\r\nPush $7\r\nIfErrors", StringComparison.Ordinal)
                && lexical.Split("Pop $7\r\nPop $6", StringSplitOptions.None).Length == 5
                && !lexical.Contains("System::Alloc", StringComparison.Ordinal) && !lexical.Contains("System::Free", StringComparison.Ordinal));
        }
        var flush = RuntimeProfileCache.EmitRequest("$R9\\pending.ini");
        check("all-null profile-cache request never treats documented zero or setup-dependent last error as a success verdict",
            flush.Contains("WritePrivateProfileStringW(i 0,i 0,i 0,w \"$R9\\pending.ini\")i.r6'", StringComparison.Ordinal)
            && !flush.Contains("SetLastError", StringComparison.Ordinal) && !flush.Contains("StrCmp", StringComparison.Ordinal)
            && !flush.Contains("?e", StringComparison.Ordinal)
            && !flush.Contains("FlushFileBuffers", StringComparison.Ordinal) && !flush.Contains("FlushINI", StringComparison.Ordinal));
        (int Attributes, int Error)[] missingRoot = [(-1, 3), (0x10, 0)];
        (int Attributes, int Error)[] existingRoot = [(0x10, 0), (0x10, 0)];
        foreach (var error in new[] { 2, 3 })
            check("known missing scan root requires a normal existing ancestor and exact captured missing error " + error,
                PortabilizationValueRecipe.AcceptsScanAbsence(-1, error, missingRoot));
        check("error2 may describe a proven normal empty root while error3 may not describe an existing root",
            PortabilizationValueRecipe.AcceptsScanAbsence(-1, 2, existingRoot) && !PortabilizationValueRecipe.AcceptsScanAbsence(-1, 3, existingRoot));
        foreach (var handle in new[] { 0, 1, -2 })
            check("zero or other handles never qualify as initial missing-root evidence", !PortabilizationValueRecipe.AcceptsScanAbsence(handle, 2, missingRoot));
        foreach (var error in new[] { 0, 5, 18, 32 })
            check("unknown initial enumeration errors remain strict refusals", !PortabilizationValueRecipe.AcceptsScanAbsence(-1, error, missingRoot));
        foreach (var nodes in new (int Attributes, int Error)[][] { [], [(-1, 3)], [(-1, 3), (-1, 2)],
            [(0x20, 0), (0x10, 0)], [(0x410, 0), (0x10, 0)], [(-1, 5), (0x10, 0)],
            [(-1, 3), (0x410, 0), (0x10, 0)], Enumerable.Repeat((-1, 3), 64).Append((0x10, 0)).ToArray() })
            check("unknown node file reparse absent ancestor or depth overflow refuses before any creation", !PortabilizationValueRecipe.AcceptsScanAbsence(-1, 2, nodes));
        check("bounded multi-level missing ancestors remain accepted only after a normal ancestor is proven",
            PortabilizationValueRecipe.AcceptsScanAbsence(-1, 3, [(-1, 3), (-1, 2), (0x10, 0)]));
        var parentPaths = PortabilizationParentCleanup.Generate(AuditProfileSynthesizer.SynthesizeIsolated("Fixture.exe", "Fixture",
            [new(@"%APPDATA%\Vendor\Fixture", false, true, PortabilizationStage.CapturingRuntime, true, true)]));
        var parentPathsText = parentPaths.PrePrimaryBody + parentPaths.PostPrimaryBody;
        check("parent absence walk shares native lexical ancestry while its known existing local root probe stays unchanged",
            parentPathsText.Contains("GetFullPathNameW(w \"$R2\\..\",i 512,w .R3,i 0)i.r6 ?e", StringComparison.Ordinal)
            && parentPathsText.Contains("GetFullPathName $R3 \"$APPDATA\"", StringComparison.Ordinal)
            && !parentPathsText.Contains("GetFullPathName $R3 \"$R2\\..\"", StringComparison.Ordinal)
            && parentPathsText.Contains("GetFileAttributesW(w R2)", StringComparison.Ordinal)
            && parentPathsText.Contains("IntOp $R3 $R3 & 0x410", StringComparison.Ordinal));
        check("parent proof uses the same nonverdict cache request and retains its existing proof write and skip boundaries",
            parentPaths.PrePrimaryBody.Contains("AppWrapProfileCacheFlush:v2:RequestOnly:DurabilitySeparate", StringComparison.Ordinal)
            && parentPaths.PrePrimaryBody.Contains("WritePrivateProfileStringW(i 0,i 0,i 0", StringComparison.Ordinal)
            && !parentPaths.PrePrimaryBody.Contains("FlushINI", StringComparison.Ordinal)
            && !parentPaths.PrePrimaryBody.Contains("SetErrorLevel", StringComparison.Ordinal));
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
            artifact.PostPrimaryBody.Contains("RegDeleteValueW(i R7,w \"SharedSetting\"", StringComparison.Ordinal)
            && !artifact.PostPrimaryBody.Contains("EnumRegValue", StringComparison.Ordinal) && !artifact.PostPrimaryBody.Contains("RegEnumValue", StringComparison.Ordinal));
        var combined = artifact.PreExecPrimaryBody + artifact.PostPrimaryBody;
        check("literal-sized PAL native lengths bind returned bytes without a second output direction marker",
            combined.Contains("w .R3,*i 128 r7", StringComparison.Ordinal)
            && combined.Contains("i R6,*i 480 r7)i.r6", StringComparison.Ordinal)
            && combined.Contains("i R6,*i 480 r7,i 0,i 0", StringComparison.Ordinal)
            && !combined.Contains("*i 128 .r7", StringComparison.Ordinal) && !combined.Contains("*i 480 .r7", StringComparison.Ordinal)
            && combined.Contains("*i .R0", StringComparison.Ordinal));
        check("journal commit requests cache flush before separately mandatory disk flush and atomic rename with accurate stage reason",
            !combined.Contains("FlushINI", StringComparison.Ordinal)
            && combined.Contains("Private profile cache flush", StringComparison.Ordinal)
            && combined.Contains("AppWrapProfileCacheFlush:v2:RequestOnly:DurabilitySeparate", StringComparison.Ordinal)
            && combined.Contains("FlushFileBuffers(i r0)i.r6 ?e", StringComparison.Ordinal)
            && combined.Contains("CloseHandle(i r0)", StringComparison.Ordinal)
            && combined.Contains("MoveFileExW", StringComparison.Ordinal) && combined.Contains("i 9)i.r6 ?e", StringComparison.Ordinal));
        check("all six absent-capable value path sites use canonical native lexical emission while existing guards remain",
            !combined.Contains("GetFullPathName ", StringComparison.Ordinal) && !artifact.PrePrimaryGuardBody.Contains("GetFullPathName ", StringComparison.Ordinal)
            && System.Text.RegularExpressions.Regex.Matches(combined + artifact.PrePrimaryGuardBody, @"(?m)^; AppWrapLexicalPath:v1:512:Begin:").Count == 10);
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
            combined.Contains("AppWrapValueJournalGuard:v2:ImmediateChildren:64", StringComparison.Ordinal)
            && combined.Contains("FindFirstFileW", StringComparison.Ordinal) && combined.Contains("FindNextFileW", StringComparison.Ordinal)
            && combined.Contains("IntOp $5 $7 & 0x400", StringComparison.Ordinal));
        foreach (var body in new[] { artifact.PreExecPrimaryBody, artifact.PostPrimaryBody })
        {
            var start = body.IndexOf("; AppWrapValueAbsenceProof:v1:FixedRoot:64:NoCreate", StringComparison.Ordinal);
            var end = body.IndexOf("; AppWrapValueJournalGuard:v2:End", start, StringComparison.Ordinal);
            var validator = body[start..end];
            check("fixed-root absence validation walks bounded ancestors without creation retry or invalid-handle close",
                validator.Contains("GetFullPathNameW(w \"$EXEDIR\\Data\\AppWrap\\RegistryValues\",i 512,w .R4,i 0)i.r6 ?e", StringComparison.Ordinal)
                && validator.Contains("GetFullPathNameW(w \"$0\\..\",i 512,w .r1,i 0)i.r6 ?e", StringComparison.Ordinal)
                && validator.Contains("GetFileAttributesW(w r0)i.r7 ?e", StringComparison.Ordinal)
                && validator.Contains("IntCmp $6 64 0 0", StringComparison.Ordinal)
                && validator.Contains("StrCmp $R1 3 0", StringComparison.Ordinal)
                && validator.Contains("StrCmp $R3 1 0", StringComparison.Ordinal)
                && !validator.Contains("CreateDirectory", StringComparison.Ordinal) && !validator.Contains("FindClose", StringComparison.Ordinal)
                && !validator.Contains("GetLastError", StringComparison.Ordinal) && !validator.Contains("FindFirstFile", StringComparison.Ordinal));
        }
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
