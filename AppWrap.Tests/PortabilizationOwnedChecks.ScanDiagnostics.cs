using System.Globalization;
using System.Text;
using System.Text.RegularExpressions;
using AppWrap.Build.Audit;
using AppWrap.Core;

internal static partial class PortabilizationOwnedChecks
{
    internal static readonly string[] OwnedScanFields = ["ScanBranch", "ScanSubstage", "ScanErrorObserved", "ScanError", "ScanHandle",
        "ScanR9", "ScanChild", "ScanAttributesObserved", "ScanAttributes", "ScanCount"];

    internal sealed record OwnedScanFragment(string Stage, string OriginalText, string InstrumentedText, string OriginalSha256,
        string FailureLabel, string RuleId, string CompletionLabel, int DiagnosticHandlers, int RewrittenEdges, bool SuccessFallsThrough);
    private sealed record ScanEdge(string Label, string Target, string Branch, string Substage, bool Error, bool Handle, bool Child, bool Attributes, bool Count, string ErrorRegister);
    internal sealed record OwnedScanContext(string Branch, string Substage, bool ErrorObserved, long? NativeError, int? Handle,
        string? R9, string? Child, bool AttributesObserved, long? Attributes, int? Count);

    private static string ScanEnv(string owner, string field) => "AW_OWNED_SCAN_" + owner + "_" + field;

