using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Projects;

internal static class OwnedRefusalTraceChecks
{
    internal static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        const string owner = "1234567890abcdef1234567890abcdef";
        var recipe = PortabilizationValueRecipe.Generate([new("HKCU\\Software\\InertOwnedTrace\\Shared", "SharedSetting", "REG_SZ", "Shared",
            PortabilizationValueDisposition.Persistent, "Original inert source surgery fixture.")], "InertTracePortable");
        var rule = recipe.Storage.Single().RuleId;
        var original = "${SegmentFile}\n${SegmentPrePrimary}\n" + recipe.PrePrimaryGuardBody + recipe.PreExecPrimaryBody
            + "!macroend\n${SegmentPostPrimary}\n" + recipe.PostPrimaryBody + "!macroend\n";
        static string Hash(string text) => Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text)));
        var originalHash = Hash(original);
        var derived = PortabilizationOwnedChecks.InstrumentPrivateRefusalTrace(original, originalHash, rule, owner);
        var blockPattern = @"(?ms)^; PRIVATE OWNED REFUSAL TRACE " + owner + @" (readonly-stale|pre|post)\r?\n.*?^; END PRIVATE OWNED REFUSAL TRACE " + owner + @" \1\r?\n";
        var blocks = Regex.Matches(derived, blockPattern);
        check("private three-site source surgery reverses byte-exactly to the original generated producer", blocks.Count == 3
            && Regex.Replace(PortabilizationOwnedChecks.ReverseOwnedScanDiagnostics(derived, owner), blockPattern, "") == original && Hash(original) == originalHash
            && Regex.Matches(derived, @"(?m)^SetErrorLevel 4\r?$").Count == 3);
        var labelPrefix = "awv_" + rule[..16].ToLowerInvariant();
        var earlierLabelForm = original.Replace(labelPrefix + "_pre_refuse", labelPrefix + "_pre_fail", StringComparison.Ordinal)
            .Replace(labelPrefix + "_post_refuse", labelPrefix + "_post_fail", StringComparison.Ordinal);
        var earlierDerived = PortabilizationOwnedChecks.InstrumentPrivateRefusalTrace(earlierLabelForm, Hash(earlierLabelForm), rule, owner);
        check("phase identity uses exact hooks and rule markers across known fail/refuse private label forms", earlierLabelForm != original
            && Regex.Replace(PortabilizationOwnedChecks.ReverseOwnedScanDiagnostics(earlierDerived, owner), blockPattern, "") == earlierLabelForm && Regex.Matches(earlierDerived, blockPattern).Count == 3);
        var scans = PortabilizationOwnedChecks.BuildOwnedScanFragments(original, originalHash, owner);
        check("exact pre/post scanner ranges preserve rule identity and all original native instructions", scans.Count == 2
            && scans.Select(scan => scan.Stage).SequenceEqual(new[] { "pre", "post" })
            && scans.All(scan => scan.RuleId == rule && scan.DiagnosticHandlers == 23 && scan.RewrittenEdges == 25
                && scan.SuccessFallsThrough && PortabilizationOwnedChecks.ReverseOwnedScanDiagnostics(scan.InstrumentedText, owner) == scan.OriginalText));
        foreach (var scan in scans)
        {
            check("failure context copies all registers before any process-environment API and restores original branch target",
                scan.InstrumentedText.Contains("StrCpy $R2 $R9", StringComparison.Ordinal)
                && scan.InstrumentedText.Contains("StrCpy $R3 $5", StringComparison.Ordinal)
                && !scan.InstrumentedText.Contains("GetLastError", StringComparison.Ordinal)
                && !scan.InstrumentedText.Contains("WriteINIStr", StringComparison.Ordinal)
                && Regex.Matches(scan.InstrumentedText, "System::Store \"s\"").Count - Regex.Matches(scan.OriginalText, "System::Store \"s\"").Count == 50
                && Regex.Matches(scan.InstrumentedText, "System::Store \"l\"").Count - Regex.Matches(scan.OriginalText, "System::Store \"l\"").Count == 50);
            foreach (var category in new[] { "Allocation", "FindFirst", "ChildShape", "ForeignJournal", "FindNext", "AbsenceValidation", "LexicalPath" })
                check("private source explicitly records bounded scan category " + category, scan.InstrumentedText.Contains("w \"" + category + "\"", StringComparison.Ordinal));
            check("safe absence is not diagnosed before classification and successful fallthrough clears transient context",
                !Regex.IsMatch(scan.InstrumentedText, @"(?m)^StrCmp \$0 -1 aw_owned_scan_")
                && scan.InstrumentedText.Contains("_success_clear", StringComparison.Ordinal)
                && scan.InstrumentedText.Contains("StrCpy $R0 -1", StringComparison.Ordinal)
                && scan.InstrumentedText.Contains("; AppWrapValueAbsenceProof:v1:FixedRoot:64:NoCreate", StringComparison.Ordinal));
        }
        foreach (Match block in blocks)
        {
            var text = block.Value;
            check("private trace source saves original error before register store and restores both stack/error branches", text.IndexOf("IfErrors", StringComparison.Ordinal)
                < text.IndexOf("System::Store", StringComparison.Ordinal) && Regex.Matches(text, "System::Store \"s\"").Count == 2
                && Regex.Matches(text, "System::Store \"l\"").Count == 2 && text.Contains("Push 1", StringComparison.Ordinal)
                && text.Contains("Push 0", StringComparison.Ordinal) && Regex.Matches(text, @"Pop \$9").Count == 1
                && text.Contains("ClearErrors", StringComparison.Ordinal) && text.Contains("SetErrors", StringComparison.Ordinal)
                && !text.Contains("SetErrorLevel", StringComparison.Ordinal) && !text.Contains("Abort", StringComparison.Ordinal));
            check("private Unicode trace source uses owner-bound CREATE_NEW nofollow raw BOM writes and a4096byte ceiling",
                text.Contains("$EXEDIR\\OwnedRefusal-" + owner + ".private.ini", StringComparison.Ordinal)
                && text.Contains("i 1,i 0x200080", StringComparison.Ordinal) && text.Contains("&i2 0xFEFF", StringComparison.Ordinal)
                && text.Contains("WriteFile(i r0,w r3,i r4", StringComparison.Ordinal) && text.Contains("IntCmp $4 4094", StringComparison.Ordinal)
                && !text.Contains("WriteINIStr", StringComparison.Ordinal) && !text.Contains("PrivateProfile", StringComparison.Ordinal));
        }
        check("stale trace has fixed reason while pre/post separately retain existing clipped reason", Regex.Matches(derived, @"StrCpy \$R9 \$0 80").Count == 2
            && Regex.Matches(derived, "StrCpy \\$R9 \"unverifiable-value-recovery-state\"").Count == 1);
        var document = new ProjectDocumentDraft("custom", RuntimeSourcePolicy.LauncherPath, "nsh", derived);
        var approval = new TrustApproval(document.RelativePath, Hash(derived), "launcher");
        check("exact derived trace source remains inside existing runtime review grammar", !RuntimeSourcePolicy.Validate(document, [approval], [document]).Any(item => item.Severity == AppWrap.Core.BuildPlanning.BuildDiagnosticSeverity.Error));
        var package = Path.Combine(evidence, "owned-refusal-trace"); Directory.CreateDirectory(package);
        var input = new AppWrapInput(package, "InertTrace", "1", "App/inert.exe", false, false, Path.Combine(package, "unused"),
            AuthoredDocuments: [document], RuntimeApprovals: [approval]);
        var captured = PortabilizationOwnedChecks.MaterializeOwnedCompileInput(() => input);
        check("trace instrumentation retains original versus approved raw and effective source identities", captured.RawSource == derived
            && captured.EffectiveSource == RuntimeSourcePolicy.Resolve(document, [approval], [document]) && originalHash != Hash(derived)
            && ReferenceEquals(captured.Input, input) && input.AuthoredDocuments![0].Text == derived);
        PortabilizationOwnedChecks.RequirePrivateRefusalTraceAbsent(package, owner);
        File.WriteAllText(Path.Combine(package, PortabilizationOwnedChecks.RefusalTraceFileName(owner)), "inert already-present trace");
        bool occupied = false;
        try { PortabilizationOwnedChecks.RequirePrivateRefusalTraceAbsent(package, owner); }
        catch (IOException) { occupied = true; }
        check("private trace must be absent before any owned launcher execution", occupied);
        foreach (var phase in new[] { "Prepared", "Applied", "PortableSaved", "Restored" })
        {
            var paused = PortabilizationOwnedChecks.InstrumentPrivateSource(derived, Hash(derived), rule, phase, owner);
            check("existing exact durable phase instrumentation remains bound to the approved trace-derived source", Regex.Matches(paused, blockPattern).Count == 3
                && paused.Contains("; PRIVATE OWNED TEST INSTRUMENTATION " + owner, StringComparison.Ordinal));
        }
        var mutations = new[] { original + "SetErrorLevel 4\n", original.Replace("StrCpy $0 $0 80", "StrCpy $0 $0 79", StringComparison.Ordinal),
            original.Replace("AppWrap stopped at $0.", "Changed refusal message.", StringComparison.Ordinal),
            original.Replace("Abort", "Return", StringComparison.Ordinal),
            original.Remove(original.IndexOf("!macroend", StringComparison.Ordinal), "!macroend".Length),
            original.Replace("${SegmentPostPrimary}", "${SegmentPrePrimary}", StringComparison.Ordinal),
            original.Replace("; AppWrapValuePhase:v1:" + rule + ":Prepared:AfterDurableWrite", "; removed exact rule marker", StringComparison.Ordinal), derived };
        foreach (var mutation in mutations)
        {
            bool refused = false;
            try { PortabilizationOwnedChecks.InstrumentPrivateRefusalTrace(mutation, Hash(mutation), rule, owner); }
            catch (UserInputException) { refused = true; }
            check("changed extra ambiguous or repeated refusal instrumentation refuses before compilation", refused);
        }
        foreach (var pair in new[] { (SourceHash: new string('0', 64), Rule: rule, Owner: owner),
            (SourceHash: originalHash, Rule: new string('0', 64), Owner: owner), (SourceHash: originalHash, Rule: rule, Owner: "../foreign") })
        {
            bool refused = false;
            try { PortabilizationOwnedChecks.InstrumentPrivateRefusalTrace(original, pair.SourceHash, pair.Rule, pair.Owner); }
            catch (UserInputException) { refused = true; }
            check("source rule and owner identities are exact before private source surgery", refused);
        }
        byte[] Trace(string phase, string reason, string traceOwner = owner) => Encoding.Unicode.GetPreamble().Concat(Encoding.Unicode.GetBytes(
            "[OwnedRefusal]\r\nSchema=2\r\nOwner=" + traceOwner + "\r\nRule=" + rule + "\r\nPhase=" + phase + "\r\nReason=" + reason + "\r\n"
            + string.Concat(PortabilizationOwnedChecks.OwnedScanFields.Select(field => field + "=" + (field == "ScanBranch" ? "NotInScan" : field is "ScanErrorObserved" or "ScanAttributesObserved" ? "0" : "NotObserved") + "\r\n")))).ToArray();
        foreach (var phase in new[] { "readonly-stale", "pre", "post" })
        {
            var reason = phase == "readonly-stale" ? "unverifiable-value-recovery-state" : "  配置 Ω 😀 = exact reason  ";
            var bytes = Trace(phase, reason); var fields = PortabilizationOwnedChecks.DecodePrivateRefusalTrace(bytes, owner, rule);
            PortabilizationOwnedChecks.VerifyPrivateRefusalTraceCopy(bytes, Convert.ToHexString(SHA256.HashData(bytes)).ToLowerInvariant());
            check("bounded raw Unicode refusal trace preserves exact phase reason spaces and mixed-case content identity", fields["Phase"] == phase && fields["Reason"] == reason);
        }
        var valid = Trace("pre", "inert reason");
        var scanFields = new Dictionary<string, string>(PortabilizationOwnedChecks.DecodePrivateRefusalTrace(Trace("pre", "Stale recovery journal from another recipe"), owner, rule))
        {
            ["ScanBranch"] = "FindFirst", ["ScanSubstage"] = "pre.find-first", ["ScanErrorObserved"] = "1", ["ScanError"] = "3",
            ["ScanHandle"] = "-1", ["ScanR9"] = "C:\\Owned\\Data\\AppWrap\\RegistryValues\\" + rule
        };
        byte[] Encode(IReadOnlyDictionary<string, string> fields) => Encoding.Unicode.GetPreamble().Concat(Encoding.Unicode.GetBytes(
            "[OwnedRefusal]\r\n" + string.Concat(fields.Select(field => field.Key + "=" + field.Value + "\r\n")))).ToArray();
        var observedScan = PortabilizationOwnedChecks.DecodeOwnedScanContext(PortabilizationOwnedChecks.DecodePrivateRefusalTrace(Encode(scanFields), owner, rule));
        check("typed scan context retains captured native error and signed handle without guessing attributes", observedScan.ErrorObserved
            && observedScan.NativeError == 3 && observedScan.Handle == -1 && !observedScan.AttributesObserved && observedScan.Attributes == null && observedScan.Child == null);
        foreach (var (field, value) in new[] { ("ScanError", "NotObserved"), ("ScanHandle", "2147483648"), ("ScanError", "-1"),
            ("ScanAttributesObserved", "1"), ("ScanCount", "66"), ("ScanSubstage", "post.find-first"),
            ("ScanR9", new string('x', 481)), ("ScanChild", new string('x', 261)), ("ScanR9", "__OwnedScanOverBudget__"),
            ("ScanBranch", "NotInScan"), ("Phase", "readonly-stale"), ("Reason", "unrelated failure"), ("ScanErrorObserved", "true") })
        {
            var bad = new Dictionary<string, string>(scanFields) { [field] = value }; bool refused = false;
            try { PortabilizationOwnedChecks.DecodePrivateRefusalTrace(Encode(bad), owner, rule); } catch (IOException) { refused = true; }
            check("wrong stage stale absent overflow or malformed scan context refuses qualification", refused);
        }
        var emptyR9 = new Dictionary<string, string>(scanFields) { ["ScanR9"] = "" };
        check("observed empty R9 stays distinct from NotObserved", PortabilizationOwnedChecks.DecodeOwnedScanContext(
            PortabilizationOwnedChecks.DecodePrivateRefusalTrace(Encode(emptyR9), owner, rule)).R9 == "");
        foreach (var (branch, substage, error, handle, child, attrs, count) in new[] {
            ("Allocation", "allocation", "NotObserved", "NotObserved", "NotObserved", "NotObserved", "NotObserved"),
            ("ChildShape", "child-limit", "NotObserved", "123", "NotObserved", "NotObserved", "65"),
            ("ChildShape", "child-reparse", "NotObserved", "123", "foreign", "1040", "1"),
            ("ChildShape", "child-type", "NotObserved", "123", "file", "128", "1"),
            ("ForeignJournal", "journal-present", "0", "123", "foreign", "128", "2"),
            ("ForeignJournal", "pending-error", "5", "123", "foreign", "-1", "2"),
            ("FindNext", "find-next", "5", "123", "NotObserved", "NotObserved", "2"),
            ("AbsenceValidation", "absence-limit", "NotObserved", "-1", "NotObserved", "NotObserved", "65"),
            ("AbsenceValidation", "absence-path", "NotObserved", "-1", "NotObserved", "NotObserved", "0"),
            ("AbsenceValidation", "absence-node-error", "5", "-1", "NotObserved", "-1", "2"),
            ("AbsenceValidation", "absence-root-state", "3", "-1", "NotObserved", "16", "1"),
            ("AbsenceValidation", "absence-reparse", "0", "-1", "NotObserved", "1040", "2"),
            ("AbsenceValidation", "absence-type", "0", "-1", "NotObserved", "32", "2"),
            ("AbsenceValidation", "absence-no-ancestor", "3", "-1", "NotObserved", "-1", "4"),
            ("LexicalPath", "root-zero", "5", "-1", "NotObserved", "NotObserved", "NotObserved"),
            ("LexicalPath", "root-bounds", "NotObserved", "-1", "NotObserved", "NotObserved", "NotObserved"),
            ("LexicalPath", "root-mismatch", "NotObserved", "-1", "NotObserved", "NotObserved", "NotObserved"),
            ("LexicalPath", "parent-zero", "5", "-1", "NotObserved", "NotObserved", "NotObserved"),
            ("LexicalPath", "parent-bounds", "NotObserved", "-1", "NotObserved", "NotObserved", "NotObserved"),
            ("LexicalPath", "parent-mismatch", "NotObserved", "-1", "NotObserved", "NotObserved", "NotObserved") })
        {
            var fields = new Dictionary<string, string>(scanFields) {
                ["ScanBranch"] = branch, ["ScanSubstage"] = "pre." + substage, ["ScanErrorObserved"] = error == "NotObserved" ? "0" : "1",
                ["ScanError"] = error, ["ScanHandle"] = handle, ["ScanChild"] = child,
                ["ScanAttributesObserved"] = attrs == "NotObserved" ? "0" : "1", ["ScanAttributes"] = attrs, ["ScanCount"] = count };
            var typed = PortabilizationOwnedChecks.DecodeOwnedScanContext(PortabilizationOwnedChecks.DecodePrivateRefusalTrace(Encode(fields), owner, rule));
            check("each exact scan boundary preserves only genuinely observed fields: " + substage, typed.Branch == branch && typed.Substage == "pre." + substage);
            fields["ScanAttributesObserved"] = attrs == "NotObserved" ? "1" : "0";
            bool refused = false; try { PortabilizationOwnedChecks.DecodePrivateRefusalTrace(Encode(fields), owner, rule); } catch (IOException) { refused = true; }
            check("wrong observation flags cannot reinterpret overwritten BOOL or absent attributes", refused);
        }
        foreach (var changed in new[] { original.Replace("System::Alloc 592", "System::Alloc 591", StringComparison.Ordinal),
            original.Replace("IntCmp $6 64 0 0", "IntCmp $6 65 0 0", StringComparison.Ordinal),
            original.Replace("StrCmp $5 18 0", "StrCmp $5 17 0", StringComparison.Ordinal),
            original.Replace("; AppWrapValueJournalGuard:v2:ImmediateChildren:64", "; removed scan marker", StringComparison.Ordinal),
            original.Replace("GetFullPathNameW(w \"$0\\..\",i 512", "GetFullPathNameW(w \"$0\\..\",i 511", StringComparison.Ordinal) })
        {
            bool refused = false; try { PortabilizationOwnedChecks.BuildOwnedScanFragments(changed, Hash(changed), owner); } catch (UserInputException) { refused = true; }
            check("changed scan range allocation bound or end-error anchors refuse before instrumentation", refused);
        }
        var stale = new Dictionary<string, string>(scanFields) { ["Phase"] = "post" };
        bool staleRefused = false; try { PortabilizationOwnedChecks.DecodePrivateRefusalTrace(Encode(stale), owner, rule); } catch (IOException) { staleRefused = true; }
        check("prior pre-stage context cannot masquerade as a post-stage failure", staleRefused);
        foreach (var invalid in new[] { valid[2..], valid.Concat(new byte[] { 0 }).ToArray(), valid.Concat(new byte[4096]).ToArray(),
            Trace("other", "inert"), Trace("pre", new string('x', 81)), Trace("pre", "line\r\ninjection"), Trace("pre", "inert", new string('2', 32)), valid[..^2] })
        {
            bool refused = false;
            try { PortabilizationOwnedChecks.DecodePrivateRefusalTrace(invalid, owner, rule); }
            catch (Exception error) when (error is IOException or ArgumentException) { refused = true; }
            check("partial oversized malformed foreign or unbounded trace is never a qualified reason", refused);
        }
        bool changedCopy = false;
        try { PortabilizationOwnedChecks.VerifyPrivateRefusalTraceCopy(valid.Concat(new byte[] { 0, 0 }).ToArray(), Convert.ToHexString(SHA256.HashData(valid))); }
        catch (IOException) { changedCopy = true; }
        check("actual trace copy verification rejects content changes without case-sensitive hash mistakes", changedCopy);
        var malformed = valid[..^2];
        var rawSource = Path.Combine(package, "malformed-owned-trace.bin"); File.WriteAllBytes(rawSource, malformed);
        var rawDestination = Path.Combine(package, "retained-malformed-owned-trace.bin");
        var rawPrimary = new IOException("inert original strict refusal");
        await PortabilizationOwnedChecks.RetainOwnedFailureDiagnosticAsync(rawPrimary, () =>
        {
            PortabilizationOwnedChecks.CopyAndDecodeOwnedRefusalTrace(new(rawSource, "inert/trace", rawSource,
                Convert.ToHexString(SHA256.HashData(malformed)).ToLowerInvariant(), malformed.Length, "Present"), rawDestination, owner, rule);
            return Task.CompletedTask;
        });
        check("malformed but bounded captured trace stays raw and hash-verified before decoder refusal without replacing primary",
            File.ReadAllBytes(rawDestination).AsSpan().SequenceEqual(malformed) && rawPrimary.Data["OwnedQualification.RefusalTraceError"] is string);
        var primary = new IOException("inert original Exit4 guard"); var order = new List<string>();
        await PortabilizationOwnedChecks.RetainOwnedFailureDiagnosticAsync(primary, () => { order.Add("capture"); order.Add("copy-hash"); return Task.CompletedTask; });
        order.Add("cleanup");
        check("failure diagnostic retention seam completes before caller cleanup without qualifying original failure", order.SequenceEqual(new[] { "capture", "copy-hash", "cleanup" }));
        await PortabilizationOwnedChecks.RetainOwnedFailureDiagnosticAsync(primary, () => Task.FromException(new IOException("inert capture or trace read failed " + new string('x', 5000))));
        var identities = Enumerable.Range(1, 31).Select(index => new PortabilizationOwnedChecks.OwnedScenarioIdentity("c" + index.ToString("D2"), "inert", "inert")).ToArray();
        JsonElement summary = default; Exception? observed = null;
        try { await PortabilizationOwnedChecks.RunClaimedCases(identities, (_, _) => Task.FromException<object>(primary), value => summary = JsonSerializer.SerializeToElement(value), default); }
        catch (Exception error) { observed = error; }
        check("capture or read failure keeps original Exit4 primary and bounded durable secondary with30NotRun", ReferenceEquals(observed, primary)
            && summary.GetProperty("notRun").GetInt32() == 30 && summary.GetProperty("cases")[0].GetProperty("refusalTraceError").GetString()!.Length <= 4096);
        var token = new CancellationToken(true); var cancelled = new OperationCanceledException("inert original cancellation", token);
        await PortabilizationOwnedChecks.RetainOwnedFailureDiagnosticAsync(cancelled, () => Task.FromException(new OperationCanceledException(token)));
        check("diagnostic cancellation cannot replace original cancellation identity or token", cancelled.CancellationToken == token
            && cancelled.Data["OwnedQualification.RefusalTraceError"] is string cancellationDetail && cancellationDetail.Length <= 4096);
    }
}
