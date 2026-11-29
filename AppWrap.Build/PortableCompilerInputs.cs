using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Projects;
using AppWrap.Generators;

namespace AppWrap.Build;

internal static class PortableCompilerInputs
{
    internal static string ReadIni(string path)
    {
        InputRules.SafePath(path);
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
        if (stream.Length > 1_000_000) throw new UserInputException("Canonical portable compiler INI exceeds 1 MB: " + Path.GetFileName(path));
        var bytes = new byte[(int)stream.Length]; stream.ReadExactly(bytes);
        if (stream.ReadByte() != -1) throw new UserInputException("A canonical portable compiler INI changed during capture.");
        using var reader = new StreamReader(new MemoryStream(bytes)); return reader.ReadToEnd();
    }
    internal static void RequireCaptured(AppWrapInput input, string package)
    {
        var metadata = Path.Combine(package, input.PackageKind == PortablePackageKind.Application ? PafLayout.AppInfoPath : "App/AppInfo/plugininstaller.ini");
        var installer = Path.Combine(package, PafLayout.InstallerIniPath);
        if (!File.Exists(metadata) || !File.Exists(installer)) throw new UserInputException("Compilation requires the actual captured canonical metadata and installer INI files.");
        PortableCompilerInputPolicy.RequireValidPackage(package, ReadIni(metadata), ReadIni(installer), input.PackageKind, PortableAppsGenerator.PackageId(input));
    }
    internal static void DeclareEvidence(string package, PortablePackageKind kind, string backend)
    {
        var paths = new[] { kind == PortablePackageKind.Application ? PafLayout.AppInfoPath : "App/AppInfo/plugininstaller.ini", PafLayout.InstallerIniPath,
            PafLayout.InstallerCustomPath, RuntimeSourcePolicy.PluginInstallerPath, PafLayout.LauncherCustomPath,
            "Other/Source/AppWrap.UpgradeGuard.exe", "App/AppInfo/appicon.ico" }
            .Select(p => (Path.Combine(package, p), "EffectivePortableConfigurationOrResource"))
            .Concat(new[] { "App/installer/PortableApps.comInstaller.nsi", "App/installer/PortableApps.comInstaller.ico", "App/installer/PortableApps.comInstaller.bmp" }
                .Select(p => (Path.Combine(backend, p), "CapturedPrivateInstallerSourceOrBranding")))
            .Where(p => File.Exists(p.Item1));
        CompilerInvocationEvidence.DeclareFiles(paths);
    }
}
