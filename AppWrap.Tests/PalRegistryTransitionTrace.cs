using System.Collections.Immutable;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AppWrap.Core;

/// <summary>Development-only guarded trace of existing PAL operations. Never used by normal builds.</summary>
internal static class PalRegistryTransitionTrace
{
    internal const string Version = "appwrap-pal-registry-trace-v1";
    internal const string RegistrySha256 = "8D0B0FC966C57F000B6E4278611289D6851D4291DC2A764BEB3C8CE1751314BE";
    internal const string KeysSha256 = "C1C7412734CF9872C39BBAA088B7C37B6D87EF13C79E83F00537A806CEE382FC";
    internal sealed record TraceSource(string RelativePath, string OriginalSha256, string PatchedSha256, string OriginalPath, string PatchedPath, string PatchPath);
    internal sealed record TracePatch(string ManifestPath, string RelativeTraceDirectory, string Nonce, string ContextSha256, string Version, ImmutableArray<TraceSource> Sources);
    internal sealed record TraceSummary(bool Complete, int RecordCount, bool Truncated, string? FailureReason);

    internal static TracePatch Apply(string privatePalBackend, string nonce, string contextSha256)
    {
        if (nonce.Length != 32 || !nonce.All(char.IsAsciiHexDigit) || contextSha256.Length != 64 || !contextSha256.All(char.IsAsciiHexDigit))
            throw new InvalidDataException("Use the exact issued hexadecimal trace nonce and context hash.");
        contextSha256 = contextSha256.ToUpperInvariant();
        InputRules.SafePath(privatePalBackend);
        var originals = new[] { (Relative: "Other/Source/Segments/Registry.nsh", Sha: RegistrySha256), (Relative: "Other/Source/Segments/RegistryKeys.nsh", Sha: KeysSha256) };
        var input = originals.Select(item =>
        {
            var path = Path.Combine(privatePalBackend, item.Relative); InputRules.SafePath(path);
            var bytes = File.ReadAllBytes(path);
            if (Hash(bytes) != item.Sha) throw new InvalidDataException("The pinned PAL registry source changed; no diagnostic compile is allowed.");
            return (item.Relative, item.Sha, Path: path, Bytes: bytes, Text: new UTF8Encoding(false, true).GetString(bytes));
        }).ToArray();
        var relativeTrace = "Data/AppWrap/ValidationTrace/" + nonce;
        const string predicate = "\t${registry::KeyExists} `${_b}` $_LOGICLIB_TEMP\n";
        if (Count(input[0].Text, predicate) != 1) throw new InvalidDataException("The original KeyExists predicate site changed.");
        var registry = Header(nonce, contextSha256) + input[0].Text.Replace(predicate,
            predicate + "\t!insertmacro AWRT_Record \"$_AWRT_Phase\" \"KeyExists\" \"\" \"${_b}\" \"$_LOGICLIB_TEMP\"\n", StringComparison.Ordinal);
        var keys = InstrumentKeys(input[1].Text);
        var transformed = new[] { registry, keys };
        var folder = Path.Combine(privatePalBackend, "Other", "Source", "AppWrap-RegistryTrace");
        if (Directory.Exists(folder) || File.Exists(folder)) throw new IOException("The private trace provenance path is occupied.");
        Directory.CreateDirectory(folder);
        var sources = ImmutableArray.CreateBuilder<TraceSource>();
        for (int index = 0; index < input.Length; index++)
        {
            var item = input[index]; var bytes = Encoding.UTF8.GetBytes(transformed[index]); var name = Path.GetFileNameWithoutExtension(item.Path);
            var original = Path.Combine(folder, name + ".original.nsh"); var patched = Path.Combine(folder, name + ".patched.nsh"); var patch = Path.Combine(folder, name + ".patch");
            WriteNew(original, item.Bytes); WriteNew(patched, bytes);
            var oldLines = item.Text[..^1].Split('\n', StringSplitOptions.None); var newLines = transformed[index][..^1].Split('\n', StringSplitOptions.None);
            WriteNew(patch, Encoding.UTF8.GetBytes("--- a/" + item.Relative + "\n+++ b/" + item.Relative + "\n@@ -1," + oldLines.Length + " +1," + newLines.Length + " @@\n"
                + string.Concat(oldLines.Select(line => "-" + line + "\n")) + string.Concat(newLines.Select(line => "+" + line + "\n"))));
            sources.Add(new(item.Relative, item.Sha, Hash(bytes), original, patched, patch));
        }
        var manifest = Path.Combine(folder, "trace.json");
        var result = new TracePatch(manifest, relativeTrace, nonce, contextSha256, Version, sources.ToImmutable());
        WriteNew(manifest, JsonSerializer.SerializeToUtf8Bytes(result));
        // All transforms and provenance are complete before either source is replaced.
        // A failed replacement leaves an unqualified private stage; the caller must not compile it.
        for (int index = 0; index < input.Length; index++)
        {
            var item = input[index]; if (Hash(File.ReadAllBytes(item.Path)) != item.Sha) throw new IOException("Private trace input changed before replacement.");
            var pending = item.Path + ".awrt-pending"; WriteNew(pending, Encoding.UTF8.GetBytes(transformed[index]));
            File.Move(pending, item.Path, overwrite: true);
        }
        return result;
    }