    internal static IReadOnlyList<OwnedScanFragment> BuildOwnedScanFragments(string source, string expectedSha256, string owner)
    {
        RequireGuid(owner); RequireHash(expectedSha256);
        if (source.Length > 1_000_000 || Hash(Encoding.UTF8.GetBytes(source)) != expectedSha256.ToUpperInvariant()
            || source.Contains("; PRIVATE OWNED SCAN", StringComparison.Ordinal))
            throw new UserInputException("Owned scan diagnostics require the exact untouched source snapshot.");
        var matches = Regex.Matches(source, @"(?ms)^; AppWrapValueJournalGuard:v2:ImmediateChildren:64\r?\nSystem::Alloc 592\r?\n.*?^(?<done>[A-Za-z0-9_]+_stale_complete_[0-9]+):\r?\n; AppWrapValueJournalGuard:v2:End\r?\n");
        if (matches.Count != 2) throw new UserInputException("Exactly two canonical per-rule scan ranges are required.");
        var result = new List<OwnedScanFragment>();
        for (int index = 0; index < matches.Count; index++)
        {
            var match = matches[index]; var original = match.Value; var stage = index == 0 ? "pre" : "post";
            var failure = Regex.Match(original, @"(?m)^StrCmp \$2 0 (?<target>[A-Za-z0-9_]+)\r?$");
            var noHandle = Regex.Match(original, @"(?m)^StrCmp \$0 0 (?<target>[A-Za-z0-9_]+)\r?$");
            var scanFail = Regex.Match(original, @"(?m)^IntCmp \$6 64 0 0 (?<target>[A-Za-z0-9_]+)\r?$");
            var rules = Regex.Matches(original, @"(?m)^StrCmp \$1 (?<rule>[A-F0-9]{64}) [A-Za-z0-9_]+\r?$");
            if (!failure.Success || !noHandle.Success || !scanFail.Success || rules.Count != 1
                || !original.Contains("System::Call 'kernel32::FindFirstFileW(w \"$EXEDIR\\Data\\AppWrap\\RegistryValues\\*\",i r2)i.r0 ?e'", StringComparison.Ordinal)
                || !original.Contains("System::Call '*$2(i .r7,&v40,&w260 .r1)'", StringComparison.Ordinal))
                throw new UserInputException("Canonical scan instructions or ownership anchors changed.");
            var edges = new List<ScanEdge>(); var body = original; int changed = 0;
            ScanEdge Edge(string target, string branch, string substage, bool error = false, bool handle = true, bool child = true, bool attrs = false, bool count = true, string errorRegister = "$5")
            {
                var edge = new ScanEdge("aw_owned_scan_" + owner + "_" + stage + "_" + edges.Count, target, branch, stage + "." + substage, error, handle, child, attrs, count, errorRegister);
                edges.Add(edge); return edge;
            }
            void Redirect(string line, params ScanEdge[] replacements)
            {
                var pattern = "(?m)^" + Regex.Escape(line) + @"(?=\r?$)";
                if (Regex.Matches(body, pattern).Count != replacements.Length) throw new UserInputException("Canonical scan edge count changed.");
                int ordinal = 0;
                body = Regex.Replace(body, pattern, m => m.Value[..(m.Value.LastIndexOf(' ') + 1)] + replacements[ordinal++].Label);
                changed += ordinal;
            }
            var global = failure.Groups["target"].Value; var missing = noHandle.Groups["target"].Value; var refused = scanFail.Groups["target"].Value;
            Redirect("StrCmp $2 0 " + global, Edge(global, "Allocation", "allocation", handle: false, child: false, count: false));
            var first = Edge(missing, "FindFirst", "find-first", error: true, child: false, count: false);
            Redirect("StrCmp $5 3 0 " + missing, first); Redirect("StrCmp $0 0 " + missing, first);
            Redirect("IntCmp $6 64 0 0 " + refused, Edge(refused, "ChildShape", "child-limit", child: false));
            Redirect("StrCmp $5 0 0 " + refused, Edge(refused, "ChildShape", "child-reparse", attrs: true));
            Redirect("StrCmp $5 0 " + refused, Edge(refused, "ChildShape", "child-type", attrs: true));
            Redirect("StrCmp $7 -1 0 " + refused, Edge(refused, "ForeignJournal", "journal-present", error: true, attrs: true), Edge(refused, "ForeignJournal", "pending-present", error: true, attrs: true));
            Redirect("StrCmp $5 3 0 " + refused, Edge(refused, "ForeignJournal", "journal-error", error: true, attrs: true), Edge(refused, "ForeignJournal", "pending-error", error: true, attrs: true));
            Redirect("StrCmp $5 18 0 " + refused, Edge(refused, "FindNext", "find-next", error: true, child: false));
            string ValidatorLabel(string purpose)
            {
                var found = Regex.Matches(original, @"(?m)^(?<target>[A-Za-z0-9_]+_stale_absence_" + purpose + @"_[0-9]+):\r?$");
                if (found.Count != 1) throw new UserInputException("Canonical absence validator boundary changed.");
                return found[0].Groups["target"].Value;
            }
            var limit = ValidatorLabel("limit"); var path = ValidatorLabel("path"); var nodeError = ValidatorLabel("node_error");
            var reparse = ValidatorLabel("reparse"); var type = ValidatorLabel("type"); var rootState = ValidatorLabel("root_state"); var noAncestor = ValidatorLabel("no_ancestor");
            Redirect("IntCmp $6 64 0 0 " + limit, Edge(limit, "AbsenceValidation", "absence-limit", child: false));
            var pathEdge = Edge(path, "AbsenceValidation", "absence-path", child: false);
            Redirect("StrCmp $R4 \"\" " + path, pathEdge); Redirect("IntCmp $1 480 0 0 " + path, pathEdge);
            Redirect("StrCmp $5 3 0 " + nodeError, Edge(nodeError, "AbsenceValidation", "absence-node-error", error: true, child: false, attrs: true));
            Redirect("StrCmp $1 0 0 " + reparse, Edge(reparse, "AbsenceValidation", "absence-reparse", error: true, child: false, attrs: true));
            Redirect("StrCmp $1 0 " + type, Edge(type, "AbsenceValidation", "absence-type", error: true, child: false, attrs: true));
            Redirect("Goto " + rootState, Edge(rootState, "AbsenceValidation", "absence-root-state", error: true, child: false, attrs: true));
            Redirect("StrCmp $R3 1 0 " + noAncestor, Edge(noAncestor, "AbsenceValidation", "absence-no-ancestor", error: true, child: false, attrs: true));
            var lexical = Regex.Matches(original, @"(?m)^; AppWrapLexicalPath:v1:512:Begin:(?<prefix>[A-Za-z0-9_]+)\r?$");
            if (lexical.Count != 2) throw new UserInputException("Exactly two inline lexical dependencies are required within each scanner.");
            for (int lexicalIndex = 0; lexicalIndex < lexical.Count; lexicalIndex++)
            {
                var lexicalPrefix = lexical[lexicalIndex].Groups["prefix"].Value;
                var purpose = lexicalIndex == 0 ? "root" : "parent";
                var expectedInline = RuntimeLexicalPath.Emit(lexicalIndex == 0 ? "$EXEDIR\\Data\\AppWrap\\RegistryValues" : "$0\\..",
                    lexicalIndex == 0 ? "$R4" : "$1", path, lexicalPrefix);
                if (!original.Contains(expectedInline, StringComparison.Ordinal))
                    throw new UserInputException("Canonical native lexical path dependency changed.");
                Redirect("Goto " + lexicalPrefix + "_failure",
                    Edge(lexicalPrefix + "_failure", "LexicalPath", purpose + "-zero", error: true, child: false, count: false, errorRegister: "$7"),
                    Edge(lexicalPrefix + "_failure", "LexicalPath", purpose + "-bounds", child: false, count: false),
                    Edge(lexicalPrefix + "_failure", "LexicalPath", purpose + "-mismatch", child: false, count: false));
            }
            if (edges.Count != 23 || changed != 25) throw new UserInputException("The closed scan/absence-validator contract changed.");
            var prefix = "aw_owned_scan_" + owner + "_" + stage;
            var clear = SavedScanAction(prefix + "_clear", OwnedScanFields.Select(field =>
                "System::Call 'kernel32::SetEnvironmentVariableW(w \"" + ScanEnv(owner, field) + "\",i 0)i.r6'"));
            var injected = new StringBuilder("; PRIVATE OWNED SCAN CLEAR " + owner + " " + stage + "\n");
            injected.Append(clear).Append("; END PRIVATE OWNED SCAN CLEAR ").Append(owner).Append(' ').Append(stage).Append('\n').Append(body);
            injected.Append("; PRIVATE OWNED SCAN HANDLERS ").Append(owner).Append(' ').Append(stage).Append('\n');
            injected.Append(SavedScanAction(prefix + "_success_clear", OwnedScanFields.Select(field =>
                "System::Call 'kernel32::SetEnvironmentVariableW(w \"" + ScanEnv(owner, field) + "\",i 0)i.r6'")));
            injected.Append("Goto ").Append(prefix).Append("_continue\n");
            foreach (var edge in edges)
            {
                injected.Append("; PRIVATE OWNED SCAN EDGE ").Append(owner).Append(' ').Append(edge.Label).Append(' ').Append(edge.Target).Append('\n');
                injected.Append(edge.Label).Append(":\n");
                string[] copy = [edge.Branch is "AbsenceValidation" or "LexicalPath" ? "StrCpy $R0 -1" : "StrCpy $R0 $0", "StrCpy $R1 $1", "StrCpy $R2 $R9", "StrCpy $R3 " + edge.ErrorRegister, "StrCpy $R4 $7", "StrCpy $R5 $6"];
                string[] values = [edge.Branch, edge.Substage, edge.Error ? "1" : "0", edge.Error ? "$R3" : "NotObserved",
                    edge.Handle ? "$R0" : "NotObserved", "V:$R2", edge.Child ? "V:$R1" : "NotObserved", edge.Attributes ? "1" : "0",
                    edge.Attributes ? "$R4" : "NotObserved", edge.Count ? "$R5" : "NotObserved"];
                var writes = OwnedScanFields.Select((field, ordinal) => "System::Call 'kernel32::SetEnvironmentVariableW(w \"" + ScanEnv(owner, field) + "\",w \"" + values[ordinal] + "\")i.r6'");
                injected.Append(SavedScanAction(edge.Label + "_save", copy.Concat(writes))).Append("Goto ").Append(edge.Target).Append('\n');
            }
            injected.Append(prefix).Append("_continue:\n; END PRIVATE OWNED SCAN HANDLERS ").Append(owner).Append(' ').Append(stage).Append('\n');
            result.Add(new(stage, original, injected.ToString(), Hash(Encoding.UTF8.GetBytes(original)), global, rules[0].Groups["rule"].Value,
                match.Groups["done"].Value, edges.Count, changed, true));
        }
        if (result[0].RuleId != result[1].RuleId) throw new UserInputException("Pre/post scan rule identities differ.");
        return result;
    }

