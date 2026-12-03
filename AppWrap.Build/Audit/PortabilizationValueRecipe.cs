using System.Collections.Immutable;
using System.Security.Cryptography;
using System.Text;
using AppWrap.Core;
using AppWrap.Core.Audit;

namespace AppWrap.Build.Audit;

/// <summary>Composable closed hooks. PreExecPrimaryBody retains its original CLR/member name for
/// compatibility but MUST run first in CustomPrePrimary, immediately after PrePrimaryGuardBody,
/// before imported/parent/built-in mutation hooks. Never run it in CustomPreExecPrimary.</summary>
public sealed record GeneratedValueRecipe(string Identity, string PreExecPrimaryBody, string PostPrimaryBody,
    IReadOnlyList<string> RuntimeDataRelativePaths)
{
    public IReadOnlyList<GeneratedValueStorage> Storage { get; init; } = [];
    public string PrePrimaryGuardBody { get; init; } = "";
}
public sealed record GeneratedValueStorage(string RuleId, string CurrentRelativePath, string JournalRelativePath, PortabilizationValueRule Rule);
/// <summary>Private qualification bytes only, never normal UI/log evidence or distributed defaults.</summary>
public sealed record ParsedPortableValue(bool Present, string Kind, ImmutableArray<byte> Data);

/// <summary>Deterministic, closed exact-value hooks. Runtime bytes never enter generated source/default data.
/// Existing shared HKCU key required; absence of its exact value is supported. No key creation/deletion.
/// Requires Unicode NSIS and Windows 10 CompareObjectHandles. Runtime qualification is separate.</summary>
public static class PortabilizationValueRecipe
{
    // This finite policy also supplies the emitted initial-error cases. Native enumeration
    // and the following CreateNew transaction retain their independent runtime checks.
    internal static bool AcceptsScanAbsence(int handle, int error, IReadOnlyList<(int Attributes, int Error)> nodes)
    {
        if (handle != -1 || error is not (2 or 3) || nodes.Count is < 2 or > 64) return false;
        bool ancestor = false;
        for (int index = 0; index < nodes.Count; index++)
        {
            var node = nodes[index];
            if (node.Attributes == -1) { if (node.Error is not (2 or 3)) return false; }
            else
            {
                if ((node.Attributes & 0x400) != 0 || (node.Attributes & 0x10) == 0) return false;
                if (index != 0) ancestor = true;
            }
        }
        return ancestor && (error == 2 || nodes[0].Attributes == -1);
    }
    public const string ProducerVersion = "AppWrapValueRecipe:v1";
    private const int RefusalExitCode = 4;
    private const string Section = "AppWrapValue";
    private static readonly string[] JournalFields = ["Schema", "Rule", "Machine", "User", "Package", "View", "PID", "Creation", "Phase", "OriginalPresent", "OriginalKind", "OriginalHex", "ExpectedPresent", "ExpectedKind", "ExpectedHex"];
    private static readonly string[] CurrentFields = ["Schema", "Rule", "View", "Present", "Kind", "Hex"];

