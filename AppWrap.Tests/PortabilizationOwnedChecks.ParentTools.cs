using System.Reflection.PortableExecutable;
using System.Text;
using System.Text.Json;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Core;
using AppWrap.Core.PortableProfiles;
using AppWrap.Generators;

internal static partial class PortabilizationOwnedChecks
{
    internal enum ParentDirectoryOperation { CreateParent, QueryParent, QueryLeaf }
    internal static string ParentDirectoryToolSource(string roaming, string parent, ParentDirectoryOperation operation, string output)
    {
        if (!Enum.IsDefined(operation)) throw new IOException("Use a fixed parent directory operation.");
        bool create = operation == ParentDirectoryOperation.CreateParent;
        if (!Path.IsPathFullyQualified(roaming) || !Path.IsPathFullyQualified(parent) || !Path.IsPathFullyQualified(output)
            || new[] { roaming, parent, output }.Any(path => path.StartsWith(@"\\", StringComparison.Ordinal) || path.StartsWith("//", StringComparison.Ordinal) || path.Any(char.IsControl)))
            throw new IOException("Use absolute local owned helper paths.");
        roaming = Path.GetFullPath(roaming); parent = Path.GetFullPath(parent);
        if (!Path.IsPathFullyQualified(roaming) || roaming.StartsWith(@"\\", StringComparison.Ordinal)
            || !string.Equals(Path.GetDirectoryName(parent), roaming, StringComparison.OrdinalIgnoreCase)
            || !System.Text.RegularExpressions.Regex.IsMatch(Path.GetFileName(parent), "^AWAutonomy[a-fA-F0-9]{32}Parents$")
            || parent.Length > 470 || roaming.Concat(parent).Any(char.IsControl))
            throw new IOException("Use the exact original owned parent namespace.");
        string Quote(string value) => value.Replace("$", "$$", StringComparison.Ordinal).Replace("\"", "$\\\"", StringComparison.Ordinal);
        var b = new StringBuilder(); void L(string line) => b.AppendLine(line);
        L("Name \"Owned parent directory fixture\""); L("OutFile \"" + Quote(output) + "\"");
        L("SilentInstall silent"); L("AutoCloseWindow true"); L("RequestExecutionLevel user"); L("Section");
        L("SetShellVarContext current"); L("StrCpy $R0 \"" + Quote(parent) + "\""); L("StrCpy $R1 $R0"); L("StrCpy $R5 0");
        if (operation == ParentDirectoryOperation.QueryLeaf) L("StrCpy $R1 \"$R0\\Leaf\"");
        L("StrCpy $R2 \"" + Quote(roaming) + "\""); L("StrCpy $5 0"); L("ancestor:");
        L("IntOp $5 $5 + 1"); L("IntCmp $5 64 0 0 failed");
        L("System::Call 'kernel32::GetFileAttributesW(w R2)i.r6 ?e'"); L("Pop $7"); L("StrCmp $6 -1 failed");
        L("IntOp $6 $6 & 0x410"); L("StrCmp $6 16 0 failed");
        b.Append(RuntimeLexicalPath.Emit("$R2\\..", "$R3", "failed", "owned_parent_ancestor"));
        L("StrCmpS $R2 $R3 ancestors_done"); L("StrCpy $R2 $R3"); L("Goto ancestor"); L("ancestors_done:");
        if (create)
        {
            L("System::Call 'kernel32::CreateDirectoryW(w R0,i 0)i.r6 ?e'"); L("Pop $7"); L("StrCmp $6 1 0 failed");
        }
        else
        {
            L("StrCmpS $R1 $R0 target"); L("System::Call 'kernel32::GetFileAttributesW(w R0)i.r6 ?e'"); L("Pop $7");
            L("StrCmp $6 -1 parent_missing"); L("IntOp $6 $6 & 0x410"); L("StrCmp $6 16 target failed");
            L("parent_missing:"); L("StrCmp $7 2 parent_absent"); L("StrCmp $7 3 0 failed"); L("parent_absent:"); L("StrCpy $R5 1");
        }
        L("target:"); L("System::Call 'kernel32::GetFileAttributesW(w R1)i.r6 ?e'"); L("Pop $7");
        L("StrCmp $6 -1 missing"); L("IntOp $6 $6 & 0x410"); L("StrCmp $6 16 0 failed"); L("StrCmp $R5 0 0 failed");
        L("SetErrorLevel 0"); L("Quit"); L("missing:");
        if (!create) { L("StrCmp $7 2 absent"); L("StrCmp $7 3 0 failed"); L("absent:"); L("SetErrorLevel 1"); L("Quit"); }
        L("failed:"); L("SetErrorLevel 4"); L("Quit"); L("SectionEnd");
        return b.ToString();
    }

