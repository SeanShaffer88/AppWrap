namespace AppWrap.Core.PortableProfiles;

/// <summary>
/// P4 validation of a profile's installer (installer.ini) and metadata (appinfo.ini)
/// documents. Configuration-only: no host access, no downloads, nothing is executed.
///
/// Guard-owned values produce visible override diagnostics and remain mandatory.
/// Actual DownloadFiles/CopyLocalFiles/LegacyVersions/plugin inputs are supported
/// through the private pinned-template AppWrapPreMutation gate before destination
/// mutation; HTTPS/hash, data-preservation and conflicting-entry checks still apply.
/// Executable qualification of the current adapter remains a separate gate.
/// </summary>
public static class InstallerValidator
{
    /// <summary>The upstream per-list limit for the preserve/remove families.</summary>
    public const int MaxListEntries = 10;

    /// <summary>Section/key pairs owned by the trusted upgrade guard; profiles must not set them.</summary>
    private static readonly (string Section, string Key)[] GuardOwnedKeys =
    [
        ("Source", "IncludeInstallerSource"),
        ("MainDirectories", "RemoveAppDirectory"),
        ("MainDirectories", "RemoveOtherDirectory"),
        ("MainDirectories", "RemoveDataDirectory"),
        ("CheckRunning", "CloseEXE"),
    ];

    private static string InstallerPath(IniEntryNode e) => $"Installer/[{e.Section}] {e.Key} line {e.LineStart}";
    private static string MetadataPath(IniEntryNode e) => $"Metadata/[{e.Section}] {e.Key} line {e.LineStart}";

    /// <summary>
    /// Validates the installer and metadata documents of a profile. When
    /// <paramref name="wizardAppId"/> is supplied (the wizard-derived package
    /// identity, e.g. <c>PortableAppsGenerator.PackageId</c>), a conflicting
    /// metadata AppID is an error: the wizard-owned identity is canonical and a
    /// conflict is diagnosed, never silently overwritten in either direction.
    /// </summary>
    public static IReadOnlyList<ProfileDiagnostic> ValidateInstaller(PortableProfile profile, string? wizardAppId = null)
    {
        var result = new List<ProfileDiagnostic>();

        var installerDoc = profile.Installer;
        var metadataDoc = profile.Metadata;
        var surface = InstallerRules.From(profile);
        var installer = surface.Installer;
        var metadata = surface.Metadata;

        if (installerDoc is not null)
            foreach (var issue in installerDoc.ParseIssues)
                result.Add(new ProfileDiagnostic("ControlCharacters", $"Installer line {issue.Line}", ProfileSeverity.Error, CapabilityStatus.Unrecognized, issue.Message));
        if (metadataDoc is not null)
            foreach (var issue in metadataDoc.ParseIssues)
                result.Add(new ProfileDiagnostic("ControlCharacters", $"Metadata line {issue.Line}", ProfileSeverity.Error, CapabilityStatus.Unrecognized, issue.Message));
        if (installerDoc is null) return result;

        ValidateGuardOwnership(result, installerDoc);
        ValidatePreserveRemove(result, installerDoc, installer);
        ValidateMainDirectories(result, installerDoc, installer);
        ValidateOptionalComponents(result, installerDoc, installer, metadata);
        ValidateLanguages(result, installerDoc, installer);
        ValidateDownloads(result, installerDoc, installer);
        ValidateCopyLocal(result, installerDoc, installer);
        ValidateLegacy(result, installerDoc, installer);
        ValidatePlugin(result, installerDoc, metadataDoc, installer);
        ValidatePackagePaths(result, installerDoc);
        ValidateMetadata(result, metadataDoc, metadata, wizardAppId);
        return result;
    }

    private static void ValidateGuardOwnership(List<ProfileDiagnostic> result, IniDocument doc)
    {
        foreach (var e in doc.AllEntries)
        {
            if (e.Section is null) continue;
            if (GuardOwnedKeys.Any(g => string.Equals(g.Section, e.Section, StringComparison.OrdinalIgnoreCase)
                                      && string.Equals(g.Key, e.Key, StringComparison.OrdinalIgnoreCase)))
                result.Add(new ProfileDiagnostic("GuardSettingOverride", InstallerPath(e), ProfileSeverity.Warning, CapabilityStatus.Expert,
                    $"[{e.Section}] {e.Key} is owned by the trusted upgrade guard and cannot be set by a profile; the guard's value always wins."));
        }
    }

