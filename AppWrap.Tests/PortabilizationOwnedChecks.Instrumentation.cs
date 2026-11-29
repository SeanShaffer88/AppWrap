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
