using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.Json.Serialization;

namespace AppWrap.Core.Projects;

/// <summary>One completed build recorded in a project's history.</summary>
public sealed record BuildModeRecord(string Mode, DateTimeOffset CompletedUtc);

/// <summary>
/// The persisted AppWrap project model (appwrap.project.json, schema version 3).
/// This is the durable, human-readable record of a PortableApps project: which PAF
/// specification it targets, a deterministic snapshot hash of its source tree, the
/// history of build modes completed against it, the user's configuration choices,
/// and the project's icon and sidebar images (first-class properties since v3, so
/// a reopened project restores the same pictures the wizard last used).
/// Unknown JSON properties are preserved verbatim through a load/save round-trip via
/// <see cref="ExtensionData"/> so newer or older tooling never silently drops data.
/// </summary>
public sealed class PafProject
{
    public const int CurrentSchemaVersion = 4;

    public ProjectAuthoring? Authoring { get; set; }

    public int SchemaVersion { get; set; } = CurrentSchemaVersion;
    public string Name { get; set; } = "";
    public string PafSpecVersion { get; set; } = PafLayout.DefaultPafSpecVersion;
    public DateTimeOffset CreatedUtc { get; set; } = DateTimeOffset.UtcNow;

    /// <summary>
    /// The project's launcher icon, as a stored path: project-relative in
    /// forward-slash form when the file lives inside the project root, absolute
    /// when the chosen file lives outside it (the record stays truthful rather
    /// than silently copying user files into the project). Null when no icon
    /// has been chosen; packaging then generates the default icon set.
    /// Resolve with <see cref="ProjectStore.ResolveStoredPath"/>.
    /// </summary>
    public string? IconPath { get; set; }

    /// <summary>
    /// The project's installer sidebar image, stored like <see cref="IconPath"/>.
    /// Null when none has been chosen. The sidebar applies to the compiled
    /// portable output only: the official PortableApps.com Installer has no
    /// package-side sidebar concept (see docs/PAF-COMPLIANCE.md), so a PAF
    /// Package folder never carries it.
    /// </summary>
    public string? SidebarImagePath { get; set; }

    /// <summary>SHA-256 of the source tree snapshot, or null when no snapshot has been taken (or the tree exceeded the snapshot bounds).</summary>
    public string? SourceSnapshotHash { get; set; }

    /// <summary>True when the last snapshot stopped at the source bounds; <see cref="SourceSnapshotHash"/> is null in that case.</summary>
    public bool SourceSnapshotTruncated { get; set; }

    public List<BuildModeRecord> BuildModeHistory { get; set; } = [];

    /// <summary>Free-form user configuration choices recorded by the wizard (for example the preferred filename style).</summary>
    public Dictionary<string, string> UserChoices { get; set; } = new(StringComparer.Ordinal);

    /// <summary>Properties AppWrap does not model, carried verbatim so a round-trip loses nothing.</summary>
    [JsonExtensionData]
    public Dictionary<string, JsonElement>? ExtensionData { get; set; }

