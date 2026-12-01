using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Projects;
using AppWrap.Generators;

namespace AppWrap.Build;

internal static class CompilerPathBudget
{
    internal const int MaximumPathCharacters = 259;
    private static readonly string Nonce = new('0', 32);
    internal static BuildDiagnostic? Validate(AppWrapInput input, string scratchRoot, int targetIndex, string? effectiveMetadata = null)
    {
        if (input.Mode == OutputMode.Standard) return null;
        var stage = Path.Combine(Path.GetFullPath(scratchRoot), "appwrap-build-" + Nonce);
        var target = Path.Combine(stage, "target-" + targetIndex);
        var package = Path.Combine(target, "portable");
        var paths = new List<string>();
        if (input.Mode == OutputMode.PortableApps)
        {
            paths.Add(Path.Combine(package, "Other", "Source", input.PackageKind == PortablePackageKind.Application ? "PortableApps.comInstallerConfig.nsh" : "PortableApps.comInstallerPluginConfig.nsh"));
            paths.Add(Path.Combine(target, "builder", "AppWrapPackagingBuilder.exe"));
            paths.Add(InstallerArtifactPath(input, target, effectiveMetadata));
        }
        var writesLauncher = input.LaunchKind != ProjectLaunchKind.DataOnly && (input.Profile?.ExecutionKind == Core.PortableProfiles.PortableExecutionKind.Pal || input.LaunchKind == ProjectLaunchKind.Application && input.SourceKind == ProjectSourceKind.RawApplicationFolder);
        if (writesLauncher) paths.Add(Path.Combine(package, PortableAppsGenerator.LauncherFileName(input)));
        if (writesLauncher && input.Profile?.ExecutionKind != Core.PortableProfiles.PortableExecutionKind.Pal)
        {
            paths.Add(Path.Combine(target, "launcher.nsi"));
            paths.Add(Path.Combine(target, "builder", "App", "nsis", "makensis.exe"));
        }
        if (writesLauncher && input.Profile?.ExecutionKind == Core.PortableProfiles.PortableExecutionKind.Pal)
        {
            paths.Add(Path.Combine(stage, "tools", "third_party", "pal", "Other", "Source", "PortableApps.comLauncher.nsi"));
            paths.Add(Path.Combine(package, PafLayout.LauncherIniPath(PortableAppsGenerator.PackageId(input))));
        }
        var over = paths.FirstOrDefault(p => p.Length > MaximumPathCharacters);
        return over == null ? null : Diagnostic(over, over.Length);
    }
    internal static void RequireRecipe(string ownedStage, RecipeGuardInput input, string sourcePackage)
    {
        var stage = Path.Combine(Path.GetFullPath(ownedStage), "recipe-" + Nonce);
        var package = Path.Combine(stage, "package");
        var metadata = PortableCompilerInputs.ReadIni(Path.Combine(sourcePackage, input.PackageKind == PortablePackageKind.Application ? PafLayout.AppInfoPath : "App/AppInfo/plugininstaller.ini"));
        var installer = PortableCompilerInputs.ReadIni(Path.Combine(sourcePackage, PafLayout.InstallerIniPath));
        var profile = Core.PortableProfiles.PortableProfileCodec.FromIniTexts("", installer, metadata, null, Core.PortableProfiles.PortableExecutionKind.PackagingOnly);
        var recipeInput = new AppWrapInput(sourcePackage, input.AppName, input.AppVersion, input.MainExecutable, false, false, "recipe.paf.exe", OutputMode.PortableApps,
            Profile: profile, SourceKind: input.SourceKind, LaunchKind: input.LaunchKind, PackageKind: input.PackageKind);
        RequireActual([Path.Combine(package, "Other", "Source", input.PackageKind == PortablePackageKind.Application ? "PortableApps.comInstallerConfig.nsh" : "PortableApps.comInstallerPluginConfig.nsh"), Path.Combine(stage, "builder", "App", "nsis", "makensis.exe"), InstallerArtifactPath(recipeInput, stage, metadata)]);
    }
    internal static void RequireActual(IEnumerable<string> paths)
    {
        var longest = paths.FirstOrDefault(p => Path.GetFullPath(p).Length > MaximumPathCharacters);
        if (longest != null) throw new UserInputException(Diagnostic(longest, Path.GetFullPath(longest).Length).Message);
    }
    internal static string InstallerArtifactPath(AppWrapInput input, string target, string? effectiveMetadata = null)
    {
        var metadata = Core.PortableProfiles.IniDocument.Parse(effectiveMetadata ?? PortableAppsGenerator.Generate(input));
        var name = (input.PackageKind == PortablePackageKind.Application ? metadata.GetValue("Details", "AppID") ?? PortableAppsGenerator.PackageId(input) : metadata.GetValue("Details", "PluginName") ?? input.AppName)
            + "_" + (metadata.GetValue("Version", "DisplayVersion") ?? input.AppVersion);
        var language = metadata.GetValue("Details", "Language");
        if (string.IsNullOrEmpty(language)) language = "English";
        if (!language.Equals("Multilingual", StringComparison.OrdinalIgnoreCase)) name += "_" + language;
        foreach (var (from, to) in new[] { (" ", "_"), ("(", ""), (")", ""), ("[", ""), ("]", ""), ("~", "-"), ("&", "-"), ("#", "-"), ("\"", "-"), ("*", "-"), ("/", "_"), ("\\", "_"), (":", "."), ("<", "-"), (">", "-"), ("?", ""), ("|", "-"), ("=", "-"), (",", "."), (";", "."), ("+", "Plus") }) name = name.Replace(from, to, StringComparison.Ordinal);
        if (!string.IsNullOrEmpty(input.Profile?.Installer.GetValue("DownloadFiles", "DownloadURL"))) name += "_online";
        return Path.Combine(target, name + ".paf.exe");
    }
    private static BuildDiagnostic Diagnostic(string path, int length) => new("CompilerPathLimit", BuildDiagnosticSeverity.Error,
        $"The pinned NSIS compiler's planned private path is {length} characters; its supported limit is {MaximumPathCharacters}. Choose an explicit shorter local scratch folder (CLI --scratch or Advanced scratch storage), then create a new plan. The public application identity is preserved.", path,
        Hint: "For example, choose a short existing local folder such as C:\\AppWrapScratch. No scratch folder or output has been created by this preflight.");
}
