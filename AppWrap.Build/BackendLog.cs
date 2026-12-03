using System.Text;

namespace AppWrap.Build;

internal static class BackendLog
{
    private const int ByteLimit = 262144, TextLimit = 131072, HalfText = (TextLimit - 512) / 2;
    internal sealed record TextWindow(string Text, int OriginalLength, int RetainedLength, int HeadLength,
        int TailStart, int TailLength, int OmittedLength, bool Truncated);
    internal static TextWindow CaptureText(string text)
    {
        if (text.Length <= TextLimit) return new(text, text.Length, text.Length, text.Length, text.Length, 0, 0, false);
        int head = HeadLength(text, HalfText), tailStart = TailStart(text, HalfText);
        int retained = head + text.Length - tailStart, omitted = text.Length - retained;
        var marker = $"\n[text omitted={omitted} UTF16 units; original={text.Length}; head=[0,{head}); tail=[{tailStart},{text.Length})]\n";
        return new(text[..head] + marker + text[tailStart..], text.Length, retained, head, tailStart, text.Length - tailStart, omitted, true);
    }
    private static int HeadLength(string text, int maximum)
    {
        int length = Math.Min(text.Length, maximum);
        if (length > 0 && length < text.Length && char.IsHighSurrogate(text[length - 1]) && char.IsLowSurrogate(text[length])) length--;
        return length;
    }
    private static int TailStart(string text, int maximum)
    {
        int start = Math.Max(0, text.Length - maximum);
        if (start > 0 && start < text.Length && char.IsLowSurrogate(text[start]) && char.IsHighSurrogate(text[start - 1])) start++;
        return start;
    }
    private enum Charset { Utf8, Utf16Le, Utf16Be }
    private static (Charset Kind, int Bom) Detect(byte[] head)
    {
        if (head.AsSpan().StartsWith(new byte[] { 0xff, 0xfe })) return (Charset.Utf16Le, 2);
        if (head.AsSpan().StartsWith(new byte[] { 0xfe, 0xff })) return (Charset.Utf16Be, 2);
        if (head.AsSpan().StartsWith(new byte[] { 0xef, 0xbb, 0xbf })) return (Charset.Utf8, 3);
        int oddNulls = 0;
        for (int i = 1; i < head.Length; i += 2) if (head[i] == 0) oddNulls++;
        return head.AsSpan().StartsWith(Encoding.Unicode.GetBytes("ERROR: ")) || head.Length >= 4 && oddNulls >= head.Length / 4
            ? (Charset.Utf16Le, 0) : (Charset.Utf8, 0);
    }
    private sealed record DecodedWindow(string Text, int StartTrim, int EndTrim, bool Fallback);
    private static DecodedWindow DecodeWindow(byte[] bytes, long offset, bool atEof, Charset kind, int bom)
    {
        int start = offset == 0 ? Math.Min(bom, bytes.Length) : 0, end = bytes.Length;
        if (kind == Charset.Utf8)
        {
            if (offset > 0) while (start < end && start < 3 && (bytes[start] & 0xc0) == 0x80) start++;
            if (!atEof && end > start)
            {
                int lead = end - 1, continuations = 0;
                while (lead >= start && continuations < 3 && (bytes[lead] & 0xc0) == 0x80) { lead--; continuations++; }
                if (lead >= start)
                {
                    int width = bytes[lead] is >= 0xc2 and <= 0xdf ? 2 : bytes[lead] is >= 0xe0 and <= 0xef ? 3 : bytes[lead] is >= 0xf0 and <= 0xf4 ? 4 : 0;
                    if (width > end - lead) end = lead;
                }
            }
        }
        else
        {
            if ((offset + start - bom) % 2 != 0) start++;
            if (!atEof && (offset + end - bom) % 2 != 0) end--;
            ushort Unit(int index) => kind == Charset.Utf16Le ? (ushort)(bytes[index] | bytes[index + 1] << 8) : (ushort)(bytes[index] << 8 | bytes[index + 1]);
            if (offset > 0 && end - start >= 2 && Unit(start) is >= 0xdc00 and <= 0xdfff) start += 2;
            if (!atEof && end - start >= 2 && Unit(end - 2) is >= 0xd800 and <= 0xdbff) end -= 2;
        }
        start = Math.Min(start, end);
        try
        {
            Encoding encoding = kind == Charset.Utf8 ? new UTF8Encoding(false, true) : new UnicodeEncoding(kind == Charset.Utf16Be, false, true);
            return new(encoding.GetString(bytes, start, end - start), start, bytes.Length - end, false);
        }
        catch (DecoderFallbackException)
        {
            // Known UTF16 stays readable: only malformed units/odd bytes are escaped,
            // in original byte order. UTF8's marked Latin1 display preserves its sampled bytes.
            return kind == Charset.Utf8 ? new(Encoding.Latin1.GetString(bytes), 0, 0, true)
                : new(InvalidUtf16Display(bytes.AsSpan(start, end - start), kind == Charset.Utf16Be), start, bytes.Length - end, true);
        }
    }
    private static string InvalidUtf16Display(ReadOnlySpan<byte> bytes, bool bigEndian)
    {
        var text = new StringBuilder(); int at = 0;
        while (at + 1 < bytes.Length)
        {
            char unit = (char)(bigEndian ? bytes[at] << 8 | bytes[at + 1] : bytes[at] | bytes[at + 1] << 8);
            if (char.IsHighSurrogate(unit) && at + 3 < bytes.Length)
            {
                char next = (char)(bigEndian ? bytes[at + 2] << 8 | bytes[at + 3] : bytes[at + 2] | bytes[at + 3] << 8);
                if (char.IsLowSurrogate(next)) { text.Append(unit).Append(next); at += 4; continue; }
            }
            if (char.IsSurrogate(unit)) text.Append($"\\x{bytes[at]:X2}\\x{bytes[at + 1]:X2}");
            else text.Append(unit);
            at += 2;
        }
        if (at < bytes.Length) text.Append($"\\x{bytes[at]:X2}");
        return text.ToString();
    }
    internal static async Task<string> ReadAsync(string path, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        if (!File.Exists(path)) return "";
        await using var stream = File.OpenRead(path);
        long original = stream.Length;
        async Task<byte[]> Read(long offset, int length)
        {
            stream.Position = offset;
            var buffer = new byte[length]; int count = 0;
            while (count < length)
            {
                int read = await stream.ReadAsync(buffer.AsMemory(count, length - count), token).ConfigureAwait(false);
                if (read == 0) break;
                count += read;
            }
            return count == length ? buffer : buffer[..count];
        }
        bool completeSample = original <= ByteLimit;
        var headBytes = await Read(0, (int)Math.Min(original, completeSample ? ByteLimit : ByteLimit / 2)).ConfigureAwait(false);
        long tailOffset = completeSample ? original : original - ByteLimit / 2;
        var tailBytes = completeSample ? Array.Empty<byte>() : await Read(tailOffset, ByteLimit / 2).ConfigureAwait(false);
        var selected = Detect(headBytes);
        var head = DecodeWindow(headBytes, 0, completeSample && headBytes.LongLength == original, selected.Kind, selected.Bom);
        var tail = DecodeWindow(tailBytes, tailOffset, true, selected.Kind, selected.Bom);
        bool changed = stream.Length != original || headBytes.Length != Math.Min(original, completeSample ? ByteLimit : ByteLimit / 2)
            || !completeSample && tailBytes.Length != ByteLimit / 2;
        if (completeSample && !changed && !head.Fallback && head.Text.Length <= TextLimit) return head.Text;
        string first = head.Text, last = tail.Text;
        if (completeSample)
        {
            int split = first.Length / 2;
            if (split > 0 && split < first.Length && char.IsHighSurrogate(first[split - 1]) && char.IsLowSurrogate(first[split])) split--;
            last = first[split..]; first = first[..split];
        }
        int headChars = HeadLength(first, HalfText), tailCharsStart = TailStart(last, HalfText);
        long gap = Math.Max(0, original - headBytes.Length - tailBytes.Length);
        string totalChars = completeSample && !changed && !head.Fallback ? head.Text.Length.ToString(System.Globalization.CultureInfo.InvariantCulture) : "Unknown";
        string fallbackDisplay = selected.Kind == Charset.Utf8 ? "Latin1" : "Utf16InvalidBytesEscaped";
        var marker = $"[backend log originalBytes={original}; sampled=[0,{headBytes.Length}),[{tailOffset},{tailOffset + tailBytes.Length}); omittedBytes={gap}; encoding={selected.Kind}; invalidFallback={head.Fallback || tail.Fallback}; fallbackDisplay={fallbackDisplay}; changedOrShort={changed}; originalChars={totalChars}; boundaryTrimBytes={head.StartTrim}/{head.EndTrim},{tail.StartTrim}/{tail.EndTrim}; displayOmittedChars={first.Length - headChars + tailCharsStart}]\n";
        if (marker.Length + 1 > 512) throw new IOException("Compiler evidence marker exceeded its fixed bound.");
        return first[..headChars] + "\n" + marker + last[tailCharsStart..];
    }

