using AppWrap.Core;
using AppWrap.Core.PortableProfiles;
using AppWrap.Generators;
using AppWrap.Imaging;
using System.Text;
namespace AppWrap.Build;
internal static class PortableBuild
{
    /// <summary>
    /// The guard helper's location inside a PAF package folder, written package-relative
    /// (the upstream installer template resolves its own source files the same way from
    /// App\installer, the same depth below the package root as Other\Source). The compiled
    /// .paf.exe flow instead embeds the helper from a build-machine staging path, because
    /// AppWrap's packaging builder compiles the folder immediately on that machine.
    /// </summary>
    internal const string PafGuardHelperPath = "..\\..\\Other\\Source\\AppWrap.UpgradeGuard.exe";

    public static async Task<string> BuildAsync(AppWrapInput input, string payload, string stage, string baseDirectory, CancellationToken token)
    {
        var package = await StagePackageAsync(input, payload, stage, baseDirectory, token, pafPackage: false, compileLauncher: true).ConfigureAwait(false);
        var backend = Path.Combine(stage, "builder");
        BrandingRecipe.ApplyToPrivateBackend(input, backend);
        PortableCompilerInputs.RequireCaptured(input, package);
        CompilerPathBudget.RequireActual([CompilerPathBudget.InstallerArtifactPath(input, stage, PortableCompilerInputs.ReadIni(Path.Combine(package, input.PackageKind == AppWrap.Core.Projects.PortablePackageKind.Application ? AppWrap.Core.Projects.PafLayout.AppInfoPath : "App/AppInfo/plugininstaller.ini")))]);
        PortableCompilerInputs.DeclareEvidence(package, input.PackageKind, backend);
        var result = await ProcessRunner.RunAsync(Path.Combine(backend, "AppWrapPackagingBuilder.exe"), [package], backend, token, environment: BuildProcessEnvironment.ForNsis(Path.Combine(backend, "App", "nsis"), stage)).ConfigureAwait(false);
        var logPath = Path.Combine(backend, "Data", "PortableApps.comInstallerLog.txt");
        var log = await BackendLog.ReadAsync(logPath, token).ConfigureAwait(false);
        var artifacts = Directory.GetFiles(stage, "*.paf.exe", SearchOption.TopDirectoryOnly);
        if (result.ExitCode != 0 || artifacts.Length != 1) throw new BuildFailureException("AppWrap couldn’t build the portable package. Check the app folder and try again.", $"Builder exit code: {result.ExitCode}\n{result.Log}\n{log}");
        return artifacts[0];
    }

    /// <summary>
    /// Builds a PAF Package: the same staged portable tree as the compiled portable
    /// package, left as a folder for the official PortableApps.com Installer to
    /// consume unchanged. No AppWrap packaging-compiler step runs; the folder is the
    /// output. See docs/PAF-COMPLIANCE.md for the exact relationship.
    /// </summary>
    public static Task<string> BuildPafPackageAsync(AppWrapInput input, string payload, string stage, string baseDirectory, CancellationToken token) =>
        StagePackageAsync(input, payload, stage, baseDirectory, token, pafPackage: true, compileLauncher: true);

