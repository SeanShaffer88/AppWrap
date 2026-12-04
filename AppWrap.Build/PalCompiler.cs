using System.Security.Cryptography;
using AppWrap.Core;
using AppWrap.Core.PortableProfiles;
using AppWrap.Generators;

namespace AppWrap.Build;

/// <summary>
/// Direct adapter for the pinned official PortableApps.com Launcher (PAL) compiler.
/// The backend lives under <c>third_party/pal</c> beside AppWrap (prepared by
/// <c>tools/Prepare-PalBackend.ps1</c>); its bundled NSIS 2.46.5-Unicode
/// <c>makensis.exe</c> is hash-verified against <see cref="EngineLock.Pinned"/> before it
/// is ever run. Compilation failure is fatal: there is never a fallback to the basic
/// packaging shim for a profile (PAL) package.
/// </summary>
public static class PalCompiler
{
    /// <summary>The prepared pinned backend root beside AppWrap.</summary>
    internal static string BackendRoot(string baseDirectory) => Path.Combine(baseDirectory, "third_party", "pal");

    /// <summary>
    /// The exact compiler argument array for a compile, built once here so the
    /// compile itself and the P6 source bundle's build recipe can never drift apart.
    /// </summary>
    internal static string[] BuildArguments(AppWrapInput input, PortableProfile profile, string package, string stage, string backend)
    {
        var appId = PortableLauncherGenerator.AppId(input);
        var namePortable = SafeName(input.AppName + " Portable");
        var logPath = Path.Combine(stage, "pal-compiler.log");
        return PalLaunchArguments.Build(backend, package, logPath, namePortable, appId, profile.Engine.PalVersion,
            PortableLauncherGenerator.ConditionalDefines(profile));
    }

