using System.Text.Json;
using System.Text.Json.Serialization;

namespace AppWrap.Core.Projects;

public enum ProjectSourceKind { RawApplicationFolder, ExistingPafProject }
public enum ComplexityMode { Standard, Advanced }
public enum ProjectLaunchKind { Application, ProfileDefined, DataOnly }
public enum PortablePackageKind { Application, AppPlugin, CommonFilesPlugin }

/// <summary>Durable authoring data. Invalid and inactive drafts are deliberately retained.</summary>
public sealed class ProjectAuthoring
{
    public string? SourceFolder { get; set; }
    public ProjectSourceKind SourceKind { get; set; }
    public ComplexityMode Complexity { get; set; }
    public string AppVersion { get; set; } = "1.0";
    public string MainExecutable { get; set; } = "";
    public ProjectLaunchKind LaunchKind { get; set; }
    public PortablePackageKind PackageKind { get; set; }
    public bool CreateStartMenuShortcut { get; set; } = true;
    public bool CreateDesktopShortcut { get; set; }
    public OutputMode SelectedOutput { get; set; }
    public List<OutputMode> Targets { get; set; } = [OutputMode.Standard];
    public Dictionary<OutputMode, string> OutputPaths { get; set; } = [];
    public string NamingStyle { get; set; } = "Versioned";
    public string? ScratchRoot { get; set; }
    public string? PolicyPath { get; set; }
    public string? SetupIconPath { get; set; }
    public StandardInstallerOptions StandardOptions { get; set; } = new();
    public StandardSetupProfile StandardSetup { get; set; } = new();
    public string? PortableProfileJson { get; set; }
    public PortableProfiles.PortableExecutionKind PortableExecutionKind { get; set; }
    public Dictionary<string, string> RawFields { get; set; } = [];
    public List<ProjectDocumentDraft> Documents { get; set; } = [];
    [JsonExtensionData] public Dictionary<string, JsonElement>? ExtensionData { get; set; }
}

public sealed class StandardSetupProfile
{
    public string ScriptText { get; set; } = "";
    public string RuntimePascal { get; set; } = "";
    public Dictionary<string, string> Setup { get; set; } = new(StringComparer.OrdinalIgnoreCase);
    public Dictionary<string, List<string>> Sections { get; set; } = new(StringComparer.OrdinalIgnoreCase);
    [JsonExtensionData] public Dictionary<string, JsonElement>? ExtensionData { get; set; }
}

public sealed record ProjectDocumentDraft(string Id, string RelativePath, string Language, string Text)
{
    [JsonExtensionData] public Dictionary<string, JsonElement>? ExtensionData { get; init; }
    internal ProjectDocumentDraft DeepClone() => this with { ExtensionData = ExtensionData?.ToDictionary(p => p.Key, p => p.Value.Clone(), StringComparer.Ordinal) };
}

public sealed class ProjectDocumentState(string id, string relativePath, string language, string text, Action<string>? changed = null, Dictionary<string, JsonElement>? extensionData = null)
{
    private readonly Dictionary<string, JsonElement>? extension = extensionData?.ToDictionary(p => p.Key, p => p.Value.Clone(), StringComparer.Ordinal);
    public string Id { get; } = id;
    public string RelativePath { get; } = relativePath;
    public string Language { get; } = language;
    private string currentText = text;
    public string Text { get => currentText; set { ArgumentNullException.ThrowIfNull(value); if (value == currentText) return; currentText = value; changed?.Invoke(RelativePath); } }
    private string savedText = text;
    public bool IsDirty => Text != savedText;
    internal void MarkSaved() => savedText = Text;
    internal ProjectDocumentDraft Freeze() => new ProjectDocumentDraft(Id, RelativePath, Language, Text) { ExtensionData = extension }.DeepClone();
}

public sealed record TrustApproval(string RelativePath, string Sha256, string Purpose, string Scope = "RuntimeSource");

/// <summary>Immutable serialized state: every accessor returns an independent graph.</summary>
public sealed class ProjectSnapshot
{
    private readonly string projectJson;
    private readonly ProjectDocumentDraft[] documents;
    public string Root { get; }
    public string SourceRoot => Authoring.SourceFolder is { Length: > 0 } source ? Path.GetFullPath(Path.IsPathRooted(source) ? source : Path.Combine(Root, source)) : Root;
    public string Revision { get; }
    public PafProject Project => PafProject.FromJson(projectJson);
    public ProjectAuthoring Authoring => Project.Authoring!;
    public IReadOnlyList<ProjectDocumentDraft> Documents => Array.AsReadOnly(documents.Select(d => d.DeepClone()).ToArray());
    public IReadOnlyList<TrustApproval> Approvals { get; }
    public ProjectSnapshot(string root, PafProject project, IEnumerable<ProjectDocumentDraft>? drafts = null, IEnumerable<TrustApproval>? approvals = null)
    {
        Root = Path.GetFullPath(root);
        var frozen = PafProject.FromJson(project.ToJson()); frozen.Authoring ??= new();
        projectJson = frozen.ToJson();
        documents = (drafts ?? frozen.Authoring.Documents).Select(d => d.DeepClone()).ToArray();
        Approvals = Array.AsReadOnly((approvals ?? []).ToArray());
        Revision = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(projectJson + JsonSerializer.Serialize(documents))));
    }
}
