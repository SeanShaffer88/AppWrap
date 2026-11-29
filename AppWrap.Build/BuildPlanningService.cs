using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Projects;
using AppWrap.Core.PortableProfiles;
using AppWrap.Generators;

namespace AppWrap.Build;

/// <summary>Shared offline preflight. This class never creates files or starts a process.</summary>
public sealed class BuildPlanningService(string baseDirectory, string stateDirectory)
{
    public Task<BuildPlanResult> CreatePlanAsync(ProjectSnapshot snapshot, CancellationToken token = default) =>
        Task.Run(() => CreatePlan(snapshot, token), token);

    public static ProjectSnapshot SnapshotFromInputs(params AppWrapInput[] inputs)
    {
        if (inputs.Length == 0) throw new UserInputException("Choose at least one output format.");
        if (inputs.Select(i => i.Mode).Distinct().Count() != inputs.Length) throw new UserInputException("Choose distinct output formats; paired builds require one standard and one portable installer.");
        foreach (var input in inputs) InputRules.Validate(input);
        var first = inputs[0];
        if (inputs.Any(i => !Same(i.SourceFolder, first.SourceFolder) || i.AppName != first.AppName || i.AppVersion != first.AppVersion || i.MainExecutable != first.MainExecutable || i.SourceKind != first.SourceKind
            || i.CreateStartMenuShortcut != first.CreateStartMenuShortcut || i.CreateDesktopShortcut != first.CreateDesktopShortcut)) throw new UserInputException("Every output in a batch must use the same application snapshot and choices.");
        var initialDocuments = first.AuthoredDocuments ?? (first.SourceKind == ProjectSourceKind.ExistingPafProject ? ProjectSession.Open(first.SourceFolder).CreateSnapshot().Documents : []);
        var authoring = new ProjectAuthoring
        {
            SourceFolder = Path.GetFullPath(first.SourceFolder), SourceKind = first.SourceKind,
            AppVersion = first.AppVersion, MainExecutable = first.MainExecutable, LaunchKind = first.LaunchKind, PackageKind = first.PackageKind,
            CreateStartMenuShortcut = first.CreateStartMenuShortcut, CreateDesktopShortcut = first.CreateDesktopShortcut,
            Targets = inputs.Select(i => i.Mode).ToList(), OutputPaths = inputs.ToDictionary(i => i.Mode, i => i.OutputPath),
            SelectedOutput = first.Mode, StandardOptions = first.StandardOptions ?? new(), StandardSetup = first.StandardSetup ?? new(),
            ScratchRoot = first.ScratchRoot, SetupIconPath = SharedImage(i => i.SetupIconPath), Documents = initialDocuments.ToList()
        };
        var portable = inputs.FirstOrDefault(i => i.Mode != OutputMode.Standard)?.Profile ?? first.Profile;
        var approvals = (first.RuntimeApprovals ?? []).ToList();
        if (portable != null)
        {
            if (portable.Engine != EngineLock.Pinned || portable.SchemaVersion != PortableProfile.CurrentSchemaVersion || !Enum.IsDefined(portable.ExecutionKind)) throw new UserInputException("Portable builds require the declared current profile schema, execution kind and pinned engine lock.");
            var workspace = new ProfileWorkspaceState(); workspace.LoadProfile(portable); authoring.PortableProfileJson = workspace.ExportProfileText();
            authoring.PortableExecutionKind = portable.ExecutionKind;
            if (portable.ForceCleanupAcknowledged) approvals.Add(new("profile", Hash(authoring.PortableProfileJson), "ForceCleanup", "RuntimeSource"));
            foreach (var extension in portable.TrustedExtensions)
            {
                var path = Path.GetFullPath(Path.Combine(first.SourceFolder, extension.RelativePath));
                if (Path.IsPathRooted(extension.RelativePath) || !InputRules.IsWithin(path, first.SourceFolder)) throw new UserInputException("Extension files must stay inside the application folder.");
                InputRules.SafePath(path);
                if (!File.Exists(path) || new FileInfo(path).Length > 1_000_000) throw new UserInputException("Extension source is missing or exceeds 1 MB: " + extension.RelativePath);
                var text = File.ReadAllText(path);
                if (!authoring.Documents.Any(d => d.RelativePath.Equals(extension.RelativePath, StringComparison.OrdinalIgnoreCase))) authoring.Documents.Add(new(extension.RelativePath, extension.RelativePath, "nsh", text));
                if (extension.Trusted && Hash(text).Equals(extension.Sha256, StringComparison.OrdinalIgnoreCase)) approvals.Add(new(extension.RelativePath, Hash(text), extension.Purpose));
            }
        }
        var project = new PafProject { Name = first.AppName, IconPath = SharedImage(i => i.LauncherIconPath), SidebarImagePath = SharedImage(i => i.SidebarImagePath), Authoring = authoring };
        return new(first.SourceFolder, project, authoring.Documents, approvals);
        string? SharedImage(Func<AppWrapInput, string?> select)
        {
            var values = inputs.Select(select).Where(p => !string.IsNullOrWhiteSpace(p)).Select(p => Path.GetFullPath(p!)).Distinct(StringComparer.OrdinalIgnoreCase).ToArray();
            if (values.Length > 1) throw new UserInputException("Both output formats must share the same reviewed branding selection.");
            return values.FirstOrDefault();
        }
    }

