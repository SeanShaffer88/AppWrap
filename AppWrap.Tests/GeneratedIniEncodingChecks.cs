using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AppWrap.Build;
using AppWrap.Core;

/// <summary>Original inert byte/source fixtures; real Windows/PAL reader qualification is separate.</summary>
internal static class GeneratedIniEncodingChecks
{
    internal static async Task RunAsync(string repositoryRoot, string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "generated-ini-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        const string text = "[Launch]\r\nProgramExecutable=Payload\\é-Ж-界-🙂.exe\r\n[Environment]\r\nFIRST=\" accented é \"\r\nLAST=Ж界🙂\r\n";
        var bytes = GeneratedWindowsIni.Encode(text);
        check("generated Windows INI has exactly one UTF16LE BOM and preserves every scalar and CRLF",
            bytes.AsSpan(0, 2).SequenceEqual(new byte[] { 255, 254 }) && bytes.Length == 2 + text.Length * 2
            && new UnicodeEncoding(false, false, true).GetString(bytes.AsSpan(2)) == text && bytes[2] == (byte)'[' && bytes[3] == 0);
        check("generated INI empty text still has its explicit encoding boundary", GeneratedWindowsIni.Encode("").SequenceEqual(new byte[] { 255, 254 }));
        check("generated INI accepts a physical line with room for CRLF and NUL", GeneratedWindowsIni.Encode(new string('x', 1021) + "\r\n").Length == 2048);
        foreach (var invalid in new[] { "\ufeff[Launch]", "x\0y", "\ud800", "\udc00", "a\ud800z", new string('x', 500_000), new string('x', 1022) + "\r\n" })
        {
            bool refused = false; try { GeneratedWindowsIni.Encode(invalid); } catch (UserInputException) { refused = true; }
            check("generated INI refuses lossy, NUL or oversized input before writing: " + invalid.Length, refused);
        }
        var path = Path.Combine(root, "generated.ini"); await GeneratedWindowsIni.WriteAsync(path, text, default);
        bool invalidWriteRefused = false;
        try { await GeneratedWindowsIni.WriteAsync(path, "\ud800", default); } catch (UserInputException) { invalidWriteRefused = true; }
        check("invalid generated text cannot truncate an existing compiler input", invalidWriteRefused && File.ReadAllBytes(path).SequenceEqual(bytes));
        check("generated INI file and corresponding-source bytes can be copied without re-encoding",
            (await File.ReadAllBytesAsync(path)).SequenceEqual(bytes));
        var sourceBundlePath = Path.Combine(root, "source-copy.ini"); File.Copy(path, sourceBundlePath);
        check("copied canonical compiler input retains exact SHA256", SHA256.HashData(await File.ReadAllBytesAsync(sourceBundlePath)).SequenceEqual(SHA256.HashData(bytes)));
        using var cancelled = new CancellationTokenSource(); cancelled.Cancel();
        bool cancelledWrite = false; try { await GeneratedWindowsIni.WriteAsync(Path.Combine(root, "cancelled.ini"), text, cancelled.Token); } catch (OperationCanceledException) { cancelledWrite = true; }
        check("generated INI asynchronous write preserves caller cancellation", cancelledWrite);

        var originalPath = Path.Combine(repositoryRoot, "third_party", "pal", "Other", "Source", "ForEachINIPair.nsh");
        var original = await File.ReadAllBytesAsync(originalPath); var originalHash = Convert.ToHexString(SHA256.HashData(original));
        check("adapter fixture consumes the exact original pinned PAL source", originalHash == PinnedPalIniReaderAdapter.OriginalSha256);
        var source = new UTF8Encoding(false, true).GetString(original);
        var patched = PinnedPalIniReaderAdapter.Transform(source);
        static int Count(string value, string token) => value.Split(token, StringSplitOptions.None).Length - 1;
        check("both exact enumerator read sites dispatch Unicode while retaining legacy FileRead",
            Count(patched, "FileReadUTF16LE $_FEIP_FileHandle $_FEIP_Line") == 2 && Count(patched, "FileRead $_FEIP_FileHandle $_FEIP_Line") == 2
            && Count(patched, "FileReadByte $_FEIP_FileHandle") == 2 && Count(patched, "FileSeek $_FEIP_FileHandle $_AppWrap_FEIP_Offset") == 2);
        check("adapter retains ASCII and CRLF source without embedding a source BOM",
            patched.All(c => c <= 127) && !patched.Replace("\r\n", "", StringComparison.Ordinal).Contains('\n') && !patched.StartsWith('\ufeff'));
        foreach (var drift in new[] { source + "\r\n", source.Replace("FileSeek $_FEIP_FileHandle 0", "FileSeek $_FEIP_FileHandle 1", StringComparison.Ordinal),
            source.Replace("FileRead $_FEIP_FileHandle $_FEIP_Line", "FileRead $_FEIP_FileHandle $0", StringComparison.Ordinal), patched })
        {
            bool refused = false; try { PinnedPalIniReaderAdapter.Transform(drift); } catch (UserInputException) { refused = true; }
            check("unknown, structurally drifted or already patched PAL source is refused", refused);
        }
        var backend = Path.Combine(root, "private-backend"); var stagedSource = Path.Combine(backend, "Other", "Source"); Directory.CreateDirectory(stagedSource);
        var stagedPath = Path.Combine(stagedSource, "ForEachINIPair.nsh"); await File.WriteAllBytesAsync(stagedPath, original);
        PinnedPalIniReaderAdapter.Apply(backend);
        var adapterEvidence = Path.Combine(stagedSource, "AppWrap-IniAdapter");
        using var manifest = JsonDocument.Parse(await File.ReadAllBytesAsync(Path.Combine(adapterEvidence, "adapter.json")));
        var patch = File.ReadAllText(Path.Combine(adapterEvidence, "ForEachINIPair.patch"));
        var patchLines = patch.Split("\r\n", StringSplitOptions.None);
        var beforeCount = source[..^2].Split("\r\n", StringSplitOptions.None).Length;
        var afterCount = patched[..^2].Split("\r\n", StringSplitOptions.None).Length;
        check("retained unified patch accounts for every exact original and modified source line",
            patchLines[0] == "--- a/ForEachINIPair.nsh" && patchLines[1] == "+++ b/ForEachINIPair.nsh"
            && patchLines[2] == $"@@ -1,{beforeCount} +1,{afterCount} @@"
            && patchLines.Skip(3).Take(beforeCount).All(line => line.StartsWith('-'))
            && patchLines.Skip(3 + beforeCount).Take(afterCount).All(line => line.StartsWith('+'))
            && string.Join("\r\n", patchLines.Skip(3).Take(beforeCount).Select(line => line[1..])) + "\r\n" == source
            && string.Join("\r\n", patchLines.Skip(3 + beforeCount).Take(afterCount).Select(line => line[1..])) + "\r\n" == patched);
        check("staged adapter retains exact original, actual patched compile input and versioned provenance",
            File.ReadAllBytes(Path.Combine(adapterEvidence, "ForEachINIPair.original.nsh")).SequenceEqual(original)
            && File.ReadAllBytes(stagedPath).SequenceEqual(Encoding.UTF8.GetBytes(patched))
            && File.ReadAllBytes(Path.Combine(adapterEvidence, "ForEachINIPair.patched.nsh")).SequenceEqual(File.ReadAllBytes(stagedPath))
            && manifest.RootElement.GetProperty("patchVersion").GetString() == PinnedPalIniReaderAdapter.PatchVersion
            && manifest.RootElement.GetProperty("originalSha256").GetString() == originalHash
            && manifest.RootElement.GetProperty("patchedSha256").GetString() == Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(stagedPath))));
        check("applying a staged patch never modifies the original tool source", File.ReadAllBytes(originalPath).SequenceEqual(original));
        bool secondApplyRefused = false; try { PinnedPalIniReaderAdapter.Apply(backend); } catch (UserInputException) { secondApplyRefused = true; }
        check("a second adapter application cannot silently repatch the staged include", secondApplyRefused);
    }
}
