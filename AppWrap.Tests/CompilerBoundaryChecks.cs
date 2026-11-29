using System.Text.Json;
using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.PortableProfiles;
using AppWrap.Core.Projects;
using AppWrap.Generators;

internal static class CompilerBoundaryChecks
{
    public static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "compiler-boundaries-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        foreach (var language in new[] { "text", "NSH" })
        foreach (var relative in new[] { PafLayout.LauncherCustomPath.ToUpperInvariant(), PafLayout.InstallerCustomPath, RuntimeSourcePolicy.PluginInstallerPath.ToUpperInvariant() })
        {
            var session = ProjectSession.Open(root); session.AddDocument("custom", relative, language, "DetailPrint reviewed");
            var input = new AppWrapInput(root, "Fixture", "1", "app.exe", false, false, Path.Combine(root, "out.exe"), OutputMode.PortableApps,
                Profile: PortableProfile.PackagingOnly() with { ExecutionKind = PortableExecutionKind.Pal });
            foreach (var json in new[] { "{\"allowRuntimeCustomSource\":false}", "{\"allowRuntimeDownloads\":false}" })
                check("Runtime policy follows canonical consumer path regardless of language " + language, OrganizationBuildPolicy.Parse(json).Validate(session.CreateSnapshot(), [input], 0).Any(d => d.Severity == BuildDiagnosticSeverity.Error));
        }
        var source = Path.Combine(root, "package"); var metadataDirectory = Path.Combine(source, "App", "AppInfo"); Directory.CreateDirectory(metadataDirectory);
        Directory.CreateDirectory(Path.Combine(source, "App", "bin")); File.WriteAllText(Path.Combine(source, "App", "bin", "app.exe"), "inert source");
        var ordinary = new AppWrapInput(source, "Fixture", "1", "App/bin/app.exe", false, false, Path.Combine(root, "out.exe"), OutputMode.PortableApps,
            SourceKind: ProjectSourceKind.ExistingPafProject, AuthoredDocuments: []);
        var validMetadata = PortableAppsGenerator.Generate(ordinary);
        var badMetadata = validMetadata + "\n[Extra]\nCompilerValue=$unsafe\n";
        File.WriteAllText(Path.Combine(metadataDirectory, "appinfo.ini"), badMetadata);
        File.WriteAllText(Path.Combine(metadataDirectory, "installer.ini"), UpgradeGuardGenerator.InstallerSettings);
        var plan = await new BuildPlanningService(Path.Combine(root, "missing-tools"), Path.Combine(root, "state")).CreatePlanAsync(BuildPlanningService.SnapshotFromInputs(ordinary));
        check("Existing PAF no-profile/no-docs public input gets actual metadata literal validation", !plan.CanBuild && plan.Diagnostics.Any(d => d.Code == "PortableCompilerLiteral") && !Directory.Exists(Path.Combine(root, "state")));
        foreach (var bad in new[] { "$unsafe", "a`b", "a\"b", "a\tb" })
            check("Shared portable literal policy rejects compiler syntax", PortableCompilerInputPolicy.Validate(validMetadata + "\n[Extra]\nValue=" + bad, "", PortablePackageKind.Application).Any(d => d.Severity == BuildDiagnosticSeverity.Error));
        check("Shared portable semantic policy rejects installer traversal", PortableCompilerInputPolicy.Validate(validMetadata, "[DirectoriesToRemove]\nRemoveDirectory1=..\\outside\n", PortablePackageKind.Application).Any(d => d.Severity == BuildDiagnosticSeverity.Error));
        check("Low-level recipe callback compiler is not a public policy bypass", typeof(BrandingRecipe).GetMethod("CompileAsync") == null && typeof(RecipeBuildService).GetMethod("ExecuteAsync") != null);
        foreach (var kind in new[] { PortablePackageKind.Application, PortablePackageKind.CommonFilesPlugin })
        {
            var path = Path.Combine(metadataDirectory, kind == PortablePackageKind.Application ? "appinfo.ini" : "plugininstaller.ini");
            File.WriteAllText(path, badMetadata + (kind == PortablePackageKind.Application ? "" : "\n[Details]\nPluginName=Fixture component\nPluginType=CommonFiles\n"));
            var recipe = new OfflineBrandingRecipe(1, BrandingRecipe.BackendVersion, BrandingRecipe.ArchiveSha256, "inert fixture", "fixture",
                new("Fixture", "1", "App/bin/app.exe", ProjectSourceKind.ExistingPafProject, "FixturePortable", PackageKind: kind), [], [], "unused.ico", "unused.bmp");
            var recipePath = Path.Combine(source, BrandingRecipe.RecipeRelativePath); Directory.CreateDirectory(Path.GetDirectoryName(recipePath)!); File.WriteAllText(recipePath, JsonSerializer.Serialize(recipe));
            var refused = false; try { await RecipePackageValidation.ValidateAsync(source, []); } catch (UserInputException error) { refused = error.Message.StartsWith("Portable compiler inputs are invalid:", StringComparison.Ordinal); }
            check("Recipe captured canonical INI is validated before any compiler " + kind, refused);
        }
        var maliciousProfile = PortableProfile.PackagingOnly() with { ExecutionKind = PortableExecutionKind.Pal, Launcher = IniDocument.Parse("[Launch]\nProgramExecutable=bin\\app.exe\n"), Metadata = IniDocument.Parse(badMetadata) };
        var palRefused = false; try { await PalCompiler.CompileAsync(ordinary, maliciousProfile, source, root, root, default); } catch (UserInputException) { palRefused = true; }
        check("Public PAL compiler rejects unvalidated metadata before compiler selection", palRefused);
        var effectiveScript = Path.Combine(root, "effective.iss"); File.WriteAllText(effectiveScript, "[Setup]\nAppName=Exact merged script");
        using (CompilerInvocationEvidence.Begin((root, "{scratch}")))
        {
            CompilerInvocationEvidence.DeclareFiles([(effectiveScript, "EffectiveStandardSetup")]);
            CompilerInvocationEvidence.Record(typeof(BuildService).Assembly.Location, [effectiveScript]);
            var identity = CompilerInvocationEvidence.Records.Single().Inputs.Single();
            check("Successful compiler evidence binds exact effective source hash/bytes without raw text", identity.Path.StartsWith("{scratch}", StringComparison.Ordinal) && identity.Sha256 == OutputIdentity.HashFile(effectiveScript) && identity.Bytes == new FileInfo(effectiveScript).Length);
            var oversized = Path.Combine(root, "oversized-resource.bmp"); using (var file = File.Create(oversized)) file.SetLength(64L * 1024 * 1024 + 1);
            var bounded = false; try { CompilerInvocationEvidence.DeclareFiles([(oversized, "CapturedResource")]); } catch (UserInputException) { bounded = true; }
            check("Compiler input receipt rejects oversized declarations before hashing", bounded);
        }
    }
}
