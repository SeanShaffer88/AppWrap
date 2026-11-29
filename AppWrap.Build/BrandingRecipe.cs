using AppWrap.Core;
using AppWrap.Core.Projects;
using AppWrap.Generators;
using System.Text.Json;
using System.Text;

namespace AppWrap.Build;

public sealed record RecipeGuardInput(string AppName, string AppVersion, string MainExecutable, ProjectSourceKind SourceKind, string AppID,
    ProjectLaunchKind LaunchKind = ProjectLaunchKind.Application, PortablePackageKind PackageKind = PortablePackageKind.Application);
public sealed record RecipeFile(string Path, string Sha256, long Bytes);
public sealed record OfflineBrandingRecipe(int Schema, string BackendVersion, string BackendArchiveSha256,
    string BackendKind, string TemplatePatchVersion, RecipeGuardInput GuardInput, IReadOnlyList<RecipeFile> BackendFiles, IReadOnlyList<RecipeFile> PackageFiles,
    string IconPath, string SidebarPath, IReadOnlyList<ProjectDocumentDraft>? AuthoringDocuments = null);

/// <summary>Offline compile of an existing canonical PAF tree. Recipes cannot select executables or shell commands.</summary>
public static class BrandingRecipe
{
    public const string RecipeRelativePath = "Other/Source/AppWrap/recipe.json";
    public const string BrandingRelativePath = "Other/Source/AppWrap/Branding";
    public const string BackendVersion = "3.9.24";
    public const int MaximumRecipeBytes = 16 * 1024 * 1024;
    public const string ArchiveSha256 = "7EF6E2758CB578843D767FB5FAFDBDE8BF872B84F0ACD6E64F18AFBB05C04F00";
    private static readonly JsonSerializerOptions JsonOptions = new() { WriteIndented = true, PropertyNameCaseInsensitive = false, MaxDepth = 32 };

    /// <summary>The pinned wizard copies these private-clone files into package-local source, replacing stock artwork.</summary>
    public static void ApplyToPrivateBackend(AppWrapInput input, string privateBackend)
    {
        InputRules.SafePath(privateBackend);
        var target = Path.Combine(privateBackend, "App", "installer"); InputRules.SafePath(target);
        if (!Directory.Exists(target)) throw new UserInputException("The private packaging backend is incomplete.");
        // These input paths have already been rewritten to immutable captured conversions.
        File.Copy(input.SetupIconPath ?? input.LauncherIconPath ?? throw new UserInputException("Capture branding before preparing the backend."), Path.Combine(target, "PortableApps.comInstaller.ico"), true);
        File.Copy(input.SidebarImagePath ?? throw new UserInputException("Capture installer artwork before preparing the backend."), Path.Combine(target, "PortableApps.comInstaller.bmp"), true);
    }