    private static void ValidatePreserveRemove(List<ProfileDiagnostic> result, IniDocument doc, InstallerDocumentRules installer)
    {
        var lists = new[]
        {
            (Section: "DirectoriesToPreserve", Prefix: "PreserveDirectory", Entries: installer.PreserveRemove.DirectoriesToPreserve),
            (Section: "DirectoriesToRemove", Prefix: "RemoveDirectory", Entries: installer.PreserveRemove.DirectoriesToRemove),
            (Section: "FilesToPreserve", Prefix: "PreserveFile", Entries: installer.PreserveRemove.FilesToPreserve),
            (Section: "FilesToRemove", Prefix: "RemoveFile", Entries: installer.PreserveRemove.FilesToRemove),
        };
        foreach (var list in lists)
        {
            var count = InstallerRules.NumberedCount(doc, list.Section, list.Prefix);
            if (count > MaxListEntries || list.Entries.Any(e => e.Index > MaxListEntries))
                result.Add(new ProfileDiagnostic("InstallerListLimit", $"Installer/[{list.Section}]", ProfileSeverity.Error, CapabilityStatus.Expert,
                    $"[{list.Section}] holds {Math.Max(count, list.Entries.Count)} {list.Prefix} entries; the upstream limit is {MaxListEntries}."));
        }

        var preserved = installer.PreserveRemove.DirectoriesToPreserve.Cast<InstallerListEntry>()
            .Concat(installer.PreserveRemove.FilesToPreserve).ToList();
        var removed = installer.PreserveRemove.DirectoriesToRemove.Cast<InstallerListEntry>()
            .Concat(installer.PreserveRemove.FilesToRemove).ToList();
        foreach (var keep in preserved)
        foreach (var drop in removed)
        {
            if (PathsOverlap(keep.Value, drop.Value))
                result.Add(new ProfileDiagnostic("PreserveRemoveOverlap", $"Installer preserve '{keep.Value}' / remove '{drop.Value}'", ProfileSeverity.Error, CapabilityStatus.Expert,
                    $"Preserve entry '{keep.Value}' and remove entry '{drop.Value}' name the same path or one contains the other; an upgrade cannot both keep and delete it."));
        }

        foreach (var drop in removed)
        {
            var normalized = NormalizePath(drop.Value);
            if (normalized.Equals("Data", StringComparison.OrdinalIgnoreCase)
                || normalized.StartsWith("Data\\", StringComparison.OrdinalIgnoreCase))
                result.Add(new ProfileDiagnostic("RemoveTargetsData", $"Installer remove '{drop.Value}' line {drop.Line}", ProfileSeverity.Error, CapabilityStatus.Expert,
                    $"Remove entry '{drop.Value}' targets the package Data folder. User data is preserved by default and is never an upgrade remove target."));
        }
    }

    private static void ValidateMainDirectories(List<ProfileDiagnostic> result, IniDocument doc, InstallerDocumentRules installer)
    {
        if (!installer.MainDirectories.HasRemoveDataDirectory) return;
        var entry = doc.Entries("MainDirectories")
            .First(e => string.Equals(e.Key, "RemoveDataDirectory", StringComparison.OrdinalIgnoreCase));
        if (InstallerRules.ParseBool(entry.Value) == false) return; // The owned guard's legacy compatibility setting is inert.
        result.Add(new ProfileDiagnostic("RemovedDataDirectoryNotSupported", InstallerPath(entry), ProfileSeverity.Error, CapabilityStatus.Unsupported,
            "[MainDirectories] RemoveDataDirectory is not part of the current published PortableApps.com Format; it survives only as a source-history leftover and cannot become a user-data wipe switch."));
    }