    private static string SavedScanAction(string label, IEnumerable<string> action)
    {
        return string.Join('\n', new[] { "IfErrors " + label + "_error " + label + "_clear", label + "_error:", "System::Store \"s\"", "Push 1", "Goto " + label + "_saved",
            label + "_clear:", "System::Store \"s\"", "Push 0", label + "_saved:" }.Concat(action).Concat(new[] {
            "Pop $9", "StrCmp $9 1 " + label + "_restore_error", "System::Store \"l\"", "ClearErrors", "Goto " + label + "_done",
            label + "_restore_error:", "System::Store \"l\"", "SetErrors", label + "_done:" })) + "\n";
    }

    internal static string ReverseOwnedScanDiagnostics(string source, string owner)
    {
        RequireGuid(owner);
        var edges = Regex.Matches(source, @"(?m)^; PRIVATE OWNED SCAN EDGE " + owner + @" (?<from>[A-Za-z0-9_]+) (?<to>[A-Za-z0-9_]+)\r?$");
        var body = Regex.Replace(source, @"(?ms)^; PRIVATE OWNED SCAN (?:CLEAR|HANDLERS) " + owner + @" (?<stage>pre|post)\r?\n.*?^; END PRIVATE OWNED SCAN (?:CLEAR|HANDLERS) " + owner + @" \k<stage>\r?\n", "");
        foreach (Match edge in edges)
            body = Regex.Replace(body, @"(?<![A-Za-z0-9_])" + Regex.Escape(edge.Groups["from"].Value) + @"(?![A-Za-z0-9_])", edge.Groups["to"].Value);
        return body;
    }

    internal static string OwnedScanFixtureTraceBlock(string owner, string rule, string phase)
    {
        RequireGuid(owner); RequireHash(rule);
        if (phase is not ("pre" or "post" or "readonly-stale")) throw new UserInputException("Choose one controlled refusal phase.");
        return RefusalTraceBlock(owner, rule, phase);
    }

