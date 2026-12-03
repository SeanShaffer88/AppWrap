using System.Globalization;
using System.Text;
using AppWrap.Build;

/// <summary>Original inert owned log files; these do not execute or qualify a compiler.</summary>
internal static class BoundedLogChecks
{
    private const int ByteBudget = 262144, WindowBytes = 131072, TextBudget = 131072;
    public static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "bounded-log-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        async Task<string> Read(string name, byte[] bytes)
        {
            var path = Path.Combine(root, name + ".log");
            await File.WriteAllBytesAsync(path, bytes);
            return await BackendLog.ReadAsync(path, default);
        }
        static Dictionary<string, string> Marker(string text)
        {
            const string prefix = "[backend log ";
            int start = text.IndexOf(prefix, StringComparison.Ordinal);
            if (start < 0) return new(StringComparer.Ordinal);
            int end = text.IndexOf(']', start);
            if (end < 0) return new(StringComparer.Ordinal);
            return text[(start + prefix.Length)..end].Split(';', StringSplitOptions.TrimEntries)
                .Select(field => field.Split('=', 2)).Where(parts => parts.Length == 2)
                .ToDictionary(parts => parts[0], parts => parts[1], StringComparer.Ordinal);
        }
        static bool Number(Dictionary<string, string> fields, string key, long expected) =>
            fields.TryGetValue(key, out var value) && long.TryParse(value, NumberStyles.None, CultureInfo.InvariantCulture, out var number) && number == expected;
        static bool ValidUtf16(string text)
        {
            try { _ = new UnicodeEncoding(false, false, true).GetBytes(text); return true; }
            catch (EncoderFallbackException) { return false; }
        }
        const string begin = "BEGIN_ORIGINAL_COMPILER_TEXT\n", footer = "\nFATAL_AT_EOF_original_fixture\n", middle = "MIDDLE_MUST_NOT_APPEAR";
        var enormous = begin + new string('h', 300000) + middle + new string('t', 300000) + footer;
        var large = await Read("large-ascii", Encoding.UTF8.GetBytes(enormous));
        var facts = Marker(large);
        check("bounded compiler evidence retains original beginning and actual EOF fatal line without the omitted middle",
            large.Contains(begin, StringComparison.Ordinal) && large.EndsWith(footer, StringComparison.Ordinal) && !large.Contains(middle, StringComparison.Ordinal));
        check("large log marker distinguishes original bytes from sampled ranges and unknown full character count",
            Number(facts, "originalBytes", enormous.Length) && Number(facts, "omittedBytes", enormous.Length - ByteBudget)
            && facts.GetValueOrDefault("sampled") == $"[0,{WindowBytes}),[{enormous.Length - WindowBytes},{enormous.Length})"
            && facts.GetValueOrDefault("originalChars") == "Unknown" && facts.GetValueOrDefault("encoding") == "Utf8"
            && facts.GetValueOrDefault("invalidFallback") == "False" && facts.GetValueOrDefault("changedOrShort") == "False"
            && large.Length <= TextBudget && ValidUtf16(large));

        foreach (int length in new[] { ByteBudget - 1, ByteBudget, ByteBudget + 1 })
        {
            var source = begin + new string('x', length - begin.Length - footer.Length) + footer;
            var text = await Read("byte-budget-" + length, Encoding.UTF8.GetBytes(source)); var marker = Marker(text);
            check("byte-budget boundary preserves both ends within the rendered cap: " + length,
                text.Contains(begin, StringComparison.Ordinal) && text.EndsWith(footer, StringComparison.Ordinal) && text.Length <= TextBudget
                && Number(marker, "originalBytes", length) && Number(marker, "omittedBytes", Math.Max(0, length - ByteBudget)));
            if (length > ByteBudget) check("omitted source bytes never fabricate a complete decoded character count", marker.GetValueOrDefault("originalChars") == "Unknown");
            check("display-character omission is explicit even when all file bytes were sampled: " + length,
                marker.TryGetValue("displayOmittedChars", out var value) && long.TryParse(value, out var omitted) && omitted > 0);
        }

