using System.Reflection;
using System.Runtime.ExceptionServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.Projects;

internal static partial class ProjectChecks
{
    private static void CapturedFileIdentityChecks(string evidence, Action<string, bool> check, Action<string, Action> reject)
    {
        var root = Path.Combine(evidence, "read-identity"); Directory.CreateDirectory(root);
        var original = new PafProject { Name = "Read A", Authoring = new() { SourceFolder = root } };
        original.Authoring!.RawFields["Invalid:retained"] = "unfinished user draft";
        original.ExtensionData = new() { ["futureIdentityField"] = JsonSerializer.SerializeToElement(new { value = "retained" }) };
        var path = ProjectStore.PathFor(root);
        var a = Encoding.UTF8.GetBytes(original.ToJson()); File.WriteAllBytes(path, a);
        var observedA = Capture(path, optional: false);
        check("project captured identity hashes exact parsed raw bytes", Observed<string>(observedA, "Sha256") == Convert.ToHexString(SHA256.HashData(a))
            && Observed<long>(observedA, "Length") == a.LongLength && Observed<bool>(observedA, "Exists"));
        var replacement = new PafProject { Name = "External B", Authoring = new() { SourceFolder = root } };
        var b = Encoding.UTF8.GetBytes(replacement.ToJson()); File.WriteAllBytes(path, b);
        var session = Construct(observedA);
        check("project session constructs A from captured bytes after pathname replacement B", session.Project.Name == "Read A"
            && session.Authoring.RawFields["Invalid:retained"] == "unfinished user draft");
        session.Project.Name = "Local unsaved edit";
        reject("project save refuses replacement made before session construction", session.Save);
        check("project concurrent replacement remains byte-identical after refused save", File.ReadAllBytes(path).SequenceEqual(b));

        var missingRoot = Path.Combine(root, "missing"); Directory.CreateDirectory(missingRoot);
        var missingPath = ProjectStore.PathFor(missingRoot); var missing = Capture(missingPath, optional: true);
        check("project missing is explicit captured state", !Observed<bool>(missing, "Exists") && Observed<long>(missing, "Length") == 0);
        File.WriteAllBytes(missingPath, b);
        var inferred = Construct(missing); inferred.Project.Name = "Inferred draft";
        reject("project missing then appeared refuses save instead of adopting appeared identity", inferred.Save);
        check("project appeared record is preserved exactly", File.ReadAllBytes(missingPath).SequenceEqual(b));

        var externalRoot = Path.Combine(root, "external"); Directory.CreateDirectory(externalRoot);
        var source = Path.Combine(root, "application"); Directory.CreateDirectory(source);
        var externalPath = Path.Combine(externalRoot, "chosen.json");
        var international = new PafProject { Name = "Café 漢字", Authoring = new() { SourceFolder = source } };
        international.Authoring!.RawFields["Invalid:custom"] = "still unfinished";
        international.ExtensionData = new() { ["futureUnicode"] = JsonSerializer.SerializeToElement("preserved") };
        string unicodeJson = international.ToJson().Replace("\\u00E9", "é", StringComparison.Ordinal).Replace("\\u6F22", "漢", StringComparison.Ordinal).Replace("\\u5B57", "字", StringComparison.Ordinal);
        var bom = Encoding.UTF8.GetPreamble().Concat(Encoding.UTF8.GetBytes(unicodeJson)).ToArray(); File.WriteAllBytes(externalPath, bom);
        var unrelated = ProjectStore.PathFor(externalRoot); File.WriteAllText(unrelated, "unrelated conventional record");
        using (var unrelatedLock = new FileStream(unrelated, FileMode.Open, FileAccess.Read, FileShare.None))
        {
            var external = ProjectSession.OpenFile(externalPath);
            check("external project never reads unrelated conventional project identity", external.ProjectFilePath == Path.GetFullPath(externalPath)
                && external.Project.Name == international.Name && external.SourceRoot == source);
            check("project BOM identity is original bytes not decoded re-encoding", SavedHash(external) == Convert.ToHexString(SHA256.HashData(bom))
                && unicodeJson.Contains("Café 漢字", StringComparison.Ordinal));
            external.Save();
            var saved = ProjectSession.OpenFile(externalPath);
            check("external save preserves non-ASCII unknown fields and inactive invalid drafts", saved.Project.Name == international.Name
                && saved.Project.ExtensionData!.ContainsKey("futureUnicode") && saved.Authoring.RawFields["Invalid:custom"] == "still unfinished"
                && SavedHash(external) == Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(externalPath))));
        }
        var conventional = ProjectSession.Open(root); conventional.Project.Name = "Conventional saved"; conventional.Save();
        check("unchanged conventional session save still works", ProjectStore.Load(root)!.Name == "Conventional saved");

        var oversizedRoot = Path.Combine(root, "oversized"); Directory.CreateDirectory(oversizedRoot);
        using (var oversized = new FileStream(ProjectStore.PathFor(oversizedRoot), FileMode.CreateNew, FileAccess.Write, FileShare.None)) oversized.SetLength(ProjectStore.MaxBytes + 1L);
        reject("project oversize rejected by opened-handle length before allocation", () => ProjectStore.Load(oversizedRoot));
        var blockedRoot = Path.Combine(root, "locked"); Directory.CreateDirectory(blockedRoot); ProjectStore.Save(blockedRoot, original);
        using (var locked = new FileStream(ProjectStore.PathFor(blockedRoot), FileMode.Open, FileAccess.Read, FileShare.None))
        {
            bool failed = false; try { _ = ProjectStore.Load(blockedRoot); } catch (IOException) { failed = true; }
            check("project IO uncertainty is not treated as missing", failed);
        }
        var directoryRoot = Path.Combine(root, "directory"); Directory.CreateDirectory(ProjectStore.PathFor(directoryRoot));
        bool nonFile = false;
        try { _ = ProjectStore.Load(directoryRoot); } catch (UnauthorizedAccessException) { nonFile = true; } catch (IOException) { nonFile = true; } catch (UserInputException) { nonFile = true; }
        check("project directory cannot become a missing file observation", nonFile);
        var malformed = Path.Combine(root, "invalid.json"); File.WriteAllText(malformed, "{invalid");
        reject("invalid project publishes no partial session", () => ProjectSession.OpenFile(malformed));

        var target = Path.Combine(root, "link-target"); Directory.CreateDirectory(target); File.WriteAllBytes(ProjectStore.PathFor(target), b);
        var link = Path.Combine(root, "link-alias");
        var junction = ProcessRunner.RunAsync(Path.Combine(Environment.SystemDirectory, "cmd.exe"), ["/d", "/c", "mklink", "/J", link, target], root, default, TimeSpan.FromSeconds(10)).GetAwaiter().GetResult();
        check("project identity owned junction fixture created", junction.ExitCode == 0);
        reject("project identity refuses linked parent path", () => ProjectStore.Load(link));
        check("project identity rejection preserves linked target bytes", File.ReadAllBytes(ProjectStore.PathFor(target)).SequenceEqual(b));
    }
    private static object Capture(string path, bool optional)
    {
        var type = typeof(ProjectStore).Assembly.GetType("AppWrap.Core.Projects.ProjectFileSnapshot", throwOnError: true)!;
        var read = type.GetMethod("Read", BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.DeclaredOnly,
            binder: null, types: [typeof(string), typeof(bool), typeof(CancellationToken)], modifiers: null)
            ?? throw new IOException("The narrow captured-project test seam changed.");
        return InvokeReadSeam(read, [path, optional, CancellationToken.None])!;
    }
    private static ProjectSession Construct(object observed)
    {
        var build = typeof(ProjectSession).GetMethod("FromReadSnapshot", BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.DeclaredOnly,
            binder: null, types: [observed.GetType(), typeof(CancellationToken)], modifiers: null)
            ?? throw new IOException("The narrow captured-session test seam changed.");
        return (ProjectSession)InvokeReadSeam(build, [observed, CancellationToken.None])!;
    }
    private static object? InvokeReadSeam(MethodInfo method, object[] arguments)
    {
        try { return method.Invoke(null, arguments); }
        catch (TargetInvocationException error) when (error.InnerException != null)
        { ExceptionDispatchInfo.Capture(error.InnerException).Throw(); throw; }
    }
    private static T Observed<T>(object value, string property) => (T)(value.GetType().GetProperty(property,
        BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.DeclaredOnly)?.GetValue(value) ?? throw new IOException("Missing captured identity observation."));
    private static string SavedHash(ProjectSession session)
    {
        var observed = typeof(ProjectSession).GetField("savedFile", BindingFlags.NonPublic | BindingFlags.Instance)!.GetValue(session)!;
        return Observed<string>(observed, "Sha256");
    }
}
