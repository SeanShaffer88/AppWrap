using System.Text;

namespace AppWrap.Build.Audit;

/// <summary>Closed Win32 profile-cache request. The all-null operation documents zero on success;
/// its return/last-error pair is not a success verdict. File durability remains separately mandatory.</summary>
internal static class RuntimeProfileCache
{
    internal static string EmitRequest(string file)
    {
        if (string.IsNullOrWhiteSpace(file) || file.Any(c => c is '\r' or '\n' or '\"'))
            throw new ArgumentException("Use a closed profile-cache flush contract.");
        var text = new StringBuilder();
        text.AppendLine("; AppWrapProfileCacheFlush:v2:RequestOnly:DurabilitySeparate");
        text.AppendLine($"System::Call 'kernel32::WritePrivateProfileStringW(i 0,i 0,i 0,w \"{file}\")i.r6'");
        return text.ToString();
    }
}