    public static async Task<string> ExportAsync(string package, AppWrapInput input, string baseDirectory, CancellationToken token, bool writeRecipe = true)
    {
        InputRules.SafePath(package);
        var backend = Path.Combine(baseDirectory, "third_party", "portableapps");
        VerifyBackendPin(backend);
        var root = Path.Combine(package, "Other", "Source", "AppWrap");
        var canonicalRoot = root;
        Dictionary<string, string>? previousOwnership = null;
        if (Directory.Exists(root))
        {
            previousOwnership = ReadRefreshOwnership(root);
            var history = Path.Combine(package, "Other", "Source", "AppWrapHistory", Guid.NewGuid().ToString("N"));
            CopyTree(root, history, token);
            root = Path.Combine(package, "Other", "Source", ".appwrap-export-" + Guid.NewGuid().ToString("N"));
        }
        Directory.CreateDirectory(root);
        try
        {
        await BrandingReceiptEncoding.WriteAsync(Path.Combine(root, "authoring-documents.json"), input.AuthoredDocuments ?? [], token).ConfigureAwait(false);
        var assets = Path.Combine(root, "Branding"); Directory.CreateDirectory(assets);
        var icon = input.SetupIconPath ?? input.LauncherIconPath ?? throw new UserInputException("Capture branding before exporting a recipe.");
        File.Copy(icon, Path.Combine(assets, "setup.ico"));
        File.Copy(input.SidebarImagePath ?? throw new UserInputException("Capture installer artwork before exporting a recipe."), Path.Combine(assets, "sidebar.bmp"));
        var menu = Path.Combine(package, "App", "AppInfo");
        foreach (var file in Directory.EnumerateFiles(menu).Where(p => Path.GetFileName(p).StartsWith("appicon", StringComparison.OrdinalIgnoreCase)))
            File.Copy(file, Path.Combine(assets, Path.GetFileName(file)));
        // Retain the exact customized template/wizard and their notices. The recipe pins the
        // complete locally prepared backend including compiler/includes/plugins; no downloads occur.
        var source = Path.Combine(root, "BuilderSource"); Directory.CreateDirectory(source);
        CopyTree(Path.Combine(backend, "Other"), Path.Combine(source, "Other"), token);
        CopyTree(Path.Combine(backend, "App", "installer"), Path.Combine(source, "App", "installer"), token);
        File.Copy(Path.Combine(backend, "provenance.json"), Path.Combine(source, "provenance.json"));
        var template = Path.Combine(source, "App", "installer", "PortableApps.comInstaller.nsi");
        File.Copy(template, template + ".upstream");
        PinnedInstallerTemplate.Apply(source);
        await File.WriteAllTextAsync(Path.Combine(root, "README.txt"),
            "AppWrap offline canonical PAF build recipe, schema 1.\r\n" +
            "The official 3.9.24 wizard replaces/deletes package-local ICO/BMP files. Artwork is retained under Branding.\r\n" +
            "AppWrap compiles this existing tree using a private copy of its exact pinned modified builder and applies the retained artwork there. No wrapping or network acquisition occurs.\r\n" +
            "Use AppWrap's compile-recipe command with the externally reviewed recipe SHA-256 and local source approvals. Source validation is mandatory.\r\n" +
            "All backend bytes, source, configuration and artwork are hash-pinned. Compiler timestamps may prevent byte-identical EXEs.\r\n" +
            "BuilderSource retains exact installer/wizard source and licenses; backend compiler/plugin notices remain in the offline AppWrap distribution.\r\n", new UTF8Encoding(false), token).ConfigureAwait(false);
        if (previousOwnership != null)
        {
            foreach (var generated in Inventory(root, token))
            {
                var target = Path.Combine(canonicalRoot, generated.Path); InputRules.SafePath(target);
                if (File.Exists(target) && (!previousOwnership.TryGetValue(generated.Path, out var expected) || !OutputIdentity.HashFile(target).Equals(expected, StringComparison.OrdinalIgnoreCase)))
                    throw new UserInputException("A generated recipe file conflicts with unowned or edited source: Other/Source/AppWrap/" + generated.Path + ". Preserve or rename that file explicitly before rebuilding.");
            }
            foreach (var generated in Inventory(root, token))
            {
                var target = Path.Combine(canonicalRoot, generated.Path); Directory.CreateDirectory(Path.GetDirectoryName(target)!);
                File.Copy(Path.Combine(root, generated.Path), target, overwrite: true);
            }
            Directory.Delete(root, recursive: true); root = canonicalRoot;
            foreach (var name in new[] { "recipe.json", "source-manifest.json" })
            { var old = Path.Combine(root, name); if (File.Exists(old)) { if (!previousOwnership.TryGetValue(name, out var expected) || OutputIdentity.HashFile(old) != expected) throw new UserInputException("The prior recipe receipt changed during regeneration."); File.Delete(old); } }
        }
        if (!writeRecipe)
        {
            await File.AppendAllTextAsync(Path.Combine(root, "README.txt"), "This compiled artifact carries source/artwork evidence only. Its generated-source mutation prevents claiming that this installed tree has an executable full-package recipe. Export PAF Package for that route.\r\n", token).ConfigureAwait(false);
            var manifest = Path.Combine(root, "source-manifest.json");
            await BrandingReceiptEncoding.WriteAsync(manifest, new
            {
                schemaVersion = 1, executableRecipe = false,
                reason = "The compiled installer wizard mutates generated source; this source/artwork receipt is not an executable full-package recipe.",
                receiptExcluded = "source-manifest.json", backendVersion = BackendVersion, backendArchiveSha256 = ArchiveSha256,
                templatePatchVersion = PinnedInstallerTemplate.PatchVersion,
                backendFiles = Inventory(backend, token), retainedSourceAndBrandingFiles = Inventory(root, token)
            }, token).ConfigureAwait(false);

            return manifest;
        }
        var recipe = new OfflineBrandingRecipe(1, BackendVersion, ArchiveSha256, "AppWrap private modified PortableApps.com builder", PinnedInstallerTemplate.PatchVersion,
            new RecipeGuardInput(input.AppName, input.AppVersion, input.MainExecutable, input.SourceKind, PortableAppsGenerator.PackageId(input), input.LaunchKind, input.PackageKind),
            Inventory(backend, token), Inventory(package, token), BrandingRelativePath + "/setup.ico", BrandingRelativePath + "/sidebar.bmp", input.AuthoredDocuments?.ToArray());
        var path = Path.Combine(package, RecipeRelativePath);
        await BrandingReceiptEncoding.WriteAsync(path, recipe, token).ConfigureAwait(false);
        return path;
        }
        catch (Exception error)
        {
            OperationCleanup.Attach(error, new("Retained", [root], ["Partial branding/source export remains inside the owned package stage; no complete recipe was published."]));
            throw;
        }
    }

