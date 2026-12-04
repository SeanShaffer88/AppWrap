using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Core;

// Development qualification only. No fault flag or pause is added to shipped generators.
internal static partial class PortabilizationOwnedChecks
{
    private static readonly string[] DurablePhases = ["Prepared", "Applied", "PortableSaved", "Restored"];

    internal static string RefusalTraceFileName(string owner)
    { RequireGuid(owner); return "OwnedRefusal-" + owner + ".private.ini"; }
    internal static void RequirePrivateRefusalTraceAbsent(string package, string owner)
    {
        var path = Path.Combine(package, RefusalTraceFileName(owner)); InputRules.SafePath(path);
        try { _ = File.GetAttributes(path); throw new IOException("The new owner-bound private trace already exists."); }
        catch (FileNotFoundException) { }
        catch (DirectoryNotFoundException) { }
    }

    internal static string InstrumentPrivateRefusalTrace(string generatedSource, string expectedSha256, string ruleId, string owner)
    {
        RequireHash(expectedSha256); RequireHash(ruleId); RequireGuid(owner);
        if (generatedSource.Length > 1_000_000 || Hash(Encoding.UTF8.GetBytes(generatedSource)) != expectedSha256.ToUpperInvariant()
            || generatedSource.Contains("; PRIVATE OWNED REFUSAL TRACE", StringComparison.Ordinal)
            || Regex.Matches(generatedSource, "(?m)^SetErrorLevel 4\\r?$").Count != 3)
            throw new UserInputException("Private refusal trace requires the exact uninstrumented three-refusal source.");
        var boxes = Regex.Matches(generatedSource, "(?m)^MessageBox MB_OK\\|MB_ICONSTOP \"AppWrap (?:found unfinished or unverifiable value recovery state[.]|stopped at \\$0[.])[^\\r\\n]*");
        if (boxes.Count != 3 || !boxes[0].Value.Contains("found unfinished", StringComparison.Ordinal))
            throw new UserInputException("Private refusal trace anchors changed or are ambiguous.");
        var pre = Regex.Matches(generatedSource, "(?ms)^\\$\\{SegmentPrePrimary\\}\\r?\\n(?<body>.*?)^!macroend\\r?$");
        var post = Regex.Matches(generatedSource, "(?ms)^\\$\\{SegmentPostPrimary\\}\\r?\\n(?<body>.*?)^!macroend\\r?$");
        bool Within(Match box, Group segment) => box.Index >= segment.Index && box.Index + box.Length <= segment.Index + segment.Length;
        if (pre.Count != 1 || post.Count != 1 || Regex.Matches(generatedSource, "(?m)^\\$\\{SegmentPrePrimary\\}\\r?$").Count != 1
            || Regex.Matches(generatedSource, "(?m)^\\$\\{SegmentPostPrimary\\}\\r?$").Count != 1
            || pre[0].Index + pre[0].Length > post[0].Index
            || !Within(boxes[0], pre[0].Groups["body"]) || !Within(boxes[1], pre[0].Groups["body"])
            || !Within(boxes[2], post[0].Groups["body"]) || boxes[1].Index >= boxes[2].Index)
            throw new UserInputException("Private refusal phases differ from the exact reviewed rule.");
        foreach (var phase in DurablePhases)
            if (Regex.Matches(generatedSource, "(?m)^" + Regex.Escape("; AppWrapValuePhase:v1:" + ruleId + ":" + phase + ":AfterDurableWrite") + "\\r?$").Count != 1)
                throw new UserInputException("The exact rule's four durable markers changed or are ambiguous.");
        for (int index = 0; index < boxes.Count; index++)
        {
            var match = boxes[index];
            if (!match.Value.EndsWith("/SD IDOK", StringComparison.Ordinal)
                || !Regex.IsMatch(generatedSource[(match.Index + match.Length)..], "^\\r?\\nSystem::Store \"l\"\\r?\\nSetErrorLevel 4\\r?\\nAbort(?:\\r?\\n|$)"))
                throw new UserInputException("The original refusal message, exit or abort sequence changed.");
            if (index != 0 && !generatedSource[..match.Index].Replace("\r\n", "\n", StringComparison.Ordinal).EndsWith("Pop $0\nStrCpy $0 $0 80\n", StringComparison.Ordinal))
                throw new UserInputException("The exact original refusal reason was not retained.");
        }
        var body = new StringBuilder(generatedSource);
        for (int index = boxes.Count - 1; index >= 0; index--)
            body.Insert(boxes[index].Index, RefusalTraceBlock(owner, ruleId, index == 0 ? "readonly-stale" : index == 1 ? "pre" : "post"));
        var traced = body.ToString();
        foreach (var fragment in BuildOwnedScanFragments(traced, Hash(Encoding.UTF8.GetBytes(traced)), owner))
        {
            if (fragment.RuleId != ruleId) throw new UserInputException("Private diagnostic scan belongs to a different exact rule.");
            if (Regex.Matches(traced, Regex.Escape(fragment.OriginalText)).Count != 1)
                throw new UserInputException("Canonical diagnostic scan range is not unique.");
            traced = traced.Replace(fragment.OriginalText, fragment.InstrumentedText, StringComparison.Ordinal);
        }
        return traced;
    }

