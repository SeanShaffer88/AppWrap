using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Projects;

namespace AppWrap.Build;

/// <summary>Closed compiler-input grammar. Runtime review cannot authorize preprocessing or host file capture.</summary>
public static class RuntimeSourcePolicy
{
    public const string LauncherPath = "App/AppInfo/Launcher/Custom.nsh";
    public const string InstallerPath = "Other/Source/PortableApps.comInstallerCustom.nsh";
    public const string PluginInstallerPath = PafLayout.PluginInstallerCustomPath;
    private static readonly HashSet<string> InstallerMacros = new(StringComparer.Ordinal)
        { "CustomCodePreInstall", "CustomCodePostInstall", "CustomCodeOptionalCleanup" };
    private static readonly HashSet<string> LauncherHooks = new(StringComparer.Ordinal)
        { ".onInit", "Init", "Pre", "PrePrimary", "PreSecondary", "PreExec", "PreExecPrimary", "PreExecSecondary", "PostPrimary", "PostSecondary", "Post", "Unload" };
    private static readonly HashSet<string> LogicCommands = new(StringComparer.Ordinal)
        { "If", "IfNot", "ElseIf", "ElseIfNot", "Else", "EndIf", "AndIf", "AndIfNot", "OrIf", "OrIfNot" };
    private static readonly HashSet<string> LogicConditions = new(StringComparer.Ordinal)
        { "Errors", "FileExists", "Silent", "RebootFlag", "Abort" };
    private static readonly HashSet<string> RuntimeCommands = new(StringComparer.OrdinalIgnoreCase)
    {
        "StrCpy", "StrCmp", "StrCmpS", "StrLen", "IntOp", "IntCmp", "IntCmpU", "Goto", "IfErrors", "ClearErrors", "SetErrors",
        "IfFileExists", "IfSilent", "IfAbort", "IfRebootFlag", "SetRebootFlag", "Push", "Pop", "Exch", "Sleep", "DetailPrint", "MessageBox",
        "Abort", "Quit", "Return", "Exec", "ExecWait", "ExecShell", "ReadEnvStr", "ExpandEnvStrings", "GetFullPathName", "GetTempFileName",
        "SetOutPath", "SetOverwrite", "CreateDirectory", "CopyFiles", "Rename", "Delete", "RMDir", "FileOpen", "FileRead", "FileWrite", "FileClose",
        "FileSeek", "FileReadByte", "FileWriteByte", "ReadINIStr", "WriteINIStr", "DeleteINIStr", "DeleteINISec", "FlushINI",
        "ReadRegStr", "ReadRegDWORD", "WriteRegStr", "WriteRegExpandStr", "WriteRegDWORD", "WriteRegBin", "DeleteRegValue", "DeleteRegKey",
        "EnumRegKey", "EnumRegValue", "SetRegView", "SetShellVarContext", "GetErrorLevel", "SetErrorLevel", "FindFirst", "FindNext", "FindClose",
        "FindWindow", "SendMessage", "IsWindow", "ShowWindow", "GetDlgItem", "EnableWindow", "CreateShortCut", "SetFileAttributes",
        "GetFileTime", "GetDLLVersion", "SetDetailsPrint", "SetDetailsView", "BringToFront", "HideWindow", "LockWindow", "SetAutoClose",
        "System::Call", "System::Alloc", "System::Free", "System::Store", "nsExec::Exec", "nsExec::ExecToLog", "nsExec::ExecToStack",
        "inetc::get", "inetc::post", "NSISdl::download", "NSISdl::download_quiet"
    };

    public static IEnumerable<BuildDiagnostic> Validate(ProjectDocumentDraft document, IReadOnlyList<TrustApproval> approvals) => Validate(document, approvals, [document]);

    public static string Resolve(ProjectDocumentDraft document, IReadOnlyList<TrustApproval> approvals, IReadOnlyList<ProjectDocumentDraft> documents)
    {
        var diagnostics = Validate(document, approvals, documents).Where(d => d.Severity == BuildDiagnosticSeverity.Error).ToArray();
        if (diagnostics.Length != 0) throw new UserInputException(string.Join("\n", diagnostics.Select(d => d.Message)));
        return CapturedSourceClosure.Expand(document, documents, approvals, false);
    }
    public static CapturedSourceText ResolveWithOrigins(ProjectDocumentDraft document, IReadOnlyList<TrustApproval> approvals, IReadOnlyList<ProjectDocumentDraft> documents)
    {
        var diagnostics = Validate(document, approvals, documents).Where(d => d.Severity == BuildDiagnosticSeverity.Error).ToArray();
        if (diagnostics.Length != 0) throw new UserInputException(string.Join("\n", diagnostics.Select(d => d.Code + ": " + d.Message)));
        return CapturedSourceClosure.ExpandWithOrigins(document, documents, approvals, false);
    }

