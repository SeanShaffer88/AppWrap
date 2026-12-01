using System.Text.Json;
using System.Text.Json.Serialization;
using AppWrap.Core.Projects;
using AppWrap.Core.PortableProfiles;

namespace AppWrap.Core.BuildPlanning;

public sealed record MultiProjectBuildItem(string Id, string ProjectFilePath);

/// <summary>Ordered batch selection only. A manifest never carries runtime trust or replacement consent.</summary>
public sealed class MultiProjectBuildManifest
{
    public const int MaximumBytes = 4 * 1024 * 1024;
    public const int MaximumItems = 64;
    public int SchemaVersion => 1;
    public string ManifestPath { get; }
    public bool ContinueOnError { get; }
    public IReadOnlyList<MultiProjectBuildItem> Items { get; }
    public MultiProjectBuildManifest(string manifestPath, IEnumerable<MultiProjectBuildItem> items, bool continueOnError = false)
    {
        ArgumentNullException.ThrowIfNull(items);
        ManifestPath = LocalPath(manifestPath, null);
        var captured = items.Take(MaximumItems + 1).ToArray();
        if (captured.Length is < 1 or > MaximumItems) throw new UserInputException("A batch requires 1–64 projects.");
        var ids = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        Items = Array.AsReadOnly(captured.Select(item =>
        {
            if (item == null || string.IsNullOrWhiteSpace(item.Id) || item.Id.Length > 80 || !item.Id.All(c => char.IsAsciiLetterOrDigit(c) || c is '-' or '_' or '.') || !ids.Add(item.Id))
                throw new UserInputException("Batch item IDs must be unique, 1–80 ASCII letters, numbers, dots, hyphens or underscores.");
            var project = LocalPath(item.ProjectFilePath, Path.GetDirectoryName(ManifestPath));
            if (!project.EndsWith(".json", StringComparison.OrdinalIgnoreCase)) throw new UserInputException("Every batch item must name a saved project JSON file.");
            return new MultiProjectBuildItem(item.Id, project);
        }).ToArray());
        ContinueOnError = continueOnError;
    }
    public static MultiProjectBuildManifest Load(string path)
    {
        path = LocalPath(path, null); InputRules.SafePath(path);
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
        if (stream.Length is < 2 or > MaximumBytes) throw new UserInputException("Batch manifest is empty or exceeds 4 MiB.");
        var bytes = new byte[checked((int)stream.Length)]; stream.ReadExactly(bytes);
        try
        {
            using var parsed = JsonDocument.Parse(bytes, new JsonDocumentOptions { MaxDepth = 32 });
            UniqueObject(parsed.RootElement);
            var itemsElement = parsed.RootElement.EnumerateObject().FirstOrDefault(p => p.Name.Equals("items", StringComparison.OrdinalIgnoreCase)).Value;
            if (itemsElement.ValueKind != JsonValueKind.Array || itemsElement.GetArrayLength() is < 1 or > MaximumItems)
                throw new JsonException("Expected 1–64 items.");
            foreach (var item in itemsElement.EnumerateArray()) UniqueObject(item);
            var dto = JsonSerializer.Deserialize<ManifestDocument>(bytes, new JsonSerializerOptions
            {
                PropertyNameCaseInsensitive = true, MaxDepth = 32, UnmappedMemberHandling = JsonUnmappedMemberHandling.Disallow
            }) ?? throw new JsonException("Manifest must be an object.");
            if (dto.SchemaVersion != 1 || dto.Items == null) throw new JsonException("Expected schemaVersion 1 and an items array.");
            return new(path, dto.Items, dto.ContinueOnError);
        }
        catch (JsonException error) { throw new UserInputException("Invalid batch manifest: " + error.Message); }
    }
    private static void UniqueObject(JsonElement value)
    {
        if (value.ValueKind != JsonValueKind.Object) throw new JsonException("Manifest and items must be objects.");
        var names = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var property in value.EnumerateObject()) if (!names.Add(property.Name)) throw new JsonException("Duplicate property: " + property.Name);
    }
    private static string LocalPath(string? path, string? relativeTo)
    {
        if (string.IsNullOrWhiteSpace(path) || path.Length > 32700) throw new UserInputException("Batch paths must name a local file.");
        if (Path.IsPathRooted(path) && !Path.IsPathFullyQualified(path)) throw new UserInputException("Use an absolute local path or a plain manifest-relative path; drive-relative paths are ambiguous.");
        string full;
        try { full = Path.GetFullPath(path, relativeTo ?? Environment.CurrentDirectory); }
        catch (Exception error) when (error is ArgumentException or NotSupportedException or PathTooLongException)
        { throw new UserInputException("Invalid local batch path: " + error.Message); }
        if (full.StartsWith(@"\\", StringComparison.Ordinal) || full.IndexOf(':', 2) >= 0) throw new UserInputException("Batch paths must use a local volume without device paths or alternate streams.");
        InputRules.SafePath(full); return full;
    }
    private sealed class ManifestDocument
    {
        public ManifestDocument() { }
        public int SchemaVersion { get; set; }
        public bool ContinueOnError { get; set; }
        public MultiProjectBuildItem[]? Items { get; set; }
    }
}

