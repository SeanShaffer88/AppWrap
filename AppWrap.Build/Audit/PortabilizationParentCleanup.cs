using System.Security.Cryptography;
using System.Text;
using AppWrap.Core.Audit;

namespace AppWrap.Build.Audit;

public sealed record GuardedParentTarget(string Identity, string Path, bool Registry);
public sealed record GeneratedParentCleanup(string PrePrimaryBody, string PostPrimaryBody, IReadOnlyList<GuardedParentTarget> Targets);

/// <summary>Per-launch absence proof, never a claim based on the analysis machine's baseline.</summary>
public static class PortabilizationParentCleanup
{
    public static GeneratedParentCleanup Generate(IsolatedProfileSynthesis synthesis)
    {
        var candidates = new Dictionary<string, GuardedParentTarget>(StringComparer.OrdinalIgnoreCase);
        void Add(string path, bool registry)
        {
            var parts = path.Replace('/', '\\').Split('\\');
            var floor = registry ? 3 : 2;
            if (parts.Length > (registry ? 4 : 3) || parts.Any(part => part is "." or "..")
                || parts.Any(part => new[] { "Microsoft", "Windows", "Classes", "CLSID", "Uninstall", "Run", "RunOnce", "Policies", "Services" }.Contains(part, StringComparer.OrdinalIgnoreCase))) return;
            if (registry && (parts.Length < 3 || !parts[0].Equals("HKCU", StringComparison.OrdinalIgnoreCase) || !parts[1].Equals("Software", StringComparison.OrdinalIgnoreCase))) return;
            if (!registry && parts[0] is not ("%APPDATA%" or "%LOCALAPPDATA%")) return;
            for (var count = parts.Length; count >= floor; count--)
            {
                var parent = string.Join('\\', parts.Take(count));
                if (parts.Skip(registry ? 2 : 1).Take(count - (registry ? 2 : 1)).Any(part => part.Length == 0
                    || part.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not (' ' or '.' or '_' or '-')))) continue;
                var id = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes((registry ? "key:" : "directory:") + parent.ToUpperInvariant())))[..20];
                candidates.TryAdd((registry ? "key:" : "directory:") + parent, new(id, parent, registry));
            }
        }
        foreach (var value in synthesis.Profile.Launcher.Entries("RegistryKeys")) Add(value.Value, true);
        foreach (var value in synthesis.Profile.Launcher.Entries("DirectoriesMove")) Add(value.Value, false);
        var targets = candidates.Values.OrderByDescending(target => target.Path.Count(c => c == '\\')).ThenBy(target => target.Path, StringComparer.Ordinal).Take(32).ToArray();
        var pre = new StringBuilder(); var post = new StringBuilder();
        foreach (var target in targets)
        {
            var path = target.Registry ? target.Path : target.Path.Replace("%APPDATA%", "$APPDATA", StringComparison.Ordinal).Replace("%LOCALAPPDATA%", "$LOCALAPPDATA", StringComparison.Ordinal);
            var context = "$PLUGINSDIR\\AppWrapParent-" + target.Identity + ".ini";
            var p = "aw_parent_" + target.Identity.ToLowerInvariant();
            pre.AppendLine("System::Store \"s\"");
            pre.AppendLine("System::Call 'kernel32::GetCurrentProcessId()i.r7'");
            pre.AppendLine("System::Call 'kernel32::GetProcessTimes(i -1,*l .r8,*l .r1,*l .r2,*l .r3)i.r6'");
            pre.AppendLine($"StrCmp $6 1 0 {p}_pre_end");
            pre.AppendLine($"StrCmp $PLUGINSDIR \"\" {p}_pre_end");
            pre.AppendLine("StrCpy $9 $8"); pre.AppendLine("StrCpy $8 $7");
            EmitLocalRoot(pre, target, p + "_pre_end");
            EmitPresence(pre, target, path, p + "_pre");
            pre.AppendLine($"StrCmp $R0 1 0 {p}_pre_end");
            pre.AppendLine("ClearErrors");
            pre.AppendLine($"WriteINIStr \"{context}\" Proof Path \"{path}\"");
            pre.AppendLine($"IfErrors {p}_pre_end");
            pre.AppendLine($"WriteINIStr \"{context}\" Proof PID $8");
            pre.AppendLine($"IfErrors {p}_pre_end");
            pre.AppendLine($"WriteINIStr \"{context}\" Proof Creation $9");
            pre.AppendLine($"IfErrors {p}_pre_end");
            pre.AppendLine($"WriteINIStr \"{context}\" Proof Absent 1");
            pre.AppendLine($"IfErrors {p}_pre_end");
            pre.Append(RuntimeProfileCache.EmitRequest(context));
            pre.AppendLine($"{p}_pre_end:"); pre.AppendLine("System::Store \"l\"");

            post.AppendLine("System::Store \"s\"");
            post.AppendLine("System::Call 'kernel32::GetCurrentProcessId()i.r7'");
            post.AppendLine("System::Call 'kernel32::GetProcessTimes(i -1,*l .r8,*l .r1,*l .r2,*l .r3)i.r6'");
            post.AppendLine($"StrCmp $6 1 0 {p}_post_end");
            post.AppendLine("ClearErrors"); post.AppendLine($"ReadINIStr $0 \"{context}\" Proof Absent");
            post.AppendLine($"IfErrors {p}_post_end"); post.AppendLine($"StrCmpS $0 1 0 {p}_post_end");
            post.AppendLine($"ReadINIStr $0 \"{context}\" Proof PID"); post.AppendLine($"IfErrors {p}_post_end");
            post.AppendLine($"StrCmpS $0 $7 0 {p}_post_end");
            post.AppendLine($"ReadINIStr $0 \"{context}\" Proof Creation"); post.AppendLine($"IfErrors {p}_post_end");
            post.AppendLine($"StrCmpS $0 $8 0 {p}_post_end");
            post.AppendLine($"ReadINIStr $0 \"{context}\" Proof Path"); post.AppendLine($"IfErrors {p}_post_end");
            post.AppendLine($"StrCmpS $0 \"{path}\" 0 {p}_post_end");
            EmitLocalRoot(post, target, p + "_post_end");
            EmitPresence(post, target, path, p + "_post");
            post.AppendLine($"StrCmp $R0 2 0 {p}_post_end");
            post.AppendLine(target.Registry ? $"DeleteRegKey /ifempty HKCU \"{target.Path[5..]}\"" : $"RMDir \"{path}\"");
            post.AppendLine($"{p}_post_end:"); post.AppendLine("System::Store \"l\"");
        }
        return new(pre.ToString(), post.ToString(), targets);
    }

    private static void EmitLocalRoot(StringBuilder text, GuardedParentTarget target, string skip)
    {
        if (target.Registry) return;
        var root = target.Path.StartsWith("%APPDATA%", StringComparison.Ordinal) ? "$APPDATA" : "$LOCALAPPDATA";
        text.AppendLine($"StrCmp {root} \"\" {skip}");
        text.AppendLine($"StrCpy $R3 \"{root}\" 1 1");
        text.AppendLine($"StrCmpS $R3 \":\" 0 {skip}");
        text.AppendLine($"GetFullPathName $R3 \"{root}\"");
        text.AppendLine($"StrCmpS $R3 \"{root}\" 0 {skip}");
    }

    private static void EmitPresence(StringBuilder text, GuardedParentTarget target, string path, string label)
    {
        text.AppendLine("StrCpy $R0 0");
        if (target.Registry)
        {
            text.AppendLine("StrCpy $R4 0x80000001");
            foreach (var (part, index) in target.Path.Split('\\').Skip(1).Select((part, index) => (part, index)))
            {
                text.AppendLine($"System::Call 'advapi32::RegOpenKeyExW(i R4,w \"{part}\",i 8,i 1,*i .R5)i.R6'");
                text.AppendLine($"StrCmp $R4 0x80000001 {label}_opened_{index}");
                text.AppendLine("System::Call 'advapi32::RegCloseKey(i R4)'");
                text.AppendLine($"{label}_opened_{index}:");
                text.AppendLine("StrCpy $R4 0");
                text.AppendLine($"StrCmp $R6 2 {label}_absent"); text.AppendLine($"StrCmp $R6 3 {label}_absent");
                text.AppendLine($"StrCmp $R6 0 0 {label}_done"); text.AppendLine("StrCpy $R4 $R5");
                text.AppendLine("System::Call 'advapi32::RegQueryValueExW(i R4,w \"SymbolicLinkValue\",i 0,*i .R6,i 0,*i .R7)i.R5'");
                text.AppendLine($"StrCmp $R5 2 {label}_no_link_{index}");
                text.AppendLine($"StrCmp $R5 0 0 {label}_close"); text.AppendLine($"StrCmp $R6 6 {label}_close");
                text.AppendLine($"{label}_no_link_{index}:");
            }
            text.AppendLine("StrCpy $R0 2"); text.AppendLine($"Goto {label}_close");
            text.AppendLine($"{label}_absent:"); text.AppendLine("StrCpy $R0 1"); text.AppendLine($"Goto {label}_done");
            text.AppendLine($"{label}_close:"); text.AppendLine("System::Call 'advapi32::RegCloseKey(i R4)'");
        }
        else
        {
            text.AppendLine($"StrCpy $R2 \"{path}\""); text.AppendLine("StrCpy $R0 2"); text.AppendLine("StrCpy $R8 0");
            text.AppendLine($"{label}_walk:"); text.AppendLine("IntOp $R8 $R8 + 1");
            text.AppendLine($"IntCmp $R8 64 {label}_unknown 0 {label}_unknown");
            text.AppendLine("System::Call 'kernel32::GetFileAttributesW(w R2)i.R3 ?e'"); text.AppendLine("Pop $R6");
            text.AppendLine($"StrCmp $R3 -1 {label}_missing");
            text.AppendLine("IntOp $R3 $R3 & 0x410"); text.AppendLine($"StrCmp $R3 16 0 {label}_unknown");
            text.AppendLine($"Goto {label}_parent");
            text.AppendLine($"{label}_missing:"); text.AppendLine("StrCpy $R3 $R6");
            text.AppendLine($"StrCmp $R0 1 {label}_missing_allowed");
            text.AppendLine($"IntCmp $R8 1 {label}_missing_allowed {label}_unknown {label}_unknown");
            text.AppendLine($"{label}_missing_allowed:");
            text.AppendLine($"StrCmp $R3 2 {label}_proved_absent"); text.AppendLine($"StrCmp $R3 3 0 {label}_unknown");
            text.AppendLine($"{label}_proved_absent:"); text.AppendLine("StrCpy $R0 1");
            text.AppendLine($"{label}_parent:"); text.Append(RuntimeLexicalPath.Emit("$R2\\..", "$R3", label + "_unknown", label + "_lex_parent"));
            text.AppendLine($"StrCmpS $R3 $R2 {label}_done"); text.AppendLine("StrCpy $R2 $R3"); text.AppendLine($"Goto {label}_walk");
            text.AppendLine($"{label}_unknown:"); text.AppendLine("StrCpy $R0 0");
        }
        text.AppendLine($"{label}_done:");
    }
}
