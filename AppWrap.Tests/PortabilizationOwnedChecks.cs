using System.Collections.Immutable;
using System.Reflection;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.PortableProfiles;
using AppWrap.Core.Projects;
using AppWrap.Generators;

/// <summary>Explicit owned qualification only. Never called by the ordinary regression suite.</summary>
internal static partial class PortabilizationOwnedChecks
{
    private sealed record Pin(string Path, string Sha256);
    private sealed record Member(string Path, string Sha256, long Bytes);
    private sealed record Tree(string Root, ImmutableArray<Member> Files);
    private sealed record OwnedConfiguration(int SchemaVersion, string Owner, string PreparedRoot,
        string NativeInstallationDirectory, string AppName, string FixtureRunId, string MainExecutable,
        Tree Package, Tree PalBackend, ImmutableDictionary<string, string> AssemblyPins,
        ImmutableDictionary<string, Pin> SystemTools, ImmutableArray<Pin> NativeTools,
        Pin ValueProducerSource, Pin ParentProducerSource, Pin CompositionSource);
    private sealed record OwnedCase(string Id, string Variant, string Fault, string Owner,
        string PackageRelativePath, string LauncherFile, string NormalRelativePath,
        string NormalSha256, string FaultSha256, string RuleId, string JournalRelativePath,
        string CurrentRelativePath, string GeneratedSourceSha256, string InstrumentedSourceSha256);
    private sealed record PreparedOwned(int SchemaVersion, OwnedConfiguration Configuration,
        ImmutableArray<OwnedCase> Cases, ImmutableArray<Member> Files);
    private static readonly JsonSerializerOptions OwnedJson = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase, PropertyNameCaseInsensitive = false,
        UnmappedMemberHandling = JsonUnmappedMemberHandling.Disallow, MaxDepth = 12, WriteIndented = true
    };
    private static readonly string[] Variants = ["StringPresent", "StringAbsent", "DwordPresent", "DwordAbsent", "StringOverDword"];
    private static readonly string[] Refusals = ["WrongMachine", "WrongUser", "WrongPackage", "LiveOwner", "PidReuse", "Corrupt", "Conflict", "MissingKey", "UnsupportedOriginalType"];

    internal static async Task PrepareAsync(string configurationPath, string reviewedSha256, bool trustedOwned, CancellationToken token = default)
    {
        var cfg = ReadReviewed<OwnedConfiguration>(configurationPath, reviewedSha256, trustedOwned);
        ValidateConfiguration(cfg);
        if (Directory.Exists(cfg.PreparedRoot) || File.Exists(cfg.PreparedRoot)) throw new UserInputException("Use a NEW short owned preparation root.");
        VerifyAssemblies(cfg); VerifySystemTools(cfg); VerifyPin(cfg.ValueProducerSource); VerifyPin(cfg.ParentProducerSource); VerifyPin(cfg.CompositionSource);
        VerifyTree(cfg.Package, 512 * 1024 * 1024L); VerifyTree(cfg.PalBackend, 512 * 1024 * 1024L);
        Directory.CreateDirectory(cfg.PreparedRoot);
        WriteNew(Path.Combine(cfg.PreparedRoot, "owner.json"), JsonSerializer.Serialize(new { schemaVersion = 1, cfg.Owner, configurationSha256 = reviewedSha256 }, OwnedJson));
        var backendBase = Path.Combine(cfg.PreparedRoot, "backend");
        CopyTree(cfg.PalBackend, Path.Combine(backendBase, "third_party", "pal"));
        PinnedPalIniReaderAdapter.Apply(Path.Combine(backendBase, "third_party", "pal"));
        var template = Path.Combine(cfg.PreparedRoot, "template"); CopyTree(cfg.Package, template);
        var cases = ImmutableArray.CreateBuilder<OwnedCase>();
        var specs = Variants.SelectMany(variant => DurablePhases.Select(phase => (Variant: variant, Fault: phase)))
            .Concat(Refusals.Select(fault => (Variant: "StringPresent", Fault: fault)))
            .Concat(new[] { (Variant: "Parents", Fault: "ParentsAbsent"), (Variant: "Parents", Fault: "ParentsPresent") }).ToArray();
        if (specs.Length != 31) throw new IOException("The complete closed recovery matrix changed.");
        var closures = new Dictionary<string, CompiledClosure>(StringComparer.Ordinal);
        foreach (var spec in specs)
        {
            token.ThrowIfCancellationRequested();
            bool parents = spec.Variant == "Parents";
            string kind = spec.Variant.StartsWith("Dword", StringComparison.Ordinal) ? "REG_DWORD" : "REG_SZ";
            string key = parents ? "parents" : kind == "REG_DWORD" ? "dword" : "string";
            if (!closures.TryGetValue(key, out var closure))
            {
                closure = await CompileClosure(cfg, template, backendBase, key, kind, parents, token).ConfigureAwait(false);
                closures.Add(key, closure);
            }
            string id = "c" + (cases.Count + 1).ToString("D2", System.Globalization.CultureInfo.InvariantCulture);
            var root = Path.Combine(cfg.PreparedRoot, id); var package = Path.Combine(root, "package");
            Directory.CreateDirectory(root); CopyRuntimeTemplate(closure.Package, package);
            string phase = DurablePhases.Contains(spec.Fault) ? spec.Fault : "Prepared";
            var binary = parents ? closure.Normal : closure.Phases[phase];
            var launcher = Path.Combine(package, closure.LauncherFile);
            CopyNew(binary.Path, launcher);
            var custom = Path.Combine(package, PafLayout.LauncherCustomPath);
            File.WriteAllText(custom, ReadText(binary.SourcePath, 1_000_000), new UTF8Encoding(false));
            var normal = Path.Combine(root, "normal-launcher.bin"); CopyNew(closure.Normal.Path, normal);
            cases.Add(new(id, spec.Variant, spec.Fault, cfg.Owner, id + "/package", closure.LauncherFile,
                id + "/normal-launcher.bin", closure.Normal.Sha256, binary.Sha256,
                closure.RuleId, closure.JournalPath, closure.CurrentPath, closure.Normal.SourceSha256, binary.SourceSha256));
        }
        await CompileParentDirectoryTools(cfg, backendBase, token).ConfigureAwait(false);
        var files = Inventory(cfg.PreparedRoot);
        var prepared = new PreparedOwned(1, cfg, cases.ToImmutable(), files);
        WriteNew(Path.Combine(cfg.PreparedRoot, "prepared.json"), JsonSerializer.Serialize(prepared, OwnedJson));
        Console.WriteLine("Prepared private owned-test artifacts; not executed. Manifest: " + Path.Combine(cfg.PreparedRoot, "prepared.json"));
        Console.WriteLine("SHA256: " + Hash(ReadBounded(Path.Combine(cfg.PreparedRoot, "prepared.json"), 16 * 1024 * 1024)));
    }
    private sealed record CompiledArtifact(string Path, string Sha256, string SourcePath, string SourceSha256);
    private sealed record CompiledClosure(string Package, string LauncherFile, CompiledArtifact Normal,
        Dictionary<string, CompiledArtifact> Phases, string RuleId, string JournalPath, string CurrentPath);
    private static async Task<CompiledClosure> CompileClosure(OwnedConfiguration cfg, string template,
        string backendBase, string key, string kind, bool parents, CancellationToken token)
    {
        var root = Path.Combine(cfg.PreparedRoot, "compiled-" + key); var package = Path.Combine(root, "package");
        Directory.CreateDirectory(root); CopyRuntimeTemplate(template, package);
        var customPath = Path.Combine(package, PafLayout.LauncherCustomPath);
        if (File.Exists(customPath))
        {
            WriteNew(Path.Combine(root, "previous-custom.txt"), ReadText(customPath, 1_000_000));
            File.Delete(customPath); // Only this new private clone, with the exact original retained in template.
        }
        var session = ProjectSession.Open(package, token);
        var info = IniDocument.Parse(PortableCompilerInputs.ReadIni(Path.Combine(package, PafLayout.AppInfoPath)));
        var identifier = info.GetValue("Details", "AppID") ?? throw new IOException("Captured AppID missing.");
        var launcherPath = Path.Combine(package, PafLayout.LauncherIniPath(identifier));
        var launch = IniDocument.Parse(PortableCompilerInputs.ReadIni(launcherPath));
        foreach (var section in new[] { "RegistryKeys", "DirectoriesMove", "FilesMove", "RegistryValueBackupDelete", "RegistryValueWrite", "RegistryCleanupForce", "DirectoriesCleanupForce", "RegistryCleanupIfEmpty", "DirectoriesCleanupIfEmpty", "Environment" })
            foreach (var entry in launch.Entries(section).ToArray()) launch.RemoveEntry(entry);
        launch.SetValue("Launch", "ProgramExecutable", "Payload\\bin\\" + cfg.AppName + ".exe");
        launch.SetValue("Launch", "CommandLineArguments", "--fixture-run " + cfg.FixtureRunId);
        launch.SetValue("Launch", "SinglePortableAppInstance", "false"); launch.SetValue("Launch", "SingleAppInstance", "false");
        launch.SetValue("Activate", "Registry", "true");
        if (parents)
        {
            launch.SetValue("RegistryKeys", "owned-parent", "HKCU\\Software\\" + cfg.AppName + "Parents\\Leaf");
            launch.SetValue("DirectoriesMove", "owned-parent", "%APPDATA%\\" + cfg.AppName + "Parents\\Leaf");
        }
        var profile = PortableProfileCodec.FromIniTexts(launch.Serialize(), PortableCompilerInputs.ReadIni(Path.Combine(package, PafLayout.InstallerIniPath)), info.Serialize(), null, PortableExecutionKind.Pal);
        var rules = parents ? Array.Empty<PortabilizationValueRule>() : new[] { new PortabilizationValueRule(
            "HKCU\\Software\\" + cfg.AppName + "\\Shared", "SharedSetting", kind, "Shared", PortabilizationValueDisposition.Persistent,
            "Original GUID-owned boxed fixture only; fixed value and neighbor.") };
        session.Authoring.PortableExecutionKind = PortableExecutionKind.Pal;
        PortabilizationRuntimeRecipe.Install(session, new IsolatedProfileSynthesis(profile, [], []), rules, identifier);
        var values = PortabilizationValueRecipe.Generate(rules, identifier);
        var source = session.Documents.Single(document => document.RelativePath.Equals(RuntimeSourcePolicy.LauncherPath, StringComparison.OrdinalIgnoreCase));
        var originalGeneratedSource = source.Text;
        var originalGeneratedSha256 = Hash(Encoding.UTF8.GetBytes(originalGeneratedSource));
        var scanFragments = parents ? Array.Empty<OwnedScanFragment>() : BuildOwnedScanFragments(originalGeneratedSource, originalGeneratedSha256, cfg.Owner).ToArray();
        if (!parents)
        {
            source.Text = InstrumentPrivateRefusalTrace(originalGeneratedSource, originalGeneratedSha256, values.Storage.Single().RuleId, cfg.Owner);
            session.ApproveRuntimeSource(RuntimeSourcePolicy.LauncherPath, "launcher");
        }
        var normalSource = source.Text; var normalHash = Hash(Encoding.UTF8.GetBytes(normalSource));
        await GeneratedWindowsIni.WriteAsync(launcherPath, launch.Serialize(), token).ConfigureAwait(false);
        WriteNew(Path.Combine(package, Path.GetDirectoryName(cfg.MainExecutable)!, "owned-value-mode.ini"),
            "[OwnedValue]\nRun=" + cfg.FixtureRunId + "\nKind=" + (parents ? "None" : kind) + "\nValue=" + (kind == "REG_DWORD" ? "23" : "portable-one") + "\nParents=" + (parents ? "true" : "false") + "\n");
        async Task<CompiledArtifact> Compile(string name)
        {
            var stage = Path.Combine(root, name); Directory.CreateDirectory(stage);
            var captured = MaterializeOwnedCompileInput(() => InputFor(cfg, session, profile, package));
            var originalAbi = OwnedSystemAbiChecks.RequireSource(originalGeneratedSource, parents, false);
            var rawAbi = OwnedSystemAbiChecks.RequireSource(captured.RawSource, parents, !parents);
            var effectiveAbi = OwnedSystemAbiChecks.RequireSource(captured.EffectiveSource, parents, !parents);
            var sourceCopy = Path.Combine(root, name + ".nsh"); WriteNew(sourceCopy, captured.RawSource);
            var effectiveCopy = Path.Combine(root, name + ".effective.nsh"); WriteNew(effectiveCopy, captured.EffectiveSource);
            WriteNew(Path.Combine(root, name + ".source-capture.private.json"), JsonSerializer.Serialize(new
            {
                schemaVersion = 1, rawSource = name + ".nsh", rawSha256 = Hash(Encoding.UTF8.GetBytes(captured.RawSource)),
                effectiveSource = name + ".effective.nsh", effectiveSha256 = Hash(Encoding.UTF8.GetBytes(captured.EffectiveSource)),
                capturedApprovals = captured.Input.RuntimeApprovals, originalGeneratedSource, originalGeneratedSha256,
                originalAbi, rawAbi, effectiveAbi,
                scanDiagnosticsSchema = parents ? 0 : 2, scanDiagnosticCategories = parents ? Array.Empty<string>() : new[] { "Allocation", "FindFirst", "ChildShape", "ForeignJournal", "FindNext", "AbsenceValidation", "LexicalPath" },
                scanDiagnosticFragments = scanFragments.Select(fragment => new { fragment.Stage, fragment.RuleId, fragment.OriginalSha256, fragment.DiagnosticHandlers, fragment.RewrittenEdges, fragment.SuccessFallsThrough }),
                refusalTraceSourceSha256 = normalHash, refusalTraceSites = parents ? Array.Empty<string>() : new[] { "readonly-stale", "pre", "post" },
                traceOwner = cfg.Owner, traceRule = parents ? null : values.Storage.Single().RuleId
            }, OwnedJson));
            var result = await PalCompiler.CompileAsync(captured.Input, profile, package, stage, backendBase, token).ConfigureAwait(false);
            var copy = Path.Combine(root, name + ".bin"); CopyNew(result, copy);
            return new(copy, Hash(ReadBounded(copy, 16 * 1024 * 1024)), sourceCopy, Hash(Encoding.UTF8.GetBytes(captured.RawSource)));
        }
        var normal = await Compile("normal").ConfigureAwait(false);
        var phases = new Dictionary<string, CompiledArtifact>(StringComparer.Ordinal);
        string ruleId = "", journal = "", current = "";
        if (!parents)
        {
            var storage = values.Storage.Single(); ruleId = storage.RuleId; journal = storage.JournalRelativePath; current = storage.CurrentRelativePath;
            foreach (var phase in DurablePhases)
            {
                source.Text = InstrumentPrivateSource(normalSource, normalHash, ruleId, phase, cfg.Owner);
                session.ApproveRuntimeSource(RuntimeSourcePolicy.LauncherPath, "launcher");
                phases.Add(phase, await Compile("phase-" + phase).ConfigureAwait(false));
            }
        }
        return new(package, identifier + ".exe", normal, phases, ruleId, journal, current);
    }
    internal sealed record OwnedCompileInput(AppWrapInput Input, string RawSource, string EffectiveSource);
    internal static OwnedCompileInput MaterializeOwnedCompileInput(Func<AppWrapInput> capture)
    {
        var input = capture();
        var documents = input.AuthoredDocuments ?? throw new UserInputException("Owned compilation requires captured authored documents.");
        var document = documents.Single(item => item.RelativePath.Equals(RuntimeSourcePolicy.LauncherPath, StringComparison.OrdinalIgnoreCase));
        var effective = RuntimeSourcePolicy.Resolve(document, input.RuntimeApprovals ?? [], documents);
        var path = Path.Combine(input.SourceFolder, PafLayout.LauncherCustomPath); InputRules.SafePath(path);
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        File.WriteAllText(path, effective, new UTF8Encoding(false));
        return new(input, document.Text, effective);
    }
    private static AppWrapInput InputFor(OwnedConfiguration cfg, ProjectSession session, PortableProfile profile, string package)
    {
        var snapshot = session.CreateSnapshot();
        return new(package, cfg.AppName, "1.0.0.0", cfg.MainExecutable, false, false, Path.Combine(package, "unused-output"), OutputMode.PafPackage,
            Profile: profile, SourceKind: ProjectSourceKind.ExistingPafProject, AuthoredDocuments: snapshot.Documents, RuntimeApprovals: snapshot.Approvals);
    }
    private static T ReadReviewed<T>(string path, string sha, bool trustedOwned)
    {
        if (!trustedOwned || !OperatingSystem.IsWindows()) throw new UserInputException("Explicit trusted-owned Windows qualification is required.");
        RequireHash(sha); var bytes = ReadBounded(path, 16 * 1024 * 1024);
        if (Hash(bytes) != sha.ToUpperInvariant()) throw new UserInputException("Reviewed owned-test configuration changed.");
        return JsonSerializer.Deserialize<T>(bytes, OwnedJson) ?? throw new UserInputException("Missing owned-test configuration.");
    }
    private static void ValidateConfiguration(OwnedConfiguration cfg)
    {
        RequireGuid(cfg.Owner); RequireGuid(cfg.FixtureRunId);
        if (cfg.SchemaVersion != 1 || cfg.AppName != "AWAutonomy" + cfg.FixtureRunId.ToLowerInvariant()
            || cfg.MainExecutable.Replace('\\', '/') != "App/Payload/bin/" + cfg.AppName + ".exe") throw new UserInputException("Only the original GUID-bound native fixture is supported.");
        InputRules.SafePath(cfg.PreparedRoot); InputRules.SafePath(cfg.NativeInstallationDirectory);
        if (!Path.IsPathFullyQualified(cfg.PreparedRoot) || Path.GetFileName(cfg.PreparedRoot) != "aw-owned-" + cfg.Owner || cfg.PreparedRoot.Length > 110)
            throw new UserInputException("Use a new short local aw-owned-<ownerGUID> preparation root.");
        foreach (var tree in new[] { cfg.Package, cfg.PalBackend })
            if (InputRules.IsWithin(cfg.PreparedRoot, tree.Root) || InputRules.IsWithin(tree.Root, cfg.PreparedRoot) || Path.GetFullPath(tree.Root) == Path.GetFullPath(cfg.PreparedRoot))
                throw new UserInputException("Owned output must be separate from captured source/backend inputs.");
    }
    private static void VerifyAssemblies(OwnedConfiguration cfg)
    {
        var assemblies = new[] { typeof(PortabilizationOwnedChecks).Assembly, typeof(PalCompiler).Assembly, typeof(AppWrapInput).Assembly, typeof(PortableLauncherGenerator).Assembly };
        if (cfg.AssemblyPins.Count != assemblies.Length) throw new UserInputException("Pin the exact four loaded owned managed modules.");
        foreach (var assembly in assemblies)
            if (!cfg.AssemblyPins.TryGetValue(assembly.GetName().Name!, out var expected) || Hash(ReadBounded(assembly.Location, 32 * 1024 * 1024)) != expected.ToUpperInvariant())
                throw new IOException("Loaded owned assembly differs from its reviewed SHA.");
    }
    private static void VerifySystemTools(OwnedConfiguration cfg)
    {
        if (cfg.SystemTools == null || cfg.SystemTools.Count != 2 || cfg.NativeTools.IsDefaultOrEmpty || cfg.NativeTools.Length > 16)
            throw new UserInputException("Pin exactly reg.exe/cmd.exe and the complete reported native capture tool identities.");
        foreach (var name in new[] { "reg.exe", "cmd.exe" })
        {
            if (!cfg.SystemTools.TryGetValue(name, out var pin) || !Path.GetFullPath(pin.Path).Equals(Path.Combine(Environment.SystemDirectory, name), StringComparison.OrdinalIgnoreCase))
                throw new UserInputException("Only the explicitly pinned Windows system fixture tools are supported.");
            VerifyPin(pin);
        }
        if (!cfg.NativeTools.Any(pin => Path.GetFullPath(pin.Path).Equals(Path.Combine(cfg.NativeInstallationDirectory, "SbieDll.dll"), StringComparison.OrdinalIgnoreCase)))
            throw new UserInputException("The reflection observer must use the same pinned installed SbieDll as capture readiness.");
        foreach (var pin in cfg.NativeTools) { RequireHash(pin.Sha256); if (Hash(ReadBounded(pin.Path, 64 * 1024 * 1024)) != pin.Sha256.ToUpperInvariant()) throw new IOException("Reviewed native provider tool changed."); }
    }
    private static void VerifyPin(Pin pin)
    { RequireHash(pin.Sha256); if (Hash(ReadBounded(pin.Path, 1_000_000)) != pin.Sha256.ToUpperInvariant()) throw new IOException("Reviewed producer source changed."); }
    private static void VerifyTree(Tree tree, long maximum)
    {
        if (tree.Files.IsDefaultOrEmpty || tree.Files.Length > 10000) throw new UserInputException("A complete finite captured tree is required.");
        long bytes = 0; var names = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var file in tree.Files)
        {
            var path = Within(tree.Root, file.Path); if (!names.Add(file.Path)) throw new IOException("Duplicate owned capture member.");
            var content = ReadBounded(path, 64 * 1024 * 1024); bytes += content.Length;
            if (bytes > maximum || content.LongLength != file.Bytes || Hash(content) != file.Sha256.ToUpperInvariant()) throw new IOException("Owned capture tree changed or exceeded its limits.");
        }
        var actual = Enumerate(tree.Root).Select(path => Path.GetRelativePath(tree.Root, path).Replace('\\', '/')).ToHashSet(StringComparer.OrdinalIgnoreCase);
        if (!actual.SetEquals(names)) throw new IOException("Captured tree membership differs from its complete manifest.");
    }
    private static IEnumerable<string> Enumerate(string root)
    {
        int count = 0; var pending = new Stack<(string Path, int Depth)>(); pending.Push((root, 0));
        while (pending.TryPop(out var item))
        {
            InputRules.SafePath(item.Path); if (item.Depth > 40) throw new IOException("Owned tree depth exceeded.");
            foreach (var path in Directory.EnumerateFileSystemEntries(item.Path))
            {
                if (++count > 20000) throw new IOException("Owned tree entry count exceeded."); InputRules.SafePath(path);
                if (Directory.Exists(path)) pending.Push((path, item.Depth + 1)); else yield return path;
            }
        }
    }
    private static ImmutableArray<Member> Inventory(string root) => Enumerate(root).Order(StringComparer.Ordinal).Select(path =>
    { var data = ReadBounded(path, 64 * 1024 * 1024); return new Member(Path.GetRelativePath(root, path).Replace('\\', '/'), Hash(data), data.LongLength); }).ToImmutableArray();
    private static string Within(string root, string relative)
    {
        if (string.IsNullOrEmpty(relative) || Path.IsPathRooted(relative) || relative.Split('/', '\\').Any(part => part is ".." or "." or "") || relative.Contains(':')) throw new IOException("Unsafe owned relative member.");
        var path = Path.GetFullPath(Path.Combine(root, relative)); if (!InputRules.IsWithin(path, root)) throw new IOException("Owned member escaped its root."); InputRules.SafePath(path); return path;
    }
    private static void CopyTree(Tree tree, string output)
    {
        Directory.CreateDirectory(output);
        foreach (var file in tree.Files)
        {
            var target = Within(output, file.Path); Directory.CreateDirectory(Path.GetDirectoryName(target)!);
            using var input = OpenRegular(Within(tree.Root, file.Path));
            if (input.Length != file.Bytes || Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(input)) != file.Sha256.ToUpperInvariant()) throw new IOException("Captured input changed before its private copy.");
            input.Position = 0; using var copied = new FileStream(target, FileMode.CreateNew, FileAccess.Write, FileShare.Read); input.CopyTo(copied); copied.Flush(true);
        }
    }
    private static void CopyRuntimeTemplate(string input, string output)
    {
        Directory.CreateDirectory(output);
        foreach (var file in Enumerate(input))
        {
            var relative = Path.GetRelativePath(input, file).Replace('\\', '/');
            if (!relative.StartsWith("App/", StringComparison.OrdinalIgnoreCase) && !relative.Equals(PafLayout.LauncherCustomPath, StringComparison.OrdinalIgnoreCase)) continue;
            CopyNew(file, Within(output, relative));
        }
    }
    private static void CopyNew(string source, string destination)
    { Directory.CreateDirectory(Path.GetDirectoryName(destination)!); using var input = OpenRegular(source); using var output = new FileStream(destination, FileMode.CreateNew, FileAccess.Write, FileShare.Read); input.CopyTo(output); output.Flush(true); }
    private static void WriteNew(string path, string text)
    { InputRules.SafePath(path); Directory.CreateDirectory(Path.GetDirectoryName(path)!); using var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.Read); using var writer = new StreamWriter(stream, new UTF8Encoding(false), 4096, leaveOpen: true); writer.Write(text); writer.Flush(); stream.Flush(true); }
    private static string ReadText(string path, int maximum) => new UTF8Encoding(false, true).GetString(ReadBounded(path, maximum)).TrimStart('\uFEFF');
}