    internal static Dictionary<string, string> ReadRefreshOwnership(string root)
    {
        try
        {
        var recipe = Path.Combine(root, "recipe.json"); var manifest = Path.Combine(root, "source-manifest.json");
        var receipt = File.Exists(recipe) ? recipe : manifest;
        InputRules.SafePath(receipt);
        if (!File.Exists(receipt) || new FileInfo(receipt).Length > MaximumRecipeBytes) throw new UserInputException("Existing Other/Source/AppWrap requires its bounded recipe/source manifest before generated files can be refreshed; export to a new source tree or resolve the namespace explicitly.");
        using var json = JsonDocument.Parse(File.ReadAllText(receipt));
        var isRecipe = receipt == recipe;
        if (!json.RootElement.TryGetProperty(isRecipe ? "PackageFiles" : "retainedSourceAndBrandingFiles", out var entries) || entries.ValueKind != JsonValueKind.Array || entries.GetArrayLength() > 50000) throw new UserInputException("The prior recipe ownership manifest is invalid.");
        var result = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var entry in entries.EnumerateArray())
        {
            var path = entry.GetProperty("Path").GetString() ?? ""; var hash = entry.GetProperty("Sha256").GetString() ?? "";
            if (isRecipe) { const string prefix = "Other/Source/AppWrap/"; if (!path.StartsWith(prefix, StringComparison.Ordinal)) continue; path = path[prefix.Length..]; }
            var absolute = Path.GetFullPath(Path.Combine(root, path));
            if (!InputRules.IsWithin(absolute, root) || Path.IsPathRooted(path) || hash.Length != 64 || !hash.All(Uri.IsHexDigit) || !result.TryAdd(path, hash)) throw new UserInputException("The prior recipe ownership manifest has unsafe or duplicate paths.");
        }
        result[Path.GetFileName(receipt)] = OutputIdentity.HashFile(receipt);
        return result;
        }
        catch (Exception error) when (error is JsonException or InvalidOperationException or KeyNotFoundException or ArgumentException)
        { throw new UserInputException("The prior AppWrap recipe/source ownership manifest is invalid: " + error.Message); }
    }

    internal static void ValidateRefreshConflicts(string package, string backend, CancellationToken token)
    {
        var root = Path.Combine(package, "Other", "Source", "AppWrap"); var ownership = ReadRefreshOwnership(root);
        var paths = new List<string> { "authoring-documents.json", "README.txt", "BuilderSource/provenance.json", "BuilderSource/appwrap-template-patch.json", "BuilderSource/App/installer/PortableApps.comInstaller.nsi.upstream", "Branding/setup.ico", "Branding/sidebar.bmp" };
        paths.AddRange(new[] { "appicon.ico", "appicon_16.png", "appicon_32.png", "appicon_75.png", "appicon_128.png", "appicon_256.png" }.Select(p => "Branding/" + p));
        foreach (var relative in new[] { "Other", "App/installer" })
            if (Directory.Exists(Path.Combine(backend, relative))) paths.AddRange(Inventory(Path.Combine(backend, relative), token).Select(f => "BuilderSource/" + relative + "/" + f.Path));
        var icons = Path.Combine(package, "App", "AppInfo");
        if (Directory.Exists(icons)) paths.AddRange(Directory.EnumerateFiles(icons).Where(p => Path.GetFileName(p).StartsWith("appicon", StringComparison.OrdinalIgnoreCase)).Select(p => "Branding/" + Path.GetFileName(p)));
        foreach (var relative in paths.Distinct(StringComparer.OrdinalIgnoreCase))
        {
            token.ThrowIfCancellationRequested(); var path = Path.Combine(root, relative); InputRules.SafePath(path);
            if (Directory.Exists(path) || File.Exists(path) && (!ownership.TryGetValue(relative, out var expected) || !OutputIdentity.HashFile(path).Equals(expected, StringComparison.OrdinalIgnoreCase)))
                throw new UserInputException("Generated recipe refresh conflicts with unowned/edited source at Other/Source/AppWrap/" + relative + ". Rename or resolve this exact file before building; prior bytes will not be replaced.");
        }
    }

    /// <summary>Requires an independently reviewed recipe hash AND the caller's normal closed-source validation; neither grants trust by loading JSON.</summary>
    internal static async Task<string> CompileAsync(string recipePath, string expectedRecipeSha256, string baseDirectory, string ownedStage,
        Func<string, CancellationToken, Task> validateCapturedPackage, CancellationToken token, string? evidenceStateDirectory = null)
    {
        ArgumentNullException.ThrowIfNull(validateCapturedPackage); token.ThrowIfCancellationRequested();
        InputRules.SafePath(recipePath); InputRules.SafePath(ownedStage);
        if (string.IsNullOrWhiteSpace(expectedRecipeSha256) || expectedRecipeSha256.Length != 64 || !expectedRecipeSha256.All(Uri.IsHexDigit))
            throw new UserInputException("The offline recipe does not match the reviewed SHA-256. Review it again before compilation.");
        if (new FileInfo(recipePath).Length > MaximumRecipeBytes) throw new UserInputException("The offline recipe is too large.");
        // Read and hash the same bytes so a replacement between verification and parsing cannot rebind approval.
        byte[] recipeBytes;
        using (var stream = new FileStream(recipePath, FileMode.Open, FileAccess.Read, FileShare.Read))
        {
            if (stream.Length > MaximumRecipeBytes) throw new UserInputException("The offline recipe is too large.");
            BrandingAssets.VerifyOpenedFile(stream, recipePath);
            recipeBytes = new byte[checked((int)stream.Length)]; stream.ReadExactly(recipeBytes);
        }
        if (!string.Equals(Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(recipeBytes)), expectedRecipeSha256, StringComparison.OrdinalIgnoreCase))
            throw new UserInputException("The reviewed recipe changed while being captured.");
        var recipe = JsonSerializer.Deserialize<OfflineBrandingRecipe>(recipeBytes, JsonOptions) ?? throw new UserInputException("The offline recipe is empty.");
        if (recipe.Schema != 1 || recipe.GuardInput == null || recipe.TemplatePatchVersion != PinnedInstallerTemplate.PatchVersion || recipe.BackendVersion != BackendVersion || recipe.BackendArchiveSha256 != ArchiveSha256 ||
            recipe.IconPath != BrandingRelativePath + "/setup.ico" || recipe.SidebarPath != BrandingRelativePath + "/sidebar.bmp")
            throw new UserInputException("This recipe needs a different backend or schema. Use its matching offline AppWrap release.");
        var suffix = RecipeRelativePath.Replace('/', Path.DirectorySeparatorChar);
        var full = Path.GetFullPath(recipePath);
        if (!full.EndsWith(Path.DirectorySeparatorChar + suffix, StringComparison.OrdinalIgnoreCase))
            throw new UserInputException("Choose Other/Source/AppWrap/recipe.json inside an exported PAF package.");
        var package = full[..^(suffix.Length + 1)];
        var backend = Path.Combine(baseDirectory, "third_party", "portableapps"); VerifyBackendPin(backend);
        var scratch = Path.GetFullPath(ownedStage);
        if (!Directory.Exists(scratch) || InputRules.IsWithin(scratch, package) || InputRules.IsWithin(package, scratch) ||
            string.Equals(scratch, package, StringComparison.OrdinalIgnoreCase) || InputRules.IsWithin(scratch, backend) ||
            InputRules.IsWithin(backend, scratch) || string.Equals(scratch, Path.GetFullPath(backend), StringComparison.OrdinalIgnoreCase))
            throw new UserInputException("Choose an existing owned recipe workspace outside the package and installed backend boundaries.");
        MatchInventory(Inventory(backend, token), recipe.BackendFiles, "The offline backend differs from the exported recipe.");
        CompilerPathBudget.RequireRecipe(ownedStage, recipe.GuardInput, package);
        var stage = Path.Combine(ownedStage, "recipe-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(stage);
        try
        {
        await File.WriteAllTextAsync(Path.Combine(stage, ".appwrap-recipe"), expectedRecipeSha256.ToUpperInvariant(), token).ConfigureAwait(false);
        var captured = Path.Combine(stage, "package"); CopyTree(package, captured, token);
        await File.WriteAllBytesAsync(Path.Combine(captured, RecipeRelativePath), recipeBytes, token).ConfigureAwait(false);
        MatchInventory(Inventory(captured, token), recipe.PackageFiles, "The exported package changed. Re-export its offline recipe.");
        await validateCapturedPackage(captured, token).ConfigureAwait(false);
        var clone = Path.Combine(stage, "builder"); CopyTree(backend, clone, token);
        MatchInventory(Inventory(clone, token), recipe.BackendFiles, "The backend changed while being captured.");
        PinnedInstallerTemplate.Apply(clone);
        ApplyToPrivateBackend(new AppWrapInput(captured, "Recipe", "1", "unused.exe", false, false, "unused.exe",
            LauncherIconPath: Path.Combine(captured, recipe.IconPath), SidebarImagePath: Path.Combine(captured, recipe.SidebarPath)), clone);
        CompilerFailureEvidence.Register(stage, Path.Combine(captured, "Other", "Source", recipe.GuardInput.PackageKind == PortablePackageKind.Application ? "PortableApps.comInstaller.nsi" : "PortableApps.comInstallerPlugin.nsi"), Path.Combine(clone, "App", "installer", "PortableApps.comInstaller.nsi"));
        foreach (var hook in new[] { "PortableApps.comInstallerCustom.nsh", "PortableApps.comInstallerPluginCustom.nsh" })
        {
            var source = Path.Combine(captured, "Other", "Source", hook); if (File.Exists(source)) CompilerFailureEvidence.Register(stage, source, source);
        }
        PortableCompilerInputs.DeclareEvidence(captured, recipe.GuardInput.PackageKind, clone);
        var result = await ProcessRunner.RunAsync(Path.Combine(clone, "AppWrapPackagingBuilder.exe"), [captured], clone, token, environment: BuildProcessEnvironment.ForNsis(Path.Combine(clone, "App", "nsis"), stage)).ConfigureAwait(false);
        var artifacts = Directory.GetFiles(stage, "*.paf.exe", SearchOption.TopDirectoryOnly);
        if (result.ExitCode != 0 || artifacts.Length != 1)
            throw new BuildFailureException("The offline recipe could not compile the existing PAF package.", $"Builder exit code: {result.ExitCode}\n{result.Log}\nOwned recovery workspace: {stage}");
        return artifacts[0];
        }
        catch (Exception error)
        {
            if (error is BuildFailureException compilerFailure && evidenceStateDirectory != null) CompilerFailureEvidence.Preserve(evidenceStateDirectory, stage, compilerFailure);
            OperationCleanup.Attach(error, new("Retained", [stage], ["The offline recipe workspace is retained for the owning caller to recover or clean up."]));
            throw;
        }
    }

    public static IReadOnlyList<RecipeFile> Inventory(string root, CancellationToken token)
    {
        var files = new List<RecipeFile>(); long bytes = 0; int entries = 0;
        void Walk(string directory, int depth)
        {
            if (depth > 40) throw new UserInputException("The recipe tree is too deeply nested.");
            InputRules.SafePath(directory);
            foreach (var path in Directory.EnumerateFileSystemEntries(directory).Order(StringComparer.Ordinal))
            {
                token.ThrowIfCancellationRequested(); InputRules.SafePath(path);
                if (++entries > 50000) throw new UserInputException("The recipe tree exceeds its entry limit.");
                if (Directory.Exists(path)) { Walk(path, depth + 1); continue; }
                var relative = Path.GetRelativePath(root, path).Replace('\\', '/');
                if (relative.Equals(RecipeRelativePath, StringComparison.OrdinalIgnoreCase)) continue;
                var size = new FileInfo(path).Length; bytes += size;
                if (files.Count >= 50000 || bytes > 20L * 1024 * 1024 * 1024) throw new UserInputException("The recipe tree exceeds its safe inventory limit.");
                files.Add(new(relative, BrandingAssets.Hash(path, token), size));
            }
        }
        Walk(root, 0); return files.AsReadOnly();
    }
    private static void MatchInventory(IReadOnlyList<RecipeFile> actual, IReadOnlyList<RecipeFile>? expected, string message)
    {
        if (expected == null || expected.Count != actual.Count || !actual.OrderBy(f => f.Path, StringComparer.Ordinal)
            .SequenceEqual(expected.OrderBy(f => f.Path, StringComparer.Ordinal))) throw new UserInputException(message);
    }
    private static void VerifyBackendPin(string backend)
    {
        InputRules.SafePath(backend);
        var path = Path.Combine(backend, "provenance.json");
        if (!File.Exists(path) || new FileInfo(path).Length > 65536) throw new UserInputException("The offline backend provenance is missing.");
        using var document = JsonDocument.Parse(File.ReadAllText(path));
        if (document.RootElement.GetProperty("version").GetString() != BackendVersion || document.RootElement.GetProperty("archiveSha256").GetString() != ArchiveSha256)
            throw new UserInputException("The offline PortableApps backend pin does not match this AppWrap version.");
        if (!File.Exists(Path.Combine(backend, "AppWrapPackagingBuilder.exe")) || !File.Exists(Path.Combine(backend, "App", "nsis", "makensis.exe")))
            throw new UserInputException("The offline packaging backend is incomplete. Use a complete AppWrap distribution.");
    }
    private static void CopyTree(string source, string destination, CancellationToken token)
    {
        if (Directory.Exists(destination) || File.Exists(destination)) throw new UserInputException("The recipe workspace destination must be new.");
        var inventory = Inventory(source, token); Directory.CreateDirectory(destination);
        int directories = 0;
        void CopyDirectories(string from, string to, int depth)
        {
            if (depth > 40) throw new UserInputException("The recipe tree is too deeply nested.");
            foreach (var directory in Directory.EnumerateDirectories(from))
            {
                token.ThrowIfCancellationRequested(); InputRules.SafePath(directory);
                if (++directories > 50000) throw new UserInputException("The recipe tree exceeds its directory limit.");
                var target = Path.Combine(to, Path.GetFileName(directory)); InputRules.SafePath(target);
                Directory.CreateDirectory(target); CopyDirectories(directory, target, depth + 1);
            }
        }
        CopyDirectories(source, destination, 0);
        foreach (var file in inventory)
        {
            token.ThrowIfCancellationRequested(); var from = Path.Combine(source, file.Path); var to = Path.Combine(destination, file.Path);
            InputRules.SafePath(from); InputRules.SafePath(to); Directory.CreateDirectory(Path.GetDirectoryName(to)!);
            using var reader = new FileStream(from, FileMode.Open, FileAccess.Read, FileShare.Read);
            BrandingAssets.VerifyOpenedFile(reader, from);
            using var writer = new FileStream(to, FileMode.CreateNew, FileAccess.Write, FileShare.None);
            var buffer = new byte[81920]; long count = 0; int read;
            while ((read = reader.Read(buffer)) != 0)
            {
                token.ThrowIfCancellationRequested(); count += read;
                if (count > file.Bytes) throw new UserInputException("A recipe input changed during capture.");
                writer.Write(buffer, 0, read);
            }
        }
        MatchInventory(Inventory(destination, token), inventory, "A recipe input changed during capture.");
    }
}