    private static string RefusalTraceBlock(string owner, string rule, string phase)
    {
        var label = "aw_owned_refusal_" + owner + "_" + phase.Replace('-', '_');
        var lines = new List<string> { "; PRIVATE OWNED REFUSAL TRACE " + owner + " " + phase,
            "IfErrors " + label + "_save_error " + label + "_save_clear",
            label + "_save_error:", "System::Store \"s\"", "Push 1", "Goto " + label + "_flag_saved", label + "_save_clear:", "System::Store \"s\"", "Push 0", label + "_flag_saved:",
            phase == "readonly-stale" ? "StrCpy $R9 \"unverifiable-value-recovery-state\"" : "StrCpy $R9 $0 80",
            "System::Call 'kernel32::CreateFileW(w \"$EXEDIR\\" + RefusalTraceFileName(owner) + "\",i 0x40000000,i 0,i 0,i 1,i 0x200080,i 0)i.r0'",
            "StrCmp $0 -1 " + label + "_finish", "StrCmp $0 0 " + label + "_finish",
            "System::Call '*(&i2 0xFEFF)i.r2'", "StrCmp $2 0 " + label + "_close",
            "System::Call 'kernel32::WriteFile(i r0,i r2,i 2,*i .r7,i 0)i.r6'", "System::Free $2", "StrCpy $2 0",
            "StrCmp $6 0 " + label + "_close", "StrCmp $7 2 0 " + label + "_close",
            "StrCpy $3 \"[OwnedRefusal]$\\r$\\nSchema=2$\\r$\\nOwner=" + owner + "$\\r$\\nRule=" + rule + "$\\r$\\nPhase=" + phase + "$\\r$\\nReason=$R9$\\r$\\n\"",
            "StrLen $4 $3", "IntOp $4 $4 * 2", "IntCmp $4 4094 " + label + "_write " + label + "_write " + label + "_close",
            label + "_write:", "System::Call 'kernel32::WriteFile(i r0,w r3,i r4,*i .r7,i 0)i.r6'",
            "StrCmp $6 0 " + label + "_close", "StrCmp $7 $4 0 " + label + "_close", "IntOp $8 $4 + 2" };
        foreach (var field in OwnedScanFields)
        {
            string tag = label + "_" + field;
            string fallback = field == "ScanBranch" ? "NotInScan" : field is "ScanErrorObserved" or "ScanAttributesObserved" ? "0" : "NotObserved";
            bool encoded = field is "ScanR9" or "ScanChild";
            int limit = field == "ScanR9" ? 480 : field == "ScanChild" ? 260 : 64;
            int capacity = limit + (encoded ? 3 : 1);
            lines.Add("StrCpy $R6 \"" + fallback + "\"");
            if (phase != "readonly-stale")
            {
                lines.AddRange(["System::Call 'kernel32::GetEnvironmentVariableW(w \"" + ScanEnv(owner, field) + "\",w .R6,i " + capacity + ")i.r6'",
                    "StrCmp $6 0 " + tag + "_missing", "IntCmp $6 " + capacity + " " + tag + "_over " + tag + "_value " + tag + "_over",
                    tag + "_over:", "StrCpy $R6 \"__OwnedScanOverBudget__\"", "Goto " + tag + "_ready",
                    tag + "_missing:", "StrCpy $R6 \"" + fallback + "\"", "Goto " + tag + "_ready", tag + "_value:"]);
                if (encoded) lines.AddRange(["StrCmp $R6 NotObserved " + tag + "_ready", "StrCpy $7 $R6 2", "StrCmp $7 V: 0 " + tag + "_over", "StrCpy $R6 $R6 \"\" 2"]);
                lines.Add(tag + "_ready:");
            }
            lines.AddRange(["StrCpy $3 \"" + field + "=$R6$\\r$\\n\"", "StrLen $4 $3", "IntOp $4 $4 * 2", "IntOp $8 $8 + $4",
                "IntCmp $8 4096 " + tag + "_write " + tag + "_write " + label + "_close", tag + "_write:",
                "System::Call 'kernel32::WriteFile(i r0,w r3,i r4,*i .r7,i 0)i.r6'", "StrCmp $6 0 " + label + "_close", "StrCmp $7 $4 0 " + label + "_close"]);
        }
        lines.AddRange(["System::Call 'kernel32::FlushFileBuffers(i r0)i.r6'", label + "_close:", "System::Call 'kernel32::CloseHandle(i r0)'",
            label + "_finish:", "Pop $9", "StrCmp $9 1 " + label + "_restore_error",
            "System::Store \"l\"", "ClearErrors", "Goto " + label + "_done", label + "_restore_error:",
            "System::Store \"l\"", "SetErrors", label + "_done:", "; END PRIVATE OWNED REFUSAL TRACE " + owner + " " + phase]);
        return string.Join(Environment.NewLine, lines) + Environment.NewLine;
    }

