using System.IO;
using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.PortableProfiles;

internal static partial class PalChecks
{
    /// <summary>
    /// Build-boundary checks: a missing PAL backend is a build failure (never a silent
    /// shim fallback), and a Pal profile on a standard input is rejected by BuildService.
    /// No compiler is executed here.
    /// </summary>
    internal static async Task RunAsync(string root, string evidence, AppWrapInput input, Action<string, bool> check, Action<string, Action> reject)
    {
        Run(input, check, reject);

        var profile = Pal("[Launch]\nProgramExecutable=Payload\\bin\\Demo.exe\n");
        var emptyBase = Path.Combine(evidence, "pal-empty-base"); Directory.CreateDirectory(emptyBase);
        var package = Path.Combine(evidence, "pal-package"); var metadata = Path.Combine(package, "App", "AppInfo"); Directory.CreateDirectory(metadata);
        File.WriteAllText(Path.Combine(metadata, "appinfo.ini"), AppWrap.Generators.PortableAppsGenerator.Generate(input with { Profile = profile }));
        File.WriteAllText(Path.Combine(metadata, "installer.ini"), AppWrap.Generators.UpgradeGuardGenerator.InstallerSettings);
        var launcherIni = Path.Combine(package, AppWrap.Core.Projects.PafLayout.LauncherIniPath(AppWrap.Generators.PortableLauncherGenerator.AppId(input with { Profile = profile })));
        Directory.CreateDirectory(Path.GetDirectoryName(launcherIni)!);
        File.WriteAllText(launcherIni, AppWrap.Generators.PortableLauncherGenerator.Generate(input with { Profile = profile }, profile));
        var missingFailed = false;
        try
        {
            await PalCompiler.CompileAsync(input, profile, package, evidence, emptyBase, CancellationToken.None);
        }
        catch (BuildFailureException) { missingFailed = true; }
        catch (UserInputException error) when (error.Message == "PAL compilation requires the verified private BOM-aware INI reader snapshot.") { missingFailed = true; }
        check("empty unverified PAL backend is refused without fallback", missingFailed);

        var standardRejected = false;
        try
        {
            await new BuildService(root, Path.Combine(evidence, "pal-state")).BuildAsync(input with { Profile = profile }, CancellationToken.None);
        }
        catch (UserInputException) { standardRejected = true; }
        check("pal profile with standard mode rejected", standardRejected);
    }
}