    public static IEnumerable<BuildDiagnostic> Validate(ProjectDocumentDraft document, IReadOnlyList<TrustApproval> approvals, IReadOnlyList<ProjectDocumentDraft> documents)
    {
        var diagnostics = new List<BuildDiagnostic>();
        if (CapturedSourceClosure.NormalizeLines(document.Text).Split('\n').All(line => StripComment(line).Trim().Length == 0)) return diagnostics;
        var path = document.RelativePath.Replace('\\', '/');
        var launcher = path.Equals(LauncherPath, StringComparison.OrdinalIgnoreCase);
        var installer = path.Equals(InstallerPath, StringComparison.OrdinalIgnoreCase) || path.Equals(PluginInstallerPath, StringComparison.OrdinalIgnoreCase);
        if (!launcher && !installer)
        {
            diagnostics.Add(Error("RuntimeSourceExportOnly", "This source has no supported captured runtime consumer; preserve/export it without compiling.", document.RelativePath));
            return diagnostics;
        }
        if (Encoding.UTF8.GetByteCount(document.Text) > 1_000_000)
            return [Error("RuntimeSourceSize", "Runtime source exceeds the 1 MB limit.", path)];
        var purpose = launcher ? "launcher" : "installer";
        var hash = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(document.Text)));
        if (!approvals.Any(a => a.RelativePath.Replace('\\', '/').Equals(path, StringComparison.OrdinalIgnoreCase)
            && a.Sha256.Equals(hash, StringComparison.OrdinalIgnoreCase) && a.Purpose.Equals(purpose, StringComparison.OrdinalIgnoreCase)
            && a.Scope == "RuntimeSource"))
            diagnostics.Add(new("RuntimeSourceReviewRequired", BuildDiagnosticSeverity.Error,
                "Review this exact runtime source before compilation. Changes invalidate the review.", path,
                Hint: "Approve its SHA-256 with purpose '" + purpose + "' and scope RuntimeSource.", Effect: BuildDiagnosticEffect.ReviewRequired));
        string expanded;
        try { expanded = CapturedSourceClosure.Expand(document, documents, approvals, false); }
        catch (UserInputException error) { diagnostics.Add(Error("RuntimeIncludeClosure", error.Message, path)); return diagnostics; }
        bool inMacro = false, segmentFile = false;
        var names = new HashSet<string>(StringComparer.Ordinal);
        var lines = CapturedSourceClosure.NormalizeLines(expanded).Split('\n');
        for (var i = 0; i < lines.Length; i++)
        {
            var raw = lines[i];
            var line = StripComment(raw).Trim();
            if (line.Length == 0) continue;
            if (line.EndsWith('\\') || line.Contains("/*", StringComparison.Ordinal) || line.Contains("*/", StringComparison.Ordinal)
                || line.Contains("$%", StringComparison.Ordinal) || line.Any(c => char.IsControl(c) && c != '\t'))
            { diagnostics.Add(Error("RuntimeSourceLexical", "Continuations, block comments and compiler environment expansion are export-only.", path, i + 1)); continue; }
            if (launcher && line == "${SegmentFile}" && !segmentFile && !inMacro)
            { segmentFile = true; continue; }
            if (launcher && line.StartsWith("${Segment", StringComparison.Ordinal) && line.EndsWith('}') && !inMacro)
            {
                var hook = line[9..^1];
                if (segmentFile && LauncherHooks.Contains(hook) && names.Add(hook)) { inMacro = true; continue; }
            }
            var macroDeclaration = Regex.Match(line, @"^!macro[ \t]+([A-Za-z_][A-Za-z0-9_]*)$", RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);
            if (installer && macroDeclaration.Success && !inMacro)
            {
                var name = macroDeclaration.Groups[1].Value;
                if (InstallerMacros.Contains(name) && names.Add(name)) { inMacro = true; continue; }
            }
            if (line.Equals("!macroend", StringComparison.OrdinalIgnoreCase) && inMacro) { inMacro = false; continue; }
            if (inMacro && IsSafeLogicCondition(line)) continue;
            if (!inMacro || line.Contains("${", StringComparison.Ordinal) || line.StartsWith('!'))
            { diagnostics.Add(Error("RuntimeSourceDirective", "Only supported runtime hook bodies compile. Uncaptured includes, definitions, output directives and indirect preprocessing are export-only.", path, i + 1)); continue; }
            var command = line.Split([' ', '\t'], 2)[0];
            if (Regex.IsMatch(line, @"^[A-Za-z_][A-Za-z0-9_]*:$", RegexOptions.CultureInvariant)) continue;
            if (!RuntimeCommands.Contains(command))
                diagnostics.Add(Error("RuntimeSourceInstruction", "Unsupported runtime instruction: " + command + ". It is preserved for export.", path, i + 1));
        }
        if (inMacro) diagnostics.Add(Error("RuntimeSourceUnclosedMacro", "Close the runtime hook with !macroend.", path, lines.Length));
        if (names.Count == 0 && document.Text.Trim().Length != 0) diagnostics.Add(Error("RuntimeSourceNoHook", "No supported runtime hook is defined.", path));
        if (!diagnostics.Any(d => d.Severity == BuildDiagnosticSeverity.Error)) diagnostics.Add(new("RuntimeSourceUsed", BuildDiagnosticSeverity.Information,
            "Exact reviewed runtime hooks are compiled from the captured source. Compiler-time execution and uncaptured includes are refused.", path, Effect: BuildDiagnosticEffect.Used));
        return diagnostics;
    }

    private static readonly HashSet<string> ComparisonOperators = new(StringComparer.Ordinal)
        { "==", "!=", "S==", "S!=", "=", "<>", "<", "<=", ">", ">=", "U<", "U<=", "U>", "U>=" };

    private static bool IsSafeLogicCondition(string line)
    {
        var command = Regex.Match(line, @"^\$\{([A-Za-z]+)\}(?:[ \t]+(.*))?$", RegexOptions.CultureInvariant);
        if (!command.Success || !LogicCommands.Contains(command.Groups[1].Value)) return false;
        var name = command.Groups[1].Value; var arguments = command.Groups[2].Value;
        if (name is "Else" or "EndIf") return arguments.Length == 0;
        var tokens = Regex.Matches(arguments, "\"[^\"]*\"|[^ \t]+").Cast<Match>().Select(match => match.Value).ToArray();
        if (tokens.Length == 1 && tokens[0].StartsWith("${", StringComparison.Ordinal) && tokens[0].EndsWith('}'))
            return LogicConditions.Contains(tokens[0][2..^1]) && tokens[0] != "${FileExists}";
        if (tokens.Length == 2 && tokens[0] == "${FileExists}") return SafeLogicOperand(tokens[1]);
        // Never dispatch caller-supplied literal operators such as Cmd through LogicLib's private macro emitter.
        return tokens.Length == 3 && ComparisonOperators.Contains(tokens[1]) && SafeLogicOperand(tokens[0]) && SafeLogicOperand(tokens[2]);
    }
    private static bool SafeLogicOperand(string token)
    {
        var quoted = token.Length >= 2 && token[0] == '"' && token[^1] == '"';
        var value = quoted ? token[1..^1] : token;
        if (!quoted && (value.Length == 0 || value.Any(char.IsWhiteSpace))) return false;
        // Pinned LogicLib wraps arguments in backticks. Reject every delimiter/expansion that could escape that wrapper.
        if (value.Any(char.IsControl) || value.IndexOfAny(['`', '\'', '"', '!', '#', ';', '%', '{', '}']) >= 0) return false;
        return !Regex.Replace(value, @"\$[A-Za-z0-9_]+", "", RegexOptions.CultureInvariant).Contains('$');
    }

    private static BuildDiagnostic Error(string code, string message, string path, int? line = null) =>
        new(code, BuildDiagnosticSeverity.Error, message, path, line, "Use captured supported runtime hooks, or export this source for manual work.", BuildDiagnosticEffect.UnsupportedForTarget);

    private static string StripComment(string line)
    {
        char quote = '\0';
        for (var i = 0; i < line.Length; i++)
        {
            var c = line[i];
            if (i > 0 && line[i - 1] == '$') continue;
            if (quote != '\0') { if (c == quote) quote = '\0'; continue; }
            if (c is '"' or '\'' or '`') quote = c;
            else if (c is ';' or '#') return line[..i];
        }
        return line;
    }
}