    internal static string Decode(ReadOnlySpan<byte> bytes)
    {
        try
        {
        if (bytes.StartsWith(new byte[] { 0xff, 0xfe })) return new UnicodeEncoding(false, false, true).GetString(bytes[2..]);
        if (bytes.StartsWith(new byte[] { 0xfe, 0xff })) return new UnicodeEncoding(true, false, true).GetString(bytes[2..]);
        if (bytes.StartsWith(new byte[] { 0xef, 0xbb, 0xbf })) return new UTF8Encoding(false, true).GetString(bytes[3..]);
        if (bytes.StartsWith(Encoding.Unicode.GetBytes("ERROR: "))) return new UnicodeEncoding(false, false, true).GetString(bytes);
        int oddNulls = 0;
        for (int i = 1; i < bytes.Length; i += 2) if (bytes[i] == 0) oddNulls++;
        // The upstream wizard writes no-BOM UTF16LE errors; makensis /O writes its
        // default compiler charset. English no-BOM UTF16 has alternating NUL bytes.
        if (bytes.Length >= 4 && oddNulls >= bytes.Length / 4) return new UnicodeEncoding(false, false, true).GetString(bytes);
        return new UTF8Encoding(false, true).GetString(bytes);
        }
        catch (DecoderFallbackException)
        {
            return "[invalid or unknown compiler charset; byte-preserving Latin-1 display]\n" + Encoding.Latin1.GetString(bytes) + "\n[raw log base64]\n" + Convert.ToBase64String(bytes);
        }
    }
}