    private static void ValidateOptionalComponents(List<ProfileDiagnostic> result, IniDocument doc, InstallerDocumentRules installer, MetadataDocumentRules metadata)
    {
        var optional = installer.OptionalComponents;
        var payloadEntries = optional.OptionalDirectories.Cast<InstallerListEntry>()
            .Concat(optional.OptionalFiles).ToList();
        if (payloadEntries.Count > 0 && optional.OptionalComponents != true)
        {
            var first = doc.Entries("OptionalComponents").First(e => payloadEntries.Any(p => p.Line == e.LineStart));
            result.Add(new ProfileDiagnostic("OptionalEntriesWithoutComponents", InstallerPath(first), ProfileSeverity.Error, CapabilityStatus.Expert,
                "Optional payload entries (OptionalDirectoryN / OptionalFileN) require OptionalComponents=true in [OptionalComponents]; otherwise they name files no optional section will ever install."));
        }

        var validTypes = new HashSet<string>(InstallerRules.BuiltInInstallTypes, StringComparer.OrdinalIgnoreCase);
        foreach (var declared in metadata.DeclaredInstallTypes) validTypes.Add(declared);
        foreach (var (key, value) in new[]
                 {
                     ("OptionalSectionSelectedInstallType", optional.OptionalSectionSelectedInstallType),
                     ("OptionalSectionNotSelectedInstallType", optional.OptionalSectionNotSelectedInstallType),
                 })
        {
            if (value is null || validTypes.Contains(value)) continue;
            var entry = doc.Entries("OptionalComponents")
                .First(e => string.Equals(e.Key, key, StringComparison.OrdinalIgnoreCase));
            result.Add(new ProfileDiagnostic("OptionalInstallTypeUnknown", InstallerPath(entry), ProfileSeverity.Error, CapabilityStatus.Expert,
                $"Install type '{value}' is not one of the built-in install types ({string.Join(", ", InstallerRules.BuiltInInstallTypes)}) or the types declared in the package metadata [Details] InstallType."));
        }
    }

    private static void ValidateLanguages(List<ProfileDiagnostic> result, IniDocument doc, InstallerDocumentRules installer)
    {
        if (!installer.HasLanguagesSection) return;
        var english = doc.Entries("Languages")
            .FirstOrDefault(e => string.Equals(e.Key, "ENGLISH", StringComparison.OrdinalIgnoreCase));
        if (english is null || InstallerRules.ParseBool(english.Value) != true)
            result.Add(new ProfileDiagnostic("InstallerLanguageEnglishRequired", "Installer/[Languages]", ProfileSeverity.Error, CapabilityStatus.Supported,
                "A [Languages] section must keep ENGLISH=true; English is the installer's required fallback language."));
        foreach (var e in doc.Entries("Languages"))
        {
            if (!InstallerRules.KnownLanguages.Contains(e.Key))
                result.Add(new ProfileDiagnostic("UnknownInstallerLanguage", InstallerPath(e), ProfileSeverity.Warning, CapabilityStatus.Unrecognized,
                    $"Language key '{e.Key}' is not in the documented PortableApps.com Format language list. It is kept as-is; only the pinned installer source can say whether it takes effect."));
        }
    }

    private static void ValidateDownloads(List<ProfileDiagnostic> result, IniDocument doc, InstallerDocumentRules installer)
    {
        var downloads = installer.Downloads;
        if (downloads.EntryCount == 0) return;

        result.Add(new ProfileDiagnostic("GuardedRuntimeDownload", "Installer/[DownloadFiles]", ProfileSeverity.Information, CapabilityStatus.Expert,
            "The generated installer performs these pinned downloads after the AppWrap pre-mutation guard. Building remains offline; use the AppWrap recipe for exported PAF folders."));

        foreach (var block in new[] { downloads.Primary, downloads.Secondary })
        {
            if (block.Url is not null && (!Uri.TryCreate(block.Url, UriKind.Absolute, out var downloadUri) || downloadUri.Scheme != Uri.UriSchemeHttps || downloadUri.Host.Length == 0 || downloadUri.UserInfo.Length != 0))
            {
                var entry = EntryForDownloadField(doc, block, "URL");
                result.Add(new ProfileDiagnostic("DownloadUrlNotHttps", entry is null ? "Installer/[DownloadFiles]" : InstallerPath(entry), ProfileSeverity.Error, CapabilityStatus.Expert,
                    $"Download{block.Prefix}URL must be an https:// address; downloads are never fetched over plain http."));
            }
            if (block.IsEnabled || block.Sha256 is not null)
            {
                if (block.Sha256 is null || !IsSha256(block.Sha256))
                {
                    var entry = EntryForDownloadField(doc, block, "SHA256");
                    result.Add(new ProfileDiagnostic("DownloadHashInvalid", entry is null ? "Installer/[DownloadFiles]" : InstallerPath(entry), ProfileSeverity.Error, CapabilityStatus.Expert,
                        $"Download{block.Prefix}SHA256 must be the download's 64-character hexadecimal SHA-256 so the fetched file can be verified before anything runs it."));
                }
            }
            if (block.IsEnabled)
            {
                if (string.IsNullOrWhiteSpace(block.Name) || string.IsNullOrWhiteSpace(block.Filename)) result.Add(new("DownloadDetailsRequired", "Installer/[DownloadFiles]", ProfileSeverity.Error, CapabilityStatus.Expert, "Enabled downloads require their Name and Filename fields before compilation."));
                if (block.Filename is { } filename && (filename.IndexOfAny(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) >= 0 || filename is "." or "..")) result.Add(new("DownloadFilenameInvalid", "Installer/[DownloadFiles]", ProfileSeverity.Error, CapabilityStatus.Expert, "Download filename must be a plain filename without directory or wildcard syntax."));
            }
        }
        if ((downloads.Primary.IsEnabled || downloads.Secondary.IsEnabled) && (!int.TryParse(downloads.AdditionalInstallSize, out var size) || size < 0)) result.Add(new("DownloadSizeRequired", "Installer/[DownloadFiles]", ProfileSeverity.Error, CapabilityStatus.Expert, "Enabled downloads require a nonnegative AdditionalInstallSize in the backend's documented kilobyte units."));
    }

