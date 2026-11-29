using System.Text;
using AppWrap.Core;

namespace AppWrap.Build;

/// <summary>A reproducible patch applied exclusively to a private pinned builder clone.</summary>
public static class PinnedInstallerTemplate
{
    public const string OriginalSha256 = "99899863B0AAD9F6856650A96CF102B8D0BD9197E5D15882BCF7E1EC8B103EAF";
    public const string PatchVersion = "appwrap-premutation-v3";
    public static void Apply(string privateBackend)
    {
        var path = Path.Combine(privateBackend, "App", "installer", "PortableApps.comInstaller.nsi"); InputRules.SafePath(path);
        if (!File.Exists(path) || OutputIdentity.HashFile(path) != OriginalSha256) throw new UserInputException("The portable installer template is not the pinned 3.9.24 source. Restore the offline backend before building.");
        var source = File.ReadAllText(path);
        const string anchor = "\tSectionIn RO\r\n\tSetOutPath $INSTDIR";
        if (source.Split(anchor, StringSplitOptions.None).Length != 2) throw new UserInputException("The installer mutation boundary differs from the reviewed pinned template.");
        var patched = source.Replace(anchor, "\t; AppWrap gate precedes destination creation, downloads, legacy migration, custom code and file mutation.\r\n\t!ifmacrodef AppWrapPreMutation\r\n\t\t!insertmacro AppWrapPreMutation\r\n\t!else\r\n\t\t!error \"AppWrap requires its owned pre-mutation guard\"\r\n\t!endif\r\n" + anchor, StringComparison.Ordinal);
        patched = "!define APPWRAP_PREMUTATION_PATCH\r\n!define APPWRAP_PACKAGE_ROOT \"${__FILEDIR__}\\..\\..\"\r\n!cd \"${NSISDIR}\\Include\"\r\n" + patched;
        // All compiler-local lookups occur under the private trusted NSIS include root.
        // The package's Other/Source may carry arbitrary original sources without shadowing backend helpers.
        patched = patched.Replace("\"..\\..\\", "\"${APPWRAP_PACKAGE_ROOT}\\", StringComparison.Ordinal);
        foreach (var resource in new[] { "PortableApps.comInstaller.ico", "PortableApps.comInstallerHeader.bmp", "PortableApps.comInstallerHeaderRTL.bmp", "PortableApps.comInstaller.bmp" })
            patched = patched.Replace("\"" + resource + "\"", "\"${APPWRAP_PACKAGE_ROOT}\\Other\\Source\\" + resource + "\"", StringComparison.Ordinal);
        foreach (var include in new[] { "PortableApps.comInstallerConfig.nsh", "PortableApps.comInstallerPluginConfig.nsh", "PortableApps.comInstallerCustom.nsh", "PortableApps.comInstallerPluginCustom.nsh" })
            patched = patched.Replace("!include " + include, "!include \"${APPWRAP_PACKAGE_ROOT}\\Other\\Source\\" + include + "\"", StringComparison.Ordinal);
        foreach (var include in new[] { "MUI2.nsh", "FileFunc.nsh", "LogicLib.nsh", "Registry.nsh", "TextFunc.nsh", "WinVer.nsh", "WordFunc.nsh" })
            patched = patched.Replace("!include " + include, "!include \"${NSISDIR}\\Include\\" + include + "\"", StringComparison.Ordinal);
        foreach (var include in new[] { "PortableApps.comInstallerMoveFiles.nsh", "PortableApps.comInstallerDriveFreeSpaceCustom.nsh", "PortableApps.comInstallerDumpLogToFile.nsh", "PortableApps.comInstallerProcFunc.nsh", "PortableApps.comInstallerTBProgress.nsh" })
            patched = patched.Replace("!include " + include, "!include \"${NSISDIR}\\..\\installer\\" + include + "\"", StringComparison.Ordinal);
        patched = patched.Replace("!include PortableApps.comInstallerLanguages\\${INSTALLERLANGUAGE}.nsh", "!include \"${NSISDIR}\\..\\installer\\PortableApps.comInstallerLanguages\\${INSTALLERLANGUAGE}.nsh\"", StringComparison.Ordinal)
            .Replace("!include PortableApps.comInstallerLanguages\\${_LANG_NAME}.nsh", "!include \"${NSISDIR}\\..\\installer\\PortableApps.comInstallerLanguages\\${_LANG_NAME}.nsh\"", StringComparison.Ordinal);
        File.WriteAllText(path, patched, new UTF8Encoding(true));
        File.WriteAllText(Path.Combine(privateBackend, "appwrap-template-patch.json"), System.Text.Json.JsonSerializer.Serialize(new
        { schemaVersion = 1, patch = PatchVersion, originalSha256 = OriginalSha256, patchedSha256 = OutputIdentity.HashFile(path), description = "Owned guard before main SectionIn RO/SetOutPath. Original license/source retained in offline backend." }));
    }
}
