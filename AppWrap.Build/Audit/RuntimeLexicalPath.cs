using System.Text;

namespace AppWrap.Build.Audit;

/// <summary>Inline PE32 System-plugin lexical canonicalization. Callers supply an already absolute
/// expression and retain their independent existence, ancestry and reparse checks.</summary>
internal static class RuntimeLexicalPath
{
    internal static string Emit(string input, string destination, string failure, string prefix)
    {
        if (destination is not ("$R9" or "$2" or "$5" or "$R4" or "$1" or "$R3")
            || string.IsNullOrWhiteSpace(input) || input.Any(c => c is '\r' or '\n' or '\"')
            || new[] { failure, prefix }.Any(s => string.IsNullOrEmpty(s) || s.Any(c => !char.IsAsciiLetterOrDigit(c) && c != '_')))
            throw new ArgumentException("Use a closed inline lexical path contract.");
        var b = new StringBuilder(); void L(string line) => b.AppendLine(line);
        void Restore(string label, string target)
        {
            L(label + ":"); L("Pop $7"); L($"StrCmp $7 1 {label}_error");
            L("Pop $7"); L("Pop $6"); L("ClearErrors"); L($"Goto {target}");
            L(label + "_error:"); L("Pop $7"); L("Pop $6"); L("SetErrors"); L($"Goto {target}");
        }
        L("; AppWrapLexicalPath:v1:512:Begin:" + prefix);
        L("Push $6"); L("Push $7"); L($"IfErrors {prefix}_save_error {prefix}_save_clear");
        L(prefix + "_save_error:"); L("Push 1"); L($"Goto {prefix}_saved");
        L(prefix + "_save_clear:"); L("Push 0"); L(prefix + "_saved:");
        var output = destination.StartsWith("$R", StringComparison.Ordinal) ? destination[1..] : "r" + destination[1..];
        L($"System::Call 'kernel32::GetFullPathNameW(w \"{input}\",i 512,w .{output},i 0)i.r6 ?e'"); L("Pop $7");
        L($"IntCmp $6 0 {prefix}_zero {prefix}_bounds 0");
        L($"IntCmpU $6 512 {prefix}_bounds 0 {prefix}_bounds");
        L($"StrCmp {destination} \"\" {prefix}_mismatch");
        L($"StrLen $7 {destination}"); L($"IntCmp $7 $6 0 {prefix}_mismatch {prefix}_mismatch");
        L($"Goto {prefix}_success");
        foreach (var edge in new[] { "zero", "bounds", "mismatch" })
        { L(prefix + "_" + edge + ":"); L("; AppWrapLexicalPath:v1:Failure:" + edge); L($"Goto {prefix}_failure"); }
        L(prefix + "_failure:"); L($"StrCpy {destination} \"\""); L($"Goto {prefix}_failure_restore");
        Restore(prefix + "_success", prefix + "_done"); Restore(prefix + "_failure_restore", failure);
        L(prefix + "_done:"); L("; AppWrapLexicalPath:v1:512:End:" + prefix);
        return b.ToString();
    }
}