    public static GeneratedValueRecipe Generate(IReadOnlyList<PortabilizationValueRule> rules, string appId)
    {
        ArgumentNullException.ThrowIfNull(rules);
        if (string.IsNullOrWhiteSpace(appId) || appId.Length > 100 || appId.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not ('.' or '_' or '-')))
            throw new UserInputException("Use a bounded ASCII application identity for exact-value recipes.");
        if (rules.Count > 16) throw new UserInputException("Exact-value recipes support at most 16 reviewed rules.");
        var identities = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var rule in rules)
        {
            if (rule == null || rule.LogicalKeyPath == null || !rule.LogicalKeyPath.StartsWith(@"HKCU\Software\", StringComparison.OrdinalIgnoreCase)
                || rule.LogicalKeyPath.Length > 512 || rule.LogicalKeyPath.Split('\\').Any(part => part is "" or "." or ".." || part.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not (' ' or '.' or '_' or '-')))
                || string.IsNullOrWhiteSpace(rule.ValueName) || rule.ValueName.Length > 120 || rule.ValueName.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not (' ' or '.' or '_' or '-'))
                || rule.Kind is not ("REG_SZ" or "REG_DWORD") || rule.View != "Shared" || !Enum.IsDefined(rule.Disposition)
                || string.IsNullOrWhiteSpace(rule.OwnershipEvidence) || rule.OwnershipEvidence.Length > 512 || rule.OwnershipEvidence.Any(char.IsControl)
                || !identities.Add(rule.LogicalKeyPath + "\0" + rule.ValueName)
                || rule.LogicalKeyPath.Split('\\').Any(part => new[] { "Microsoft", "Windows", "Classes", "CLSID", "Uninstall", "Run", "RunOnce", "Policies", "Services" }.Contains(part, StringComparer.OrdinalIgnoreCase)))
                throw new UserInputException("Use distinct reviewed exact REG_SZ/REG_DWORD values in existing non-system shared HKCU Software keys; overlapping, missing, ambiguous or whole-key rules are unsupported.");
        }
        var persistent = rules.Where(rule => rule.Disposition == PortabilizationValueDisposition.Persistent)
            .OrderBy(rule => rule.LogicalKeyPath, StringComparer.OrdinalIgnoreCase).ThenBy(rule => rule.ValueName, StringComparer.OrdinalIgnoreCase).ToArray();
        string RuleIdentity(PortabilizationValueRule rule) => Hash(ProducerVersion + "\0" + appId.ToUpperInvariant() + "\0" + rule.LogicalKeyPath.ToUpperInvariant() + "\0" + rule.ValueName.ToUpperInvariant() + "\0" + rule.Kind + "\0Shared");
        var ids = persistent.Select(RuleIdentity).ToArray();
        var identity = Hash(ProducerVersion + "\0" + appId.ToUpperInvariant() + "\0" + string.Join('\0', ids));
        var pre = new StringBuilder(); var post = new StringBuilder(); var paths = new List<string>(); var storage = new List<GeneratedValueStorage>();
        for (int index = 0; index < persistent.Length; index++)
        {
            var rule = persistent[index]; var id = ids[index];
            var scope = Hash(rule.LogicalKeyPath.ToUpperInvariant() + "\0" + rule.ValueName.ToUpperInvariant())[..24];
            var emitter = new Emitter(rule, id, scope, ids);
            pre.Append(emitter.Emit(pre: true)); post.Append(emitter.Emit(pre: false));
            foreach (var name in new[] { "journal.ini", "current.ini", "pending.ini" }) paths.Add("Data/AppWrap/RegistryValues/" + id + "/" + name);
            storage.Add(new(id, "Data/AppWrap/RegistryValues/" + id + "/current.ini", "Data/AppWrap/RegistryValues/" + id + "/journal.ini", rule with { }));
        }
        if (Encoding.UTF8.GetByteCount(pre.ToString()) + Encoding.UTF8.GetByteCount(post.ToString()) > 850000)
            throw new UserInputException("The exact-value recipes exceed the captured runtime source budget; reduce the rule count.");
        return new(identity, pre.ToString(), post.ToString(), paths.ToImmutableArray())
            { Storage = storage.ToImmutableArray(), PrePrimaryGuardBody = EarlyStaleGuard(ids, identity) };
    }
    private static string Hash(string value) => Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(value)));
    private static string EarlyStaleGuard(IReadOnlyList<string> activeIds, string identity)
    {
        var text = new StringBuilder(); var p = "awv_stale_" + identity[..16].ToLowerInvariant();
        void L(string line) => text.AppendLine(line);
        L("; AppWrapValueRecipe:v1:ReadonlyPrePrimaryGuard"); L("System::Store \"s\"");
        L("StrCpy $R0 0"); L("StrCpy $R1 -1"); L("StrCpy $R2 0");
        text.Append(RuntimeLexicalPath.Emit("$EXEDIR\\Data\\AppWrap\\RegistryValues", "$R9", p + "_fail", p + "_lex_root")); L("StrCpy $0 $R9"); L("StrCpy $1 0");
        L(p + "_walk:"); L("IntOp $1 $1 + 1"); L($"IntCmp $1 64 {p}_fail 0 {p}_fail");
        L("System::Call 'kernel32::GetFileAttributesW(w r0)i.r6 ?e'"); L("Pop $7");
        L($"StrCmp $6 -1 {p}_missing"); L("IntOp $7 $6 & 0x400"); L($"StrCmp $7 0 0 {p}_fail");
        L("IntOp $7 $6 & 0x10"); L($"StrCmp $7 0 {p}_fail");
        L($"StrCmp $0 $R9 0 {p}_parent"); L("StrCpy $R2 1"); L($"Goto {p}_parent");
        L(p + "_missing:"); L($"StrCmp $7 2 {p}_parent"); L($"StrCmp $7 3 0 {p}_fail");
        L(p + "_parent:"); text.Append(RuntimeLexicalPath.Emit("$0\\..", "$2", p + "_fail", p + "_lex_parent")); L($"StrCmp $0 $2 {p}_walk_done"); L("StrCpy $0 $2"); L($"Goto {p}_walk");
        L(p + "_walk_done:"); L($"StrCmp $R2 0 {p}_done"); L("System::Alloc 592"); L("Pop $R0"); L($"StrCmp $R0 0 {p}_fail");
        L("System::Call 'kernel32::FindFirstFileW(w \"$R9\\*\",i R0)i.R1 ?e'"); L("Pop $7");
        L($"StrCmp $R1 -1 {p}_empty"); L($"StrCmp $R1 0 {p}_fail"); L("StrCpy $2 0");
        L(p + "_scan:"); L("IntOp $2 $2 + 1"); L($"IntCmp $2 64 0 0 {p}_fail");
        L("System::Call '*$R0(i .r6,&v40,&w260 .r0)'"); L($"StrCmpS $0 . {p}_next"); L($"StrCmpS $0 .. {p}_next");
        L("IntOp $7 $6 & 0x400"); L($"StrCmp $7 0 0 {p}_fail"); L("IntOp $7 $6 & 0x10"); L($"StrCmp $7 0 {p}_fail");
        // Pending is uncertain for every ID, including currently active rules. It must
        // refuse here before PAL's built-in PrePrimary mutation sections can run.
        foreach (var file in new[] { "pending.ini" })
        {
            L($"System::Call 'kernel32::GetFileAttributesW(w \"$R9\\$0\\{file}\")i.r6 ?e'"); L("Pop $7");
            L($"StrCmp $6 -1 0 {p}_fail"); var absent = p + "_absent_" + file.Replace('.', '_');
            L($"StrCmp $7 2 {absent}"); L($"StrCmp $7 3 0 {p}_fail"); L(absent + ":");
        }
        foreach (var id in activeIds) L($"StrCmp $0 {id} {p}_next");
        L("System::Call 'kernel32::GetFileAttributesW(w \"$R9\\$0\\journal.ini\")i.r6 ?e'"); L("Pop $7");
        L($"StrCmp $6 -1 0 {p}_fail"); L($"StrCmp $7 2 {p}_next"); L($"StrCmp $7 3 0 {p}_fail");
        L(p + "_next:"); L("System::Call 'kernel32::FindNextFileW(i R1,i R0)i.r6 ?e'"); L("Pop $7");
        L($"StrCmp $6 1 {p}_scan"); L($"StrCmp $7 18 {p}_done"); L($"Goto {p}_fail");
        L(p + "_empty:"); L($"StrCmp $7 2 {p}_done"); L($"Goto {p}_fail");
        L(p + "_fail:"); L($"StrCmp $R1 -1 {p}_fail_no_find"); L($"StrCmp $R1 0 {p}_fail_no_find"); L("System::Call 'kernel32::FindClose(i R1)'");
        L(p + "_fail_no_find:"); L($"StrCmp $R0 0 {p}_fail_no_memory"); L("System::Free $R0"); L(p + "_fail_no_memory:");
        L("MessageBox MB_OK|MB_ICONSTOP \"AppWrap found unfinished or unverifiable value recovery state. Keep all files in Data\\AppWrap\\RegistryValues beneath this portable app. Finish recovery with the earlier reviewed recipe before changing value rules. No application or shared-value change was started.\" /SD IDOK");
        L("System::Store \"l\""); L($"SetErrorLevel {RefusalExitCode}"); L("Abort");
        L(p + "_done:"); L($"StrCmp $R1 -1 {p}_done_no_find"); L($"StrCmp $R1 0 {p}_done_no_find"); L("System::Call 'kernel32::FindClose(i R1)'");
        L(p + "_done_no_find:"); L($"StrCmp $R0 0 {p}_done_no_memory"); L("System::Free $R0"); L(p + "_done_no_memory:"); L("System::Store \"l\"");
        return text.ToString();
    }
    internal static string ComputeFrameDigest(IReadOnlyDictionary<string, string> fields, bool current)
    {
        var order = current ? CurrentFields : JournalFields;
        if (fields.Count > order.Length + 1 || fields.Keys.Any(key => key != "Digest" && !order.Contains(key, StringComparer.Ordinal)))
            throw new UserInputException("The private value frame contains unknown fields.");
        using var digest = IncrementalHash.CreateHash(HashAlgorithmName.SHA256); int bytes = 0;
        foreach (var key in order)
        {
            if (!fields.TryGetValue(key, out var value) || value == null || value.Length > 961 || value.Any(char.IsControl))
                throw new UserInputException("The private value frame is missing a bounded canonical field.");
            var encoded = Encoding.Unicode.GetBytes(value + "\0");
            if ((bytes += encoded.Length) > 16384) throw new UserInputException("The private value frame exceeds 16 KiB.");
            digest.AppendData(encoded);
        }
        return Convert.ToHexString(digest.GetHashAndReset());
    }
    /// <summary>Bounded inert current-frame reader for private owned qualification. Grants no execution or recovery authority.</summary>
    public static ParsedPortableValue ParseCurrent(IReadOnlyDictionary<string, string> fields, string expectedRuleId, string expectedKind)
    {
        ArgumentNullException.ThrowIfNull(fields);
        if (fields.Count != CurrentFields.Length + 1 || !fields.TryGetValue("Digest", out var digest) || digest == null || digest.Length != 64
            || !ComputeFrameDigest(fields, current: true).Equals(digest, StringComparison.OrdinalIgnoreCase)
            || fields["Schema"] != "1" || fields["Rule"] != expectedRuleId || fields["View"] != "Shared"
            || expectedKind is not ("REG_SZ" or "REG_DWORD")) throw new UserInputException("The private portable-value frame identity, schema or digest is invalid.");
        var hex = fields["Hex"];
        if (!hex.StartsWith('X') || hex.Length > 961 || (hex.Length - 1) % 2 != 0 || hex.Skip(1).Any(c => !char.IsAsciiHexDigit(c)))
            throw new UserInputException("The private portable-value HEX frame is invalid.");
        if (fields["Present"] == "0")
        {
            if (fields["Kind"] != "0" || hex != "X") throw new UserInputException("Absent and empty portable values must remain distinct.");
            return new(false, "Absent", []);
        }
        var kind = expectedKind == "REG_SZ" ? "1" : "4";
        var data = Convert.FromHexString(hex[1..]);
        if (fields["Present"] != "1" || fields["Kind"] != kind || data.Length > 480
            || expectedKind == "REG_SZ" && data.Length % 2 != 0 || expectedKind == "REG_DWORD" && data.Length != 4)
            throw new UserInputException("The private portable value has unsupported presence, type or size.");
        return new(true, expectedKind, data.ToImmutableArray());
    }

    // All helpers below emit inline runtime instructions only; no Function/Call/macros/preprocessor expansion.
    private sealed class Emitter(PortabilizationValueRule rule, string id, string scope, IReadOnlyList<string> activeRuleIds)
    {
        private StringBuilder code = new();
        private string tag = "";
        private int serial;
        private string Fail => tag + "_refuse";
        private string Journal => "$R9\\journal.ini";
        private string Current => "$R9\\current.ini";
        private string Pending => "$R9\\pending.ini";
        private string Env => "AW_VALUE_" + id[..24];
        private string ReasonEnv => "AW_VALUE_REASON_" + id[..24];
        private int DeclaredKind => rule.Kind == "REG_SZ" ? 1 : 4;
        private void L(string line) => code.AppendLine(line);
        private string Label(string purpose) => tag + "_" + purpose + "_" + (++serial);
        private void Reason(string reason) => L($"System::Call 'kernel32::SetEnvironmentVariableW(w \"{ReasonEnv}\",w \"{reason}\")i.r6'");
        private void Need(string register, string value = "1") => L($"StrCmpS {register} {value} 0 {Fail}");
        private void Read(string file, string field, string register = "$0") { L("ClearErrors"); L($"ReadINIStr {register} \"{file}\" {Section} {field}"); L($"IfErrors {Fail}"); }
        private void Write(string file, string field, string value) { L("ClearErrors"); L($"WriteINIStr \"{file}\" {Section} {field} \"{value}\""); L($"IfErrors {Fail}"); }
        private void CloseReader() { var skip = Label("reader_closed"); L($"StrCmp $8 0 {skip}"); L("System::Call 'kernel32::CloseHandle(i r8)i.r6'"); L("StrCpy $8 0"); L(skip + ":"); }

        internal string Emit(bool pre)
        {
            code = new(); serial = 0; tag = "awv_" + id[..16].ToLowerInvariant() + (pre ? "_pre" : "_post");
            L("; " + ProducerVersion); L("System::Store \"s\"");
            if (pre) L("; AppWrapValuePreparation:v1:RequiresFirstCustomPrePrimary");
            L("; Expected-state checks are optimistic: matching concurrent writers cannot be identified perfectly.");
            foreach (var register in new[] { "$R6", "$R7", "$R8", "$2", "$3", "$4", "$8" }) L("StrCpy " + register + " 0");
            code.Append(RuntimeLexicalPath.Emit("$EXEDIR\\Data\\AppWrap\\RegistryValues\\" + id, "$R9", Fail, Label("lex_active")));
            L("StrLen $0 $R9"); L($"IntCmp $0 480 0 0 {Fail}");
            Identity(); Directories(); StaleJournalGuard(); ProfileMappingGuard(); OpenKey();
            L("System::Alloc 480"); L("Pop $R6"); L($"StrCmp $R6 0 {Fail}");
            if (pre) EmitPre(); else EmitPost();
            L($"Goto {tag}_done");
            L(Fail + ":");
            L($"ReadEnvStr $0 \"{ReasonEnv}\""); L("Push $0");
            Cleanup();
            L("Pop $0"); L("StrCpy $0 $0 80");
            L($"MessageBox MB_OK|MB_ICONSTOP \"AppWrap stopped at $0. Keep Data\\AppWrap\\RegistryValues\\{id} beneath this portable app for recovery. Close the earlier owned application before retrying; never copy recovery journals between machines or packages. Resolve exact-value conflicts before deleting recovery files. No neighboring values were removed.\" /SD IDOK");
            L("System::Store \"l\""); L($"SetErrorLevel {RefusalExitCode}"); L("Abort");
            L(tag + "_done:");
            if (!pre) ReleaseMutex();
            L($"System::Call 'kernel32::SetEnvironmentVariableW(w \"{ReasonEnv}\",i 0)i.r6'");
            CloseReader(); L("System::Call 'advapi32::RegCloseKey(i R7)i.r6'"); L("System::Free $R6");
            L("System::Store \"l\"");
            return code.ToString();
        }
        private void Identity()
        {
            Reason("Machine and user identity");
            // Missing OS API must refuse before the initial host mutation, not only during post restoration.
            L("System::Call 'kernelbase::CompareObjectHandles(i -1,i -1)i.r6'"); Need("$6");
            L("System::Call 'kernel32::GetCurrentProcessId()i.R5'");
            L("System::Call 'kernel32::GetProcessTimes(i -1,*l .R4,*l .r0,*l .r1,*l .r7)i.r6 ?e'"); L("Pop $7"); Need("$6");
            L("System::Call 'advapi32::RegGetValueW(i 0x80000002,w \"SOFTWARE\\Microsoft\\Cryptography\",w \"MachineGuid\",i 0x10002,i 0,w .R3,*i 128 r7)i.r6'"); Need("$6", "0");
            L("StrCmp $R3 \"\" " + Fail);
            L("System::Call 'advapi32::OpenProcessToken(i -1,i 8,*i .r0)i.r6 ?e'"); L("Pop $7"); Need("$6");
            L("System::Alloc 1024"); L("Pop $1");
            var tokenFail = Label("token_fail"); var tokenDone = Label("token_done");
            L($"StrCmp $1 0 {tokenFail}");
            L("System::Call 'advapi32::GetTokenInformation(i r0,i 1,i r1,i 1024,*i .r7)i.r6 ?e'"); L("Pop $7"); L($"StrCmp $6 1 0 {tokenFail}");
            L("System::Call '*$1(i .r2)'");
            L("System::Call 'advapi32::ConvertSidToStringSidW(i r2,*i .r2)i.r6 ?e'"); L("Pop $7"); L($"StrCmp $6 1 0 {tokenFail}");
            L("System::Call '*$2(&w185 .R2)'"); L("System::Call 'kernel32::LocalFree(i r2)i.r2'");
            L("System::Free $1"); L("System::Call 'kernel32::CloseHandle(i r0)i.r6'"); L($"Goto {tokenDone}");
            L(tokenFail + ":"); L("System::Free $1"); L("System::Call 'kernel32::CloseHandle(i r0)i.r6'"); L("StrCpy $2 0"); L($"Goto {Fail}");
            L(tokenDone + ":"); L("StrCpy $2 0"); L("StrLen $0 $R2"); L($"IntCmp $0 184 0 0 {Fail}"); L($"StrCmp $R2 \"\" {Fail}");
            L("StrCpy $3 0"); L("StrCpy $4 0");
        }
        private void Directories()
        {
            Reason("Private recovery path");
            L("StrCpy $0 $R9"); L("StrCpy $1 0"); var loop = Label("path_walk"); var parent = Label("path_parent"); var done = Label("path_done");
            L(loop + ":"); L("IntOp $1 $1 + 1"); L($"IntCmp $1 64 {Fail} 0 {Fail}");
            L("System::Call 'kernel32::GetFileAttributesW(w r0)i.r6 ?e'"); L("Pop $7");
            L($"StrCmp $6 -1 0 {parent}"); L($"StrCmp $7 2 {parent}"); L($"StrCmp $7 3 0 {Fail}");
            L(parent + ":"); var exists = Label("path_exists"); L($"StrCmp $6 -1 {exists}");
            L("IntOp $7 $6 & 0x400"); L($"StrCmp $7 0 0 {Fail}"); L("IntOp $7 $6 & 0x10"); L($"StrCmp $7 0 {Fail}");
            L(exists + ":"); code.Append(RuntimeLexicalPath.Emit("$0\\..", "$5", Fail, Label("lex_directory_parent"))); L($"StrCmp $0 $5 {done}"); L("StrCpy $0 $5"); L($"Goto {loop}");
            L(done + ":"); L("StrCpy $2 0"); L("ClearErrors"); L("CreateDirectory \"$R9\""); L($"IfErrors {Fail}");
        }
        private void OpenKey()
        {
            Reason("Existing shared registry key");
            L("StrCpy $R7 0x80000001"); int index = 0;
            foreach (var part in rule.LogicalKeyPath.Split('\\').Skip(1))
            {
                var opened = Label("key_opened_" + index++);
                L($"System::Call 'advapi32::RegOpenKeyExW(i R7,w \"{part}\",i 8,i 3,*i .r0)i.r6'");
                L($"StrCmp $R7 0x80000001 {opened}"); L("System::Call 'advapi32::RegCloseKey(i R7)'"); L(opened + ":"); L("StrCpy $R7 0"); Need("$6", "0"); L("StrCpy $R7 $0");
                L("System::Call 'advapi32::RegQueryValueExW(i R7,w \"SymbolicLinkValue\",i 0,*i .r7,i 0,*i .r6)i.r0'");
                var safe = Label("key_not_link"); L($"StrCmp $0 2 {safe}"); L($"StrCmp $0 0 0 {Fail}"); L($"StrCmp $7 6 {Fail}"); L(safe + ":");
            }
        }
        private void ProfileMappingGuard()
        {
            Reason("Private INI mapping");
            // Profile APIs can redirect INI writes to the registry. Refuse any mapping for
            // these exact private names (both registry views/full-path forms), before use.
            L("; AppWrapValueIniTransport:v1:UnicodeBOM:NoRegistryMapping");
            foreach (var filename in new[] { "journal.ini", "current.ini", "pending.ini" })
            {
                foreach (var name in new[] { filename, "$R9\\" + filename })
                foreach (var access in new[] { "0x101", "0x201" })
                {
                    var absent = Label("ini_unmapped"); var present = Label("ini_mapped");
                    L($"System::Call 'advapi32::RegOpenKeyExW(i 0x80000002,w \"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\IniFileMapping\\{name}\",i 8,i {access},*i .r0)i.r6'");
                    L($"StrCmp $6 2 {absent}"); L($"StrCmp $6 3 {absent}"); L($"StrCmp $6 0 {present}"); L($"Goto {Fail}");
                    L(present + ":"); L("System::Call 'advapi32::RegCloseKey(i r0)'"); L($"Goto {Fail}"); L(absent + ":");
                }
                var noCache = Label("ini_no_existing_cache"); L($"IfFileExists \"$R9\\{filename}\" 0 {noCache}");
                code.Append(RuntimeProfileCache.EmitRequest("$R9\\" + filename));
                L(noCache + ":");
            }
        }
        private void StaleJournalGuard()
        {
            Reason("Stale recovery journal from another recipe");
            L("; AppWrapValueJournalGuard:v2:ImmediateChildren:64");
            var loop = Label("stale_scan"); var next = Label("stale_next"); var fail = Label("stale_refuse"); var done = Label("stale_done"); var noHandle = Label("stale_no_handle");
            var firstFailed = Label("stale_first_failed"); var validate = Label("stale_absence_validate"); var released = Label("stale_absence_released"); var complete = Label("stale_complete");
            L("System::Alloc 592"); L("Pop $2"); L($"StrCmp $2 0 {Fail}");
            L("System::Call 'kernel32::FindFirstFileW(w \"$EXEDIR\\Data\\AppWrap\\RegistryValues\\*\",i r2)i.r0 ?e'"); L("Pop $5");
            L($"StrCmp $0 -1 {firstFailed}"); L($"StrCmp $0 0 {noHandle}"); L("StrCpy $6 0");
            L(loop + ":"); L("IntOp $6 $6 + 1"); L($"IntCmp $6 64 0 0 {fail}");
            L("System::Call '*$2(i .r7,&v40,&w260 .r1)'");
            L($"StrCmpS $1 . {next}"); L($"StrCmpS $1 .. {next}");
            L("IntOp $5 $7 & 0x400"); L($"StrCmp $5 0 0 {fail}"); L("IntOp $5 $7 & 0x10"); L($"StrCmp $5 0 {fail}");
            foreach (var allowed in activeRuleIds) L($"StrCmp $1 {allowed} {next}");
            // Only immediate unknown children with no journal are left untouched. Every
            // existing unknown journal, access error or reparse point is an actionable refusal.
            foreach (var file in new[] { "journal.ini", "pending.ini" })
            {
                var absent = Label("stale_file_absent");
                L($"System::Call 'kernel32::GetFileAttributesW(w \"$EXEDIR\\Data\\AppWrap\\RegistryValues\\$1\\{file}\")i.r7 ?e'"); L("Pop $5");
                L($"StrCmp $7 -1 0 {fail}"); L($"StrCmp $5 2 {absent}"); L($"StrCmp $5 3 0 {fail}"); L(absent + ":");
            }
            L(next + ":"); L("System::Call 'kernel32::FindNextFileW(i r0,i r2)i.r7 ?e'"); L("Pop $5"); L($"StrCmp $7 1 {loop}"); L($"StrCmp $5 18 0 {fail}"); L($"Goto {done}");
            L(fail + ":"); L("System::Call 'kernel32::FindClose(i r0)'"); L(noHandle + ":"); L("System::Free $2"); L("StrCpy $2 0"); L($"Goto {Fail}");
            L(done + ":"); L("System::Call 'kernel32::FindClose(i r0)'");
            L(released + ":"); L("System::Free $2"); L("StrCpy $2 0"); L($"Goto {complete}");
            L(firstFailed + ":");
            var safeErrors = new[] { 2, 3 }.Where(error => AcceptsScanAbsence(-1, error, [(-1, error), (0x10, 0)])).ToArray();
            foreach (var error in safeErrors) L($"StrCmp $5 {error} {validate}");
            // The final comparison is a distinct original-error refusal edge for diagnostics.
            L($"StrCmp $5 3 0 {noHandle}"); L($"Goto {validate}");
            L(validate + ":"); EmitScanAbsenceValidation(noHandle, released);
            L(complete + ":"); L("; AppWrapValueJournalGuard:v2:End");
        }

        private void EmitScanAbsenceValidation(string failure, string success)
        {
            var walk = Label("stale_absence_walk"); var missing = Label("stale_absence_missing"); var parent = Label("stale_absence_parent");
            var root = Label("stale_absence_root"); var top = Label("stale_absence_top"); var accepted = Label("stale_absence_accepted"); var rejected = Label("stale_absence_rejected");
            var limit = Label("stale_absence_limit"); var path = Label("stale_absence_path"); var nodeError = Label("stale_absence_node_error");
            var reparse = Label("stale_absence_reparse"); var type = Label("stale_absence_type"); var rootState = Label("stale_absence_root_state"); var noAncestor = Label("stale_absence_no_ancestor");
            var saveError = Label("stale_absence_save_error"); var saveClear = Label("stale_absence_save_clear"); var saved = Label("stale_absence_saved");
            L("; AppWrapValueAbsenceProof:v1:FixedRoot:64:NoCreate"); L($"IfErrors {saveError} {saveClear}");
            L(saveError + ":"); L("System::Store \"s\""); L("Push 1"); L($"Goto {saved}");
            L(saveClear + ":"); L("System::Store \"s\""); L("Push 0"); L(saved + ":");
            L("StrCpy $R1 $5"); L("StrCpy $R3 0"); L("StrCpy $6 0");
            code.Append(RuntimeLexicalPath.Emit("$EXEDIR\\Data\\AppWrap\\RegistryValues", "$R4", path, Label("lex_absence_root")));
            L($"StrCmp $R4 \"\" {path}"); L("StrLen $1 $R4"); L($"IntCmp $1 480 0 0 {path}"); L("StrCpy $0 $R4");
            L(walk + ":"); L("IntOp $6 $6 + 1"); L($"IntCmp $6 64 0 0 {limit}");
            L("System::Call 'kernel32::GetFileAttributesW(w r0)i.r7 ?e'"); L("Pop $5"); L($"StrCmp $7 -1 {missing}");
            L("IntOp $1 $7 & 0x400"); L($"StrCmp $1 0 0 {reparse}"); L("IntOp $1 $7 & 0x10"); L($"StrCmp $1 0 {type}");
            L($"StrCmp $6 1 {root}"); L("StrCpy $R3 1"); L($"Goto {parent}");
            L(root + ":");
            if (!AcceptsScanAbsence(-1, 3, [(0x10, 0), (0x10, 0)]))
            { L($"StrCmp $R1 3 0 {parent}"); L("StrCpy $5 $R1"); L($"Goto {rootState}"); }
            L($"Goto {parent}");
            L(missing + ":"); L($"StrCmp $5 2 {parent}"); L($"StrCmp $5 3 0 {nodeError}");
            L(parent + ":"); code.Append(RuntimeLexicalPath.Emit("$0\\..", "$1", path, Label("lex_absence_parent"))); L($"StrCmp $0 $1 {top}"); L("StrCpy $0 $1"); L($"Goto {walk}");
            L(top + ":"); L($"StrCmp $R3 1 0 {noAncestor}"); L($"Goto {accepted}");
            foreach (var target in new[] { limit, path, nodeError, reparse, type, rootState, noAncestor }) { L(target + ":"); L($"Goto {rejected}"); }
            void Restore(string label, string target)
            {
                var flagged = Label("stale_absence_restore_error");
                L(label + ":"); L("Pop $9"); L($"StrCmp $9 1 {flagged}"); L("System::Store \"l\""); L("ClearErrors"); L($"Goto {target}");
                L(flagged + ":"); L("System::Store \"l\""); L("SetErrors"); L($"Goto {target}");
            }
            Restore(accepted, success); Restore(rejected, failure);
        }
        private string MutexName => "Global\\AppWrapValue_" + scope + "_$R2";
        private void AcquireMutex()
        {
            Reason("Exclusive exact-value ownership");
            L($"System::Call 'kernel32::CreateMutexW(i 0,i 0,w \"{MutexName}\")i.R8 ?e'"); L("Pop $7"); L($"StrCmp $R8 0 {Fail}");
            L("System::Call 'kernel32::WaitForSingleObject(i R8,i 0)i.r6'"); var held = Label("mutex_held"); L($"StrCmp $6 0 {held}"); L($"StrCmp $6 128 0 {Fail}"); L(held + ":");
        }
        private void RememberMutex()
        {
            L($"System::Call 'kernel32::SetEnvironmentVariableW(w \"{Env}\",w R8)i.r6 ?e'"); L("Pop $7"); Need("$6");
        }
        private void ReleaseMutex()
        {
            var done = Label("mutex_release_done"); L($"StrCmp $R8 0 {done}");
            L("System::Call 'kernel32::ReleaseMutex(i R8)i.r6'"); L("System::Call 'kernel32::CloseHandle(i R8)i.r6'"); L("StrCpy $R8 0");
            L(done + ":"); L($"System::Call 'kernel32::SetEnvironmentVariableW(w \"{Env}\",i 0)i.r6'");
        }
        private void EmitPre()
        {
            L($"ReadEnvStr $0 \"{Env}\""); L($"StrCmp $0 \"\" 0 {Fail}"); AcquireMutex(); RememberMutex();
            RequireNoPending();
            var fresh = Label("fresh"); L($"IfFileExists \"{Journal}\" 0 {fresh}");
            LoadFrame(Journal, current: false); DeadOwner(); Recover();
            L(fresh + ":");
            L($"IfFileExists \"{Pending}\" {Fail}");
            Snapshot();
            FrameBase(Pending, current: false); Write(Pending, "PID", "$R5"); Write(Pending, "Creation", "$R4"); Write(Pending, "Phase", "Prepared");
            StoreSnapshot(Pending, "Original"); StoreSnapshot(Pending, "Expected");
            var noCurrent = Label("no_current"); L($"IfFileExists \"{Current}\" 0 {noCurrent}");
            LoadFrame(Current, current: true); LoadSnapshot(Current, ""); StoreSnapshot(Pending, "Expected"); CloseReader();
            L(noCurrent + ":"); Commit(Pending, Journal, current: false); PhaseMarker("Prepared");
            LoadFrame(Journal, current: false); Snapshot(); Compare(Journal, "Original", Fail);
            var apply = Label("apply_portable"); var applied = Label("portable_applied"); Compare(Journal, "Expected", apply); L($"Goto {applied}");
            L(apply + ":"); LoadSnapshot(Journal, "Expected"); Apply(); L(applied + ":"); Snapshot(); Compare(Journal, "Expected", Fail);
            RewriteJournal("Applied"); PhaseMarker("Applied");
        }
        private void EmitPost()
        {
            RequireNoPending();
            var end = tag + "_done"; L($"IfFileExists \"{Journal}\" 0 {end}"); LoadFrame(Journal, current: false);
            Read(Journal, "PID"); var recovery = Label("post_recovery"); L($"StrCmpS $0 $R5 0 {recovery}"); Read(Journal, "Creation"); L($"StrCmpS $0 $R4 0 {recovery}");
            L($"ReadEnvStr $0 \"{Env}\""); L($"StrCmp $0 \"\" {Fail}");
            L($"System::Call 'kernel32::OpenMutexW(i 0x100001,i 0,w \"{MutexName}\")i.R8 ?e'"); L("Pop $7"); L($"StrCmp $R8 0 {Fail}");
            L("System::Call 'kernelbase::CompareObjectHandles(i r0,i R8)i.r6'"); Need("$6");
            // Positive current-thread ownership proof, then reacquire before reading/mutating state.
            L("System::Call 'kernel32::ReleaseMutex(i R8)i.r6 ?e'"); L("Pop $7"); Need("$6"); L("System::Call 'kernel32::CloseHandle(i r0)i.r6'");
            L("System::Call 'kernel32::WaitForSingleObject(i R8,i 0)i.r6'"); Need("$6", "0"); RememberMutex();
            Snapshot(); var absent = Label("final_absent"); L($"StrCmp $9 0 {absent}"); Need("$R0", DeclaredKind.ToString()); L(absent + ":");
            RewriteJournal("Applied", replaceExpected: true);
            // Only a normal, verified live-owner post path writes portable current data.
            LoadFrame(Journal, current: false); LoadSnapshot(Journal, "Expected"); FrameBase(Pending, current: true); StoreSnapshot(Pending, "");
            var noCurrent = Label("post_no_current"); L($"IfFileExists \"{Current}\" 0 {noCurrent}"); LoadFrame(Current, current: true); L(noCurrent + ":"); Commit(Pending, Current, current: true);
            RewriteJournal("PortableSaved"); PhaseMarker("PortableSaved");
            LoadFrame(Journal, current: false); Snapshot(); Compare(Journal, "Expected", Fail); RestoreOriginal();
            RewriteJournal("Restored"); PhaseMarker("Restored"); DeleteJournal(); L($"Goto {end}");
            L(recovery + ":"); CloseReader(); AcquireMutex(); LoadFrame(Journal, current: false); DeadOwner(); Recover();
        }
        private void Recover()
        {
            Read(Journal, "Phase"); var restored = Label("recovery_restored"); L($"StrCmpS $0 Restored {restored}");
            Snapshot(); var original = Label("recovery_original"); var allowed = Label("recovery_allowed"); Compare(Journal, "Expected", original); L($"Goto {allowed}");
            L(original + ":"); Compare(Journal, "Original", Fail); L(allowed + ":");
            RestoreOriginal(); RewriteJournal("Restored");
            L($"; AppWrapValueRecoveryRestored:v1:{id}:AfterDurableWrite");
            L(restored + ":"); DeleteJournal();
        }
        private void RequireNoPending()
        {
            Reason("Unfinished private pending frame"); var absent = Label("pending_absent");
            L($"System::Call 'kernel32::GetFileAttributesW(w \"{Pending}\")i.r6 ?e'"); L("Pop $7");
            L($"StrCmp $6 -1 0 {Fail}"); L($"StrCmp $7 2 {absent}"); L($"StrCmp $7 3 0 {Fail}"); L(absent + ":");
        }
        private void DeadOwner()
        {
            Reason("Live or reused process ownership");
            Read(Journal, "PID", "$0"); Digits("$0", 10);
            L("System::Call 'kernel32::OpenProcess(i 0x101000,i 0,i r0)i.r1 ?e'"); L("Pop $7");
            var gone = Label("owner_dead"); var opened = Label("owner_open"); L($"StrCmp $1 0 0 {opened}"); L($"StrCmp $7 87 {gone}"); L($"Goto {Fail}");
            L(opened + ":"); L("System::Call 'kernel32::GetProcessTimes(i r1,*l .r5,*l .r0,*l .r6,*l .r7)i.r7 ?e'"); L("Pop $0");
            var processFail = Label("owner_query_failed"); L($"StrCmp $7 1 0 {processFail}"); Read(Journal, "Creation", "$0");
            var reused = Label("owner_reused"); L($"StrCmpS $0 $5 0 {reused}"); L("System::Call 'kernel32::WaitForSingleObject(i r1,i 0)i.r7'");
            L("System::Call 'kernel32::CloseHandle(i r1)'"); Need("$7", "0"); L($"Goto {gone}");
            L(reused + ":"); L("System::Call 'kernel32::CloseHandle(i r1)'"); L($"Goto {Fail}");
            L(processFail + ":"); L("System::Call 'kernel32::CloseHandle(i r1)'"); L($"Goto {Fail}"); L(gone + ":"); L("StrCpy $2 0");
        }
        private void Snapshot()
        {
            Reason("Supported exact value type and size");
            L("StrCpy $R0 0"); L("StrCpy $R1 \"\""); L("StrCpy $9 0");
            L($"System::Call 'advapi32::RegQueryValueExW(i R7,w \"{rule.ValueName}\",i 0,*i .R0,i R6,*i 480 r7)i.r6'");
            var done = Label("snapshot_done"); L($"StrCmp $6 2 {done}"); Need("$6", "0"); L("StrCpy $9 1"); ValidateBytes();
            L("System::Call 'crypt32::CryptBinaryToStringW(i R6,i r7,i 0x4000000c,w .R1,*i 961)i.r6 ?e'"); L("Pop $0"); Need("$6");
            L(done + ":"); var present = Label("snapshot_present"); L($"StrCmp $9 1 {present}"); L("StrCpy $R0 0"); L("StrCpy $R1 \"\""); L(present + ":");
        }
        private void ValidateBytes()
        {
            L($"IntCmp $7 480 0 0 {Fail}"); var text = Label("bytes_text"); var done = Label("bytes_done");
            L($"StrCmp $R0 1 {text}"); Need("$R0", "4"); Need("$7", "4"); L($"Goto {done}");
            L(text + ":"); L("IntOp $0 $7 % 2"); Need("$0", "0"); L(done + ":");
        }
        private void StoreSnapshot(string file, string prefix)
        { Write(file, prefix + "Present", "$9"); Write(file, prefix + "Kind", "$R0"); Write(file, prefix + "Hex", "X$R1"); }
        private void LoadSnapshot(string file, string prefix)
        {
            Read(file, prefix + "Present", "$9"); Read(file, prefix + "Kind", "$R0"); Read(file, prefix + "Hex", "$R1");
            L("StrCpy $0 $R1 1"); Need("$0", "X"); L("StrCpy $R1 $R1 \"\" 1"); L("StrLen $0 $R1"); L($"IntCmp $0 960 0 0 {Fail}");
            var absent = Label("value_absent"); var done = Label("value_decoded"); L($"StrCmpS $9 0 {absent}"); Need("$9");
            L("IntOp $1 $0 % 2"); Need("$1", "0");
            var empty = Label("value_empty"); L($"StrCmp $R1 \"\" {empty}");
            L("System::Call 'crypt32::CryptStringToBinaryW(w R1,i 0,i 12,i R6,*i 480 r7,i 0,i 0)i.r6 ?e'"); L("Pop $0"); Need("$6"); ValidateBytes();
            L("System::Call 'crypt32::CryptBinaryToStringW(i R6,i r7,i 0x4000000c,w .r0,*i 961)i.r6 ?e'"); L("Pop $1"); Need("$6"); L($"StrCmpS $0 $R1 0 {Fail}"); L($"Goto {done}");
            L(empty + ":"); Need("$R0", "1"); L("StrCpy $7 0"); L($"Goto {done}");
            L(absent + ":"); Need("$R0", "0"); L($"StrCmpS $R1 \"\" 0 {Fail}"); L("StrCpy $7 0"); L(done + ":");
        }
        private void Apply()
        {
            Reason("Exact value write and restoration");
            var absent = Label("apply_absent"); var done = Label("apply_done"); L($"StrCmp $9 0 {absent}");
            L($"System::Call 'advapi32::RegSetValueExW(i R7,w \"{rule.ValueName}\",i 0,i R0,i R6,i r7)i.r6'"); Need("$6", "0"); L($"Goto {done}");
            L(absent + ":"); L($"System::Call 'advapi32::RegDeleteValueW(i R7,w \"{rule.ValueName}\")i.r6'"); L($"StrCmp $6 2 {done}"); Need("$6", "0"); L(done + ":");
        }
        private void RestoreOriginal()
        {
            var apply = Label("restore_original"); var done = Label("original_restored");
            Compare(Journal, "Original", apply); L($"Goto {done}"); L(apply + ":");
            LoadSnapshot(Journal, "Original"); Apply(); Snapshot(); Compare(Journal, "Original", Fail); L(done + ":");
        }
        private void Compare(string file, string prefix, string mismatch)
        {
            Reason("Exact value state conflict");
            Read(file, prefix + "Present"); L($"StrCmpS $0 $9 0 {mismatch}"); Read(file, prefix + "Kind"); L($"StrCmpS $0 $R0 0 {mismatch}");
            Read(file, prefix + "Hex"); L("StrCpy $0 $0 \"\" 1"); L($"StrCmpS $0 $R1 0 {mismatch}");
        }
        private void FrameBase(string file, bool current)
        {
            // CREATE_NEW proves staging ownership; an explicit UTF-16LE BOM keeps paths
            // lossless when WritePrivateProfileString backs the allowed NSIS INI commands.
            L($"System::Call 'kernel32::CreateFileW(w \"{file}\",i 0x40000000,i 0,i 0,i 1,i 0x200080,i 0)i.r0 ?e'"); L("Pop $7"); L($"StrCmp $0 -1 {Fail}"); L($"StrCmp $0 0 {Fail}");
            L("System::Call '*(&i2 0xFEFF)i.r2'"); var bom = Label("bom_ready"); L($"StrCmp $2 0 0 {bom}"); L("System::Call 'kernel32::CloseHandle(i r0)'"); L($"Goto {Fail}"); L(bom + ":");
            L("System::Call 'kernel32::WriteFile(i r0,i r2,i 2,*i .r7,i 0)i.r6 ?e'"); L("Pop $5");
            L("System::Call 'kernel32::CloseHandle(i r0)'"); L("System::Free $2"); L("StrCpy $2 0"); Need("$6"); Need("$7", "2");
            Write(file, "Schema", "1"); Write(file, "Rule", id); Write(file, "View", "Shared");
            if (!current) { Write(file, "Machine", "$R3"); Write(file, "User", "$R2"); Write(file, "Package", "$EXEDIR"); }
        }
        private void PinFrame(string file)
        {
            CloseReader();
            L($"System::Call 'kernel32::CreateFileW(w \"{file}\",i 0x80000000,i 1,i 0,i 3,i 0x200000,i 0)i.r8 ?e'"); L("Pop $7");
            L($"StrCmp $8 -1 {Fail}"); L($"StrCmp $8 0 {Fail}");
            L("System::Alloc 52"); L("Pop $2"); L($"StrCmp $2 0 {Fail}"); L("System::Call 'kernel32::GetFileInformationByHandle(i r8,i r2)i.r6 ?e'"); L("Pop $7"); Need("$6");
            L("System::Call '*$2(i .r0,&v28,i .r1,i .r5,i .r7)'"); L("System::Free $2"); L("StrCpy $2 0");
            L("IntOp $0 $0 & 0x400"); Need("$0", "0"); Need("$1", "0"); L($"IntCmpU $5 16384 0 0 {Fail}"); Need("$7", "1");
        }
        private void LoadFrame(string file, bool current)
        {
            Reason("Private frame identity and schema");
            PinFrame(file); Read(file, "Schema"); Need("$0"); Read(file, "Rule"); Need("$0", id); Read(file, "View"); Need("$0", "Shared");
            if (!current)
            {
                Read(file, "Machine"); L($"StrCmpS $0 $R3 0 {Fail}"); Read(file, "User"); L($"StrCmpS $0 $R2 0 {Fail}"); Read(file, "Package"); L($"StrCmpS $0 $EXEDIR 0 {Fail}");
                Read(file, "PID"); Digits("$0", 10); L("IntOp $7 $0 + 0"); L($"StrCmpS $7 $0 0 {Fail}"); L($"IntCmp $7 0 {Fail} {Fail}");
                Read(file, "Creation"); Digits("$0", 20);
                L("System::Call '*(l r0)i.r2'"); L($"StrCmp $2 0 {Fail}"); L("System::Call '*$2(l .r7)'"); L("System::Free $2"); L("StrCpy $2 0");
                L($"StrCmpS $7 $0 0 {Fail}"); L($"StrCmpS $0 0 {Fail}");
                Read(file, "Phase"); var phase = Label("phase_valid"); foreach (var value in new[] { "Prepared", "Applied", "PortableSaved", "Restored" }) L($"StrCmpS $0 {value} {phase}"); L($"Goto {Fail}"); L(phase + ":");
            }
            HashFrame(file, current); Read(file, "Digest"); L($"StrCmpS $0 $5 0 {Fail}");
            if (current) { LoadSnapshot(file, ""); var absent = Label("portable_absent"); L($"StrCmp $9 0 {absent}"); Need("$R0", DeclaredKind.ToString()); L(absent + ":"); }
            else { LoadSnapshot(file, "Original"); LoadSnapshot(file, "Expected"); }
        }
        private void Digits(string register, int maximum)
        {
            L($"StrLen $1 {register}"); L($"IntCmp $1 0 {Fail}"); L($"IntCmp $1 {maximum} 0 0 {Fail}"); L("StrCpy $6 0");
            var loop = Label("digits"); var digit = Label("digit"); var done = Label("digits_done"); L(loop + ":"); L($"IntCmp $6 $1 {done}");
            L($"StrCpy $7 {register} 1 $6"); foreach (var value in "0123456789") L($"StrCmpS $7 {value} {digit}"); L($"Goto {Fail}"); L(digit + ":"); L("IntOp $6 $6 + 1"); L($"Goto {loop}"); L(done + ":");
        }
        private void HashFrame(string file, bool current)
        {
            Reason("Private frame integrity");
            L("System::Call 'advapi32::CryptAcquireContextW(*i .r4,i 0,i 0,i 24,i 0xF0000000)i.r6 ?e'"); L("Pop $7"); Need("$6");
            L("System::Call 'advapi32::CryptCreateHash(i r4,i 0x800c,i 0,i 0,*i .r3)i.r6 ?e'"); L("Pop $7"); Need("$6");
            foreach (var field in current ? CurrentFields : JournalFields)
            {
                Read(file, field, "$1"); L("StrLen $0 $1"); L($"IntCmp $0 961 0 0 {Fail}"); L("IntOp $0 $0 + 1"); L("IntOp $0 $0 * 2");
                L("System::Call 'advapi32::CryptHashData(i r3,w r1,i r0,i 0)i.r6 ?e'"); L("Pop $7"); Need("$6");
            }
            L("System::Alloc 32"); L("Pop $2"); L($"StrCmp $2 0 {Fail}");
            L("System::Call 'advapi32::CryptGetHashParam(i r3,i 2,i r2,*i 32,i 0)i.r6 ?e'"); L("Pop $7"); Need("$6");
            L("System::Call 'crypt32::CryptBinaryToStringW(i r2,i 32,i 0x4000000c,w .r5,*i 65)i.r6 ?e'"); L("Pop $7"); Need("$6");
            L("System::Free $2"); L("StrCpy $2 0"); L("System::Call 'advapi32::CryptDestroyHash(i r3)'"); L("StrCpy $3 0"); L("System::Call 'advapi32::CryptReleaseContext(i r4,i 0)'"); L("StrCpy $4 0");
        }
        private void Commit(string source, string destination, bool current)
        {
            HashFrame(source, current); Write(source, "Digest", "$5");
            Reason("Private profile cache flush"); code.Append(RuntimeProfileCache.EmitRequest(source));
            Reason("Durable private journal commit");
            L($"System::Call 'kernel32::CreateFileW(w \"{source}\",i 0xC0000000,i 1,i 0,i 3,i 0x200000,i 0)i.r0 ?e'"); L("Pop $7"); L($"StrCmp $0 -1 {Fail}"); L($"StrCmp $0 0 {Fail}");
            L("System::Call 'kernel32::FlushFileBuffers(i r0)i.r6 ?e'"); L("Pop $7"); L("System::Call 'kernel32::CloseHandle(i r0)'"); Need("$6"); CloseReader();
            L($"System::Call 'kernel32::MoveFileExW(w \"{source}\",w \"{destination}\",i 9)i.r6 ?e'"); L("Pop $7"); Need("$6");
        }
        private void RewriteJournal(string phase, bool replaceExpected = false)
        {
            L($"System::Call 'kernel32::CopyFileW(w \"{Journal}\",w \"{Pending}\",i 1)i.r6 ?e'"); L("Pop $7"); Need("$6");
            Write(Pending, "Phase", phase); if (replaceExpected) StoreSnapshot(Pending, "Expected"); Commit(Pending, Journal, current: false);
        }
        private void PhaseMarker(string phase) => L($"; AppWrapValuePhase:v1:{id}:{phase}:AfterDurableWrite");
        private void DeleteJournal()
        {
            CloseReader(); L($"System::Call 'kernel32::DeleteFileW(w \"{Journal}\")i.r6 ?e'"); L("Pop $7"); Need("$6");
        }
        private void Cleanup()
        {
            CloseReader();
            var hashDone = Label("hash_cleanup"); L($"StrCmp $3 0 {hashDone}"); L("System::Call 'advapi32::CryptDestroyHash(i r3)'"); L(hashDone + ":");
            var contextDone = Label("context_cleanup"); L($"StrCmp $4 0 {contextDone}"); L("System::Call 'advapi32::CryptReleaseContext(i r4,i 0)'"); L(contextDone + ":");
            var memoryDone = Label("memory_cleanup"); L($"StrCmp $2 0 {memoryDone}"); L("System::Free $2"); L(memoryDone + ":");
            var rawDone = Label("raw_cleanup"); L($"StrCmp $R6 0 {rawDone}"); L("System::Free $R6"); L(rawDone + ":");
            var keyDone = Label("key_cleanup"); L($"StrCmp $R7 0 {keyDone}"); L($"StrCmp $R7 0x80000001 {keyDone}"); L("System::Call 'advapi32::RegCloseKey(i R7)'"); L(keyDone + ":"); ReleaseMutex();
            L($"System::Call 'kernel32::SetEnvironmentVariableW(w \"{ReasonEnv}\",i 0)i.r6'");
        }
    }
}