        var formats = new (string Name, Encoding Encoding, byte[] Bom, string Label)[]
        {
            ("utf8", new UTF8Encoding(false, true), [], "Utf8"),
            ("utf8-bom", new UTF8Encoding(false, true), [0xef, 0xbb, 0xbf], "Utf8"),
            ("utf16-le-bom", new UnicodeEncoding(false, false, true), [0xff, 0xfe], "Utf16Le"),
            ("utf16-be-bom", new UnicodeEncoding(true, false, true), [0xfe, 0xff], "Utf16Be"),
            ("utf16-le-no-bom", new UnicodeEncoding(false, false, true), [], "Utf16Le")
        };
        foreach (var format in formats)
        {
            var source = BoundaryFile(format.Encoding, format.Bom, begin, footer, middle);
            var text = await Read("window-boundary-" + format.Name, source); var marker = Marker(text);
            check("one head-selected encoding preserves non-BMP boundary text and original fatal suffix: " + format.Name,
                text.Contains(begin, StringComparison.Ordinal) && text.Contains("VISIBLE_é_🙂", StringComparison.Ordinal)
                && text.EndsWith(footer, StringComparison.Ordinal) && !text.Contains(middle, StringComparison.Ordinal)
                && text.Length <= TextBudget && ValidUtf16(text) && marker.GetValueOrDefault("encoding") == format.Label
                && marker.GetValueOrDefault("invalidFallback") == "False");
            var boundary = marker.GetValueOrDefault("boundaryTrimBytes", "").Split(',');
            bool trimmed = boundary.Length == 2 && boundary[0].Split('/') is var head && head.Length == 2
                && boundary[1].Split('/') is var tail && tail.Length == 2
                && int.TryParse(head[1], out var headEnd) && headEnd > 0 && int.TryParse(tail[0], out var tailStart) && tailStart > 0;
            check("partial sampled byte sequences are reported as boundary trims, not malformed source: " + format.Name,
                trimmed && Number(marker, "originalBytes", source.Length) && Number(marker, "omittedBytes", source.Length - ByteBudget));
        }

        const string small = "ERROR: small café 🙂\noriginal final text\n";
        foreach (var format in formats)
            check("complete small valid logs remain unchanged: " + format.Name,
                await Read("small-" + format.Name, format.Bom.Concat(format.Encoding.GetBytes(small)).ToArray()) == small);
        check("empty and missing compiler logs retain their existing empty result",
            await Read("empty", []) == "" && await BackendLog.ReadAsync(Path.Combine(root, "absent.log"), default) == "");

