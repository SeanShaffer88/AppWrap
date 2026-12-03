using System.Text;
using AppWrap.Core;

namespace AppWrap.Build;

/// <summary>Encoding boundary for generated Windows/PAL INIs, never payload or user INIs.</summary>
internal static class GeneratedWindowsIni
{
    internal static byte[] Encode(string text)
    {
        // Windows profile APIs recognize UTF16LE BOM. PAL's staged enumerator is adapted
        // together with this writer; see docs/generated-ini-encoding.md.
        ArgumentNullException.ThrowIfNull(text);
        if (text.Length > 499_999 || text.Contains('\0') || text.StartsWith('\uFEFF')) throw new UserInputException("Generated portable INI exceeds its bounded text contract or contains a duplicate BOM.");
        // Leave room for CRLF and NUL in the pinned NSIS minimum 1024-unit buffer.
        if (text.Split('\n').Any(line => line.TrimEnd('\r').Length > 1021))
            throw new UserInputException("Generated portable INI has a physical line exceeding the pinned reader's 1024-unit capacity.");
        var encoding = new UnicodeEncoding(false, true, true);
        try { return [.. encoding.GetPreamble(), .. encoding.GetBytes(text)]; }
        catch (EncoderFallbackException) { throw new UserInputException("Generated portable INI contains an invalid UTF16 surrogate."); }
    }

    internal static Task WriteAsync(string path, string text, CancellationToken token) =>
        File.WriteAllBytesAsync(path, Encode(text), token);
}