    internal static void RequireParentCompilerLog(string text, string nsisRoot)
    {
        if (text.Length > 1_000_000) throw new IOException("Parent compiler log exceeds its evidence budget.");
        var lines = text.Replace("\r\n", "\n", StringComparison.Ordinal).Split('\n');
        var roots = lines.Where(line => line.StartsWith("Processing plugin dlls: ", StringComparison.Ordinal)).ToArray();
        var expected = "Processing plugin dlls: \"" + Path.GetFullPath(Path.Combine(nsisRoot, "Plugins")) + "\\*.dll\"";
        if (roots.Length != 1 || roots[0] != expected) throw new IOException("Parent helper plug-in resolution changed.");
        var entries = lines.Select((line, index) => (line, index)).Where(row =>
            System.Text.RegularExpressions.Regex.IsMatch(row.line, "(?i)^File: \"System[.]dll\"|->\"\\$PLUGINSDIR\\\\System[.]dll\"")).ToArray();
        if (entries.Length != 1 || !System.Text.RegularExpressions.Regex.IsMatch(entries[0].line,
            "^File: \"System[.]dll\"->\"\\$PLUGINSDIR\\\\System[.]dll\" (?:\\[compress\\] [1-9][0-9]{0,6}/)?11264 bytes$")
            || entries[0].index + 1 >= lines.Length || !lines[entries[0].index + 1].StartsWith("Plugin Command: Call ", StringComparison.Ordinal))
            throw new IOException("Parent helper System payload binding changed.");
    }

    private static async Task CompileParentDirectoryTools(OwnedConfiguration cfg, string backendBase, CancellationToken token)
    {
        var backend = Path.Combine(backendBase, "third_party", "pal");
        var compiler = Path.Combine(backend, "App", "NSIS", "makensis.exe");
        using var compilerPin = OpenRegular(compiler);
        if (Hash(ReadBounded(compiler, 16 * 1024 * 1024)) != EngineLock.Pinned.NsisSha256.ToUpperInvariant()) throw new IOException("Parent helper compiler changed.");
        using var pluginPin = PalSystemPlugin.Open(backend);
        var root = Path.Combine(cfg.PreparedRoot, "parent-tools"); Directory.CreateDirectory(root);
        var roaming = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
        var parent = Path.Combine(roaming, cfg.AppName + "Parents"); InputRules.SafePath(roaming); InputRules.SafePath(parent);
        var records = new List<object>();
        foreach (var selected in Enum.GetValues<ParentDirectoryOperation>())
        {
            var operation = selected switch { ParentDirectoryOperation.CreateParent => "create", ParentDirectoryOperation.QueryParent => "query-parent", _ => "query-leaf" };
            bool create = selected == ParentDirectoryOperation.CreateParent;
            var source = Path.Combine(root, operation + ".nsi"); var binary = Path.Combine(root, operation + ".exe");
            var text = ParentDirectoryToolSource(roaming, parent, selected, binary);
            using (var stream = new FileStream(source, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            { stream.Write(Encoding.Unicode.GetPreamble()); stream.Write(Encoding.Unicode.GetBytes(text)); stream.Flush(true); }
            var result = await ProcessRunner.RunAsync(compiler, ["/NOCONFIG", "/V4", source], root, token, TimeSpan.FromSeconds(60),
                BuildProcessEnvironment.ForNsis(Path.GetDirectoryName(compiler)!, root)).ConfigureAwait(false);
            WriteNew(Path.Combine(root, operation + ".compiler.log"), result.Log);
            if (result.ExitCode != 0) throw new IOException("The fixed parent directory helper did not compile: " + operation);
            RequireParentCompilerLog(result.Log, Path.GetDirectoryName(compiler)!);
            using (var image = OpenRegular(binary))
            using (var pe = new PEReader(image, PEStreamOptions.LeaveOpen))
                if (pe.PEHeaders.CoffHeader.Machine != Machine.I386 || pe.PEHeaders.PEHeader?.Magic != PEMagic.PE32 || pe.PEHeaders.IsDll || pe.HasMetadata)
                    throw new IOException("The fixed parent helper is not a native I386 PE32 executable.");
            var record = new { schemaVersion = 1, operation, logicalParent = parent,
                logicalTarget = selected == ParentDirectoryOperation.QueryLeaf ? Path.Combine(parent, "Leaf") : parent,
                queryScopes = create ? Array.Empty<string>() : new[] { selected == ParentDirectoryOperation.QueryParent ? "Parent" : "Leaf" },
                source = Path.GetFileName(source), sourceSha256 = Hash(ReadBounded(source, 1_000_000)), sourceEncoding = "UTF16LE-BOM",
                executable = Path.GetFileName(binary), executableSha256 = Hash(ReadBounded(binary, 16 * 1024 * 1024)),
                compilerSha256 = EngineLock.Pinned.NsisSha256, pluginSha256 = PalSystemPlugin.Sha256, pluginGrammar = PalSystemPlugin.Grammar,
                compilerLogSha256 = Hash(ReadBounded(Path.Combine(root, operation + ".compiler.log"), 4 * 1024 * 1024)), exitCode = result.ExitCode };
            WriteNew(Path.Combine(root, operation + ".compiler.private.json"), JsonSerializer.Serialize(record, OwnedJson)); records.Add(record);
        }
        WriteNew(Path.Combine(root, "manifest.private.json"), JsonSerializer.Serialize(new { schemaVersion = 1, helpers = records }, OwnedJson));
    }
}
