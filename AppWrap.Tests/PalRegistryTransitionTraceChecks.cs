using System.Security.Cryptography;
using System.Text;
using AppWrap.Core;

/// <summary>Original inert transformation/receipt fixtures. No compiler, plugin or registry execution.</summary>
internal static class PalRegistryTransitionTraceChecks
{
    internal static async Task RunAsync(string repositoryRoot, string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "pal-registry-trace-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var backend = Path.Combine(root, "private-pal"); var segments = Path.Combine(backend, "Other", "Source", "Segments"); Directory.CreateDirectory(segments);
        var names = new[] { "Registry.nsh", "RegistryKeys.nsh" };
        var originals = new Dictionary<string, byte[]>();
        foreach (var name in names)
        {
            var bytes = await File.ReadAllBytesAsync(Path.Combine(repositoryRoot, "third_party", "pal", "Other", "Source", "Segments", name));
            originals[name] = bytes; await File.WriteAllBytesAsync(Path.Combine(segments, name), bytes);
        }
        const string nonce = "0123456789abcdef0123456789abcdef";
        var context = new string('A', 64);
        var patch = PalRegistryTransitionTrace.Apply(backend, nonce, context);
        check("diagnostic trace is confined to two pinned private source files with exact issued context",
            patch.Nonce == nonce && patch.ContextSha256 == context && patch.Version == PalRegistryTransitionTrace.Version
            && patch.RelativeTraceDirectory == "Data/AppWrap/ValidationTrace/" + nonce && patch.Sources.Length == 2 && File.Exists(patch.ManifestPath));
        foreach (var item in patch.Sources)
        {
            var actual = File.ReadAllBytes(Path.Combine(backend, item.RelativePath));
            var originalText = Encoding.UTF8.GetString(originals[Path.GetFileName(item.RelativePath)]);
            var patchedText = Encoding.UTF8.GetString(actual);
            var diff = File.ReadAllText(item.PatchPath).Split('\n', StringSplitOptions.None);
            int oldCount = originalText[..^1].Split('\n', StringSplitOptions.None).Length;
            int newCount = patchedText[..^1].Split('\n', StringSplitOptions.None).Length;
            check("private trace provenance retains exact original and modified bytes: " + item.RelativePath,
                File.ReadAllBytes(item.OriginalPath).SequenceEqual(originals[Path.GetFileName(item.RelativePath)])
                && File.ReadAllBytes(item.PatchedPath).SequenceEqual(actual)
                && Convert.ToHexString(SHA256.HashData(actual)) == item.PatchedSha256
                && Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(item.OriginalPath))) == item.OriginalSha256
                && File.ReadAllText(item.PatchPath).StartsWith("--- a/" + item.RelativePath + "\n+++ b/" + item.RelativePath + "\n", StringComparison.Ordinal));
            check("LF unified patch losslessly accounts for every pinned source line: " + item.RelativePath,
                !originalText.Contains('\r') && !patchedText.Contains('\r')
                && diff[2] == $"@@ -1,{oldCount} +1,{newCount} @@"
                && string.Join("\n", diff.Skip(3).Take(oldCount).Select(line => line[1..])) + "\n" == originalText
                && string.Join("\n", diff.Skip(3 + oldCount).Take(newCount).Select(line => line[1..])) + "\n" == patchedText);
        }
        var keys = File.ReadAllText(Path.Combine(segments, "RegistryKeys.nsh"));
        var originalKeys = Encoding.UTF8.GetString(originals["RegistryKeys.nsh"]);
        var originalRegistry = Encoding.UTF8.GetString(originals["Registry.nsh"]);
        var registry = File.ReadAllText(Path.Combine(segments, "Registry.nsh"));
        var restoredKeys = string.Join("\n", keys.Split('\n', StringSplitOptions.None).Where(line =>
            !line.StartsWith("!insertmacro AWRT_Record ", StringComparison.Ordinal) && !line.StartsWith("StrCpy $_AWRT_Active ", StringComparison.Ordinal)));
        check("removing only diagnostic insertions reproduces every stock RegistryKeys byte and control-flow line", restoredKeys == originalKeys);
        const string predicateTrace = "\t!insertmacro AWRT_Record \"$_AWRT_Phase\" \"KeyExists\" \"\" \"${_b}\" \"$_LOGICLIB_TEMP\"\n";
        var helper = registry[..registry.IndexOf("${SegmentFile}", StringComparison.Ordinal)];
        check("existing KeyExists executes exactly once and its original LogicLib comparison remains unchanged",
            registry.Replace(predicateTrace, "", StringComparison.Ordinal).EndsWith(originalRegistry, StringComparison.Ordinal)
            && Count(registry, "${registry::KeyExists}") == Count(originalRegistry, "${registry::KeyExists}")
            && registry.Contains("${registry::KeyExists} `${_b}` $_LOGICLIB_TEMP\n" + predicateTrace + "\t!insertmacro _= $_LOGICLIB_TEMP 0", StringComparison.Ordinal));
        check("diagnostic producer adds no registry queries, plugins, stack manipulation or newer path builtin",
            !helper.Contains("System::", StringComparison.Ordinal) && !helper.Contains("registry::", StringComparison.Ordinal)
            && !helper.Split('\n').Any(line => line.TrimStart().StartsWith("Push ", StringComparison.Ordinal) || line.TrimStart().StartsWith("Pop ", StringComparison.Ordinal))
            && !helper.Contains("__FILEDIR__", StringComparison.Ordinal)
            && Count(keys, "${registry::") == Count(originalKeys, "${registry::"));
        check("fresh trace variables preserve original registers, returned R9 and error state around each call",
            helper.Contains("IfErrors 0 +3\n    StrCpy $_AWRT_Error 1", StringComparison.Ordinal)
            && helper.Contains("StrCmp $_AWRT_Error 1 0 +3\n    SetErrors\n    Goto +2\n    ClearErrors", StringComparison.Ordinal)
            && !System.Text.RegularExpressions.Regex.IsMatch(helper, @"(?m)^\s*(?:StrCpy|IntOp|StrLen|FileOpen|FileSeek|GetTempFileName)\s+\$(?!_AWRT_)")
            && Count(keys, "!insertmacro AWRT_Record") == 16);
        check("each launcher uses an issued-directory unique trace and bounded append limits",
            helper.Contains("GetTempFileName $_AWRT_Path \"$EXEDIR\\Data\\AppWrap\\ValidationTrace\\" + nonce + "\"", StringComparison.Ordinal)
            && helper.Contains("IntCmp $_AWRT_Count 128", StringComparison.Ordinal) && helper.Contains("IntCmp $_AWRT_Length 65472", StringComparison.Ordinal)
            && helper.Contains("AWRT-TRUNCATED", StringComparison.Ordinal));
        bool reapplyRefused = false; try { PalRegistryTransitionTrace.Apply(backend, nonce, context); } catch (InvalidDataException) { reapplyRefused = true; }
        check("already instrumented or unknown source cannot be silently transformed again", reapplyRefused);
        foreach (var name in names)
            check("original installed PAL input remains unchanged: " + name, File.ReadAllBytes(Path.Combine(repositoryRoot, "third_party", "pal", "Other", "Source", "Segments", name)).SequenceEqual(originals[name]));
        var drift = Path.Combine(root, "drift-pal"); Directory.CreateDirectory(Path.Combine(drift, "Other", "Source", "Segments"));
        foreach (var name in names) await File.WriteAllBytesAsync(Path.Combine(drift, "Other", "Source", "Segments", name), originals[name]);
        await File.AppendAllTextAsync(Path.Combine(drift, "Other", "Source", "Segments", "RegistryKeys.nsh"), "; drift\r\n");
        bool driftRefused = false; try { PalRegistryTransitionTrace.Apply(drift, nonce, context); } catch (InvalidDataException) { driftRefused = true; }
        check("source drift fails before provenance or source replacement", driftRefused && !Directory.Exists(Path.Combine(drift, "Other", "Source", "AppWrap-RegistryTrace")));
        bool nonceRefused = false; try { PalRegistryTransitionTrace.Apply(drift, "../unissued", context); } catch (InvalidDataException) { nonceRefused = true; }
        check("unissued trace paths cannot be inserted into NSIS source", nonceRefused);

        var header = "AWRT1|" + nonce + "|" + context + "|" + PalRegistryTransitionTrace.RegistrySha256 + "|" + PalRegistryTransitionTrace.KeysSha256 + "\r\n";
        var rows = new[]
        {
            "1|PrePrimary|Entry|||true|0", "2|PrePrimary|KeyExists||HKCU\\Software\\OriginalFixture|0|1",
            "3|PrePrimary|Exit||||0", "4|PostPrimary|Entry|||true|0", "5|PostPrimary|SaveKey|settings1|HKCU\\Software\\OriginalFixture|0|0",
            "6|PostPrimary|DeleteKey|settings1|HKCU\\Software\\OriginalFixture|-1|1", "7|PostPrimary|Exit||||0"
        };
        static byte[] Encoded(string text) => [255, 254, .. new UnicodeEncoding(false, false, true).GetBytes(text)];
        var valid = header + string.Join("\r\n", rows) + "\r\n";
        var summary = PalRegistryTransitionTrace.ValidateReceipt(Encoded(valid), patch);
        check("complete diagnostic receipts retain failed stock returns and flags without claiming restoration success", summary.Complete && summary.RecordCount == 7 && !summary.Truncated);
        var invalid = new[]
        {
            valid.Replace(context, new string('B',64), StringComparison.Ordinal), valid.Replace("6|PostPrimary|DeleteKey", "8|PostPrimary|DeleteKey", StringComparison.Ordinal),
            valid.Replace("6|PostPrimary|DeleteKey", "6|PostPrimary|UnknownOperation", StringComparison.Ordinal), valid.Replace("|-1|1", "|-1|2", StringComparison.Ordinal),
            valid.Replace("7|PostPrimary|Exit||||0\r\n", "", StringComparison.Ordinal), valid[..^1],
            valid.Replace("settings1", new string('x',2049), StringComparison.Ordinal), valid.Replace("PostPrimary", "OtherPhase", StringComparison.Ordinal)
        };
        foreach (var text in invalid) check("incomplete, unbound or malformed trace cannot satisfy diagnostic completeness", !PalRegistryTransitionTrace.ValidateReceipt(Encoded(text), patch).Complete);
        var truncated = PalRegistryTransitionTrace.ValidateReceipt(Encoded(header + rows[0] + "\r\nAWRT-TRUNCATED\r\n"), patch);
        check("explicit writer resource exhaustion is retained as incomplete and truncated", !truncated.Complete && truncated.Truncated);
        check("trace byte budget and encoding are strict", !PalRegistryTransitionTrace.ValidateReceipt(new byte[65538], patch).Complete
            && !PalRegistryTransitionTrace.ValidateReceipt(Encoded(valid)[..^1], patch).Complete
            && !PalRegistryTransitionTrace.ValidateReceipt(Encoding.UTF8.GetBytes(valid), patch).Complete);
    }
    private static int Count(string text, string token) => text.Split(token, StringSplitOptions.None).Length - 1;
}