        var malformed = Encoding.UTF8.GetBytes(begin).Concat(new byte[] { 0xff, 0xfe, 0x80 }).Concat(Encoding.UTF8.GetBytes(new string('q', 400000) + footer)).ToArray();
        var fallback = await Read("malformed-utf8", malformed); var fallbackMarker = Marker(fallback);
        check("malformed interior bytes are honestly labeled while the actual ASCII fatal footer stays last",
            fallbackMarker.GetValueOrDefault("invalidFallback") == "True" && fallback.EndsWith(footer, StringComparison.Ordinal)
            && fallback.Length <= TextBudget && !fallback.Contains("[raw log base64]", StringComparison.Ordinal));
        foreach (bool bigEndian in new[] { false, true })
        {
            var encoding = new UnicodeEncoding(bigEndian, false, true);
            byte[] bom = bigEndian ? [0xfe, 0xff] : [0xff, 0xfe];
            byte[] isolatedLowSurrogate = bigEndian ? [0xdc, 0x00] : [0x00, 0xdc];
            var bytes = bom.Concat(encoding.GetBytes(begin + new string('p', 200000) + "BEFORE_🙂\n"))
                .Concat(isolatedLowSurrogate).Concat(encoding.GetBytes("AFTER_🙂\n" + footer)).ToArray();
            var text = await Read(bigEndian ? "malformed-tail-utf16-be" : "malformed-tail-utf16-le", bytes); var marker = Marker(text);
            var escaped = bigEndian ? @"\xDC\x00" : @"\x00\xDC";
            check("malformed UTF16 tail units keep readable fatal text and valid scalar neighbors: " + bigEndian,
                text.Contains("BEFORE_🙂\n" + escaped + "AFTER_🙂\n", StringComparison.Ordinal)
                && text.EndsWith(footer, StringComparison.Ordinal) && !text.Contains('\0') && ValidUtf16(text)
                && marker.GetValueOrDefault("encoding") == (bigEndian ? "Utf16Be" : "Utf16Le")
                && marker.GetValueOrDefault("invalidFallback") == "True" && marker.GetValueOrDefault("originalChars") == "Unknown"
                && marker.GetValueOrDefault("fallbackDisplay") == "Utf16InvalidBytesEscaped" && text.Length <= TextBudget);
        }
        var oddUtf16 = new byte[] { 0xff, 0xfe }.Concat(Encoding.Unicode.GetBytes(begin + new string('z', 160000) + footer)).Concat(new byte[] { 0xff }).ToArray();
        var odd = await Read("odd-final-utf16-byte", oddUtf16); var oddMarker = Marker(odd);
        check("a true odd UTF16 final byte is invalid evidence rather than a silently trimmed success",
            oddMarker.GetValueOrDefault("invalidFallback") == "True" && odd.Length <= TextBudget
            && oddMarker.GetValueOrDefault("fallbackDisplay") == "Utf16InvalidBytesEscaped"
            && odd.EndsWith(footer + @"\xFF", StringComparison.Ordinal) && !odd.Contains('\0') && ValidUtf16(odd));

        var cancelledPath = Path.Combine(root, "cancel.log"); await File.WriteAllTextAsync(cancelledPath, enormous);
        using (var cancellation = new CancellationTokenSource())
        {
            cancellation.Cancel(); bool preserved = false;
            try { await BackendLog.ReadAsync(cancelledPath, cancellation.Token); }
            catch (OperationCanceledException error) { preserved = error.CancellationToken == cancellation.Token; }
            check("bounded file sampling preserves the caller cancellation token", preserved);
        }
        var lockedPath = Path.Combine(root, "locked.log"); await File.WriteAllTextAsync(lockedPath, "owned fixture");
        using (var locked = new FileStream(lockedPath, FileMode.Open, FileAccess.ReadWrite, FileShare.None))
        {
            bool failed = false;
            try { await BackendLog.ReadAsync(lockedPath, default); } catch (IOException) { failed = true; }
            check("a sharing failure stays an IO failure rather than fabricated empty or successful evidence", failed);
        }
    }

    private static byte[] BoundaryFile(Encoding encoding, byte[] bom, string begin, string footer, string middle)
    {
        int unit = encoding is UnicodeEncoding ? 2 : 1;
        var prefix = bom.Concat(encoding.GetBytes(begin)).ToArray(); var emoji = encoding.GetBytes("🙂");
        int partialHead = unit == 2 ? 2 : 1;
        var headPadding = encoding.GetBytes(new string('h', (WindowBytes - prefix.Length - partialHead) / unit));
        var middleBytes = encoding.GetBytes(middle + new string('m', 200000 / unit - middle.Length));
        var visibleTail = encoding.GetBytes("VISIBLE_é_🙂\n"); var ending = encoding.GetBytes(footer);
        // Tail starts two bytes inside the second non-BMP scalar in both encodings.
        var tailPadding = encoding.GetBytes(new string('t', (WindowBytes - 2 - visibleTail.Length - ending.Length) / unit));
        return prefix.Concat(headPadding).Concat(emoji).Concat(middleBytes).Concat(emoji)
            .Concat(tailPadding).Concat(visibleTail).Concat(ending).ToArray();
    }
}