    public static async Task<string> CompileAsync(AppWrapInput input, PortableProfile profile, string package, string stage, string baseDirectory, CancellationToken token)
    {
        if (profile.Engine != EngineLock.Pinned || profile.SchemaVersion != PortableProfile.CurrentSchemaVersion || profile.ExecutionKind != PortableExecutionKind.Pal) throw new UserInputException("PAL compilation requires the declared current profile schema and exact pinned engine lock.");
        input = input with { Profile = profile };
        var boundaryErrors = PortableProfileValidator.Validate(profile)
            .Where(d => d.Severity == ProfileSeverity.Error).Select(d => d.Message)
            .Concat(AppWrap.Core.BuildPlanning.PortableCompilerInputPolicy.Validate(profile.Metadata?.Serialize() ?? "", profile.Installer.Serialize(), input.PackageKind)
                .Where(d => d.Severity == AppWrap.Core.BuildPlanning.BuildDiagnosticSeverity.Error).Select(d => d.Message)).ToArray();
        if (boundaryErrors.Length != 0) throw new UserInputException("PAL compiler inputs are invalid: " + string.Join(" ", boundaryErrors.Take(8)));
        PortableCompilerInputs.RequireCaptured(input, package);
        var launcherIni = Path.Combine(package, AppWrap.Core.Projects.PafLayout.LauncherIniPath(PortableLauncherGenerator.AppId(input)));
        var expectedLauncher = PortableLauncherGenerator.Generate(input, profile with { Launcher = IniDocument.Parse(profile.Launcher.Serialize()) });
        if (!File.Exists(launcherIni) || PortableCompilerInputs.ReadIni(launcherIni) != expectedLauncher)
            throw new UserInputException("The PAL compiler's actual launcher configuration differs from the validated profile capture.");
        var customPath = Path.Combine(package, AppWrap.Core.Projects.PafLayout.LauncherCustomPath); InputRules.SafePath(customPath);
        if (File.Exists(customPath))
        {
            if (new FileInfo(customPath).Length > AppWrap.Core.BuildPlanning.CapturedSourceClosure.MaximumBytes) throw new UserInputException("Captured launcher runtime source exceeds its limit.");
            var custom = input.AuthoredDocuments?.SingleOrDefault(d => d.RelativePath.Equals(AppWrap.Core.Projects.PafLayout.LauncherCustomPath, StringComparison.OrdinalIgnoreCase)) ?? throw new UserInputException("The PAL compiler consumer has uncaptured launcher source.");
            if (File.ReadAllText(customPath) != RuntimeSourcePolicy.Resolve(custom, input.RuntimeApprovals ?? [], input.AuthoredDocuments ?? [])) throw new UserInputException("The PAL compiler's launcher source differs from its exact reviewed capture.");
        }
        var backend = BackendRoot(baseDirectory);
        // ProjectExecution applies this original adapter only after verifying the
        // private tools snapshot. Direct callers cannot silently compile an unadapted reader.
        var adaptedInclude = Path.Combine(backend, "Other", "Source", "ForEachINIPair.nsh");
        var adapterManifest = Path.Combine(backend, "Other", "Source", "AppWrap-IniAdapter", "adapter.json");
        if (!File.Exists(adapterManifest)) throw new UserInputException("PAL compilation requires the verified private BOM-aware INI reader snapshot.");
        using (var manifest = System.Text.Json.JsonDocument.Parse(File.ReadAllBytes(adapterManifest)))
            if (manifest.RootElement.GetProperty("patchVersion").GetString() != PinnedPalIniReaderAdapter.PatchVersion
                || manifest.RootElement.GetProperty("originalSha256").GetString() != PinnedPalIniReaderAdapter.OriginalSha256
                || manifest.RootElement.GetProperty("patchedSha256").GetString() != OutputIdentity.HashFile(adaptedInclude))
                throw new UserInputException("The private PAL INI adapter source differs from its captured provenance.");
        var compiler = Path.Combine(backend, "App", "NSIS", "makensis.exe");
        using var heldSystemPlugin = PalSystemPlugin.Open(backend);
        var systemContract = Path.Combine(stage, "pal-system-plugin.private.json");
        using (var contract = new FileStream(systemContract, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            System.Text.Json.JsonSerializer.Serialize(contract, new
            {
                schemaVersion = 1, relativePath = PalSystemPlugin.RelativePath, sha256 = PalSystemPlugin.Sha256,
                bytes = heldSystemPlugin.Length, machine = "I386", format = "PE32", grammar = PalSystemPlugin.Grammar
            });
        var script = Path.Combine(backend, "Other", "Source", "PortableApps.comLauncher.nsi");
        CompilerPathBudget.RequireActual([script, launcherIni, Path.Combine(package, PortableLauncherGenerator.AppId(input) + ".exe")]);
        if (!File.Exists(compiler) || !File.Exists(script))
            throw new BuildFailureException("A packaging component is missing. Download a complete copy of AppWrap and try again.", "Missing pinned PortableApps.com Launcher backend under: " + backend);

        string hash;
        await using (var stream = File.OpenRead(compiler))
            hash = Convert.ToHexString(await SHA256.HashDataAsync(stream, token).ConfigureAwait(false));
        if (!string.Equals(hash, EngineLock.Pinned.NsisSha256, StringComparison.OrdinalIgnoreCase))
            throw new BuildFailureException("A packaging component is not the pinned version. Download a complete copy of AppWrap and try again.",
                $"Pinned PAL compiler hash mismatch. Expected makensis.exe SHA-256 {EngineLock.Pinned.NsisSha256}, found {hash.ToLowerInvariant()}. The compiler was not run.");

        var appId = PortableLauncherGenerator.AppId(input);
        var logPath = Path.Combine(stage, "pal-compiler.log");
        var args = BuildArguments(input, profile, package, stage, backend);
        CompilerFailureEvidence.Register(stage, script, script);
        CompilerInvocationEvidence.DeclareFiles(new[] { (script, "EffectivePalSetup"), (Path.Combine(package, AppWrap.Core.Projects.PafLayout.LauncherIniPath(appId)), "EffectiveLauncherConfiguration"), (Path.Combine(package, "App", "AppInfo", "appicon.ico"), "CapturedLauncherIcon") }
            .Concat(new[] { (Path.Combine(backend, PalSystemPlugin.RelativePath), "PinnedPalSystemPlugin") })
            .Concat(new[] { (systemContract, "PinnedPalSystemPluginContract") })
            .Concat(new[] { (adaptedInclude, "EffectiveBomAwarePalIniReader"), (adapterManifest, "PalIniReaderAdapterProvenance") })
            .Concat(File.Exists(customPath) ? new[] { (customPath, "EffectiveLauncherCustomSource") } : []));
        var result = await ProcessRunner.RunAsync(compiler, args, stage, token, environment: BuildProcessEnvironment.ForNsis(Path.Combine(backend, "App", "NSIS"), stage)).ConfigureAwait(false);
        var log = await BackendLog.ReadAsync(logPath, token).ConfigureAwait(false);
        var launcher = Path.Combine(package, appId + ".exe");
        if (result.ExitCode != 0 || !File.Exists(launcher) || new FileInfo(launcher).Length <= 10000)
            throw new BuildFailureException("AppWrap couldn’t build the portable launcher. Check the app folder and try again.",
                $"PAL compiler exit code: {result.ExitCode}\n{result.Log}\n{log}");
        return launcher;
    }

    // Mirrors the local Safe check in PortableAppsGenerator.Generate: names handed to the
    // compiler as /D defines must never carry quote, dollar, backtick or "{#" fragments.
    private static string SafeName(string value)
    {
        if (value.Any(char.IsControl) || value.IndexOfAny(['$', '`', '"']) >= 0 || value.Contains("{#", StringComparison.Ordinal))
            throw new UserInputException("For a portable package, choose a name and launch file without quote, dollar, or backtick symbols.");
        return value;
    }
}