    internal static IReadOnlyDictionary<string, string> DecodePrivateRefusalTrace(byte[] bytes, string owner, string rule)
    {
        RequireGuid(owner); RequireHash(rule);
        if (bytes.Length is < 2 or > 4096 || bytes.Length % 2 != 0 || bytes[0] != 255 || bytes[1] != 254)
            throw new IOException("Private refusal trace encoding or byte bound is invalid.");
        var text = new UnicodeEncoding(false, false, true).GetString(bytes.AsSpan(2));
        if (!text.EndsWith("\r\n", StringComparison.Ordinal)) throw new IOException("Private refusal trace is incomplete.");
        var lines = text.Split("\r\n", StringSplitOptions.None);
        if (lines.Length != 17 || lines[0] != "[OwnedRefusal]" || lines[^1] != "") throw new IOException("Private refusal trace shape changed.");
        var fields = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (var line in lines[1..^1])
        { var pair = line.Split('=', 2); if (pair.Length != 2 || !fields.TryAdd(pair[0], pair[1])) throw new IOException("Private refusal trace fields are malformed."); }
        if (fields.Count != 15 || fields.GetValueOrDefault("Schema") != "2" || fields.GetValueOrDefault("Owner") != owner
            || !string.Equals(fields.GetValueOrDefault("Rule"), rule, StringComparison.OrdinalIgnoreCase)
            || fields.GetValueOrDefault("Phase") is not ("readonly-stale" or "pre" or "post")
            || !fields.TryGetValue("Reason", out var reason) || reason.Length > 80 || reason.Any(char.IsControl)
            || fields["Phase"] == "readonly-stale" && reason != "unverifiable-value-recovery-state")
            throw new IOException("Private refusal trace does not match this owner, rule and bounded phase.");
        _ = DecodeOwnedScanContext(fields);
        return fields;
    }
    internal static void VerifyPrivateRefusalTraceCopy(byte[] bytes, string expectedSha256)
    {
        RequireHash(expectedSha256);
        if (bytes.Length is < 2 or > 4096 || !Hash(bytes).Equals(expectedSha256, StringComparison.OrdinalIgnoreCase))
            throw new IOException("Private refusal trace copy changed or exceeded its byte bound.");
    }

    internal static IReadOnlyDictionary<string, string> CopyAndDecodeOwnedRefusalTrace(AppWrap.Core.Pipeline.SandboxCapturedFile file,
        string destination, string owner, string rule)
    {
        var bytes = ReadCaptured(file, 4096);
        CopyNew(file.PhysicalPath, destination);
        VerifyPrivateRefusalTraceCopy(ReadBounded(destination, 4096), file.Sha256);
        // Preserve bounded, hash-verified raw bytes even when a field cannot be qualified.
        return DecodePrivateRefusalTrace(bytes, owner, rule);
    }