    internal static OwnedScanContext DecodeOwnedScanContext(IReadOnlyDictionary<string, string> fields)
    {
        if (OwnedScanFields.Any(field => !fields.ContainsKey(field))) throw new IOException("Scan context fields are incomplete.");
        string branch = fields["ScanBranch"], substage = fields["ScanSubstage"];
        bool Flag(string field) => fields[field] switch { "0" => false, "1" => true, _ => throw new IOException("Scan observation flag is invalid.") };
        long? Number(string field, long minimum, long maximum)
        {
            var text = fields[field]; if (text == "NotObserved") return null;
            if (!long.TryParse(text, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out var value) || value < minimum || value > maximum
                || value.ToString(CultureInfo.InvariantCulture) != text) throw new IOException("Scan numeric context is invalid.");
            return value;
        }
        string? Text(string field, int limit)
        {
            string text = fields[field]; if (text == "NotObserved") return null;
            if (text.Length > limit || text.Any(char.IsControl) || text == "__OwnedScanOverBudget__") throw new IOException("Scan text context exceeds its exact bounded representation.");
            return text;
        }
        bool errorObserved = Flag("ScanErrorObserved"), attrsObserved = Flag("ScanAttributesObserved");
        var error = Number("ScanError", 0, uint.MaxValue); var handle = Number("ScanHandle", int.MinValue, int.MaxValue);
        var attrs = Number("ScanAttributes", int.MinValue, uint.MaxValue); var count = Number("ScanCount", 0, 65);
        var r9 = Text("ScanR9", 480); var child = Text("ScanChild", 260);
        if (errorObserved != error.HasValue || attrsObserved != attrs.HasValue) throw new IOException("Scan observation flags and values disagree.");
        if (branch == "NotInScan")
        {
            if (substage != "NotObserved" || errorObserved || attrsObserved || handle.HasValue || count.HasValue || r9 != null || child != null)
                throw new IOException("Non-scan refusal contains stale scan context.");
        }
        else
        {
            var allowed = new Dictionary<string, string[]> { ["Allocation"] = ["allocation"], ["FindFirst"] = ["find-first"],
                ["ChildShape"] = ["child-limit", "child-reparse", "child-type"], ["ForeignJournal"] = ["journal-present", "journal-error", "pending-present", "pending-error"], ["FindNext"] = ["find-next"],
                ["AbsenceValidation"] = ["absence-limit", "absence-path", "absence-node-error", "absence-reparse", "absence-type", "absence-root-state", "absence-no-ancestor"],
                ["LexicalPath"] = ["root-zero", "root-bounds", "root-mismatch", "parent-zero", "parent-bounds", "parent-mismatch"] };
            string phase = fields["Phase"];
            if (phase is not ("pre" or "post") || fields["Reason"] != "Stale recovery journal from another recipe"
                || !allowed.TryGetValue(branch, out var stages) || !stages.Any(stage => substage == phase + "." + stage)
                || (branch != "Allocation" && !handle.HasValue) || (branch == "Allocation" && (handle.HasValue || count.HasValue || errorObserved || attrsObserved || child != null))
                || (branch == "FindFirst" && (count.HasValue || attrsObserved || child != null || !errorObserved))
                || (branch == "FindNext" && (attrsObserved || child != null || !errorObserved)) || r9 == null)
                throw new IOException("Scan context does not match the current controlled failure edge.");
            bool requiresCount = branch is "ChildShape" or "ForeignJournal" or "FindNext" or "AbsenceValidation";
            bool requiresChild = branch == "ForeignJournal" || substage.EndsWith(".child-reparse", StringComparison.Ordinal) || substage.EndsWith(".child-type", StringComparison.Ordinal);
            bool validatorObservation = branch == "AbsenceValidation" && !substage.EndsWith(".absence-limit", StringComparison.Ordinal) && !substage.EndsWith(".absence-path", StringComparison.Ordinal);
            bool requiresAttrs = requiresChild || validatorObservation;
            bool requiresError = branch is "FindFirst" or "ForeignJournal" or "FindNext" || validatorObservation || (branch == "LexicalPath" && substage.EndsWith("-zero", StringComparison.Ordinal));
            if (requiresCount != count.HasValue || requiresChild != (child != null) || requiresAttrs != attrsObserved || requiresError != errorObserved)
                throw new IOException("Scan observation flags do not match the exact native instruction boundary.");
            if ((branch is "AbsenceValidation" or "LexicalPath") && handle != -1) throw new IOException("Absence validator context must retain its exact invalid initial handle.");
        }
        return new(branch, substage, errorObserved, error, handle.HasValue ? (int)handle.Value : null, r9, child, attrsObserved, attrs, count.HasValue ? (int)count.Value : null);
    }
}
