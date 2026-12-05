using System.Text.RegularExpressions;
using AppWrap.Build.Audit;
using AppWrap.Core;
using AppWrap.Build;
using AppWrap.Core.Audit;
using AppWrap.Core.PortableProfiles;

/// <summary>Closed source contract for the pinned PE32 PAL System plug-in.</summary>
internal static class OwnedSystemAbiChecks
{
    internal sealed record SourceProof(string Grammar, int Calls, int WordBomAllocations, int RawWrites);

    internal static SourceProof RequireSource(string source, bool parents, bool traced)
    {
        if (Regex.IsMatch(source, @"(?m)^FlushINI(?: |\t)"))
            throw new UserInputException("Owned PAL source contains a boolean-only profile-cache flush.");
        var calls = Regex.Matches(source, @"System::Call\s+'([^'\r\n]*)'");
        foreach (Match match in calls)
        {
            var call = match.Groups[1].Value;
            if (Regex.IsMatch(call, @"(?<=[(,])\*?[phPH](?=[ .])|(?<=\))[phPH](?=[ .])"))
                throw new UserInputException("Owned PAL source contains a non-pinned pointer or WORD type alias.");
            if (Regex.IsMatch(call, @"\*i (?:128|480) \.r7(?=[,)])"))
                throw new UserInputException("Owned PAL source lost its literal-sized in/out length binding.");
        }
        int bom = Regex.Matches(source, Regex.Escape("*(&i2 0xFEFF)i.r2")).Count;
        int writes = Regex.Matches(source, Regex.Escape("kernel32::WriteFile(")).Count;
        int expectedBom = parents ? 0 : traced ? 5 : 2;
        int expectedWrites = parents ? 0 : traced ? 38 : 2;
        if (bom != expectedBom || writes != expectedWrites || calls.Count == 0)
            throw new UserInputException("Owned PAL source differs from the closed PE32 BOM/write contract.");
        if (!parents && (!source.Contains("kernel32::WriteFile(i r0,i r2,i 2,*i .r7,i 0)i.r6", StringComparison.Ordinal)
            || !source.Contains("kernel32::GetProcessTimes(i -1,*l", StringComparison.Ordinal)
            || !source.Contains("System::Call '*$1(i .r2)'", StringComparison.Ordinal)))
            throw new UserInputException("Owned PAL source lost its exact pointer, FILETIME or SID field signature.");
        return new("PinnedPalSystem_PE32_i_inout_i_Word_i2_v1", calls.Count, bom, writes);
    }

    internal static void Run(string evidence, Action<string, bool> check)
    {
        var backend = Path.Combine(Environment.CurrentDirectory, "third_party", "pal");
        if (File.Exists(Path.Combine(backend, PalSystemPlugin.RelativePath)))
            PluginIdentityCases(evidence, check);
        else
            Console.WriteLine("SKIP: exact pinned PAL System.dll identity and shadow-path checks require the prepared PAL backend.");
        foreach (var kind in new[] { "REG_SZ", "REG_DWORD" })
        {
            var generated = PortabilizationValueRecipe.Generate([new("HKCU\\Software\\OwnedSystemAbi\\Shared", "Setting", kind, "Shared",
                PortabilizationValueDisposition.Persistent, "Original ABI source regression.")], "OwnedSystemAbiPortable");
            string raw = "${SegmentFile}\n${SegmentPrePrimary}\n" + generated.PrePrimaryGuardBody + generated.PreExecPrimaryBody
                + "!macroend\n${SegmentPostPrimary}\n" + generated.PostPrimaryBody + "!macroend\n";
            var proof = RequireSource(raw, false, false);
            check("PE32 value source uses two exact WORD BOM writes and retains FILETIME for " + kind,
                proof.WordBomAllocations == 2 && proof.RawWrites == 2 && raw.Contains("*l .R4", StringComparison.Ordinal));
            foreach (var bad in new[] { raw.Replace("*(&i2 0xFEFF)i.r2", "*(h 0xFEFF)i.r2", StringComparison.Ordinal),
                raw.Replace("GetProcessTimes(i -1", "GetProcessTimes(p -1", StringComparison.Ordinal),
                raw.Replace("*$1(i .r2)", "*$1(p .r2)", StringComparison.Ordinal),
                raw.Replace("*i .r4,i 0,i 0,i 24", "*p .r4,i 0,i 0,i 24", StringComparison.Ordinal),
                raw.Replace("*(&i2 0xFEFF)i.r2", "*(&i2 0xFEFF)p.r2", StringComparison.Ordinal),
                raw.Replace("*i 128 r7", "*i 128 .r7", StringComparison.Ordinal),
                raw.Replace("*i 480 r7", "*i 480 .r7", StringComparison.Ordinal),
                raw + "\nFlushINI \"$R9\\pending.ini\"\n" })
            {
                bool refused = false;
                try { RequireSource(bad, false, false); } catch (UserInputException) { refused = true; }
                check("legacy argument, inout, field, return or WORD spelling refuses before owned compilation", bad != raw && refused);
            }
        }
        var profile = PortableProfile.PackagingOnly() with
        {
            Launcher = IniDocument.Parse("[RegistryKeys]\nowned=HKCU\\Software\\OwnedSystemAbiParents\\Leaf\n")
        };
        var parents = PortabilizationParentCleanup.Generate(new IsolatedProfileSynthesis(profile, [], []));
        var parentText = parents.PrePrimaryBody + parents.PostPrimaryBody;
        var parentProof = RequireSource(parentText, true, false);
        check("guarded parent cleanup retains exact handle inout and FILETIME slots on PE32",
            parentProof.WordBomAllocations == 0 && parentText.Contains("RegOpenKeyExW(i R4", StringComparison.Ordinal)
            && parentText.Contains("*i .R5", StringComparison.Ordinal) && parentText.Contains("*l .r8", StringComparison.Ordinal));
    }