    private static string InstrumentKeys(string source)
    {
        var lines = source.Split('\n', StringSplitOptions.None); var result = new StringBuilder(); string phase = "";
        int hooks = 0, ends = 0, observations = 0;
        foreach (var line in lines.Take(lines.Length - 1))
        {
            var text = line.Trim();
            if (text == "!macroend") { result.Append(Emit(phase, "Exit", "", "", "")); result.AppendLine("StrCpy $_AWRT_Active 0"); ends++; }
            result.Append(line).Append('\n');
            if (text is "${SegmentPrePrimary}" or "${SegmentPostPrimary}")
            {
                phase = text == "${SegmentPrePrimary}" ? "PrePrimary" : "PostPrimary"; hooks++;
                result.AppendLine("StrCpy $_AWRT_Active 1"); result.Append(Emit(phase, "Entry", "", "", "$UsesRegistry")); continue;
            }
            string? operation = text switch
            {
                "${ValidateRegistryKey} $1" => "KeyIdentity",
                "${registry::MoveKey} $1 HKEY_CURRENT_USER\\Software\\PortableApps.com\\Keys\\$1 $R9" => "BackupMoveKey",
                "${registry::RestoreKey} $DataDirectory\\settings\\$0.reg $R9" => "RestoreKey",
                "${WriteRuntimeData} FailedRegistryKeys $0 true" => "WriteFailedRegistryKeys",
                "${ReadRuntimeData} $R9 FailedRegistryKeys $0" => "ReadFailedRegistryKeys",
                "${registry::SaveKey} $1 $DataDirectory\\settings\\$0.reg \"\" $R9" => "SaveKey",
                "${registry::DeleteKey} $1 $R9" => "DeleteKey",
                "${registry::MoveKey} HKEY_CURRENT_USER\\Software\\PortableApps.com\\Keys\\$1 $1 $R9" => "RestoreMoveKey",
                "${registry::DeleteKeyEmpty} HKEY_CURRENT_USER\\Software\\PortableApps.com\\Keys\\$1 $R9" => "DeleteKeyEmptyParent",
                "${registry::DeleteKeyEmpty} HKEY_CURRENT_USER\\Software\\PortableApps.com $R9" => "DeleteKeyEmptyRoot",
                _ => null
            };
            if (operation == null) continue;
            observations++;
            var status = operation == "WriteFailedRegistryKeys" ? "true" : operation == "KeyIdentity" ? "" : "$R9";
            result.Append(Emit(phase, operation, operation == "DeleteKeyEmptyRoot" ? "" : "$0", operation == "DeleteKeyEmptyRoot" ? "HKEY_CURRENT_USER\\Software\\PortableApps.com" : "$1", status));
        }
        if (hooks != 2 || ends != 2 || observations != 12) throw new InvalidDataException("The reviewed registry transition sites changed.");
        return Lf(result.ToString());
    }