    internal static JsonSerializerOptions JsonOptions { get; } = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        PropertyNameCaseInsensitive = true,
        WriteIndented = true,
        Converters = { new JsonStringEnumConverter() },
    };

    /// <summary>Serializes the project at the current schema version.</summary>
    public string ToJson()
    {
        SchemaVersion = CurrentSchemaVersion;
        return JsonSerializer.Serialize(this, JsonOptions);
    }

    /// <summary>
    /// Parses a project document of any supported schema version and migrates it
    /// forward to the current version. Throws <see cref="UserInputException"/> for
    /// malformed JSON, a missing/invalid schema version, or a version newer than
    /// this build understands (never silently downgrades a newer file).
    /// </summary>
    public static PafProject FromJson(string json)
    {
        ArgumentNullException.ThrowIfNull(json);
        if (json.Length > ProjectStore.MaxBytes || System.Text.Encoding.UTF8.GetByteCount(json) > ProjectStore.MaxBytes) throw new UserInputException("The project exceeds the 16 MiB supported authoring size.");
        JsonObject root;
        try { root = JsonNode.Parse(json) as JsonObject ?? throw new JsonException("Root is not an object."); }
        catch (JsonException ex) { throw new UserInputException("The project file (appwrap.project.json) is not valid JSON: " + ex.Message); }
        var migrated = ProjectMigrator.MigrateToCurrent(root);
        try
        {
            var project = migrated.Deserialize<PafProject>(JsonOptions)
                ?? throw new UserInputException("The project file (appwrap.project.json) could not be read.");
            if (project.Name == null || project.BuildModeHistory == null || project.UserChoices == null) throw new UserInputException("The project's name, history and user choices must have their declared text/array/object shapes.");
            if (project.Authoring is { } authoring)
            {
                if (authoring.AppVersion == null || authoring.MainExecutable == null || authoring.Targets == null || authoring.OutputPaths == null || authoring.RawFields == null || authoring.Documents == null || authoring.StandardOptions == null || authoring.StandardSetup == null
                    || authoring.StandardSetup.Setup == null || authoring.StandardSetup.Sections == null || authoring.StandardSetup.ScriptText == null || authoring.StandardSetup.RuntimePascal == null)
                    throw new UserInputException("Project authoring collections and standard setup data must have their declared object/array/text shapes.");
                if (authoring.Documents.Any(d => d == null || string.IsNullOrWhiteSpace(d.Id) || string.IsNullOrWhiteSpace(d.RelativePath) || d.Text == null || d.Language == null))
                    throw new UserInputException("Every saved document needs a stable identifier, relative path, language and exact text.");
                RequireDefined(authoring.SourceKind, "authoring.sourceKind");
                RequireDefined(authoring.Complexity, "authoring.complexity");
                RequireDefined(authoring.LaunchKind, "authoring.launchKind");
                RequireDefined(authoring.PackageKind, "authoring.packageKind");
                RequireDefined(authoring.SelectedOutput, "authoring.selectedOutput");
                RequireDefined(authoring.PortableExecutionKind, "authoring.portableExecutionKind");
                foreach (var target in authoring.Targets) RequireDefined(target, "authoring.targets");
                foreach (var mode in authoring.OutputPaths.Keys) RequireDefined(mode, "authoring.outputPaths key");
                if (authoring.StandardSetup.Setup.Any(p => p.Value == null) || authoring.StandardSetup.Sections.Any(p => p.Value == null || p.Value.Any(line => line == null))) throw new UserInputException("Standard setup fields and section lines must be text.");
            }
            return project;
        }
        catch (JsonException ex) { throw new UserInputException("The project file (appwrap.project.json) has an unexpected shape: " + ex.Message); }
        static void RequireDefined<T>(T value, string field) where T : struct, Enum
        {
            if (!Enum.IsDefined(value)) throw new UserInputException($"The project's {field} has an unsupported typed value ({value}). Choose a supported value in the saved JSON; keep unfinished text in RawFields. The file has not been changed.");
        }
    }
}

/// <summary>
/// Forward-only schema migrator chain for appwrap.project.json. Each step upgrades a
/// document exactly one version and fills the new fields with lossless defaults;
/// fields a step does not know about are left untouched, so migration never drops data.
/// </summary>
internal static class ProjectMigrator
{
    public static JsonObject MigrateToCurrent(JsonObject root)
    {
        if (root["schemaVersion"] is not JsonValue versionNode || !versionNode.TryGetValue<int>(out var version))
            throw new UserInputException("The project file (appwrap.project.json) has no readable schema version.");
        if (version > PafProject.CurrentSchemaVersion)
            throw new UserInputException($"The project file (appwrap.project.json) uses schema version {version}, which is newer than this version of AppWrap understands ({PafProject.CurrentSchemaVersion}). Update AppWrap to open this project.");
        if (version < 1)
            throw new UserInputException("The project file (appwrap.project.json) has an invalid schema version.");
        while (version < PafProject.CurrentSchemaVersion)
        {
            switch (version)
            {
                case 1: Migrate1To2(root); version = 2; break;
                case 2: Migrate2To3(root); version = 3; break;
                case 3: version = 4; break; // Nullable authoring preserves legacy inference and unknown fields.
                default: throw new UserInputException($"No migration exists from project schema version {version}.");
            }
            root["schemaVersion"] = version;
        }
        return root;
    }

    /// <summary>
    /// v1 shape: schemaVersion, name, pafSpecVersion, createdUtc.
    /// v2 adds sourceSnapshotHash, sourceSnapshotTruncated, buildModeHistory and
    /// userChoices, all defaulted empty/null — nothing a v1 file carried is changed.
    /// </summary>
    private static void Migrate1To2(JsonObject root)
    {
        // sourceSnapshotHash stays absent (deserializes as null) until a snapshot is taken.
        if (!root.ContainsKey("sourceSnapshotTruncated")) root["sourceSnapshotTruncated"] = false;
        if (!root.ContainsKey("buildModeHistory")) root["buildModeHistory"] = new JsonArray();
        if (!root.ContainsKey("userChoices")) root["userChoices"] = new JsonObject();
    }

    /// <summary>
    /// v3 adds iconPath and sidebarImagePath, both optional and null when absent —
    /// a v2 document carries no image choices, so there is nothing to fill in and
    /// nothing a v2 file carried is changed.
    /// </summary>
    private static void Migrate2To3(JsonObject root)
    {
        // iconPath / sidebarImagePath stay absent (deserialize as null) until chosen.
    }
}