    private static IniEntryNode? EntryForDownloadField(IniDocument doc, DownloadBlock block, string field) =>
        doc.Entries("DownloadFiles").FirstOrDefault(e =>
            string.Equals(e.Key, "Download" + block.Prefix + field, StringComparison.OrdinalIgnoreCase));

    private static bool IsSha256(string value) =>
        value.Length == 64 && value.All(c => c is >= '0' and <= '9' or >= 'a' and <= 'f' or >= 'A' and <= 'F');

    private static void ValidateCopyLocal(List<ProfileDiagnostic> result, IniDocument doc, InstallerDocumentRules installer)
    {
        if (!installer.CopyLocal.IsEnabled) return;
        result.Add(new ProfileDiagnostic("GuardedLocalCopy", "Installer/[CopyLocalFiles]", ProfileSeverity.Information, CapabilityStatus.Expert,
            "Local installation copying runs only inside the generated installer after its pre-mutation guard."));
    }

    private static void ValidateLegacy(List<ProfileDiagnostic> result, IniDocument doc, InstallerDocumentRules installer)
    {
        if (!installer.Legacy.HasAnyEntry) return;
        result.Add(new ProfileDiagnostic("GuardedLegacyMigration", "Installer/[LegacyVersions]", ProfileSeverity.Information, CapabilityStatus.Expert,
            "Pinned legacy migration runs after the pre-mutation guard; prior-version sibling directories are created only when absent."));
    }

    private static void ValidatePlugin(List<ProfileDiagnostic> result, IniDocument installerDoc, IniDocument? metadataDoc, InstallerDocumentRules installer)
    {
        var plugin = InstallerRules.ParsePlugin(installerDoc, metadataDoc);
        if (!plugin.IsPluginMode) return;
        result.Add(new ProfileDiagnostic("GuardedPluginMode", "Metadata/[Details] PluginType", ProfileSeverity.Information, CapabilityStatus.Expert,
            "Plugin/common-files installation uses the pinned destination selected by that backend and the same mandatory pre-mutation guard."));
    }

    private static void ValidateMetadata(List<ProfileDiagnostic> result, IniDocument? doc, MetadataDocumentRules metadata, string? wizardAppId)
    {
        if (doc is null) return;
        if (wizardAppId is not null && metadata.AppID is not null
            && !string.Equals(metadata.AppID, wizardAppId, StringComparison.OrdinalIgnoreCase))
        {
            var entry = doc.Entries("Details")
                .FirstOrDefault(e => string.Equals(e.Key, "AppID", StringComparison.OrdinalIgnoreCase));
            result.Add(new ProfileDiagnostic("MetadataAppIdConflict",
                entry is null ? "Metadata/[Details] AppID" : MetadataPath(entry), ProfileSeverity.Error, CapabilityStatus.Supported,
                $"Metadata AppID '{metadata.AppID}' conflicts with the wizard-derived package identity '{wizardAppId}'. The wizard identity is canonical; reconcile the profile metadata explicitly instead of overwriting either one."));
        }
        if (metadata.PackageVersion is not null)
        {
            var valid = true;
            try { InputRules.PackageVersion(metadata.PackageVersion); }
            catch (UserInputException) { valid = false; }
            if (!valid)
            {
                var entry = doc.Entries("Version")
                    .FirstOrDefault(e => string.Equals(e.Key, "PackageVersion", StringComparison.OrdinalIgnoreCase));
                result.Add(new ProfileDiagnostic("MetadataVersionInvalid",
                    entry is null ? "Metadata/[Version] PackageVersion" : MetadataPath(entry), ProfileSeverity.Error, CapabilityStatus.Supported,
                    $"Metadata PackageVersion '{metadata.PackageVersion}' is not a numeric version with one to four components (for example 1.2.3.0)."));
            }
        }
    }