    /// <summary>
    /// Assembles the canonical portable package tree under <c>stage/portable</c>:
    /// payload, generated appinfo.ini and installer.ini, launcher configuration and
    /// (when <paramref name="compileLauncher"/>) the compiled root launcher. The two
    /// outputs differ only in what a folder consumer needs: a PAF package also carries
    /// an empty Data placeholder and a self-contained upgrade-guard helper beside its
    /// hook (the compiled flow embeds the helper from the staging path instead).
    /// Launcher compilation uses the pinned Windows backends; checks pass
    /// <paramref name="compileLauncher"/>: false to verify the tree itself anywhere.
    /// </summary>
    internal static async Task<string> StagePackageAsync(AppWrapInput input, string payload, string stage, string baseDirectory, CancellationToken token, bool pafPackage, bool compileLauncher)
    {
        var sourceHooks = Path.Combine(payload, "Other", "Source");
        // Custom sources are validated by the shared build plan and read only from captured payload.
        var package = Path.Combine(stage, "portable");
        if (compileLauncher)
        {
            var compilerPaths = new List<string>();
            if (input.LaunchKind != AppWrap.Core.Projects.ProjectLaunchKind.DataOnly && (input.Profile?.ExecutionKind == PortableExecutionKind.Pal || input.LaunchKind == AppWrap.Core.Projects.ProjectLaunchKind.Application && input.SourceKind == AppWrap.Core.Projects.ProjectSourceKind.RawApplicationFolder))
                compilerPaths.Add(Path.Combine(package, PortableAppsGenerator.LauncherFileName(input)));
            if (!pafPackage)
            {
                compilerPaths.Add(Path.Combine(package, "Other", "Source", input.PackageKind == AppWrap.Core.Projects.PortablePackageKind.Application ? "PortableApps.comInstallerConfig.nsh" : "PortableApps.comInstallerPluginConfig.nsh"));
                compilerPaths.Add(CompilerPathBudget.InstallerArtifactPath(input, stage));
            }
            CompilerPathBudget.RequireActual(compilerPaths);
        }
        Directory.CreateDirectory(Path.Combine(package, "App"));
        if (pafPackage) Directory.CreateDirectory(Path.Combine(package, "Data"));
        var metadataFile = input.PackageKind == AppWrap.Core.Projects.PortablePackageKind.Application ? "appinfo.ini" : "plugininstaller.ini";
        var previousInfo = Path.Combine(payload, "App", "AppInfo", metadataFile);
        if (File.Exists(previousInfo) && new FileInfo(previousInfo).Length > 65536) throw new UserInputException("The app's existing package details are too large.");
        var existing = File.Exists(previousInfo) ? await File.ReadAllTextAsync(previousInfo, token).ConfigureAwait(false) : null;
        if (input.SourceKind == AppWrap.Core.Projects.ProjectSourceKind.ExistingPafProject)
        {
            Directory.Delete(package, recursive: true); Directory.Move(payload, package);
            Directory.CreateDirectory(Path.Combine(package, "App"));
            if (pafPackage) Directory.CreateDirectory(Path.Combine(package, "Data"));
        }
        else Directory.Move(payload, Path.Combine(package, "App", "Payload"));
        input = input with { SourceFolder = input.SourceKind == AppWrap.Core.Projects.ProjectSourceKind.ExistingPafProject ? package : Path.Combine(package, "App", "Payload") };
        var metadataDir = Path.Combine(package, "App", "AppInfo"); Directory.CreateDirectory(metadataDir);
        var launcherCustom = input.AuthoredDocuments?.FirstOrDefault(d => d.RelativePath.Equals(AppWrap.Core.Projects.PafLayout.LauncherCustomPath, StringComparison.OrdinalIgnoreCase));
        if (launcherCustom != null && input.Profile?.ExecutionKind == PortableExecutionKind.Pal && input.LaunchKind != AppWrap.Core.Projects.ProjectLaunchKind.DataOnly)
        {
            var path = Path.Combine(package, "App", "AppInfo", "Launcher", "Custom.nsh"); Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            var expanded = RuntimeSourcePolicy.ResolveWithOrigins(launcherCustom, input.RuntimeApprovals ?? [], input.AuthoredDocuments ?? []);
            await File.WriteAllTextAsync(path, expanded.Text, new UTF8Encoding(false), token).ConfigureAwait(false);
            if (compileLauncher) CompilerFailureEvidence.Register(stage, path, path, expanded.Origins, input.AuthoredDocuments);
        }
        var infoPath = Path.Combine(metadataDir, metadataFile);
        var appInfoText = PortableAppsGenerator.Generate(input, existing);
        await File.WriteAllTextAsync(infoPath, appInfoText, new UTF8Encoding(true), token).ConfigureAwait(false);
        // Never execute source-provided download actions, installer settings, or custom hooks.
        if (compileLauncher) BrandingAssets.CopyPortableAssets(input, metadataDir, token);
        else ImageAssets.WriteIcons(input.LauncherIconPath, metadataDir); // Explicit inert staging fixture route, never a product build.
        if (!File.Exists(Path.Combine(package, "help.html")))
            await File.WriteAllTextAsync(Path.Combine(package, "help.html"), "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>Application help</title><h1>Application help</h1><p>Open the application's selected launch file. This package does not change where the application stores its settings.</p></html>", token).ConfigureAwait(false);
        Directory.CreateDirectory(Path.Combine(package, "Other", "Source"));
        foreach (var notice in new[] { (Resource: "AppWrap.LICENSE", Name: "AppWrap-LICENSE.txt"), (Resource: "AppWrap.NativeNotices", Name: "AppWrap-NATIVE-NOTICES.txt") })
        {
            using var resource = typeof(PortableBuild).Assembly.GetManifestResourceStream(notice.Resource) ?? throw new BuildFailureException("A packaging component is missing.", "Missing embedded notice: " + notice.Resource);
            using var noticeFile = new FileStream(Path.Combine(package, "Other", notice.Name), FileMode.Create, FileAccess.Write);
            await resource.CopyToAsync(noticeFile, token).ConfigureAwait(false);
        }
        var guardPath = Path.Combine(stage, "AppWrap.UpgradeGuard.exe");
        using (var resource = typeof(PortableBuild).Assembly.GetManifestResourceStream("AppWrap.UpgradeGuard.exe") ?? throw new BuildFailureException("A packaging component is missing.", "Missing embedded upgrade guard."))
        using (var guardFile = File.Create(guardPath))
            await resource.CopyToAsync(guardFile, token).ConfigureAwait(false);
        // A folder consumed later by the official installer cannot reference the
        // staging path: the helper ships beside the hook and the hook addresses it
        // package-relatively. The compiled flow keeps the staging path, which its
        // packaging builder resolves during the same build.
        File.Copy(guardPath, Path.Combine(package, "Other", "Source", "AppWrap.UpgradeGuard.exe"), overwrite: true);
        string guardHelperPath = PafGuardHelperPath;
        // These settings are coupled to the trusted embedded guard. No caller-supplied hook is accepted.
        var authoredHookDocument = input.AuthoredDocuments?.Where(d => d.RelativePath.Equals(AppWrap.Core.Projects.PafLayout.InstallerCustomPath, StringComparison.OrdinalIgnoreCase) || d.RelativePath.Equals(RuntimeSourcePolicy.PluginInstallerPath, StringComparison.OrdinalIgnoreCase))
            .FirstOrDefault(d => !string.IsNullOrWhiteSpace(OwnedGuardSource.UserSource(input, d).Source.Text));
        var expandedHook = authoredHookDocument == null ? new AppWrap.Core.BuildPlanning.CapturedSourceText("", []) : OwnedGuardSource.ResolveWithOrigins(input, authoredHookDocument);
        var prefix = UpgradeGuardGenerator.Generate(input, guardHelperPath) + "\n";
        var hookOrigins = expandedHook.Origins.Select(o => o with { EffectiveLine = o.EffectiveLine + AppWrap.Core.BuildPlanning.CapturedSourceClosure.NormalizeLines(prefix).Count(c => c == '\n') }).ToArray();
        foreach (var file in new[] { "PortableApps.comInstallerCustom.nsh", "PortableApps.comInstallerPluginCustom.nsh" })
        {
            var hookPath = Path.Combine(package, "Other", "Source", file);
            await File.WriteAllTextAsync(hookPath, prefix + expandedHook.Text, new UTF8Encoding(true), token).ConfigureAwait(false);
            if (compileLauncher) CompilerFailureEvidence.Register(stage, hookPath, hookPath, hookOrigins, input.AuthoredDocuments);
        }
        // A Pal profile replaces the basic launch shim with a real compiled PAL launcher.
        // PackagingOnly (or no profile) keeps the existing shim path unchanged below.
        PortableProfile? palProfile = input.LaunchKind != AppWrap.Core.Projects.ProjectLaunchKind.DataOnly && input.Profile is { ExecutionKind: PortableExecutionKind.Pal } profile ? profile : null;
        var installerText = UpgradeGuardGenerator.InstallerSettings;
        if (input.Profile is not null)
        {
            // P4: the profile's installer document is validated before anything is
            // written from it, and merged over the guard settings with the guard
            // always winning. A profile with no installer entries keeps the exact
            // guard-only text.
            var installerErrors = InstallerValidator.ValidateInstaller(input.Profile, PortableAppsGenerator.PackageId(input))
                .Where(d => d.Severity == ProfileSeverity.Error).ToList();
            if (installerErrors.Count != 0)
                throw new UserInputException("The portable profile's installer settings are not ready to build: " +
                    string.Join(" ", installerErrors.Take(5).Select(d => d.Message)) +
                    (installerErrors.Count > 5 ? $" (+{installerErrors.Count - 5} more problems)" : ""));
            if (input.Profile.Installer.AllEntries.Any())
                installerText = InstallerDocumentMerger.Merge(UpgradeGuardGenerator.InstallerSettings, input.Profile.Installer);
            // The profile's metadata document is validated above (AppID conflicts,
            // PackageVersion shape) but deliberately does NOT replace the generated
            // appinfo.ini here: PortableAppsGenerator output stays canonical in P4,
            // and reconciling profile metadata into it is a P5 workspace concern.
        }
        await File.WriteAllTextAsync(Path.Combine(metadataDir, "installer.ini"), installerText, new UTF8Encoding(true), token).ConfigureAwait(false);
        PortableCompilerInputs.RequireCaptured(input, package);
        string? launcherFileName = null;
        string? launcherText = null;
        if (palProfile is not null)
        {
            var errors = PortableProfileValidator.Validate(palProfile).Where(d => d.Severity == ProfileSeverity.Error).ToList();
            if (errors.Count != 0)
                throw new UserInputException("The portable profile is not ready to build: " +
                    string.Join(" ", errors.Take(5).Select(d => d.Message)) +
                    (errors.Count > 5 ? $" (+{errors.Count - 5} more problems)" : ""));
            var launcherDir = Path.Combine(metadataDir, "Launcher"); Directory.CreateDirectory(launcherDir);
            launcherFileName = PortableAppsGenerator.PackageId(input) + ".ini";
            launcherText = PortableLauncherGenerator.Generate(input, palProfile);
            await File.WriteAllTextAsync(Path.Combine(launcherDir, launcherFileName), launcherText, new UTF8Encoding(true), token).ConfigureAwait(false);
        }
        if (!compileLauncher) return package;
        var backend = Path.Combine(stage, "builder");
        var installedBackend = Path.Combine(baseDirectory, "third_party", "portableapps");
        if (!File.Exists(Path.Combine(installedBackend, "AppWrapPackagingBuilder.exe"))) throw new BuildFailureException("A packaging component is missing. Download a complete copy of AppWrap and try again.", "Missing portable packaging backend.");
        Copy( installedBackend, backend, token);
        PinnedInstallerTemplate.Apply(backend);
        CompilerFailureEvidence.Register(stage, Path.Combine(package, "Other", "Source", input.PackageKind == AppWrap.Core.Projects.PortablePackageKind.Application ? "PortableApps.comInstaller.nsi" : "PortableApps.comInstallerPlugin.nsi"), Path.Combine(backend, "App", "installer", "PortableApps.comInstaller.nsi"));
        if (palProfile is not null)
        {
            // The PAL compile needs only the staged package folder and produces the root
            // launcher inside it; it runs before the packaging builder, never instead of it.
            // Failure is fatal — a profile package never falls back to the basic shim.
            var palBackend = PalCompiler.BackendRoot(baseDirectory);
            await PalCompiler.CompileAsync(input, palProfile, package, stage, baseDirectory, token).ConfigureAwait(false);
            var compiledLauncher = Path.Combine(package, PortableAppsGenerator.PackageId(input) + ".exe");
            var selectedLauncher = Path.Combine(package, PortableAppsGenerator.LauncherFileName(input));
            if (!compiledLauncher.Equals(selectedLauncher, StringComparison.OrdinalIgnoreCase)) File.Move(compiledLauncher, selectedLauncher, overwrite: true);
            // P6: the compiled launcher is GPL-covered PAL code, so its corresponding
            // source/license bundle is written into the package before the packaging
            // builder runs. A backend too incomplete to bundle fails the build here,
            // after the compile, rather than shipping a launcher without its source.
            var bundle = await PalSourceBundle.WriteAsync(palBackend, package, palProfile,
                new PalSourceBundle.GeneratedFiles(launcherFileName!, launcherText!, installerText, appInfoText),
                PalCompiler.BuildArguments(input, palProfile, package, stage, palBackend), token).ConfigureAwait(false);
            await File.WriteAllTextAsync(Path.Combine(package, "Other", "AppWrap-PAL-NOTICES.txt"),
                PalSourceBundle.NoticesText(palProfile, bundle.GplTextBundled), new UTF8Encoding(true), token).ConfigureAwait(false);
        }
        else if (input.LaunchKind == AppWrap.Core.Projects.ProjectLaunchKind.Application && input.SourceKind == AppWrap.Core.Projects.ProjectSourceKind.RawApplicationFolder)
        {
            var shimSource = Path.Combine(stage, "launcher.nsi");
            await File.WriteAllTextAsync(shimSource, LaunchShimGenerator.Generate(input, Path.Combine(package, PortableAppsGenerator.LauncherFileName(input)), Path.Combine(metadataDir, "appicon.ico")), new UTF8Encoding(true), token).ConfigureAwait(false);
            CompilerFailureEvidence.Register(stage, shimSource, shimSource);
            CompilerInvocationEvidence.DeclareFiles([(shimSource, "EffectiveRawLauncherSetup")]);
            var shim = await ProcessRunner.RunAsync(Path.Combine(backend, "App", "nsis", "makensis.exe"), ["/NOCONFIG", "/V2", shimSource], stage, token, environment: BuildProcessEnvironment.ForNsis(Path.Combine(backend, "App", "nsis"), stage)).ConfigureAwait(false);
            if (shim.ExitCode != 0) throw new BuildFailureException("AppWrap couldn’t prepare the app's portable launch file. Check the app folder and try again.", $"Launcher compiler exit code: {shim.ExitCode}\n{shim.Log}");
        }
        await BrandingRecipe.ExportAsync(package, input, baseDirectory, token, writeRecipe: pafPackage).ConfigureAwait(false);
        return package;
    }

    private static void Copy(string source, string destination, CancellationToken token)
    {
        InputRules.SafePath(source); Directory.CreateDirectory(destination);
        foreach (var path in Directory.EnumerateFileSystemEntries(source))
        {
            token.ThrowIfCancellationRequested(); InputRules.SafePath(path);
            if (Directory.Exists(path)) Copy(path, Path.Combine(destination, Path.GetFileName(path)), token);
            else File.Copy(path, Path.Combine(destination, Path.GetFileName(path)), overwrite: false);
        }
    }
}
