using AppWrap.Core.PortableProfiles;
using System.Text.Json;

namespace AppWrap.Core.Projects;

/// <summary>One editing session. Trust is kept only here and never saved in a project.</summary>
public sealed class ProjectSession
{
    public string Root { get; private set; }
    public string SourceRoot => Authoring.SourceFolder is { Length: > 0 } source ? Path.GetFullPath(Path.IsPathRooted(source) ? source : Path.Combine(Root, source)) : Root;
    public string ProjectFilePath { get; private set; }
    public PafProject Project { get; private set; }
    public ProjectAuthoring Authoring => Project.Authoring!;
    public IReadOnlyList<ProjectDocumentState> Documents => documents.AsReadOnly();
    private readonly List<ProjectDocumentState> documents = [];
    private readonly List<TrustApproval> approvals = [];
    private string savedJson;
    private ProjectFileSnapshot savedFile;
    public bool HasUnsavedChanges => documents.Any(d => d.IsDirty) || Project.ToJson() != savedJson;
    private ProjectSession(string root, PafProject project, ProjectFileSnapshot observed)
    {
        Root = Path.GetFullPath(root); Project = project; ProjectFilePath = observed.SourcePath; savedFile = observed;
        Project.Authoring ??= InferAuthoring(Root);
        foreach (var draft in Authoring.Documents)
        {
            _ = DocumentPath(draft.RelativePath);
            if (string.IsNullOrWhiteSpace(draft.Id) || documents.Any(d => d.Id == draft.Id || d.RelativePath.Equals(draft.RelativePath, StringComparison.OrdinalIgnoreCase))) throw new UserInputException("Project document paths and identifiers must be unique.");
            if (System.Text.Encoding.UTF8.GetByteCount(draft.Text) > 1_000_000) throw new UserInputException("A project document exceeds 1 MB.");
            documents.Add(new(draft.Id, draft.RelativePath, draft.Language, draft.Text, RevokeRuntimeApprovals, draft.ExtensionData));
        }
        foreach (var path in KnownDocuments(SourceRoot))
        {
            if (documents.Any(d => d.RelativePath.Equals(path, StringComparison.OrdinalIgnoreCase))) continue;
            var full = DocumentPath(path); InputRules.SafePath(full);
            if (!File.Exists(full)) continue;
            if (new FileInfo(full).Length > 1_000_000) throw new UserInputException("Authoring document exceeds 1 MB: " + path);
            documents.Add(new(path, path, Path.GetExtension(path).TrimStart('.'), File.ReadAllText(full), RevokeRuntimeApprovals));
        }
        Authoring.Documents = documents.Select(d => d.Freeze()).ToList();
        savedJson = Project.ToJson();
    }
    public static ProjectSession Open(string root, CancellationToken token = default) =>
        FromReadSnapshot(ProjectFileSnapshot.Read(ProjectStore.PathFor(root), optional: true, token: token), token);
    public static ProjectSession OpenFile(string projectFilePath) =>
        FromReadSnapshot(ProjectFileSnapshot.Read(projectFilePath, optional: false), default);
    // Narrow deterministic seam: construction never reopens/adopts the observed project's pathname.
    internal static ProjectSession FromReadSnapshot(ProjectFileSnapshot observed, CancellationToken token)
    {
        var root = Path.GetDirectoryName(observed.SourcePath)!;
        var project = observed.DecodeProject() ?? ProjectStore.Infer(root, token: token, captureSnapshot: false);
        return new(root, project, observed);
    }
    public ProjectDocumentState AddDocument(string id, string path, string language, string text = "")
    {
        _ = DocumentPath(path);
        if (documents.Any(d => d.Id == id || d.RelativePath.Equals(path, StringComparison.OrdinalIgnoreCase))) throw new UserInputException("That authoring document already exists.");
        var document = new ProjectDocumentState(id, path, language, text, RevokeRuntimeApprovals); documents.Add(document); return document;
    }
    public void ApproveRuntimeSource(string relativePath, string purpose)
    {
        var document = documents.SingleOrDefault(d => d.RelativePath.Equals(relativePath, StringComparison.OrdinalIgnoreCase)) ?? throw new UserInputException("Open the source document before reviewing it.");
        approvals.RemoveAll(a => a.RelativePath.Equals(relativePath, StringComparison.OrdinalIgnoreCase));
        approvals.Add(new(relativePath, Hash(document.Text), purpose));
    }
    public void ApproveDocumentReview(ProjectDocumentDraft document, string purpose)
    {
        _ = DocumentPath(document.RelativePath);
        approvals.RemoveAll(a => a.RelativePath.Equals(document.RelativePath, StringComparison.OrdinalIgnoreCase) && a.Purpose == purpose);
        approvals.Add(new(document.RelativePath, Hash(document.Text), purpose));
    }
    public void RevokeRuntimeApprovals(string? relativePath = null)
    {
        if (relativePath == null) approvals.Clear();
        else approvals.RemoveAll(a => a.RelativePath.Equals(relativePath, StringComparison.OrdinalIgnoreCase));
    }
    public ProjectSnapshot CreateSnapshot()
    {
        DiscoverSourceIncludes();
        var clone = PafProject.FromJson(Project.ToJson());
        clone.Authoring!.Documents = documents.Select(d => d.Freeze()).ToList();
        return new(Root, clone, clone.Authoring.Documents, approvals.Where(a => a.Purpose == "standard-setup" || a.Purpose == "ForceCleanup" || documents.Any(d => d.RelativePath.Equals(a.RelativePath, StringComparison.OrdinalIgnoreCase) && Hash(d.Text) == a.Sha256)));
    }
    public void DiscoverSourceIncludes()
    {
        var pending = new Queue<(ProjectDocumentDraft Document, int Depth)>(documents.Select(d => (d.Freeze(), 0)));
        if (!string.IsNullOrWhiteSpace(Authoring.StandardSetup.ScriptText) || !string.IsNullOrWhiteSpace(Authoring.StandardSetup.RuntimePascal))
            pending.Enqueue((new("standard-includes", BuildPlanning.StandardSetupSourcePolicy.ReviewPath, "iss", Authoring.StandardSetup.ScriptText + "\n" + Authoring.StandardSetup.RuntimePascal), 0));
        var inspected = new HashSet<string>(StringComparer.OrdinalIgnoreCase); int count = 0;
        while (pending.TryDequeue(out var item))
        {
            if (!inspected.Add(item.Document.RelativePath)) continue;
            if (item.Depth > 16 || ++count > 128) throw new UserInputException("Captured source includes exceed the supported depth or document limit.");
            foreach (System.Text.RegularExpressions.Match match in System.Text.RegularExpressions.Regex.Matches(BuildPlanning.CapturedSourceClosure.NormalizeLines(item.Document.Text),
                "(?m)^[ \\t]*(?:!include|#include)[ \\t]+\"([^\"\\r\\n]+)\"[ \\t]*(?:;[^\\r\\n]*)?$", System.Text.RegularExpressions.RegexOptions.CultureInvariant))
            {
                var relative = PafLayout.ToDisplayPath(Path.GetRelativePath(SourceRoot, Path.GetFullPath(Path.Combine(SourceRoot, Path.GetDirectoryName(item.Document.RelativePath) ?? "", match.Groups[1].Value.Replace('\\', Path.DirectorySeparatorChar)))));
                var current = documents.FirstOrDefault(d => d.RelativePath.Equals(relative, StringComparison.OrdinalIgnoreCase));
                if (current == null)
                {
                    var path = DocumentPath(relative); InputRules.SafePath(path);
                    if (!File.Exists(path)) continue; // The closed source policy supplies the missing-include diagnostic.
                    current = AddDocument(relative, relative, Path.GetExtension(relative).TrimStart('.'), ReadBounded(path));
                }
                pending.Enqueue((current.Freeze(), item.Depth + 1));
            }
        }
    }
    public void Save()
    {
        // Drafts live in one atomically published project record. Saving incomplete code never changes executable source files.
        Authoring.Documents = documents.Select(d => d.Freeze()).ToList();
        var json = Project.ToJson();
        if (System.Text.Encoding.UTF8.GetByteCount(json) > ProjectStore.MaxBytes) throw new UserInputException("The project exceeds the supported authoring size; reduce large drafts before saving.");
        var parent = Path.GetDirectoryName(ProjectFilePath)!; InputRules.SafePath(ProjectFilePath);
        Directory.CreateDirectory(parent);
        if (!savedFile.SameIdentity(ProjectFileSnapshot.Read(ProjectFilePath, optional: true))) throw new UserInputException("The project changed in another editor. Reload it or save your drafts to a new project file.");
        var pending = Path.Combine(parent, ".appwrap-project-" + Guid.NewGuid().ToString("N") + ".tmp");
        string? backup = null;
        var bytes = System.Text.Encoding.UTF8.GetBytes(json);
        var written = ProjectFileSnapshot.FromWritten(ProjectFilePath, bytes);
        try
        {
            using (var stream = new FileStream(pending, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            { stream.Write(bytes); stream.Flush(flushToDisk: true); }
            if (savedFile.Exists)
            {
                backup = Path.Combine(parent, ".appwrap-project-" + Guid.NewGuid().ToString("N") + ".backup"); File.Move(ProjectFilePath, backup);
                var moved = ProjectFileSnapshot.Read(backup, optional: false);
                if (moved.Sha256 != savedFile.Sha256 || moved.Length != savedFile.Length) throw new UserInputException("The project changed while saving. The original is preserved; save your drafts to another file.");
            }
            File.Move(pending, ProjectFilePath); savedFile = written; savedJson = json;
            if (backup != null) { File.Delete(backup); backup = null; }
        }
        catch (Exception error)
        {
            if (backup != null && !File.Exists(ProjectFilePath)) { try { File.Move(backup, ProjectFilePath); backup = null; } catch (IOException) { } catch (UnauthorizedAccessException) { } }
            error.Data["AppWrap.ProjectSaveRetained"] = new[] { File.Exists(pending) ? pending : null, backup }.Where(p => p != null).ToArray(); throw;
        }
        foreach (var document in documents) document.MarkSaved();
    }
    public void SaveAs(string projectFilePath, bool overwriteExisting = false)
    {
        InputRules.SafePath(projectFilePath);
        if (!projectFilePath.EndsWith(".json", StringComparison.OrdinalIgnoreCase)) throw new UserInputException("Save an AppWrap project as a .json file.");
        var source = SourceRoot;
        if (InputRules.IsWithin(projectFilePath, source) && !Path.GetFullPath(projectFilePath).Equals(ProjectStore.PathFor(source), StringComparison.OrdinalIgnoreCase)) throw new UserInputException("Save custom-named projects outside the application folder so authoring state cannot become payload. The conventional appwrap.project.json is also supported at the source root.");
        var observed = ProjectFileSnapshot.Read(projectFilePath, optional: true);
        if (observed.Exists && !overwriteExisting) throw new UserInputException("A project already exists there. Choose a new file or explicitly review replacement.");
        var previousPath = ProjectFilePath; var previousRoot = Root; var previousFile = savedFile; var previousJson = savedJson;
        var previousPolicy = Authoring.PolicyPath; var previousSource = Authoring.SourceFolder;
        try
        {
            if (Authoring.PolicyPath is { Length: > 0 } policy && !Path.IsPathRooted(policy)) Authoring.PolicyPath = Path.GetFullPath(Path.Combine(Root, policy));
            Authoring.SourceFolder = source;
            ProjectFilePath = Path.GetFullPath(projectFilePath); Root = Path.GetDirectoryName(ProjectFilePath)!; savedFile = observed; Save();
        }
        catch
        {
            ProjectFilePath = previousPath; Root = previousRoot; savedFile = previousFile; savedJson = previousJson;
            Authoring.PolicyPath = previousPolicy; Authoring.SourceFolder = previousSource;
            throw;
        }
    }
    public void ExportAuthoringSources(string newDestination, CancellationToken token = default)
    {
        InputRules.SafePath(newDestination);
        if (Directory.Exists(newDestination) || File.Exists(newDestination)) throw new UserInputException("Export source drafts into a new destination; existing folders are preserved.");
        var destination = Path.GetFullPath(newDestination); var parent = Path.GetDirectoryName(destination) ?? throw new UserInputException("Choose a new export folder.");
        if (!Directory.Exists(parent) || InputRules.IsWithin(destination, SourceRoot)) throw new UserInputException("Choose an existing parent folder outside the linked application folder.");
        foreach (var special in new[] { Environment.SpecialFolder.Windows, Environment.SpecialFolder.ProgramFiles, Environment.SpecialFolder.ProgramFilesX86 })
        { var root = Environment.GetFolderPath(special); if (root.Length != 0 && (destination.Equals(root, StringComparison.OrdinalIgnoreCase) || InputRules.IsWithin(destination, root))) throw new UserInputException("Choose an export destination outside protected system folders."); }
        var snapshot = CreateSnapshot(); var stage = Path.Combine(parent, ".appwrap-authoring-" + Guid.NewGuid().ToString("N") + ".tmp");
        Directory.CreateDirectory(stage); var marker = Path.Combine(stage, ".appwrap-authoring-owner"); var owner = Guid.NewGuid().ToString("N"); File.WriteAllText(marker, owner);
        try
        {
            foreach (var document in snapshot.Documents) WriteNew(document.RelativePath, document.Text);
            var project = snapshot.Project; project.Authoring!.SourceFolder = SourceRoot;
            WriteNew(ProjectStore.FileName, project.ToJson());
            WriteNew("Other/Source/AppWrap/standard-setup-profile.json", JsonSerializer.Serialize(snapshot.Authoring.StandardSetup, new JsonSerializerOptions { WriteIndented = true }));
            WriteNew("Other/Source/AppWrap/authoring-export.txt", "AppWrap exact authoring drafts. The project remains linked to its original application folder; application binaries are not copied. Unsupported source remains export-only. No trust approvals were exported and no compiler ran. The root ownership marker identifies this newly created export.\n");
            token.ThrowIfCancellationRequested(); InputRules.SafePath(destination); Directory.Move(stage, destination);
        }
        catch (Exception error)
        {
            try { InputRules.SafePath(stage); if (File.ReadAllText(marker) != owner) throw new IOException("Export ownership marker changed."); Directory.Delete(stage, true); }
            catch (Exception cleanup) when (cleanup is IOException or UnauthorizedAccessException or UserInputException) { error.Data["AppWrap.AuthoringExportRetained"] = stage; }
            throw;
        }
        void WriteNew(string relative, string text)
        {
            token.ThrowIfCancellationRequested(); var path = Path.GetFullPath(Path.Combine(stage, relative.Replace('/', Path.DirectorySeparatorChar)));
            if (!InputRules.IsWithin(path, stage)) throw new UserInputException("An authoring document escaped the export.");
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            using var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None); var bytes = System.Text.Encoding.UTF8.GetBytes(text); stream.Write(bytes); stream.Flush(true);
        }
    }
    public void DiscardChanges()
    {
        Project = PafProject.FromJson(savedJson); documents.Clear(); approvals.Clear();
        foreach (var draft in Authoring.Documents) documents.Add(new(draft.Id, draft.RelativePath, draft.Language, draft.Text, RevokeRuntimeApprovals, draft.ExtensionData));
        foreach (var path in KnownDocuments(SourceRoot))
            if (!documents.Any(d => d.RelativePath.Equals(path, StringComparison.OrdinalIgnoreCase)) && File.Exists(DocumentPath(path)))
                documents.Add(new(path, path, Path.GetExtension(path).TrimStart('.'), ReadBounded(DocumentPath(path)), RevokeRuntimeApprovals));
    }
    private string DocumentPath(string relative)
    {
        var full = Path.GetFullPath(Path.Combine(SourceRoot, relative.Replace('/', Path.DirectorySeparatorChar)));
        if (Path.IsPathRooted(relative) || !InputRules.IsWithin(full, SourceRoot)) throw new UserInputException("Authoring paths must stay inside the project.");
        if (!PafLayout.ToDisplayPath(relative).Equals(PafLayout.ToDisplayPath(Path.GetRelativePath(SourceRoot, full)), StringComparison.OrdinalIgnoreCase)) throw new UserInputException("Use a normalized relative authoring path without parent or current-folder aliases.");
        InputRules.SafePath(full);
        return full;
    }
    private static string ReadBounded(string path) { InputRules.SafePath(path); if (new FileInfo(path).Length > 1_000_000) throw new UserInputException("Authoring document exceeds 1 MB."); return File.ReadAllText(path); }
    private static string Hash(string text) => Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(text)));
    private static ProjectAuthoring InferAuthoring(string root)
    {
        var info = Path.Combine(root, PafLayout.AppInfoPath);
        var existing = File.Exists(info) && IniDocument.Parse(ReadBounded(info)).GetValue("Format", "Type") == "PortableApps.comFormat";
        var pluginPath = Path.Combine(root, "App", "AppInfo", "plugininstaller.ini");
        var plugin = File.Exists(pluginPath) ? IniDocument.Parse(ReadBounded(pluginPath)) : null;
        var isPlugin = !string.IsNullOrWhiteSpace(plugin?.GetValue("Details", "PluginName"));
        return new() { SourceKind = existing || isPlugin ? ProjectSourceKind.ExistingPafProject : ProjectSourceKind.RawApplicationFolder,
            LaunchKind = isPlugin ? ProjectLaunchKind.DataOnly : ProjectLaunchKind.Application,
            PackageKind = isPlugin ? plugin?.GetValue("Details", "PluginType") == "CommonFiles" ? PortablePackageKind.CommonFilesPlugin : PortablePackageKind.AppPlugin : PortablePackageKind.Application,
            CreateStartMenuShortcut = !isPlugin, StandardOptions = isPlugin ? new(false) : new() };
    }
    private static IEnumerable<string> KnownDocuments(string root)
    {
        yield return PafLayout.AppInfoPath; yield return "App/AppInfo/plugininstaller.ini"; yield return PafLayout.InstallerIniPath; yield return PafLayout.LauncherCustomPath; yield return PafLayout.InstallerCustomPath; yield return "Other/Source/PortableApps.comInstallerPluginCustom.nsh";
        var launcher = Path.Combine(root, PafLayout.LauncherDirectory);
        if (Directory.Exists(launcher))
        {
            InputRules.SafePath(launcher);
            var paths = Directory.EnumerateFiles(launcher, "*.ini").Take(101).ToArray();
            if (paths.Length > 100) throw new UserInputException("The launcher folder has too many authoring documents (up to 100).");
            foreach (var path in paths) yield return PafLayout.ToDisplayPath(Path.GetRelativePath(root, path));
        }
    }
}