    private static string NormalizePath(string path) => path.Trim().TrimEnd('\\', '/').Replace('/', '\\');

    private static void ValidatePackagePaths(List<ProfileDiagnostic> result, IniDocument document)
    {
        foreach (var entry in document.AllEntries)
        {
            var section = entry.Section ?? ""; var key = entry.Key;
            var packagePath = new[] { "DirectoriesToPreserve", "DirectoriesToRemove", "FilesToPreserve", "FilesToRemove" }.Contains(section, StringComparer.OrdinalIgnoreCase)
                || section.Equals("OptionalComponents", StringComparison.OrdinalIgnoreCase) && (key.StartsWith("OptionalDirectory", StringComparison.OrdinalIgnoreCase) || key.StartsWith("OptionalFile", StringComparison.OrdinalIgnoreCase))
                || section.Equals("DownloadFiles", StringComparison.OrdinalIgnoreCase) && key.EndsWith("To", StringComparison.OrdinalIgnoreCase)
                || section.Equals("CopyLocalFiles", StringComparison.OrdinalIgnoreCase) && key.Equals("CopyToDirectory", StringComparison.OrdinalIgnoreCase)
                || section.Equals("LegacyVersions", StringComparison.OrdinalIgnoreCase) && key.Equals("Legacy32RemoveAppSubDirectory", StringComparison.OrdinalIgnoreCase);
            if (packagePath)
            {
                var value = entry.Value.Replace('/', '\\');
                if (value == "<ROOT>" && section.Equals("DownloadFiles", StringComparison.OrdinalIgnoreCase)) continue;
                if (value.Length == 0 || value.StartsWith('\\') || value.Contains(':') || value.Contains('%') || value.Split('\\').Any(p => p is "." or ".."))
                    result.Add(new("InstallerPathBoundary", InstallerPath(entry), ProfileSeverity.Error, CapabilityStatus.Expert, "This install/upgrade path must stay relative to its declared package root; parent traversal, rooted paths and unresolved variables are refused."));
                var parts = value.Split('\\'); var fileList = section.Equals("FilesToPreserve", StringComparison.OrdinalIgnoreCase) || section.Equals("FilesToRemove", StringComparison.OrdinalIgnoreCase);
                if (parts.Take(fileList ? Math.Max(0, parts.Length - 1) : parts.Length).Any(p => p.IndexOfAny(['*', '?']) >= 0))
                    result.Add(new("InstallerWildcardDirectoryBoundary", InstallerPath(entry), ProfileSeverity.Error, CapabilityStatus.Expert, "Use explicit package directories. Wildcard directory traversal could select user Data or an undeclared destination."));
            }
            if (section.Equals("LegacyVersions", StringComparison.OrdinalIgnoreCase) && (key.EndsWith("AppIDSuffix", StringComparison.OrdinalIgnoreCase) || key.EndsWith("CustomLegacyAppID", StringComparison.OrdinalIgnoreCase))
                && (entry.Value.Length == 0 || entry.Value.Length > 100 || !entry.Value.All(c => char.IsAsciiLetterOrDigit(c) || c is '_' or '-')))
                result.Add(new("LegacyIdentityBoundary", InstallerPath(entry), ProfileSeverity.Error, CapabilityStatus.Expert, "Legacy identities/suffixes must be bounded letters, numbers, underscores or hyphens, without path traversal."));
        }
    }

    private static bool PathsOverlap(string a, string b)
    {
        var x = NormalizePath(a);
        var y = NormalizePath(b);
        if (x.Length == 0 || y.Length == 0) return false;
        return x.Equals(y, StringComparison.OrdinalIgnoreCase)
            || x.StartsWith(y + "\\", StringComparison.OrdinalIgnoreCase)
            || y.StartsWith(x + "\\", StringComparison.OrdinalIgnoreCase);
    }
}
