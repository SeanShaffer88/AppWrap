using System.Text.Json;
using System.Security.Cryptography;
using AppWrap.Core;
using AppWrap.Core.Projects;
using AppWrap.Core.BuildPlanning;
using AppWrap.Generators;

namespace AppWrap.Build;

/// <summary>Validates captured PAF source before the recipe may invoke the pinned compiler.</summary>
public static class RecipePackageValidation
{
    public static Task ValidateAsync(string capturedPackage, IReadOnlyList<TrustApproval> approvals, CancellationToken token = default)
    {
        token.ThrowIfCancellationRequested(); InputRules.SafePath(capturedPackage);
        var recipePath = Path.Combine(capturedPackage, BrandingRecipe.RecipeRelativePath);
        if (new FileInfo(recipePath).Length > 16 * 1024 * 1024) throw new UserInputException("The captured recipe exceeds its size limit.");
        var recipe = JsonSerializer.Deserialize<OfflineBrandingRecipe>(File.ReadAllText(recipePath)) ?? throw new UserInputException("The recipe is empty.");
        var guard = recipe.GuardInput;
        var metadataRelative = guard.PackageKind == PortablePackageKind.Application ? PafLayout.AppInfoPath : "App/AppInfo/plugininstaller.ini";
        var metadataText = PortableCompilerInputs.ReadIni(Path.Combine(capturedPackage, metadataRelative));
        var installerText = PortableCompilerInputs.ReadIni(Path.Combine(capturedPackage, PafLayout.InstallerIniPath));
        PortableCompilerInputPolicy.RequireValidPackage(capturedPackage, metadataText, installerText, guard.PackageKind, guard.AppID);
        var document = new ProjectDocumentDraft("appinfo", metadataRelative, "ini", metadataText);
        var documents = (recipe.AuthoringDocuments ?? []).ToList();
        documents.RemoveAll(d => d.RelativePath.Equals(document.RelativePath, StringComparison.OrdinalIgnoreCase)); documents.Add(document);
        var effectiveProfile = Core.PortableProfiles.PortableProfileCodec.FromIniTexts("", installerText, metadataText, null,
            guard.LaunchKind == ProjectLaunchKind.ProfileDefined ? Core.PortableProfiles.PortableExecutionKind.Pal : Core.PortableProfiles.PortableExecutionKind.PackagingOnly);
        var source = guard.SourceKind == ProjectSourceKind.RawApplicationFolder ? Path.Combine(capturedPackage, "App", "Payload") : capturedPackage;
        var input = new AppWrapInput(source, guard.AppName, guard.AppVersion, guard.MainExecutable, false, false,
            Path.Combine(Path.GetDirectoryName(capturedPackage)!, "recipe-output.exe"), OutputMode.PortableApps,
            Profile: effectiveProfile,
            SourceKind: guard.SourceKind, AuthoredDocuments: documents, RuntimeApprovals: approvals, LaunchKind: guard.LaunchKind, PackageKind: guard.PackageKind);
        var launcherIni = Path.Combine(capturedPackage, PafLayout.LauncherIniPath(guard.AppID)); InputRules.SafePath(launcherIni);
        if (File.Exists(launcherIni))
        {
            if (new FileInfo(launcherIni).Length > 1_000_000) throw new UserInputException("The captured launcher INI exceeds its size limit.");
            input = input with { Profile = Core.PortableProfiles.PortableProfileCodec.FromIniTexts(PortableCompilerInputs.ReadIni(launcherIni), installerText, metadataText, null, Core.PortableProfiles.PortableExecutionKind.Pal) };
        }
        if (PortableAppsGenerator.PackageId(input) != guard.AppID) throw new UserInputException("The recipe guard identity differs from its authored package metadata.");
        InputRules.Validate(input);
        var expectedPrefix = UpgradeGuardGenerator.Generate(input, PortableBuild.PafGuardHelperPath) + "\n";
        foreach (var relative in new[] { PafLayout.InstallerCustomPath, "Other/Source/PortableApps.comInstallerPluginCustom.nsh" })
        {
            var path = Path.Combine(capturedPackage, relative); InputRules.SafePath(path);
            if (!File.Exists(path) || new FileInfo(path).Length > CapturedSourceClosure.MaximumBytes + 65536) throw new UserInputException("The captured installer guard is missing or oversized.");
            var text = File.ReadAllText(path);
            if (!text.StartsWith(expectedPrefix, StringComparison.Ordinal)) throw new UserInputException("The recipe's installer guard differs from the owned generated source.");
            var custom = text[expectedPrefix.Length..];
            if (!string.IsNullOrWhiteSpace(custom))
            {
                var raw = documents.Where(d => d.RelativePath.Equals(PafLayout.InstallerCustomPath, StringComparison.OrdinalIgnoreCase) || d.RelativePath.Equals(RuntimeSourcePolicy.PluginInstallerPath, StringComparison.OrdinalIgnoreCase))
                    .FirstOrDefault(d => !string.IsNullOrWhiteSpace(OwnedGuardSource.UserSource(input with { SourceFolder = capturedPackage }, d).Source.Text));
                if (raw == null || OwnedGuardSource.Resolve(input with { SourceFolder = capturedPackage }, raw) != custom) throw new UserInputException("The recipe's expanded installer source differs from its reviewed authoring documents.");
            }
        }
        var helper = Path.Combine(capturedPackage, "Other", "Source", "AppWrap.UpgradeGuard.exe"); InputRules.SafePath(helper);
        using (var embedded = typeof(RecipePackageValidation).Assembly.GetManifestResourceStream("AppWrap.UpgradeGuard.exe") ?? throw new UserInputException("The embedded upgrade guard is missing."))
        using (var captured = File.OpenRead(helper))
            if (!SHA256.HashData(embedded).SequenceEqual(SHA256.HashData(captured))) throw new UserInputException("The recipe's upgrade helper is not this AppWrap release's owned helper.");
        var launcherPath = Path.Combine(capturedPackage, PafLayout.LauncherCustomPath); InputRules.SafePath(launcherPath);
        if (File.Exists(launcherPath))
        {
            if (new FileInfo(launcherPath).Length > CapturedSourceClosure.MaximumBytes) throw new UserInputException("Captured expanded launcher source exceeds 4 MiB.");
            var raw = documents.SingleOrDefault(d => d.RelativePath.Equals(PafLayout.LauncherCustomPath, StringComparison.OrdinalIgnoreCase)) ?? new(PafLayout.LauncherCustomPath, PafLayout.LauncherCustomPath, "nsh", File.ReadAllText(launcherPath));
            if (RuntimeSourcePolicy.Resolve(raw, approvals, documents) != File.ReadAllText(launcherPath)) throw new UserInputException("The captured launcher source differs from its reviewed expanded authoring documents.");
        }
        return Task.CompletedTask;
    }
}