    private static void PluginIdentityCases(string evidence, Action<string, bool> check)
    {
        var backend = Path.Combine(Environment.CurrentDirectory, "third_party", "pal");
        var source = Path.Combine(backend, PalSystemPlugin.RelativePath);
        using (var held = PalSystemPlugin.Open(backend))
        {
            bool refused = false;
            try { using var writer = new FileStream(source, FileMode.Open, FileAccess.Write, FileShare.ReadWrite); }
            catch (IOException) { refused = true; }
            check("actual pinned I386 System plug-in is statically accepted and held against writes", held.Length == 11264 && refused);
        }
        var bytes = File.ReadAllBytes(source);
        int pe = BitConverter.ToInt32(bytes, 0x3c);
        foreach (var mutation in new[] { "truncated", "machine", "magic" })
        {
            var changed = (byte[])bytes.Clone();
            if (mutation == "machine") { changed[pe + 4] = 0x64; changed[pe + 5] = 0x86; }
            if (mutation == "magic") { changed[pe + 24] = 0x0b; changed[pe + 25] = 0x02; }
            using var stream = new MemoryStream(mutation == "truncated" ? changed[..16] : changed);
            bool refused = false;
            try { PalSystemPlugin.RequirePe32(stream); }
            catch (Exception error) when (error is BadImageFormatException or UserInputException) { refused = true; }
            check("plugin static PE contract refuses " + mutation + " before any execution", refused);
        }
        foreach (var mutation in new[] { "missing", "hash", "shadow-file", "shadow-directory" })
        {
            var root = Path.Combine(evidence, "plugin-" + mutation); Directory.CreateDirectory(root);
            var target = Path.Combine(root, PalSystemPlugin.RelativePath); Directory.CreateDirectory(Path.GetDirectoryName(target)!);
            if (mutation != "missing") File.WriteAllBytes(target, bytes);
            if (mutation == "hash") { var changed = (byte[])bytes.Clone(); changed[^1] ^= 1; File.WriteAllBytes(target, changed); }
            var shadow = Path.Combine(root, "Other", "Source", "Plugins", "System.dll");
            if (mutation.StartsWith("shadow", StringComparison.Ordinal))
            {
                Directory.CreateDirectory(Path.GetDirectoryName(shadow)!);
                if (mutation == "shadow-file") File.WriteAllBytes(shadow, bytes); else Directory.CreateDirectory(shadow);
            }
            bool refused = false;
            try { using var held = PalSystemPlugin.Open(root); }
            catch (Exception error) when (error is IOException or UserInputException) { refused = true; }
            check("plugin consumer refuses " + mutation + " without compiler fallback", refused);
        }
        var released = Path.Combine(evidence, "plugin-hash", PalSystemPlugin.RelativePath);
        using var writable = new FileStream(released, FileMode.Open, FileAccess.ReadWrite, FileShare.None);
        check("failed plugin validation releases its owned file handle", writable.CanWrite);
        var linkRoot = Path.Combine(evidence, "plugin-shadow-link");
        var real = Path.Combine(linkRoot, PalSystemPlugin.RelativePath); Directory.CreateDirectory(Path.GetDirectoryName(real)!); File.WriteAllBytes(real, bytes);
        var link = Path.Combine(linkRoot, "Other", "Source", "Plugins"); Directory.CreateDirectory(Path.GetDirectoryName(link)!);
        var linkTarget = Path.Combine(evidence, "plugin-empty-target"); Directory.CreateDirectory(linkTarget);
        bool linkMade = false;
        try { Directory.CreateSymbolicLink(link, linkTarget); linkMade = true; }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        { File.WriteAllText(Path.Combine(evidence, "plugin-link-unsupported.txt"), "Unsupported: " + error.GetType().Name); }
        if (linkMade)
        {
            bool refused = false;
            try { using var held = PalSystemPlugin.Open(linkRoot); }
            catch (Exception error) when (error is IOException or UserInputException) { refused = true; }
            check("absent shadow leaf below a reparse ancestor refuses", refused);
        }
    }
}