public sealed record PreparedMultiProjectItem(MultiProjectBuildItem Item, ProjectSnapshot? Snapshot, BuildPlanResult Planning, Exception? PreparationFailure = null, string? DeclaredScratchRoot = null, bool PreparationNotRun = false)
{
    public bool CanBuild => !PreparationNotRun && PreparationFailure == null && Planning.CanBuild;
}
public sealed record MultiProjectOutputApproval(string PlanHash, IReadOnlyList<ReviewedOutputIdentity> Outputs);
public sealed record DeclaredBatchInput(string ItemId, string Path, string Purpose);

/// <summary>Immutable ordered plans. Cross-item errors prohibit the whole batch, even with continue-on-error.</summary>
public sealed class PreparedMultiProjectBuild
{
    public MultiProjectBuildManifest Manifest { get; }
    public IReadOnlyList<PreparedMultiProjectItem> Items { get; }
    public IReadOnlyList<BuildDiagnostic> GlobalDiagnostics { get; }
    public IReadOnlyList<DeclaredBatchInput> DeclaredInputs { get; }
    public bool HasGlobalErrors => GlobalDiagnostics.Any(d => d.Severity == BuildDiagnosticSeverity.Error);
    public bool WasCancelled => Items.Any(i => i.PreparationFailure is OperationCanceledException);
    public bool CanExecute => !WasCancelled && !HasGlobalErrors && Items.Any(i => i.CanBuild) && (Manifest.ContinueOnError || Items.All(i => i.CanBuild));
    public PreparedMultiProjectBuild(MultiProjectBuildManifest manifest, IEnumerable<PreparedMultiProjectItem> items)
    {
        Manifest = manifest;
        var captured = items.Select(i => i with { Planning = new(i.Planning.Plan, Array.AsReadOnly(i.Planning.Diagnostics.ToArray())) }).ToArray();
        if (captured.Length != manifest.Items.Count || captured.Where((p, n) => p.Item != manifest.Items[n]).Any())
            throw new UserInputException("Prepared batch projects must match the manifest in its exact order.");
        Items = Array.AsReadOnly(captured);
        var declarations = new List<DeclaredBatchInput>(); var boundaryErrors = new List<BuildDiagnostic>();
        foreach (var item in captured.Where(i => i.Snapshot != null))
        {
            try { CaptureDeclarations(item, declarations); }
            catch (Exception error) when (error is UserInputException or ArgumentException or NotSupportedException or IOException or UnauthorizedAccessException or JsonException or NullReferenceException)
            { boundaryErrors.Add(new("BatchInputBoundaryUnresolved", BuildDiagnosticSeverity.Error, $"Cannot establish every declared input boundary for {item.Item.Id}; no project may execute. {error.Message}", item.Item.ProjectFilePath)); }
        }
        DeclaredInputs = Array.AsReadOnly(declarations.ToArray());
        try { GlobalDiagnostics = Array.AsReadOnly(boundaryErrors.Concat(FindConflicts(manifest, captured, DeclaredInputs)).ToArray()); }
        catch (Exception error) when (error is ArgumentException or NotSupportedException or PathTooLongException)
        { GlobalDiagnostics = Array.AsReadOnly(new[] { new BuildDiagnostic("BatchPathUnverifiable", BuildDiagnosticSeverity.Error, "A declared project path cannot be checked for cross-project conflicts: " + error.Message) }); }
    }
    private static void CaptureDeclarations(PreparedMultiProjectItem item, List<DeclaredBatchInput> inputs)
    {
        var snapshot = item.Snapshot!; var project = snapshot.Project; var authoring = project.Authoring!;
        var count = 0;
        void Add(string? stored, string relativeTo, string purpose, bool optional = false, bool wildcard = false)
        {
            if (optional && string.IsNullOrWhiteSpace(stored)) return;
            if (string.IsNullOrWhiteSpace(stored) || stored.Length > 32700 || stored.Any(char.IsControl) || stored.IndexOfAny(['$', '%', '{', '}']) >= 0)
                throw new UserInputException("An input declaration has no bounded literal path: " + purpose);
            if (++count > 4096) throw new UserInputException("Declared batch inputs exceed 4,096 paths per project.");
            if (Path.IsPathRooted(stored) && !Path.IsPathFullyQualified(stored)) throw new UserInputException("A declared input uses an ambiguous drive-relative path.");
            if (stored.IndexOfAny(['*', '?']) >= 0)
            {
                var directory = Path.GetDirectoryName(stored);
                if (!wildcard || directory == null || directory.IndexOfAny(['*', '?']) >= 0) throw new UserInputException("A declared input has an unresolved wildcard boundary.");
                stored = directory.Length == 0 ? "." : directory; // Protect the whole known directory, including missing optional matches.
            }
            var path = ProjectStore.ResolveStoredPath(relativeTo, stored); InputRules.SafePath(path);
            inputs.Add(new(item.Item.Id, path, purpose)); // Existence, decoding and content validation are deliberately irrelevant here.
        }
        Add(project.IconPath, snapshot.SourceRoot, "ApplicationIcon", optional: true);
        Add(project.SidebarImagePath, snapshot.SourceRoot, "SidebarImage", optional: true);
        Add(authoring.SetupIconPath, snapshot.SourceRoot, "SetupIcon", optional: true);
        Add(authoring.PolicyPath, snapshot.Root, "OrganizationPolicy", optional: true);
        Add(authoring.MainExecutable, snapshot.SourceRoot, "ApplicationExecutable", optional: true);
        foreach (var document in snapshot.Documents) Add(document.RelativePath, snapshot.SourceRoot, "AuthoredSource");
        if (!string.IsNullOrWhiteSpace(authoring.PortableProfileJson))
        {
            var workspace = new ProfileWorkspaceState(); workspace.ImportProfileText(authoring.PortableProfileJson);
            foreach (var asset in workspace.WorkingProfile.Assets) Add(asset.RelativePath, snapshot.SourceRoot, "ProfileAsset");
            foreach (var extension in workspace.WorkingProfile.TrustedExtensions) Add(extension.RelativePath, snapshot.SourceRoot, "ProfileSource");
        }
        if (authoring.Targets.Contains(OutputMode.Standard))
        {
            var input = new AppWrapInput(snapshot.SourceRoot, project.Name, authoring.AppVersion, authoring.MainExecutable, false, false, "",
                AuthoredDocuments: snapshot.Documents, StandardSetup: authoring.StandardSetup, RuntimeApprovals: snapshot.Approvals,
                SetupIconPath: string.IsNullOrWhiteSpace(authoring.SetupIconPath) ? null : ProjectStore.ResolveStoredPath(snapshot.SourceRoot, authoring.SetupIconPath));
            // Reuse the canonical finite include/section parser. Unreviewed or malformed closure is globally unresolved, never implicitly trusted.
            foreach (var reference in StandardSetupSourcePolicy.CompilerInputReferences(input)) Add(reference.RelativePath, snapshot.SourceRoot, "StandardCompilerInput", wildcard: true);
        }
    }
    private static IEnumerable<BuildDiagnostic> FindConflicts(MultiProjectBuildManifest manifest, PreparedMultiProjectItem[] items, IReadOnlyList<DeclaredBatchInput> declarations)
    {
        var diagnostics = new List<BuildDiagnostic>();
        void Conflict(string code, string message, string path) => diagnostics.Add(new(code, BuildDiagnosticSeverity.Error, message, path));
        foreach (var item in items.Where(i => i.Snapshot != null && i.Snapshot.Authoring.OutputPaths == null))
            Conflict("BatchPathUnverifiable", "A project's missing destination map prevents complete cross-project safety checks.", item.Item.ProjectFilePath);
        var outputs = items.SelectMany(i => i.Planning.Plan != null
            ? i.Planning.Plan.Outputs.Select(o => (i.Item.Id, o.Path))
            : ((IEnumerable<string>?)i.Snapshot?.Authoring.OutputPaths?.Values ?? []).Select(path => (i.Item.Id, Path: path))).ToArray();
        var sources = items.Where(i => i.Snapshot != null).Select(i => (i.Item.Id, Path: i.Snapshot!.SourceRoot)).ToArray();
        var scratch = items.Where(i => i.Planning.Plan != null || i.DeclaredScratchRoot != null).Select(i => (i.Item.Id, Path: i.Planning.Plan?.ScratchRoot ?? i.DeclaredScratchRoot!)).ToArray();
        for (var a = 0; a < outputs.Length; a++)
        {
            var output = outputs[a];
            for (var b = a + 1; b < outputs.Length; b++)
                if (Overlap(output.Path, outputs[b].Path)) Conflict("BatchOutputOverlap", $"Outputs for {output.Id} and {outputs[b].Id} overlap; no project may execute.", output.Path);
            foreach (var source in sources)
                if (Overlap(output.Path, source.Path)) Conflict("BatchSourceOutputOverlap", $"Output for {output.Id} overlaps the application source for {source.Id}.", output.Path);
            foreach (var work in scratch)
                if (Overlap(output.Path, work.Path)) Conflict("BatchScratchOutputOverlap", $"Output for {output.Id} overlaps scratch storage for {work.Id}.", output.Path);
            foreach (var item in items)
            {
                if (Overlap(output.Path, item.Item.ProjectFilePath)) Conflict("BatchProjectOutputOverlap", "An output overlaps a saved batch project file.", output.Path);
                foreach (var identity in item.Planning.Plan?.InputIdentities ?? [])
                    if (Overlap(output.Path, identity.Path)) Conflict("BatchInputOutputOverlap", $"Output for {output.Id} overlaps a captured input for {item.Item.Id}.", output.Path);
            }
            foreach (var declaration in declarations)
                if (Overlap(output.Path, declaration.Path)) Conflict("BatchDeclaredInputOutputOverlap", $"Output for {output.Id} overlaps a declared {declaration.Purpose} input for {declaration.ItemId}.", output.Path);
            if (Overlap(output.Path, manifest.ManifestPath)) Conflict("BatchManifestOutputOverlap", "An output overlaps the batch manifest.", output.Path);
        }
        foreach (var work in scratch)
        {
            foreach (var source in sources)
                if (Overlap(work.Path, source.Path)) Conflict("BatchScratchSourceOverlap", $"Scratch storage for {work.Id} overlaps the application source for {source.Id}.", work.Path);
            foreach (var item in items)
                if (Overlap(work.Path, item.Item.ProjectFilePath)) Conflict("BatchScratchProjectOverlap", "Scratch storage overlaps a saved batch project file.", work.Path);
            foreach (var declaration in declarations)
                if (Overlap(work.Path, declaration.Path)) Conflict("BatchScratchInputOverlap", $"Scratch storage for {work.Id} overlaps a declared input for {declaration.ItemId}.", work.Path);
            if (Overlap(work.Path, manifest.ManifestPath)) Conflict("BatchScratchManifestOverlap", "Scratch storage overlaps the batch manifest.", work.Path);
        }
        for (var a = 0; a < sources.Length; a++)
            for (var b = a + 1; b < sources.Length; b++)
                if (Overlap(sources[a].Path, sources[b].Path)) Conflict("BatchSourceOverlap", $"Projects {sources[a].Id} and {sources[b].Id} share or nest application source folders. Prepare independent projects in separate batches.", sources[a].Path);
        for (var a = 0; a < scratch.Length; a++)
            for (var b = a + 1; b < scratch.Length; b++)
                if (!Path.GetFullPath(scratch[a].Path).TrimEnd(Path.DirectorySeparatorChar).Equals(Path.GetFullPath(scratch[b].Path).TrimEnd(Path.DirectorySeparatorChar), StringComparison.OrdinalIgnoreCase)
                    && Overlap(scratch[a].Path, scratch[b].Path)) Conflict("BatchScratchOverlap", "Distinct batch scratch roots cannot nest inside one another.", scratch[a].Path);
        // Identical scratch bases are supported: the canonical executor owns a unique child per operation.
        return diagnostics.Distinct();
    }
    private static bool Overlap(string left, string right)
    {
        left = Path.GetFullPath(left).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
        right = Path.GetFullPath(right).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
        return left.Equals(right, StringComparison.OrdinalIgnoreCase) || InputRules.IsWithin(left, right) || InputRules.IsWithin(right, left);
    }
}
