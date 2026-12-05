using System.Diagnostics;
using System.IO;
using System.Text.Json;
using System.Windows.Media.Imaging;
using AppWrap.Core;
using AppWrap.Generators;
using AppWrap.Imaging;
using AppWrap.Build;

internal static class Program
{
    private static readonly List<string> Passed = [];
    [STAThread]
    private static int Main(string[] args)
    {
        if (NativeChildChecks.TryRunFixture(args, out var nativeChildExit)) return nativeChildExit;
        // Phase 4 test-harness fixtures: when this executable is copied under a
        // Fixture* name into a package folder, it plays the packaged app for the
        // real (Windows-only) harness checks in TestHarnessAsyncChecks. The
        // harness launches it with no arguments, so dispatch is by file name.
        var selfName = Path.GetFileNameWithoutExtension(Environment.ProcessPath!);
        if (selfName.StartsWith("FixtureClean", StringComparison.Ordinal))
        {
            Directory.CreateDirectory(Path.Combine(AppContext.BaseDirectory, "Data"));
            File.WriteAllText(Path.Combine(AppContext.BaseDirectory, "Data", "settings.ini"), "clean portable fixture");
            return 0;
        }
        if (selfName.StartsWith("FixtureLeaky", StringComparison.Ordinal))
        {
            if (!TryGetOwnedFixtureRoaming(out var roaming)) return 4;
            Directory.CreateDirectory(Path.Combine(AppContext.BaseDirectory, "Data"));
            File.WriteAllText(Path.Combine(AppContext.BaseDirectory, "Data", "settings.ini"), "leaky portable fixture");
            Directory.CreateDirectory(Path.Combine(roaming, "FixtureApp"));
            File.WriteAllText(Path.Combine(roaming, "FixtureApp", "settings.ini"), "leaked into the profile");
            return 0;
        }
        if (selfName.StartsWith("FixtureHang", StringComparison.Ordinal)) { Thread.Sleep(30000); return 0; }
        if (args.FirstOrDefault() == "--hold") { Console.WriteLine("owned child started"); Thread.Sleep(30000); return 0; }
        if (args.FirstOrDefault() == "--descendant") { Process.Start(new ProcessStartInfo(Environment.ProcessPath!) { UseShellExecute = false, ArgumentList = { "--hold" } }); return 0; }
        if (args.FirstOrDefault() == "--flood") { Console.Write(new string('x', 200000)); Console.Error.Write(new string('y', 200000)); return 0; }
        if (args.FirstOrDefault() == "--fail") return 7;
        try
        {
            if (args.FirstOrDefault() == "--retirement-planner-checks")
            {
                if (args.Length != 2) throw new UserInputException("Usage: AppWrap.Tests --retirement-planner-checks <owned-evidence-directory>");
                UpgradeRetirementChecks.Run(args[1], Check);
                Console.WriteLine($"PASS: {Passed.Count} focused retirement checks.");
                return 0;
            }
            if (args.FirstOrDefault() is "--prepare-owned-portabilization" or "--run-owned-portabilization" or "--run-owned-portabilization-remaining17" or "--run-owned-portabilization-parents2" or "--run-owned-portabilization-parents1")
            {
                if (args.Length != 4 || args[3] != "--trusted-owned")
                    throw new UserInputException("Usage: AppWrap.Tests --prepare-owned-portabilization|--run-owned-portabilization|--run-owned-portabilization-remaining17|--run-owned-portabilization-parents2|--run-owned-portabilization-parents1 <reviewed-config-or-prepared-manifest> <SHA256> --trusted-owned");
                if (args[0] == "--prepare-owned-portabilization")
                    PortabilizationOwnedChecks.PrepareAsync(args[1], args[2], true).GetAwaiter().GetResult();
                else if (args[0] == "--run-owned-portabilization-remaining17") PortabilizationOwnedChecks.RunRemaining17Async(args[1], args[2], true).GetAwaiter().GetResult();
                else if (args[0] == "--run-owned-portabilization-parents2") PortabilizationOwnedChecks.RunParents2Async(args[1], args[2], true).GetAwaiter().GetResult();
                else if (args[0] == "--run-owned-portabilization-parents1") PortabilizationOwnedChecks.RunParents1Async(args[1], args[2], true).GetAwaiter().GetResult();
                else PortabilizationOwnedChecks.RunAsync(args[1], args[2], true).GetAwaiter().GetResult();
                return 0;
            }
            if (args.FirstOrDefault() == "--run-saved-pal-trace")
            {
                if (args.Length != 4 || args[3] != "--trusted-owned")
                    throw new UserInputException("Usage: AppWrap.Tests --run-saved-pal-trace <reviewed-saved-case-config> <SHA256> --trusted-owned");
                return PalTransitionTraceChecks.RunAsync(args[1], args[2], true).GetAwaiter().GetResult();
            }
            if (args.FirstOrDefault() == "--verify-icons")
            {
                if (args.Length != 3) throw new UserInputException("Usage: AppWrap.Tests --verify-icons <final-executable> <expected.ico>");
                EmbeddedBrandingChecks.CheckExecutableIcons(args[1], args[2], Check); return 0;
            }
            if (args.FirstOrDefault() == "--verify-sidebar")
            {
                if (args.Length != 3) throw new UserInputException("Usage: AppWrap.Tests --verify-sidebar <extracted-final-installer> <expected.bmp>");
                EmbeddedBrandingChecks.CheckExtractedSidebar(args[1], args[2], Check); return 0;
            }
            if (args.Length == 1 && args[0] == "--check-native-child")
            {
                var root = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "../../../../"));
                var evidence = Path.GetFullPath(Path.Combine(root, "../AppWrap-verification", "native-" + DateTime.UtcNow.ToString("yyyyMMddTHHmmss") + "-" + Guid.NewGuid().ToString("N")[..6]));
                InputRules.SafePath(evidence); Directory.CreateDirectory(evidence);
                NativeChildChecks.PureCases(Check);
                NativeChildChecks.RuntimeCasesAsync(evidence, Check).GetAwaiter().GetResult();
                Console.WriteLine("RESULT: " + Passed.Count + " native child checks passed. Evidence: " + evidence);
                return 0;
            }
            if (args.Length == 1 && args[0] == "--check-sandbox-publisher")
            { SandboxNativeCaptureChecks.PublisherIdentityCases(Check); return 0; }
            if (args.Length == 1 && args[0] == "--check-x64-only")
            {
                var root = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "../../../../"));
                var evidence = Path.GetFullPath(Path.Combine(root, "../AppWrap-verification", "x64-only-" + DateTime.UtcNow.ToString("yyyyMMddTHHmmss") + "-" + Guid.NewGuid().ToString("N")[..6]));
                InputRules.SafePath(evidence); Directory.CreateDirectory(evidence);
                PipelineChecks.RunAsync(evidence, Check, Reject).GetAwaiter().GetResult();
                SetupDeliveryChecks.Run(root, Check);
                Console.WriteLine("RESULT: " + Passed.Count + " x64 architecture and setup checks passed. Evidence: " + evidence);
                return 0;
            }
            if (args.Length == 1 && args[0] == "--check-pal-arguments")
            {
                var root = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "../../../../"));
                var evidence = Path.GetFullPath(Path.Combine(root, "../AppWrap-verification", "pal-arguments-" + DateTime.UtcNow.ToString("yyyyMMddTHHmmss") + "-" + Guid.NewGuid().ToString("N")[..6]));
                InputRules.SafePath(evidence); Directory.CreateDirectory(evidence);
                PalChecks.Run(Check, Reject);
                BundleChecks.RunAsync(evidence, Check).GetAwaiter().GetResult();
                GeneratedIniEncodingChecks.RunAsync(root, evidence, Check).GetAwaiter().GetResult();
                PalRegistryTransitionTraceChecks.RunAsync(root, evidence, Check).GetAwaiter().GetResult();
                Console.WriteLine("RESULT: " + Passed.Count + " PAL argument and inert source-bundle checks passed. Evidence: " + evidence);
                return 0;
            }
            if (args.Length == 1 && args[0] == "--check-pal-source-regressions")
            {
                var root = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "../../../../"));
                var evidence = Path.GetFullPath(Path.Combine(root, "../AppWrap-verification", "pal-source-" + DateTime.UtcNow.ToString("yyyyMMddTHHmmss") + "-" + Guid.NewGuid().ToString("N")[..6]));
                InputRules.SafePath(evidence); Directory.CreateDirectory(evidence);
                PalChecks.Run(Check, Reject);
                BundleChecks.RunAsync(evidence, Check).GetAwaiter().GetResult();
                Console.WriteLine("RESULT: " + Passed.Count + " PAL argument and inert source-bundle checks passed. Evidence: " + evidence);
                return 0;
            }
            if (args.Length == 1 && args[0] == "--check-portabilization-failures")
            {
                var root = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "../../../../"));
                var evidence = Path.GetFullPath(Path.Combine(root, "../AppWrap-verification", "portabilization-failures-" + DateTime.UtcNow.ToString("yyyyMMddTHHmmss") + "-" + Guid.NewGuid().ToString("N")[..6]));
                InputRules.SafePath(evidence); Directory.CreateDirectory(evidence);
                PortabilizationBackendChecks.RunAsync(evidence, Check).GetAwaiter().GetResult();
                PortabilizationRunReceiptChecks.RunAsync(evidence, Check).GetAwaiter().GetResult();
                LogicalRegistryExportChecks.Run(Check);
                LogicalRegistryReceiptChecks.RunAsync(evidence, Check).GetAwaiter().GetResult();
                RegistryDeletionJournalChecks.Run(Check);
                ValidationRegistryMetadataChecks.Run(Check);
                ValidationRegistryProofChecks.Run(Check);
                EngineBootstrapProofChecks.Run(Check);
                RelocationDataTransportChecks.RunAsync(evidence, Check).GetAwaiter().GetResult();
                SandboxNativeCaptureChecks.RunAsync(Check).GetAwaiter().GetResult();
                Console.WriteLine("RESULT: " + Passed.Count + " coordinator and private failure-evidence checks passed. Evidence: " + evidence);
                return 0;
            }
            Run(args).GetAwaiter().GetResult(); return 0;
        }
        catch (Exception ex) { Console.Error.WriteLine(ex); if (ex is BuildFailureException failure) Console.Error.WriteLine(failure.Details); return 1; }
    }
    private static bool TryGetOwnedFixtureRoaming(out string roaming)
    {
        roaming = "";
        try
        {
            string Required(string name) => Path.GetFullPath(Environment.GetEnvironmentVariable(name) ?? throw new IOException("Missing owned fixture environment: " + name));
            var profile = Required("USERPROFILE"); var temporary = Required("TEMP"); var local = Required("LOCALAPPDATA"); roaming = Required("APPDATA");
            var root = Path.GetDirectoryName(profile) ?? throw new IOException("Missing fixture root.");
            var name = Path.GetFileName(root);
            bool Same(string left, string right) => Path.GetFullPath(left).TrimEnd(Path.DirectorySeparatorChar).Equals(Path.GetFullPath(right).TrimEnd(Path.DirectorySeparatorChar), StringComparison.OrdinalIgnoreCase);
            if (!name.StartsWith("appwrap-test-", StringComparison.Ordinal) || !Guid.TryParseExact(name[13..], "N", out _)
                || !Same(profile, Path.Combine(root, "profile")) || !Same(temporary, Path.Combine(root, "temp"))
                || !Same(Required("TMP"), temporary) || !Same(local, Path.Combine(profile, "AppData", "Local"))
                || !Same(roaming, Path.Combine(profile, "AppData", "Roaming")) || !Same(AppContext.BaseDirectory, Path.Combine(root, "package")))
                throw new IOException("Fixture paths must belong to one appwrap-test-GUID sandbox.");
            foreach (var path in new[] { root, profile, temporary, local, roaming, AppContext.BaseDirectory })
            { InputRules.SafePath(path); if (!Directory.Exists(path)) throw new IOException("Owned fixture path is missing."); }
            InputRules.SafePath(Path.Combine(AppContext.BaseDirectory, "Data", "settings.ini"));
            InputRules.SafePath(Path.Combine(roaming, "FixtureApp", "settings.ini"));
            return true;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or UserInputException or ArgumentException)
        { Console.Error.WriteLine("Refused leaky fixture write: " + error.Message); return false; }
    }
    private static void Check(string name, bool condition) { if (!condition) throw new Exception("FAIL: " + name); Passed.Add(name); Console.WriteLine("PASS: " + name); }
    private static void Reject(string name, Action action) { try { action(); } catch (UserInputException) { Check(name, true); return; } throw new Exception("FAIL: accepted " + name); }
    private static async Task Run(string[] args)
    {
        var root = args.Length > 0 ? Path.GetFullPath(args[0]) : Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "../../../../"));
        var evidence = Path.GetFullPath(Path.Combine(root, "../AppWrap-verification", DateTime.UtcNow.ToString("yyyyMMddTHHmmss") + "-" + Guid.NewGuid().ToString("N")[..6]));
        Directory.CreateDirectory(evidence);
        NativeChildChecks.PureCases(Check);
        await NativeChildChecks.RuntimeCasesAsync(evidence, Check);
        var source = Path.Combine(evidence, "sample"); Directory.CreateDirectory(Path.Combine(source, "bin"));
        File.Copy(Environment.ProcessPath!, Path.Combine(source, "bin", "Demo.exe"));
        File.WriteAllText(Path.Combine(source, "readme.txt"), "Owned compile-only sample; never run by AppWrap.");
        File.WriteAllText(Path.Combine(source, "companion.dll"), "Original DLL fixture bytes; never loaded.");
        Directory.CreateDirectory(Path.Combine(source, "resources")); File.WriteAllText(Path.Combine(source, "resources", "settings.json"), "{\"fixture\":true}");
        var input = new AppWrapInput(source, "AppWrap Test", "1.2", "bin\\Demo.exe", true, false, Path.Combine(evidence, "standard.exe"));
        InputRules.Validate(input);
        NamingChecks.Run(Check, Reject);
        WizardChecks.Run(Check, Reject);
        WorkflowStartChecks.Run(Check);
        await CliChecks.RunAsync(evidence, Check, Reject, root);
        await PortabilizationCliChecks.RunAsync(evidence, Check);
        await PortabilizationBackendChecks.RunAsync(evidence, Check);
        await PortabilizationRunReceiptChecks.RunAsync(evidence, Check);
        LogicalRegistryExportChecks.Run(Check);
        await LogicalRegistryReceiptChecks.RunAsync(evidence, Check);
        RegistryDeletionJournalChecks.Run(Check);
        ValidationRegistryMetadataChecks.Run(Check);
        ValidationRegistryProofChecks.Run(Check);
        EngineBootstrapProofChecks.Run(Check);
        await RelocationDataTransportChecks.RunAsync(evidence, Check);
        PortabilizationValueRecipeChecks.Run(Check);
        ModeDetectorChecks.Run(Check);
        ProjectChecks.Run(evidence, Check, Reject);
        ProjectConfigChecks.Run(evidence, Check, Reject);
        ScaffoldChecks.Run(evidence, Check, Reject);
        ProfileChecks.Run(Check, Reject);
        await PalChecks.RunAsync(root, evidence, input, Check, Reject);
        await BundleChecks.RunAsync(evidence, Check);
        await GeneratedIniEncodingChecks.RunAsync(root, evidence, Check);
        PlannerChecks.Run(Check, Reject);
        InstallerChecks.Run(Check, Reject);
        WorkspaceChecks.Run(Check, Reject);
        StandardOptionsChecks.Run(input, Check, Reject);
        UpgradeGuardChecks.Run(input, Check, Reject);
        await BackendLogChecks.Run(evidence, Check);
        await BoundedLogChecks.RunAsync(evidence, Check);
        Check("nested executable discovery", InputRules.Executables(source).SequenceEqual(["bin\\Demo.exe"]));
        Check("four-part numeric version", InputRules.PackageVersion("01.2") == "1.2.0.0");
        foreach (var bad in new[] { "", "1.2.3.4.5", "1.x", "1..2", "65536", "-1" }) Reject("invalid version " + bad, () => InputRules.PackageVersion(bad));
        foreach (var bad in new[] { "x\r\n[Run]", "{#1+1}", "CON", "NUL.txt", "bad/name" }) Reject("unsafe name " + bad.Replace("\r\n", "newline"), () => InputRules.Validate(input with { AppName = bad }));
        Reject("literal preprocessor injection", () => InnoSetupGenerator.Literal("folder{#Exec('calc') }"));
        Reject("output inside source", () => InputRules.Validate(input with { OutputPath = Path.Combine(source, "out.exe") }));
        Reject("launch path escape", () => InputRules.Validate(input with { MainExecutable = "..\\outside.exe" }));
        var script = InnoSetupGenerator.Generate(input, "C:\\plain", "C:\\out");
        var newer = InnoSetupGenerator.Generate(input with { AppVersion = "2.0" }, "C:\\plain", "C:\\out");
        Check("stable upgrade identity", script.Split('\n').Single(l => l.Contains("AppId=", StringComparison.Ordinal)) == newer.Split('\n').Single(l => l.Contains("AppId=", StringComparison.Ordinal)));
        Check("literal braces and quotes escaped", InnoSetupGenerator.Literal("x{app}\"y") == "x{{app}\"\"y");
        Check("desktop default unchecked task", script.Contains("Name: desktopicon; Description: \"Create a Desktop shortcut (optional)\"; Flags: unchecked", StringComparison.Ordinal));
        Check("postinstall launch defaults selected", script.Contains("Flags: nowait postinstall skipifsilent", StringComparison.Ordinal));
        var metadata = PortableAppsGenerator.Generate(input, "[Details]\nPublisher=My Publisher\n[License]\nShareable=true\n");
        Check("portable existing publisher preserved", metadata.Contains("Publisher=My Publisher", StringComparison.Ordinal));
        Check("unknown licensing conservative", metadata.Contains("OpenSource=false", StringComparison.Ordinal) && metadata.Contains("Shareable=true", StringComparison.Ordinal));
        Check("portable native root launcher metadata", metadata.Contains("Start=" + PortableAppsGenerator.PackageId(input) + ".exe", StringComparison.Ordinal));
        Check("portable nested launch retained", LaunchShimGenerator.Generate(input, "C:\\launch.exe", "C:\\icon.ico").Contains("App\\Payload\\bin\\Demo.exe", StringComparison.Ordinal));
        Reject("launcher dollar preprocessor injection", () => LaunchShimGenerator.Generate(input with { MainExecutable = "${evil}.exe" }, "C:\\launch.exe", "C:\\icon.ico"));
        Reject("portable metadata injection", () => PortableAppsGenerator.Generate(input, "[Details]\nPublisher=$PLUGINSDIR\n"));
        var images = Path.Combine(evidence, "images"); ImageAssets.WriteIcons(null, images);
        using (var reader = new BinaryReader(File.OpenRead(Path.Combine(images, "appicon.ico"))))
        {
            reader.ReadUInt16(); Check("ICO type", reader.ReadUInt16() == 1); var count = reader.ReadUInt16(); Check("seven ICO frames", count == 7);
            var frames = new List<(int, int)>();
            for (int i = 0; i < count; i++) { var width = reader.ReadByte(); reader.ReadBytes(3); reader.ReadUInt16(); var bits = reader.ReadUInt16(); reader.ReadInt32(); reader.ReadInt32(); frames.Add((width == 0 ? 256 : width, bits)); }
            Check("six icon bit-depth pairs", new[] { 16, 32, 48 }.All(s => frames.Contains((s, 8)) && frames.Contains((s, 32))));
            Check("256 icon frame", frames.Contains((256, 32)));
        }
        foreach (int size in new[] { 16, 32, 75, 128, 256 }) { var image = ImageAssets.Load(Path.Combine(images, $"appicon_{size}.png")); Check("PNG dimensions " + size, image.PixelWidth == size && image.PixelHeight == size); }
        var transparent = System.Windows.Media.Imaging.BitmapSource.Create(2, 2, 96, 96, System.Windows.Media.PixelFormats.Bgra32, null, new byte[16], 8);
        var alphaPath = Path.Combine(images, "transparent.png"); var alphaEncoder = new PngBitmapEncoder(); alphaEncoder.Frames.Add(BitmapFrame.Create(transparent)); using (var file = File.Create(alphaPath)) alphaEncoder.Save(file);
        var alphaIcons = Path.Combine(images, "alpha"); ImageAssets.WriteIcons(alphaPath, alphaIcons); var alphaPixels = new byte[16 * 16 * 4]; ImageAssets.Load(Path.Combine(alphaIcons, "appicon_16.png")).CopyPixels(alphaPixels, 16 * 4, 0);
        Check("selected icon alpha preserved", alphaPixels.Where((_, i) => i % 4 == 3).All(a => a == 0));
        var bmp = Path.Combine(images, "sidebar.bmp"); ImageAssets.WriteSidebar(Path.Combine(images, "appicon_128.png"), bmp);
        using (var reader = new BinaryReader(File.OpenRead(bmp))) { reader.BaseStream.Position = 18; Check("sidebar dimensions", reader.ReadInt32() == 164 && reader.ReadInt32() == 314); reader.BaseStream.Position = 28; Check("sidebar 24bit", reader.ReadUInt16() == 24); }
        var malformed = Path.Combine(images, "broken.png"); File.WriteAllText(malformed, "bad"); bool invalid = false; try { ImageAssets.Load(malformed); } catch (Exception) { invalid = true; } Check("malformed image rejected", invalid);
        var service = new BuildService(root, Path.Combine(evidence, "state"));
        await service.BuildAsync(input, CancellationToken.None);
        Check("real standard compile", File.Exists(input.OutputPath) && new FileInfo(input.OutputPath).Length > 10000);
        await StandardOptionsChecks.CompileAsync(service, input, evidence, Check);
        var original = File.ReadAllBytes(input.OutputPath);
        using (var cancelled = new CancellationTokenSource()) { cancelled.Cancel(); try { await service.BuildAsync(input, cancelled.Token); } catch (OperationCanceledException) { } }
        Check("cancel preserves existing output", original.SequenceEqual(File.ReadAllBytes(input.OutputPath)));
        try { await service.BuildAsync(input with { OutputPath = Path.Combine(root, "app.exe") }, CancellationToken.None); throw new Exception("accepted own output"); } catch (UserInputException) { Check("own runtime output protected", true); }
        try { await new BuildService(root, Path.Combine(source, "Data")).BuildAsync(input, CancellationToken.None); throw new Exception("accepted recursive state"); } catch (UserInputException) { Check("source-state overlap rejected", true); }
        var portable = input with { Mode = OutputMode.PortableApps, OutputPath = Path.Combine(evidence, "portable.paf.exe") };
        await service.BuildAsync(portable, CancellationToken.None);
        Check("real portable default compile", File.Exists(portable.OutputPath) && new FileInfo(portable.OutputPath).Length > 10000);
        var custom = portable with { LauncherIconPath = Path.Combine(images, "appicon_128.png"), SidebarImagePath = bmp, OutputPath = Path.Combine(evidence, "custom.paf.exe") };
        await service.BuildAsync(custom, CancellationToken.None);
        Check("real portable custom images compile", File.Exists(custom.OutputPath) && new FileInfo(custom.OutputPath).Length > 10000);
        if (args.Length > 1)
        {
            var extracted = Path.Combine(evidence, "extracted");
            var extract = await ProcessRunner.RunAsync(args[1], ["x", "-y", "-o" + extracted, custom.OutputPath], evidence, CancellationToken.None);
            if (extract.ExitCode != 0)
                Console.Error.WriteLine($"Portable archive extraction failed with exit code {extract.ExitCode}:{Environment.NewLine}{extract.Log}");
            Check("portable static archive extraction", extract.ExitCode == 0);
            foreach (var path in Directory.GetFiles(source, "*", SearchOption.AllDirectories))
            {
                var relative = Path.GetRelativePath(source, path); var packed = Path.Combine(extracted, "App", "Payload", relative);
                Check("portable payload retained " + relative, File.Exists(packed) && File.ReadAllBytes(path).SequenceEqual(File.ReadAllBytes(packed)));
            }
            Check("portable root native launcher retained", File.Exists(Path.Combine(extracted, PortableAppsGenerator.PackageId(input) + ".exe")));
            Check("portable carries exact AppWrap MIT notice", File.ReadAllBytes(Path.Combine(root, "LICENSE")).SequenceEqual(File.ReadAllBytes(Path.Combine(extracted, "Other", "AppWrap-LICENSE.txt"))));
            Check("portable carries exact native helper notices", File.ReadAllBytes(Path.Combine(root, "native", "UpgradeGuard", "README.md")).SequenceEqual(File.ReadAllBytes(Path.Combine(extracted, "Other", "AppWrap-NATIVE-NOTICES.txt"))));
        }
        File.Copy(Path.Combine(source, "bin", "Demo.exe"), Path.Combine(source, "bin", "Bob's.exe"));
        await service.BuildAsync(portable with { MainExecutable = "bin\\Bob's.exe", OutputPath = Path.Combine(evidence, "apostrophe.paf.exe") }, CancellationToken.None);
        Check("apostrophe launch path real compile", File.Exists(Path.Combine(evidence, "apostrophe.paf.exe")));
        var flood = await ProcessRunner.RunAsync(Environment.ProcessPath!, ["--flood"], evidence, CancellationToken.None, TimeSpan.FromSeconds(5));
        Check("concurrent bounded log drains", flood.ExitCode == 0 && flood.Log.Length < 270000);
        Check("nonzero process exit retained", (await ProcessRunner.RunAsync(Environment.ProcessPath!, ["--fail"], evidence, CancellationToken.None)).ExitCode == 7);
        using (var cancel = new CancellationTokenSource(200))
        {
            bool cancelled = false; try { await ProcessRunner.RunAsync(Environment.ProcessPath!, ["--hold"], evidence, cancel.Token); } catch (OperationCanceledException) { cancelled = true; }
            Check("running process cancellation", cancelled);
        }
        var watch = Stopwatch.StartNew(); bool timeout = false;
        try { await ProcessRunner.RunAsync(Environment.ProcessPath!, ["--descendant"], evidence, CancellationToken.None, TimeSpan.FromMilliseconds(500)); } catch (TimeoutException) { timeout = true; }
        Check("descendant-pipe deadline", timeout && watch.Elapsed < TimeSpan.FromSeconds(6));
        Check("source unchanged", Directory.GetFiles(source, "*", SearchOption.AllDirectories).Length == 5 && File.ReadAllText(Path.Combine(source, "readme.txt")).StartsWith("Owned compile-only", StringComparison.Ordinal));
        Check("successful staging cleanup", Directory.GetDirectories(Path.Combine(evidence, "state", "Builds")).Length == 0);
        await BatchChecks.Run(root, evidence, input, service, args.Length > 1 ? args[1] : null, Check);
        TestHarnessChecks.Run(root, evidence, Check, Reject);
        AuditChecks.Run(evidence, Check, Reject);
        await PipelineChecks.RunAsync(evidence, Check, Reject);
        SetupDeliveryChecks.Run(root, Check);
        UpgradeRetirementChecks.Run(evidence, Check);
        await SandboxNativeCaptureChecks.RunAsync(Check);
        OwnedHiveArtifactChecks.Run(evidence, Check);
        PrivateCaptureDiagnosticsChecks.Run(evidence, Check);
        KnownRegistryAliasChecks.Run(Check);
        await TestHarnessAsyncChecks.RunAsync(evidence, Check);
        await PafPackageChecks.RunAsync(root, evidence, input, Check, Reject);
        ComplianceChecks.Run(input, Check);
        ThemeChecks.Run(root, Check);
        await LongStageChecks.Run(root, evidence, input, Check);
        await ReliabilityRemediationChecks.RunAsync(evidence, Check);
        SourcePolicyChecks.Run(evidence, Check);
        await ProjectPlanningRemediationChecks.RunAsync(evidence, Check);
        CompilerEvidenceChecks.Run(evidence, Check);
        await CompilerBoundaryChecks.RunAsync(evidence, Check);
        await RecipeScratchChecks.RunAsync(evidence, Check);
        await MultiProjectBatchChecks.RunAsync(root, evidence, Check);
        await BrandingRemediationChecks.RunAsync(root, evidence, Check);
        await UpgradeGuardAbiChecks.RunAsync(root, evidence, Check);
        File.WriteAllText(Path.Combine(evidence, "results.json"), JsonSerializer.Serialize(new { passed = Passed.Count, checks = Passed, evidence, installersExecuted = false }, new JsonSerializerOptions { WriteIndented = true }));
        Console.WriteLine($"RESULT: {Passed.Count} checks passed. Evidence: {evidence}");
    }
}