    private static string Emit(string phase, string operation, string storage, string key, string status) =>
        "!insertmacro AWRT_Record \"" + phase + "\" \"" + operation + "\" \"" + storage + "\" \"" + key + "\" \"" + status + "\"\n";

    internal static TraceSummary ValidateReceipt(byte[] bytes, TracePatch patch)
    {
        if (bytes.Length is < 2 or > 65536 || bytes.Length % 2 != 0 || bytes[0] != 255 || bytes[1] != 254 || patch.Version != Version)
            return new(false, 0, false, "Encoding, version or byte bound is invalid.");
        string text; try { text = new UnicodeEncoding(false, false, true).GetString(bytes.AsSpan(2)); }
        catch (DecoderFallbackException) { return new(false, 0, false, "Trace UTF16 is malformed."); }
        var expected = "AWRT1|" + patch.Nonce + "|" + patch.ContextSha256 + "|" + RegistrySha256 + "|" + KeysSha256;
        if (!text.EndsWith("\r\n", StringComparison.Ordinal)) return new(false, 0, false, "Trace is partial.");
        var rows = text.Split("\r\n", StringSplitOptions.None);
        if (rows[0] != expected) return new(false, 0, false, "Trace identity does not match its issued source context.");
        int count = 0, stage = 0;
        var operations = new HashSet<string>(["Entry", "Exit", "KeyExists", "KeyIdentity", "BackupMoveKey", "RestoreKey", "WriteFailedRegistryKeys", "ReadFailedRegistryKeys", "SaveKey", "DeleteKey", "RestoreMoveKey", "DeleteKeyEmptyParent", "DeleteKeyEmptyRoot"], StringComparer.Ordinal);
        foreach (var row in rows.Skip(1).Take(rows.Length - 2))
        {
            if (row == "AWRT-TRUNCATED") return new(false, count, true, "Trace resource bound was reached.");
            var fields = row.Split('|');
            if (++count > 128 || fields.Length != 7 || fields.Any(field => field.Length > 2048 || field.Any(char.IsControl))
                || fields[0] != count.ToString(System.Globalization.CultureInfo.InvariantCulture) || fields[6] is not ("0" or "1") || !operations.Contains(fields[2]))
                return new(false, count, false, "Trace record shape or sequence is invalid.");
            if (fields[1] == "PrePrimary")
            {
                if (stage == 0 && fields[2] == "Entry") stage = 1;
                else if (stage != 1 || fields[2] == "Entry") return new(false, count, false, "PrePrimary ordering is invalid.");
                if (fields[2] == "Exit") stage = 2;
            }
            else if (fields[1] == "PostPrimary")
            {
                if (stage == 2 && fields[2] == "Entry") stage = 3;
                else if (stage != 3 || fields[2] == "Entry") return new(false, count, false, "PostPrimary ordering is invalid.");
                if (fields[2] == "Exit") stage = 4;
            }
            else return new(false, count, false, "Unknown trace phase.");
        }
        return stage == 4 ? new(true, count, false, null) : new(false, count, false, "Required entry/exit records are absent.");
    }

