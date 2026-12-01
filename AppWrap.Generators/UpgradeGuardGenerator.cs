using AppWrap.Core;
namespace AppWrap.Generators;

/// <summary>Trusted selected-destination upgrade hook. Its paired settings must be used together.</summary>
public static class UpgradeGuardGenerator
{
    public const string InstallerSettings = "[Source]\r\nIncludeInstallerSource=false\r\n[MainDirectories]\r\nRemoveAppDirectory=false\r\nRemoveOtherDirectory=false\r\nRemoveDataDirectory=false\r\n[CheckRunning]\r\nCloseEXE=NONE\r\n";
    public static string Generate(AppWrapInput input, string helperPath)
    {
        static string Literal(string value)
        {
            if (value.Any(char.IsControl) || value.IndexOfAny(['$', '`', '"']) >= 0 || value.Contains("{#", StringComparison.Ordinal))
                throw new UserInputException("Choose portable package paths without quote, dollar, or backtick symbols.");
            return value;
        }
        var compilerHelper = helperPath == "..\\..\\Other\\Source\\AppWrap.UpgradeGuard.exe" ? "${APPWRAP_PACKAGE_ROOT}\\Other\\Source\\AppWrap.UpgradeGuard.exe" : Literal(helperPath);
        var targets = PayloadTargets(input);
        var command = targets.Count == 0
            ? "ExecWait \"$\\\"$PLUGINSDIR\\AppWrap.UpgradeGuard.exe$\\\" $\\\"$INSTDIR$\\\" $\\\"$\\\" $\\\"$\\\" preflight-only\" $R1"
            : targets.Count == 1
                ? "ExecWait \"$\\\"$PLUGINSDIR\\AppWrap.UpgradeGuard.exe$\\\" $\\\"$INSTDIR$\\\" $\\\"" + Literal(PortableAppsGenerator.LauncherFileName(input)) + "$\\\" $\\\"" + Literal(input.MainExecutable.Replace('/', '\\')) + "$\\\"" + (input.SourceKind == AppWrap.Core.Projects.ProjectSourceKind.ExistingPafProject ? " root-relative" : "") + "\" $R1"
                : "ExecWait \"$\\\"$PLUGINSDIR\\AppWrap.UpgradeGuard.exe$\\\" $\\\"$INSTDIR$\\\" $\\\"" + Literal(PortableAppsGenerator.LauncherFileName(input)) + "$\\\" $\\\"" + Literal(targets[0]) + "$\\\" root-relative-list " + string.Join(" ", targets.Skip(1).Select(t => "$\\\"" + Literal(t) + "$\\\"")) + "\" $R1";
        return $$"""
            ; Original trusted AppWrap hook, consumed by the captured AppWrap builder recipe.
            !ifndef APPWRAP_PREMUTATION_PATCH
              !error "This package requires the offline AppWrap build recipe and its pre-mutation template patch."
            !endif
            !macro AppWrapPreMutation
              Push $R1
              InitPluginsDir
              File "/oname=$PLUGINSDIR\AppWrap.UpgradeGuard.exe" "{{compilerHelper}}"
              ClearErrors
              {{command}}
              IfErrors appwrap_guard_failed
              StrCmp $R1 0 appwrap_guard_done
              appwrap_guard_failed:
              DetailPrint "AppWrap's selected-destination upgrade preflight failed (code $R1)."
              MessageBox MB_OK|MB_ICONEXCLAMATION "The destination could not be prepared safely (code $R1). Code 2: invalid path, link or identity. Code 3: process access denied. Code 4: inspection/close deadline. Code 5: access, enumeration or safety budget failure. Remove destination links or resolve access, close the receiving application and retry. Your installed files have not been replaced."
              Pop $R1
              Abort
              appwrap_guard_done:
              Pop $R1
            !macroend
            """;
    }
    public static IReadOnlyList<string> PayloadTargets(AppWrapInput input)
    {
        if (input.LaunchKind != AppWrap.Core.Projects.ProjectLaunchKind.Application) return [];
        var targets = new List<string> { (input.SourceKind == AppWrap.Core.Projects.ProjectSourceKind.RawApplicationFolder ? "App\\Payload\\" : "") + input.MainExecutable.Replace('/', '\\') };
        foreach (var key in new[] { "ProgramExecutable", "ProgramExecutable64", "ProgramExecutableWhenParameters", "ProgramExecutableWhenParameters64" })
        {
            var value = input.Profile?.Launcher.GetValue("Launch", key);
            if (string.IsNullOrWhiteSpace(value)) continue;
            var relative = value.Replace('/', '\\');
            if (relative.Contains('%') || relative.Contains(':') || relative.StartsWith('\\') || relative.Split('\\').Any(p => p is "." or "..") || !relative.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
                throw new UserInputException("The declared portable target cannot be covered by an exact executable upgrade guard: " + key + ". Use ProfileDefined launching for runtime-only targets and review its destination-only/manual-close scope.");
            targets.Add("App\\" + relative);
        }
        return targets.Distinct(StringComparer.OrdinalIgnoreCase).ToArray();
    }
}
