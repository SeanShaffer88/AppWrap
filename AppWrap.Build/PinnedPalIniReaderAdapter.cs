using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AppWrap.Core;

namespace AppWrap.Build;

/// <summary>Original guarded transformation of a verified private PAL tools snapshot only.</summary>
internal static class PinnedPalIniReaderAdapter
{
    internal const string OriginalSha256 = "477C94F595A316EA03ADC4087EACB037F8906BC09F2AC69E6CA7FAF634EF6E0A";
    internal const string PatchVersion = "appwrap-pal-ini-utf16-v1";
    internal static string Transform(string source)
    {
        var bytes = Encoding.UTF8.GetBytes(source);
        const string read = "FileRead $_FEIP_FileHandle $_FEIP_Line";
        const string open = "FileOpen $_FEIP_FileHandle $LauncherFile r";
        const string rewind = "FileSeek $_FEIP_FileHandle 0";
        if (Convert.ToHexString(SHA256.HashData(bytes)) != OriginalSha256 || Count(source, read) != 2 || Count(source, open) != 1 || Count(source, rewind) != 1)
            throw new UserInputException("The PAL INI reader differs from the reviewed pinned 2.2.9 source. The compiler was not run.");
        return source.Replace("Var _FEIP_Char\r\n", "Var _FEIP_Char\r\nVar _AppWrap_FEIP_Byte1\r\nVar _AppWrap_FEIP_Byte2\r\nVar _AppWrap_FEIP_Offset\r\n", StringComparison.Ordinal)
            .Replace(open, open + "\r\n\t\tStrCpy $_AppWrap_FEIP_Offset 0\r\n\t\tFileReadByte $_FEIP_FileHandle $_AppWrap_FEIP_Byte1\r\n\t\tFileReadByte $_FEIP_FileHandle $_AppWrap_FEIP_Byte2\r\n\t\t${If} $_AppWrap_FEIP_Byte1 == 255\r\n\t\t${AndIf} $_AppWrap_FEIP_Byte2 == 254\r\n\t\t\tStrCpy $_AppWrap_FEIP_Offset 2\r\n\t\t${EndIf}\r\n\t\tFileSeek $_FEIP_FileHandle $_AppWrap_FEIP_Offset", StringComparison.Ordinal)
            .Replace(rewind, "FileSeek $_FEIP_FileHandle $_AppWrap_FEIP_Offset", StringComparison.Ordinal)
            .Replace(read, "${If} $_AppWrap_FEIP_Offset == 2\r\n\t\t\tFileReadUTF16LE $_FEIP_FileHandle $_FEIP_Line\r\n\t\t${Else}\r\n\t\t\t" + read + "\r\n\t\t${EndIf}", StringComparison.Ordinal);
    }

    internal static void Apply(string privateBackend)
    {
        var path = Path.Combine(privateBackend, "Other", "Source", "ForEachINIPair.nsh");
        InputRules.SafePath(path);
        var original = File.ReadAllBytes(path);
        if (Convert.ToHexString(SHA256.HashData(original)) != OriginalSha256) throw new UserInputException("The private PAL INI source does not match its original pin.");
        var patched = Encoding.UTF8.GetBytes(Transform(new UTF8Encoding(false, true).GetString(original)));
        var evidence = Path.Combine(privateBackend, "Other", "Source", "AppWrap-IniAdapter");
        if (Directory.Exists(evidence) || File.Exists(evidence)) throw new UserInputException("The private PAL adapter evidence path is already occupied.");
        Directory.CreateDirectory(evidence);
        File.WriteAllBytes(Path.Combine(evidence, "ForEachINIPair.original.nsh"), original);
        File.WriteAllBytes(Path.Combine(evidence, "ForEachINIPair.patched.nsh"), patched);
        var beforeLines = Encoding.UTF8.GetString(original)[..^2].Split("\r\n", StringSplitOptions.None);
        var afterLines = Encoding.UTF8.GetString(patched)[..^2].Split("\r\n", StringSplitOptions.None);
        var patch = "--- a/ForEachINIPair.nsh\r\n+++ b/ForEachINIPair.nsh\r\n@@ -1," + beforeLines.Length + " +1," + afterLines.Length + " @@\r\n"
            + string.Concat(beforeLines.Select(line => "-" + line + "\r\n")) + string.Concat(afterLines.Select(line => "+" + line + "\r\n"));
        File.WriteAllText(Path.Combine(evidence, "ForEachINIPair.patch"), patch, new UTF8Encoding(false));
        File.WriteAllText(Path.Combine(evidence, "adapter.json"), JsonSerializer.Serialize(new
        {
            schemaVersion = 1, patchVersion = PatchVersion, transformationDate = "2026-11-29", originalSha256 = OriginalSha256,
            patchedSha256 = Convert.ToHexString(SHA256.HashData(patched)), patchSha256 = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(patch))), sourceEncoding = "ASCII/CRLF (UTF8 without BOM)",
            reason = "Generated Windows INIs use UTF16LE BOM; both enumerator reads and cached rewind dispatch on the first-open BOM. Legacy FileRead is preserved.",
            modifications = "Three private variables; first-open two-byte BOM probe; two conditional reads; cached byte-offset rewind. Original upstream source and license retained."
        }));
        var pending = path + ".appwrap-pending";
        try
        {
            using (var stream = new FileStream(pending, FileMode.CreateNew, FileAccess.Write, FileShare.None)) { stream.Write(patched); stream.Flush(true); }
            if (OutputIdentity.HashFile(path) != OriginalSha256) throw new UserInputException("The staged PAL reader changed before the guarded replacement.");
            File.Move(pending, path, overwrite: true);
        }
        finally { if (File.Exists(pending)) File.Delete(pending); }
    }

    private static int Count(string text, string literal) => text.Split(literal, StringSplitOptions.None).Length - 1;
}