    private BuildPlanResult CreatePlan(ProjectSnapshot snapshot, CancellationToken token)
    {
        var diagnostics = new List<BuildDiagnostic>(); var identities = new List<CapturedInputIdentity>();
        var outputs = new List<ReviewedOutputIdentity>(); var inputs = new List<AppWrapInput>();
        var project = snapshot.Project; var authoring = project.Authoring!;
        var scratch = authoring.ScratchRoot ?? Path.Combine(stateDirectory, "Builds");
        try
        {
            scratch = Path.GetFullPath(scratch);
            if (!Enum.IsDefined(authoring.PortableExecutionKind)) throw new UserInputException("Choose a declared portable execution kind.");
            InputRules.SafePath(snapshot.SourceRoot); InputRules.SafePath(scratch);
            if (IsProtectedDestination(scratch)) throw new UserInputException("Choose private local scratch storage outside Windows and program installation folders.");
            if (InputRules.IsWithin(scratch, snapshot.SourceRoot) || Same(scratch, snapshot.SourceRoot) || InputRules.IsWithin(snapshot.SourceRoot, scratch))
                throw new UserInputException("Choose scratch storage outside the application folder and its ancestors.");
            foreach (var owned in new[] { baseDirectory, stateDirectory })
                if (Same(snapshot.SourceRoot, owned) || InputRules.IsWithin(snapshot.SourceRoot, owned) || InputRules.IsWithin(owned, snapshot.SourceRoot))
                    throw new UserInputException("Choose an application folder outside AppWrap's own folders.");
            if (authoring.Targets.Count == 0 || authoring.Targets.Distinct().Count() != authoring.Targets.Count) throw new UserInputException("Choose distinct output formats.");
            ValidateDocuments(snapshot, diagnostics);
            PortableProfile? profile = null;
            if (!string.IsNullOrWhiteSpace(authoring.PortableProfileJson))
            {
                var workspace = new ProfileWorkspaceState(); workspace.ImportProfileText(authoring.PortableProfileJson); profile = workspace.WorkingProfile;
                profile = profile with { ExecutionKind = authoring.PortableExecutionKind, ForceCleanupAcknowledged = snapshot.Approvals.Any(a => a.RelativePath == "profile" && a.Purpose == "ForceCleanup" && a.Sha256 == Hash(authoring.PortableProfileJson)) };
            }
            ProjectDocumentDraft? EffectiveDocument(string relative)
            {
                var document = snapshot.Documents.FirstOrDefault(d => d.RelativePath.Equals(relative, StringComparison.OrdinalIgnoreCase));
                var path = Path.Combine(snapshot.SourceRoot, relative);
                return document ?? (authoring.SourceKind == ProjectSourceKind.ExistingPafProject && File.Exists(path) ? new(relative, relative, "ini", PortableCompilerInputs.ReadIni(path)) : null);
            }
            var installer = EffectiveDocument(PafLayout.InstallerIniPath);
            var metadata = EffectiveDocument(authoring.PackageKind == PortablePackageKind.Application ? PafLayout.AppInfoPath : "App/AppInfo/plugininstaller.ini");
            var metadataId = metadata == null ? profile?.Metadata?.GetValue("Details", "AppID") : IniDocument.Parse(metadata.Text).GetValue("Details", "AppID");
            var effectiveMetadata = metadata == null ? profile?.Metadata : IniDocument.Parse(metadata.Text);
            if (effectiveMetadata != null && authoring.Targets.Any(t => t != OutputMode.Standard))
                foreach (var (section, key, guided) in new[] { ("Details", "Name", project.Name), ("Version", "DisplayVersion", authoring.AppVersion), ("Version", "PackageVersion", InputRules.PackageVersion(authoring.AppVersion)) })
                {
                    var value = effectiveMetadata.GetValue(section, key);
                    if (value != null && !value.Equals(guided, StringComparison.Ordinal)) diagnostics.Add(new("AuthoredMetadataUsed", BuildDiagnosticSeverity.Information, $"Authored [{section}] {key}={value} is the portable output value; the guided value is {guided}.", metadata?.RelativePath ?? "Metadata", Effect: BuildDiagnosticEffect.Used));
                }
            var launcherCandidates = snapshot.Documents.Where(d => d.RelativePath.StartsWith(PafLayout.LauncherDirectory + "/", StringComparison.OrdinalIgnoreCase) && d.RelativePath.EndsWith(".ini", StringComparison.OrdinalIgnoreCase)).ToArray();
            var launcher = metadataId == null ? launcherCandidates.Length == 1 ? launcherCandidates[0] : null : launcherCandidates.FirstOrDefault(d => d.RelativePath.Equals(PafLayout.LauncherIniPath(metadataId), StringComparison.OrdinalIgnoreCase));
            if (authoring.PortableExecutionKind == PortableExecutionKind.Pal && launcherCandidates.Length > 1 && launcher == null) throw new UserInputException("The project has multiple launcher configurations. Set an AppID matching the intended canonical launcher INI.");
            if (launcher != null || installer != null || metadata != null)
            {
                profile ??= PortableProfile.PackagingOnly();
                profile = profile with { ExecutionKind = authoring.PortableExecutionKind,
                    Launcher = launcher == null ? profile.Launcher : IniDocument.Parse(launcher.Text),
                    Installer = installer == null ? profile.Installer : IniDocument.Parse(installer.Text),
                    Metadata = metadata == null ? profile.Metadata : IniDocument.Parse(metadata.Text) };
            }
            if (profile != null && authoring.Targets.Any(t => t != OutputMode.Standard))
            {
                if (profile.Launcher.GetValue("Launch", "WaitForProgram")?.Equals("false", StringComparison.OrdinalIgnoreCase) == true)
                    foreach (var custom in snapshot.Documents.Where(document => document.RelativePath.Equals(PafLayout.LauncherCustomPath, StringComparison.OrdinalIgnoreCase)))
                    {
                        if (RuntimeSourcePolicy.Validate(custom, snapshot.Approvals, snapshot.Documents).Any(diagnostic => diagnostic.Severity == BuildDiagnosticSeverity.Error)) continue;
                        var resolved = RuntimeSourcePolicy.Resolve(custom, snapshot.Approvals, snapshot.Documents);
                        if (resolved.Contains("${SegmentPost", StringComparison.Ordinal) || resolved.Contains("${SegmentUnload}", StringComparison.Ordinal))
                            diagnostics.Add(new("WaitForProgramCustomUnsafe", BuildDiagnosticSeverity.Error,
                                "Captured post-launch hooks or recovery finalization require WaitForProgram=true.", custom.RelativePath));
                    }
                diagnostics.AddRange(PortableCompilerInputPolicy.Validate(profile.Metadata?.Serialize() ?? "", profile.Installer.Serialize(), authoring.PackageKind));
                foreach (var asset in profile.Assets)
                {
                    var path = Path.GetFullPath(Path.Combine(snapshot.SourceRoot, asset.RelativePath));
                    if (Path.IsPathRooted(asset.RelativePath) || !InputRules.IsWithin(path, snapshot.SourceRoot)) throw new UserInputException("Profile assets must stay inside the application folder.");
                    AddFile(path, "Asset", asset.Sha256);
                }
                foreach (var diagnostic in PortableProfileValidator.Validate(profile))
                    diagnostics.Add(new(diagnostic.Code, (BuildDiagnosticSeverity)diagnostic.Severity, diagnostic.Message, diagnostic.DocumentPath,
                        Effect: diagnostic.Code == "GuardSettingOverride" ? BuildDiagnosticEffect.Overridden : null));
            }
            if (authoring.PackageKind != PortablePackageKind.Application)
            {
                if (metadata == null || string.IsNullOrWhiteSpace(IniDocument.Parse(metadata.Text).GetValue("Details", "PluginName"))) throw new UserInputException("Plugin output requires authored App/AppInfo/plugininstaller.ini with [Details] PluginName.");
                var pluginType = IniDocument.Parse(metadata.Text).GetValue("Details", "PluginType") ?? "App";
                if (!pluginType.Equals(authoring.PackageKind == PortablePackageKind.CommonFilesPlugin ? "CommonFiles" : "App", StringComparison.Ordinal)) throw new UserInputException("The selected package kind must match plugininstaller.ini PluginType (App or CommonFiles).");
            }
            if (authoring.LaunchKind != ProjectLaunchKind.Application && authoring.Targets.Any(t => t != OutputMode.Standard))
                diagnostics.Add(new("PreflightOnlyUpgradeScope", BuildDiagnosticSeverity.Warning, "This component or profile-defined target has no selected source executable. The upgrade gate validates the destination only; close the receiving application before installation. External host quiescence is not inferred.", Effect: BuildDiagnosticEffect.ReviewRequired));
            if (authoring.Targets.Any(t => t != OutputMode.Standard) && Directory.Exists(Path.Combine(snapshot.SourceRoot, "Other", "Source", "AppWrap")))
            {
                BrandingRecipe.ValidateRefreshConflicts(snapshot.SourceRoot, Path.Combine(baseDirectory, "third_party", "portableapps"), token);
                diagnostics.Add(new("PriorRecipePreserved", BuildDiagnosticSeverity.Information, "Prior Other/Source/AppWrap bytes are retained under Other/Source/AppWrapHistory in the output. Exact manifest-owned generated files are refreshed; unrelated top-level and nested entries remain in place. Modified/unowned filename conflicts refuse replacement.", "Other/Source/AppWrap", Effect: BuildDiagnosticEffect.Overridden));
            }
            if (authoring.Targets.Any(t => t != OutputMode.Standard))
                foreach (var diagnostic in PafValidator.Validate(snapshot.SourceRoot, project, snapshot.Documents.ToDictionary(d => d.RelativePath, d => d.Text, StringComparer.OrdinalIgnoreCase))
                    .Where(d => !((authoring.LaunchKind == ProjectLaunchKind.DataOnly || authoring.SourceKind == ProjectSourceKind.RawApplicationFolder && authoring.PortableExecutionKind != PortableExecutionKind.Pal) && d.FilePath.StartsWith(PafLayout.LauncherDirectory, StringComparison.OrdinalIgnoreCase))))
                    diagnostics.Add(new(diagnostic.Code, (BuildDiagnosticSeverity)diagnostic.Severity, diagnostic.Message, diagnostic.FilePath, Hint: diagnostic.Hint));
            foreach (var mode in authoring.Targets)
            {
                token.ThrowIfCancellationRequested();
                if (!authoring.OutputPaths.TryGetValue(mode, out var output)) { diagnostics.Add(new("OutputRequired", BuildDiagnosticSeverity.Error, "Choose an output destination for " + mode)); continue; }
                var input = new AppWrapInput(snapshot.SourceRoot, project.Name, authoring.AppVersion, authoring.MainExecutable,
                    authoring.CreateStartMenuShortcut, authoring.CreateDesktopShortcut, output, mode,
                    ResolveImage(project.IconPath), ResolveImage(project.SidebarImagePath), authoring.StandardOptions,
                    mode == OutputMode.Standard ? null : profile, authoring.SourceKind, snapshot.Documents,
                    authoring.StandardSetup, scratch, snapshot.Approvals, ResolveImage(authoring.SetupIconPath), authoring.LaunchKind, authoring.PackageKind);
                InputRules.Validate(input);
                string? effectivePortableMetadata = null;
                if (mode != OutputMode.Standard)
                {
                    var previous = Path.Combine(snapshot.SourceRoot, authoring.PackageKind == PortablePackageKind.Application ? PafLayout.AppInfoPath : "App/AppInfo/plugininstaller.ini");
                    var effectiveInfo = PortableAppsGenerator.Generate(input, File.Exists(previous) ? PortableCompilerInputs.ReadIni(previous) : null);
                    effectivePortableMetadata = effectiveInfo;
                    var effectiveInstaller = input.Profile == null ? UpgradeGuardGenerator.InstallerSettings : InstallerDocumentMerger.Merge(UpgradeGuardGenerator.InstallerSettings, input.Profile.Installer);
                    diagnostics.AddRange(PortableCompilerInputPolicy.ValidatePackage(snapshot.SourceRoot, effectiveInfo, effectiveInstaller, authoring.PackageKind, PortableAppsGenerator.PackageId(input)));
                }
                if (CompilerPathBudget.Validate(input, scratch, inputs.Count, effectivePortableMetadata) is { } pathDiagnostic) diagnostics.Add(pathDiagnostic);
                if (IsProtectedDestination(output)) throw new UserInputException("Choose an output outside protected Windows and program installation folders.");
                if (authoring.LaunchKind == ProjectLaunchKind.Application && authoring.SourceKind == ProjectSourceKind.ExistingPafProject && !InputRules.IsWithin(Path.Combine(snapshot.SourceRoot, authoring.MainExecutable), Path.Combine(snapshot.SourceRoot, "App")))
                    throw new UserInputException("Choose the application's executable inside the existing PAF App folder; root launcher executables are generated outputs.");
                foreach (var owned in new[] { baseDirectory, stateDirectory, scratch })
                    if (Same(output, owned) || InputRules.IsWithin(output, owned) || (mode == OutputMode.PafPackage && InputRules.IsWithin(owned, output)))
                        throw new UserInputException("Save outputs outside AppWrap's own folders and scratch storage.");
                if (mode != OutputMode.PafPackage && Directory.Exists(output)) throw new UserInputException("Choose a file destination for installer output.");
                inputs.Add(input);
                if (mode != OutputMode.Standard)
                {
                    var authoredHooks = snapshot.Documents.Where(d => d.RelativePath.Equals(PafLayout.InstallerCustomPath, StringComparison.OrdinalIgnoreCase) || d.RelativePath.Equals(RuntimeSourcePolicy.PluginInstallerPath, StringComparison.OrdinalIgnoreCase)).ToArray();
                    if (authoredHooks.Select(d => OwnedGuardSource.UserSource(input, d).Source.Text).Where(t => !string.IsNullOrWhiteSpace(t)).Distinct(StringComparer.Ordinal).Count() > 1)
                        diagnostics.Add(new("ConflictingInstallerHooks", BuildDiagnosticSeverity.Error, "The app and plugin installer hooks contain different runtime code. Keep one canonical hook or reconcile their exact drafts explicitly."));
                    foreach (var hook in snapshot.Documents.Where(d => d.RelativePath.Equals(PafLayout.InstallerCustomPath, StringComparison.OrdinalIgnoreCase) || d.RelativePath.Equals(RuntimeSourcePolicy.PluginInstallerPath, StringComparison.OrdinalIgnoreCase)))
                        diagnostics.AddRange(OwnedGuardSource.Validate(input, hook));
                }
                if (mode == OutputMode.PafPackage)
                {
                    var identity = FolderOutputIdentity.Capture(output); outputs.Add(new(output, identity.Exists, true, identity.Hash, 0));
                }
                else
                {
                    var identity = OutputIdentity.Capture(output); outputs.Add(new(output, identity.Exists, false, identity.Hash, identity.Bytes));
                }
                if (outputs[^1].Exists) diagnostics.Add(new("OutputReplacementReview", BuildDiagnosticSeverity.Warning, "Review replacement of the existing output; its identity is pinned to this plan.", output, Effect: BuildDiagnosticEffect.ReviewRequired));
                if (mode == OutputMode.Standard)
                {
                    diagnostics.AddRange(StandardSetupSourcePolicy.Validate(input));
                    foreach (var compilerInput in StandardSetupSourcePolicy.CompilerInputReferences(input)) ValidateCompilerInput(input.SourceFolder, compilerInput, token);
                    AddFile(Path.Combine(baseDirectory, "third_party", "innosetup", "ISCC.exe"), "Tool", "E0F9F1DC32032650C6629F6DEE41EB6D20BA140E4E3C07C25D8A24F9BA781644");
                    _ = InnoSetupGenerator.Generate(input, "CAPTURED_PAYLOAD", "CAPTURED_OUTPUT");
                }
                else
                {
                    AddFile(Path.Combine(baseDirectory, "third_party", "portableapps", "AppWrapPackagingBuilder.exe"), "Tool", "4ABA8A238B159AD4E29DF0DF513F8EDC8ABA77C8BEC5F4B170601CA77B42DE36");
                    AddFile(Path.Combine(baseDirectory, "third_party", "portableapps", "App", "installer", "PortableApps.comInstaller.nsi"), "Tool", PinnedInstallerTemplate.OriginalSha256);
                    if (profile?.ExecutionKind == PortableExecutionKind.Pal)
                    {
                        AddFile(Path.Combine(baseDirectory, "third_party", "pal", "App", "NSIS", "makensis.exe"), "Tool", EngineLock.Pinned.NsisSha256);
                        AddFile(Path.Combine(baseDirectory, "third_party", "pal", "App", "NSIS", "Plugins", "System.dll"), "Tool");
                    }
                    _ = PortableAppsGenerator.Generate(input, metadata?.Text);
                    _ = UpgradeGuardGenerator.Generate(input, PortableBuild.PafGuardHelperPath);
                    if (input.SourceKind == ProjectSourceKind.RawApplicationFolder && input.Profile?.ExecutionKind != PortableExecutionKind.Pal && input.LaunchKind == ProjectLaunchKind.Application)
                        _ = LaunchShimGenerator.Generate(input, "CAPTURED_LAUNCHER.exe", "CAPTURED_ICON.ico");
                    if (input.LaunchKind != ProjectLaunchKind.DataOnly) _ = PortableAppsGenerator.LauncherFileName(input);
                    if (profile?.ExecutionKind == PortableExecutionKind.Pal) _ = PortableLauncherGenerator.Generate(input, profile);
                    else if (input.SourceKind == ProjectSourceKind.ExistingPafProject && input.LaunchKind == ProjectLaunchKind.Application)
                    {
                        var launcherPath = Path.Combine(snapshot.SourceRoot, PortableAppsGenerator.LauncherFileName(input)); InputRules.SafePath(launcherPath);
                        if (!File.Exists(launcherPath)) throw new UserInputException("This existing PAF has no declared prebuilt root launcher. Select Configure portability with a real PAL profile, or supply the existing root launcher.");
                        diagnostics.Add(new("RetainedExistingLauncher", BuildDiagnosticSeverity.Information, "The existing root launcher is retained without recompilation. Its current INI/runtime behavior remains effective; switching off PAL compilation does not erase existing launcher behavior.", launcherPath, Effect: BuildDiagnosticEffect.Used));
                    }
                }
                foreach (var image in new[] { input.LauncherIconPath, input.SetupIconPath, input.SidebarImagePath }.Where(s => !string.IsNullOrEmpty(s))) AddFile(image!, "Image", maxBytes: 32 * 1024 * 1024);
            }
            foreach (var toolDirectory in inputs.Select(i => i.Mode == OutputMode.Standard ? "innosetup" : "portableapps").Concat(profile?.ExecutionKind == PortableExecutionKind.Pal ? ["pal"] : Array.Empty<string>()).Distinct())
            {
                var path = Path.Combine(baseDirectory, "third_party", toolDirectory); var tree = SourceSnapshot.Compute(path, token);
                if (tree.Truncated || tree.Sha256 == null) throw new UserInputException("Local backend exceeds capture bounds: " + path);
                identities.Add(new(path, tree.Sha256, tree.TotalBytes, "ToolTree"));
            }
            if (outputs.Select(o => Path.GetFullPath(o.Path)).Distinct(StringComparer.OrdinalIgnoreCase).Count() != outputs.Count) throw new UserInputException("Each output needs a different destination.");
            if (outputs.Count > 1 && outputs.Any(o => o.IsDirectory)) throw new UserInputException("Build PAF folder exports separately from paired installers.");
            if (outputs.Count > 1 && outputs.Select(o => Path.GetDirectoryName(Path.GetFullPath(o.Path))).Distinct(StringComparer.OrdinalIgnoreCase).Count() != 1) throw new UserInputException("Save paired installers in the same destination folder.");
            var source = SourceSnapshot.Compute(snapshot.SourceRoot, token);
            if (source.Truncated || source.Sha256 == null) throw new UserInputException("The source folder exceeds the supported capture limits.");
            identities.Add(new(snapshot.SourceRoot, source.Sha256, source.TotalBytes, "SourceTree"));
            if (!string.IsNullOrWhiteSpace(authoring.PolicyPath))
            {
                var path = Path.IsPathRooted(authoring.PolicyPath) ? authoring.PolicyPath : ProjectStore.ResolveStoredPath(snapshot.Root, authoring.PolicyPath);
                AddFile(path, "Policy", maxBytes: 1_000_000);
                diagnostics.AddRange(OrganizationBuildPolicy.Parse(File.ReadAllText(path)).Validate(snapshot, inputs, source.TotalBytes));
            }
            if (authoring.SourceKind == ProjectSourceKind.ExistingPafProject && metadata == null && !File.Exists(Path.Combine(snapshot.SourceRoot, authoring.PackageKind == PortablePackageKind.Application ? PafLayout.AppInfoPath : "App/AppInfo/plugininstaller.ini"))) throw new UserInputException("Existing PAF projects require their appinfo.ini or declared plugininstaller.ini metadata.");
        }
        catch (Exception ex) when (ex is UserInputException or IOException or UnauthorizedAccessException or ArgumentException)
        { diagnostics.Add(new("PreflightValidation", BuildDiagnosticSeverity.Error, ex.Message)); }
        if (diagnostics.Any(d => d.Severity == BuildDiagnosticSeverity.Error)) return new(null, diagnostics.AsReadOnly());
        var hash = Hash(snapshot.Revision + JsonSerializer.Serialize(identities) + JsonSerializer.Serialize(outputs) + scratch);
        return new(new(snapshot, inputs, identities, outputs, diagnostics, hash, scratch), diagnostics.AsReadOnly());

        string? ResolveImage(string? path) => string.IsNullOrWhiteSpace(path) ? null : Path.IsPathRooted(path) ? path : ProjectStore.ResolveStoredPath(snapshot.SourceRoot, path);
        void AddFile(string path, string purpose, string? pin = null, long maxBytes = 256 * 1024 * 1024)
        {
            path = Path.GetFullPath(path); InputRules.SafePath(path);
            if (identities.Any(i => Same(i.Path, path))) return;
            if (!File.Exists(path)) throw new UserInputException("Required local file is missing: " + path);
            var bytes = new FileInfo(path).Length; if (bytes > maxBytes) throw new UserInputException("Local input exceeds its size limit: " + path);
            using var stream = File.OpenRead(path);
            if (stream.Length > maxBytes) throw new UserInputException("Local input changed beyond its size limit: " + path);
            bytes = stream.Length;
            var hash = Convert.ToHexString(SHA256.HashDataAsync(stream, token).GetAwaiter().GetResult());
            if (pin != null && !hash.Equals(pin, StringComparison.OrdinalIgnoreCase)) throw new UserInputException("Required local tool differs from its pinned version: " + path);
            identities.Add(new(path, hash, bytes, purpose));
            if (purpose == "Image")
            {
                try { _ = Imaging.ImageAssets.RunOnStaAsync(() => Imaging.ImageAssets.Load(path), token).GetAwaiter().GetResult(); }
                catch (Exception error) when (error is IOException or NotSupportedException or FormatException or ArgumentException)
                { throw new UserInputException("The selected image cannot be decoded within supported dimensions: " + Path.GetFileName(path) + ". " + error.Message); }
            }
        }
    }
    private static void ValidateDocuments(ProjectSnapshot snapshot, List<BuildDiagnostic> diagnostics)
    {
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase); var ids = new HashSet<string>(StringComparer.Ordinal);
        if (snapshot.Authoring.SourceKind == ProjectSourceKind.ExistingPafProject && snapshot.Authoring.Targets.Any(t => t != OutputMode.Standard))
            foreach (var relative in new[] { PafLayout.LauncherCustomPath, PafLayout.InstallerCustomPath, "Other/Source/PortableApps.comInstallerPluginCustom.nsh" })
            {
                var path = Path.Combine(snapshot.SourceRoot, relative); InputRules.SafePath(path);
                if (File.Exists(path) && !snapshot.Documents.Any(d => d.RelativePath.Equals(relative, StringComparison.OrdinalIgnoreCase)))
                    diagnostics.Add(new("UncapturedRuntimeSource", BuildDiagnosticSeverity.Error, "Open this existing compiler consumer as a captured project document before building.", relative));
            }
        foreach (var document in snapshot.Documents)
        {
            var full = Path.GetFullPath(Path.Combine(snapshot.SourceRoot, document.RelativePath));
            InputRules.SafePath(full);
            if (!ids.Add(document.Id) || !seen.Add(full) || Path.IsPathRooted(document.RelativePath) || !InputRules.IsWithin(full, snapshot.SourceRoot)
                || !PafLayout.ToDisplayPath(document.RelativePath).Equals(PafLayout.ToDisplayPath(Path.GetRelativePath(snapshot.SourceRoot, full)), StringComparison.OrdinalIgnoreCase)) throw new UserInputException("Project document identifiers and normalized relative paths must be unique and bounded.");
            if (Encoding.UTF8.GetByteCount(document.Text) > 1_000_000) throw new UserInputException("Authoring document exceeds 1 MB: " + document.RelativePath);
            if (document.RelativePath.EndsWith(".nsh", StringComparison.OrdinalIgnoreCase) || document.RelativePath.EndsWith(".nsi", StringComparison.OrdinalIgnoreCase))
            {
                if (!snapshot.Authoring.Targets.Any(t => t != OutputMode.Standard)) continue;
                if (document.RelativePath.Equals(PafLayout.InstallerCustomPath, StringComparison.OrdinalIgnoreCase) || document.RelativePath.Equals(RuntimeSourcePolicy.PluginInstallerPath, StringComparison.OrdinalIgnoreCase)) continue; // Validated below with exact owned-prefix recognition and actual target identity.
                if (!document.RelativePath.Equals(PafLayout.LauncherCustomPath, StringComparison.OrdinalIgnoreCase))
                {
                    diagnostics.Add(new("SourceExportOnly", BuildDiagnosticSeverity.Information, "This original source document is retained for source export; only literal captured references from supported canonical consumers can compile it.", document.RelativePath, Effect: BuildDiagnosticEffect.UnsupportedForTarget));
                    continue;
                }
                if (snapshot.Authoring.PortableExecutionKind != PortableExecutionKind.Pal)
                {
                    diagnostics.Add(new("InactiveLauncherSource", BuildDiagnosticSeverity.Information, "Launcher custom source is retained without compilation because Configure portability is off.", document.RelativePath, Effect: BuildDiagnosticEffect.UnsupportedForTarget)); continue;
                }
                diagnostics.AddRange(RuntimeSourcePolicy.Validate(document, snapshot.Approvals, snapshot.Documents));
            }
        }
    }
    internal static string Hash(string text) => Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text)));
    private static void ValidateCompilerInput(string root, CompilerInputReference reference, CancellationToken token)
    {
        var relative = reference.RelativePath;
        var normalized = relative.Replace('\\', Path.DirectorySeparatorChar);
        var directory = Path.GetDirectoryName(normalized) ?? ""; var pattern = Path.GetFileName(normalized);
        if (directory.IndexOfAny(['*', '?']) >= 0) throw new UserInputException("Compiler input wildcard directories are not supported; choose an explicit captured directory.");
        var full = Path.GetFullPath(Path.Combine(root, normalized)); InputRules.SafePath(Path.Combine(root, directory));
        if (!InputRules.IsWithin(full, root)) throw new UserInputException("Compiler input escaped the captured application folder.");
        var entries = 0;
        bool Match(string folder, int depth)
        {
            if (!Directory.Exists(folder)) return false;
            if (depth > 40) throw new UserInputException("Compiler input search exceeds the supported depth.");
            foreach (var entry in Directory.EnumerateFileSystemEntries(folder))
            {
                token.ThrowIfCancellationRequested(); if (++entries > 50000) throw new UserInputException("Compiler input search exceeds 50,000 entries."); InputRules.SafePath(entry);
                if (Directory.Exists(entry)) { if (reference.Recursive && Match(entry, depth + 1)) return true; }
                else if (System.IO.Enumeration.FileSystemName.MatchesSimpleExpression(pattern == "*.*" ? "*" : pattern, Path.GetFileName(entry), true)) return true;
            }
            return false;
        }
        if (!Match(Path.Combine(root, directory), 0) && !reference.Optional)
            throw new UserInputException("A declared compiler input is missing from the captured application folder: " + relative);
    }
    internal static bool Same(string left, string right) => Path.GetFullPath(left).Equals(Path.GetFullPath(right), StringComparison.OrdinalIgnoreCase);
    public static bool IsProtectedDestination(string path)
    {
        var full = Path.GetFullPath(path);
        if (Same(full, Path.GetPathRoot(full)!)) return true;
        foreach (var special in new[] { Environment.SpecialFolder.Windows, Environment.SpecialFolder.ProgramFiles, Environment.SpecialFolder.ProgramFilesX86, Environment.SpecialFolder.System, Environment.SpecialFolder.SystemX86 })
        {
            var root = Environment.GetFolderPath(special);
            if (root.Length != 0 && (Same(full, root) || InputRules.IsWithin(full, root))) return true;
        }
        var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        return home.Length != 0 && Same(full, home);
    }
}