    private static string Header(string nonce, string context) => Lf(Writer.Replace("@NONCE@", nonce, StringComparison.Ordinal).Replace("@CONTEXT@", context, StringComparison.Ordinal)
        .Replace("@REGISTRY@", RegistrySha256, StringComparison.Ordinal).Replace("@KEYS@", KeysSha256, StringComparison.Ordinal));
    private static int Count(string text, string token) => text.Split(token, StringSplitOptions.None).Length - 1;
    private static string Hash(byte[] bytes) => Convert.ToHexString(SHA256.HashData(bytes));
    // These two exact pinned source files use LF. Never normalize the original inputs.
    private static string Lf(string text) => text.Replace("\r\n", "\n", StringComparison.Ordinal).Replace('\r', '\n');
    private static void WriteNew(string path, byte[] bytes) { using var output = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None); output.Write(bytes); output.Flush(true); }

    private const string Writer = """
; Original AppWrap diagnostic-only transition observer; existing PAL operations are unchanged.
Var _AWRT_Active
Var _AWRT_Phase
Var _AWRT_Op
Var _AWRT_Storage
Var _AWRT_Key
Var _AWRT_Status
Var _AWRT_Error
Var _AWRT_Path
Var _AWRT_Handle
Var _AWRT_Count
Var _AWRT_Bytes
Var _AWRT_Length
Var _AWRT_Row
Var _AWRT_Disabled

!macro AWRT_Record PHASE OP STORAGE KEY STATUS
    IfErrors 0 +3
    StrCpy $_AWRT_Error 1
    Goto +2
    StrCpy $_AWRT_Error 0
    StrCpy $_AWRT_Phase "${PHASE}"
    StrCpy $_AWRT_Op "${OP}"
    StrCpy $_AWRT_Storage "${STORAGE}"
    StrCpy $_AWRT_Key "${KEY}"
    StrCpy $_AWRT_Status "${STATUS}"
    Call AWRT_Write
    StrCmp $_AWRT_Error 1 0 +3
    SetErrors
    Goto +2
    ClearErrors
!macroend

Function AWRT_Write
    StrCmp $_AWRT_Active 1 0 awrt_done
    StrCmp $_AWRT_Disabled 1 awrt_done
    ClearErrors
    StrCmp $_AWRT_Path "" 0 awrt_existing
    GetTempFileName $_AWRT_Path "$EXEDIR\Data\AppWrap\ValidationTrace\@NONCE@"
    IfErrors awrt_failed
    FileOpen $_AWRT_Handle $_AWRT_Path w
    IfErrors awrt_failed
    FileWriteByte $_AWRT_Handle 255
    FileWriteByte $_AWRT_Handle 254
    FileWriteUTF16LE $_AWRT_Handle "AWRT1|@NONCE@|@CONTEXT@|@REGISTRY@|@KEYS@$\r$\n"
    IfErrors awrt_close_failed
    StrCpy $_AWRT_Count 0
    Goto awrt_record
awrt_existing:
    FileOpen $_AWRT_Handle $_AWRT_Path a
    IfErrors awrt_failed
awrt_record:
    FileSeek $_AWRT_Handle 0 END $_AWRT_Bytes
    IfErrors awrt_close_failed
    IntCmp $_AWRT_Count 128 awrt_truncated 0 awrt_truncated
    StrLen $_AWRT_Length $_AWRT_Storage
    IntCmp $_AWRT_Length 128 0 0 awrt_truncated
    StrLen $_AWRT_Length $_AWRT_Key
    IntCmp $_AWRT_Length 512 0 0 awrt_truncated
    StrLen $_AWRT_Length $_AWRT_Status
    IntCmp $_AWRT_Length 128 0 0 awrt_truncated
    IntOp $_AWRT_Count $_AWRT_Count + 1
    StrCpy $_AWRT_Row "$_AWRT_Count|$_AWRT_Phase|$_AWRT_Op|$_AWRT_Storage|$_AWRT_Key|$_AWRT_Status|$_AWRT_Error$\r$\n"
    StrLen $_AWRT_Length $_AWRT_Row
    IntOp $_AWRT_Length $_AWRT_Length * 2
    IntOp $_AWRT_Length $_AWRT_Length + $_AWRT_Bytes
    IntCmp $_AWRT_Length 65472 0 0 awrt_truncated
    FileWriteUTF16LE $_AWRT_Handle $_AWRT_Row
    IfErrors awrt_close_failed
    FileClose $_AWRT_Handle
    StrCpy $_AWRT_Handle ""
    Goto awrt_done
awrt_truncated:
    FileWriteUTF16LE $_AWRT_Handle "AWRT-TRUNCATED$\r$\n"
awrt_close_failed:
    FileClose $_AWRT_Handle
    StrCpy $_AWRT_Handle ""
awrt_failed:
    StrCpy $_AWRT_Disabled 1
awrt_done:
FunctionEnd

""";
}