    internal static string InstrumentPrivateSource(string generatedSource, string expectedSha256,
        string ruleId, string phase, string owner)
    {
        RequireHash(expectedSha256); RequireGuid(owner);
        if (!Regex.IsMatch(ruleId, "^[A-Fa-f0-9]{64}$", RegexOptions.CultureInvariant) || !DurablePhases.Contains(phase))
            throw new UserInputException("Choose one exact generated rule and durable journal phase.");
        if (generatedSource.Length > 1_000_000 || Hash(Encoding.UTF8.GetBytes(generatedSource)) != expectedSha256.ToUpperInvariant()
            || !generatedSource.Contains("; AppWrapValueRecipe:v1", StringComparison.Ordinal))
            throw new UserInputException("Private instrumentation requires the exact reviewed v1 generated source.");
        var lines = generatedSource.Replace("\r\n", "\n", StringComparison.Ordinal).Split('\n');
        foreach (var required in DurablePhases)
        {
            var marker = "; AppWrapValuePhase:v1:" + ruleId + ":" + required + ":AfterDurableWrite";
            if (lines.Count(line => line.Trim() == marker) != 1) throw new UserInputException("Durable phase markers changed or are ambiguous.");
        }
        var selected = "; AppWrapValuePhase:v1:" + ruleId + ":" + phase + ":AfterDurableWrite";
        var prefix = "aw_owned_" + owner;
        var body = new StringBuilder();
        foreach (var line in lines)
        {
            body.AppendLine(line);
            if (line.Trim() != selected) continue;
            body.AppendLine("; PRIVATE OWNED TEST INSTRUMENTATION " + owner + " — never a product option");
            body.AppendLine("System::Store \"s\"");
            body.AppendLine("System::Call 'kernel32::GetCurrentProcessId()i.r0'");
            body.AppendLine("CreateDirectory \"$EXEDIR\\Data\\AppWrap\"");
            body.AppendLine("ClearErrors");
            body.AppendLine("FileOpen $1 \"$EXEDIR\\Data\\AppWrap\\OwnedPause-" + owner + ".ini\" w");
            body.AppendLine("IfErrors " + prefix + "_failed");
            body.AppendLine("FileWrite $1 \"[OwnedPause]$\\r$\\nOwner=" + owner + "$\\r$\\nRule=" + ruleId + "$\\r$\\nPhase=" + phase + "$\\r$\\nPID=$0$\\r$\\n\"");
            body.AppendLine("FileClose $1");
            body.AppendLine("StrCpy $2 0");
            body.AppendLine(prefix + "_wait:");
            body.AppendLine("IfFileExists \"$EXEDIR\\Data\\AppWrap\\OwnedRelease-" + owner + ".txt\" " + prefix + "_done");
            body.AppendLine("Sleep 20");
            body.AppendLine("IntOp $2 $2 + 1");
            body.AppendLine("IntCmp $2 3000 " + prefix + "_failed " + prefix + "_wait " + prefix + "_failed");
            body.AppendLine(prefix + "_failed:");
            body.AppendLine("SetErrorLevel 93"); body.AppendLine("Quit");
            body.AppendLine(prefix + "_done:"); body.AppendLine("System::Store \"l\"");
        }
        return body.ToString();
    }

    private static string FrameDigest(IReadOnlyDictionary<string, string> fields, bool current)
    {
        // Closed pure producer function, never a user-selected reflection target.
        var type = typeof(PortabilizationValueRecipe);
        var method = type.GetMethod("ComputeFrameDigest", BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.DeclaredOnly,
            binder: null, types: [typeof(IReadOnlyDictionary<string, string>), typeof(bool)], modifiers: null);
        if (method?.ReturnType != typeof(string) || method.IsGenericMethod)
            throw new IOException("The reviewed private journal digest contract changed.");
        return (string)method.Invoke(null, [fields, current])!;
    }
    private static string Hash(byte[] bytes) => Convert.ToHexString(SHA256.HashData(bytes));
    private static void RequireHash(string value)
    { if (!Regex.IsMatch(value ?? "", "^[A-Fa-f0-9]{64}$", RegexOptions.CultureInvariant)) throw new UserInputException("An exact SHA-256 is required."); }
    private static void RequireGuid(string value)
    { if (!Guid.TryParseExact(value, "N", out _)) throw new UserInputException("An exact owned run identity is required."); }
    private static byte[] ReadBounded(string path, int maximum)
    {
        using var stream = OpenRegular(path);
        if (stream.Length > maximum) throw new IOException("Owned input exceeds its byte limit.");
        var bytes = new byte[checked((int)stream.Length)]; stream.ReadExactly(bytes);
        if (stream.ReadByte() != -1) throw new IOException("Owned input changed during capture.");
        return bytes;
    }
    private static FileStream OpenRegular(string path)
    {
        InputRules.SafePath(path);
        var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
        try
        {
            var type = typeof(PalCompiler).Assembly.GetType("AppWrap.Build.BrandingAssets", throwOnError: true)!;
            var verify = type.GetMethod("VerifyOpenedFile", BindingFlags.NonPublic | BindingFlags.Static | BindingFlags.DeclaredOnly,
                binder: null, types: [typeof(FileStream), typeof(string)], modifiers: null);
            if (verify?.ReturnType != typeof(void)) throw new IOException("Reviewed opened-file identity adapter changed.");
            verify.Invoke(null, [stream, path]); return stream;
        }
        catch { stream.Dispose(); throw; }
    }
}
