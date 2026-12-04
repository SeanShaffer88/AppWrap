using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AppWrap.Build;
using AppWrap.Core;

internal static class UpgradeRetirementChecks
{
    public static void Run(string evidence, Action<string, bool> check)
    {
        string fixture = Path.Combine(Path.GetFullPath(evidence), "upgrade-retirement-" + Guid.NewGuid().ToString("N"));
        string installed = Path.Combine(fixture, "installed"); Directory.CreateDirectory(installed);
        void Put(string path, string text) { string file = Path.Combine(installed, path.Replace('/', Path.DirectorySeparatorChar)); Directory.CreateDirectory(Path.GetDirectoryName(file)!); File.WriteAllText(file, text, new UTF8Encoding(false)); }
        object Row(string path, string text) => new { path, bytes = Encoding.UTF8.GetByteCount(text), sha256 = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text))) };
        string Manifest(string name, object[] files, string[] directories) { string path = Path.Combine(fixture, name); File.WriteAllText(path, JsonSerializer.Serialize(new { schemaVersion = 2, platform = "win-x64", version = name, files, directories })); return path; }
        string Hash(string path) { using var file = File.OpenRead(path); return Convert.ToHexString(SHA256.HashData(file)); }
        var oldFiles = new[] { Row("retire.bin", "old"), Row("required.bin", "one"), Row("modified.bin", "old"), Row("resized.bin", "old"), Row("Data/user.ini", "state"), Row("type.bin", "old"), Row("missing.bin", "old") };
        Put("retire.bin", "old"); Put("required.bin", "one"); Put("modified.bin", "new"); Put("resized.bin", "longer"); Put("foreign.bin", "foreign"); Put("Data/user.ini", "state");
        Put("nonempty-owned/foreign.txt", "user"); Put("type.bin/foreign.txt", "user");
        Directory.CreateDirectory(Path.Combine(installed, "empty-owned")); Directory.CreateDirectory(Path.Combine(installed, "kept-parent"));
        string[] oldDirs = ["Data", "empty-owned", "nonempty-owned", "kept-parent"];
        string previous = Manifest("previous.json", oldFiles, oldDirs), candidate = Manifest("candidate.json", [Row("REQUIRED.BIN", "two"), Row("kept-parent/future.dll", "future")], []);
        UpgradeRetirementPlan Plan(string? next = null) => UpgradeRetirementPlanner.Plan(installed, previous, Hash(previous), next ?? candidate, Hash(next ?? candidate));
        void Refuses(string name, Action action) { try { action(); } catch (UserInputException) { check(name, true); return; } throw new Exception("Accepted invalid retirement input: " + name); }
        byte[] previousBytes = File.ReadAllBytes(previous), candidateBytes = File.ReadAllBytes(candidate);
        var rules = UpgradeRetirementPlanner.CreateRules(previousBytes, Hash(previous), candidateBytes, Hash(candidate));
        check("pure retirement rules bind both exact manifest identities and versions", rules.SchemaVersion == 1 && rules.PredecessorManifestSha256 == Hash(previous) && rules.CandidateManifestSha256 == Hash(candidate) && rules.PredecessorVersion == "previous.json" && rules.CandidateVersion == "candidate.json");
        check("pure retirement rules are manifest difference rather than installed-state claims", rules.Files.Any(f => f.RelativePath == "missing.bin") && rules.Files.Any(f => f.RelativePath == "modified.bin") && rules.Files.All(f => !f.RelativePath.Equals("required.bin", StringComparison.OrdinalIgnoreCase)));
        check("pure retirement rules carry predecessor content hash and length", rules.Files.Single(f => f.RelativePath == "retire.bin") is { Bytes: 3 } rule && rule.Sha256 == Hash(Path.Combine(installed, "retire.bin")));
        check("pure retirement rules exclude Data and candidate implicit parents", rules.Files.All(f => !f.RelativePath.StartsWith("Data/", StringComparison.OrdinalIgnoreCase)) && !rules.DirectoryCandidates.Contains("Data") && !rules.DirectoryCandidates.Contains("kept-parent") && rules.Retained.Any(d => d.Code == "ProtectedData"));
        check("pure directory rules remain unexecuted emptiness candidates", rules.DirectoryCandidates.Contains("nonempty-owned") && rules.Guidance.Contains("no installed state was inspected", StringComparison.Ordinal));
        check("pure retirement output collections are immutable", ((IList<UpgradeRetirementFileRule>)rules.Files).IsReadOnly && ((IList<string>)rules.DirectoryCandidates).IsReadOnly);
        previousBytes.AsSpan().Fill(0); candidateBytes.AsSpan().Fill(0);
        check("pure retirement results do not retain mutable caller byte buffers", rules.Files.Any(f => f.RelativePath == "retire.bin") && rules.CandidateVersion == "candidate.json");
        Refuses("pure rules reject predecessor pin mismatch", () => UpgradeRetirementPlanner.CreateRules(File.ReadAllBytes(previous), new string('0', 64), File.ReadAllBytes(candidate), Hash(candidate)));
        Refuses("pure rules reject candidate pin mismatch", () => UpgradeRetirementPlanner.CreateRules(File.ReadAllBytes(previous), Hash(previous), File.ReadAllBytes(candidate), new string('0', 64)));
        Refuses("pure rules reject empty manifests before parsing", () => UpgradeRetirementPlanner.CreateRules(ReadOnlyMemory<byte>.Empty, new string('0', 64), File.ReadAllBytes(candidate), Hash(candidate)));
        Refuses("pure rules enforce bounded manifest bytes", () => UpgradeRetirementPlanner.CreateRules(new byte[2 * 1024 * 1024 + 1], new string('0', 64), File.ReadAllBytes(candidate), Hash(candidate)));
        var plan = Plan();
        check("retirement computes case-insensitive predecessor minus candidate", plan.Files.Count == 1 && plan.Files[0].RelativePath == "retire.bin");
        check("retirement binds exact predecessor hash length and native file identity", plan.Files[0].Bytes == 3 && plan.Files[0].Sha256 == Hash(Path.Combine(installed, "retire.bin")) && plan.Files[0].FileId != 0);
        check("retirement preserves same-length modified content", plan.Retained.Any(d => d.RelativePath == "modified.bin" && d.Code == "ContentChanged"));
        check("retirement preserves changed length", plan.Retained.Any(d => d.RelativePath == "resized.bin" && d.Code == "LengthChanged"));
        check("retirement reports foreign files", plan.Retained.Any(d => d.RelativePath == "foreign.bin" && d.Code == "Untracked"));
        check("retirement preserves manifest-listed Data without traversal", plan.Files.All(f => !f.RelativePath.StartsWith("Data/", StringComparison.OrdinalIgnoreCase)) && plan.Retained.Any(d => d.Code == "ProtectedData"));
        check("retirement preserves file-to-directory replacement", plan.Files.All(f => f.RelativePath != "type.bin") && plan.Retained.Any(d => d.RelativePath == "type.bin"));
        check("retirement reports absent predecessor without deletion authority", plan.Retained.Any(d => d.RelativePath == "missing.bin" && d.Code == "NotObserved"));
        check("retirement proposes only presently empty predecessor-owned directory", plan.EmptyDirectories.Count == 1 && plan.EmptyDirectories[0].RelativePath == "empty-owned" && plan.EmptyDirectories[0].FileId != 0);
        check("retirement preserves nonempty directory with foreign child", plan.Retained.Any(d => d.RelativePath == "nonempty-owned" && d.Code == "DirectoryNotEmpty"));
        check("retirement preserves implicit candidate parent", plan.EmptyDirectories.All(d => d.RelativePath != "kept-parent"));
        check("retirement snapshot outputs are immutable", ((IList<UpgradeRetirementFile>)plan.Files).IsReadOnly && ((IList<UpgradeRetirementDirectory>)plan.EmptyDirectories).IsReadOnly);
        check("retirement is explicitly inspection-only", plan.InspectionComplete && plan.Guidance.Contains("No file was removed", StringComparison.Ordinal));
        check("retirement has not changed installed bytes", File.ReadAllText(Path.Combine(installed, "retire.bin")) == "old" && File.ReadAllText(Path.Combine(installed, "foreign.bin")) == "foreign" && File.ReadAllText(Path.Combine(installed, "Data/user.ini")) == "state");
        using (var locked = new FileStream(Path.Combine(installed, "retire.bin"), FileMode.Open, FileAccess.ReadWrite, FileShare.None))
        {
            var blocked = Plan();
            check("retirement unknown access withholds all proposals", !blocked.InspectionComplete && blocked.Files.Count == 0 && blocked.EmptyDirectories.Count == 0 && blocked.Retained.Any(d => d.Code == "Unknown"));
        }
        Refuses("retirement rejects wrong pinned predecessor hash", () => UpgradeRetirementPlanner.Plan(installed, previous, new string('0', 64), candidate, Hash(candidate)));
        Refuses("retirement rejects wrong pinned candidate hash", () => UpgradeRetirementPlanner.Plan(installed, previous, Hash(previous), candidate, new string('0', 64)));
        foreach (string unsafePath in new[] { "../outside", "C:/outside", "x\\y", "a/../b", "a.", "a/", "NUL", "COM¹", "a//b", "x:stream" })
        {
            string malformed = Manifest("invalid-" + Guid.NewGuid().ToString("N") + ".json", [Row(unsafePath, "old")], []);
            Refuses("retirement rejects unsafe ownership path " + unsafePath, () => Plan(malformed));
        }
        string duplicate = Manifest("duplicate.json", [Row("same.bin", "old"), Row("SAME.bin", "old")], []);
        Refuses("retirement rejects case-alias manifest ownership", () => Plan(duplicate));
        Refuses("pure rules share case-alias ownership validation", () => UpgradeRetirementPlanner.CreateRules(File.ReadAllBytes(previous), Hash(previous), File.ReadAllBytes(duplicate), Hash(duplicate)));
        string ancestor = Manifest("ancestor.json", [Row("file", "old"), Row("file/child", "old")], []);
        Refuses("retirement rejects file-ancestor ownership", () => Plan(ancestor));
        string wrongLength = Manifest("negative.json", [new { path = "negative", bytes = -1, sha256 = new string('A', 64) }], []);
        Refuses("retirement rejects negative manifest length", () => Plan(wrongLength));
        string duplicateJson = Path.Combine(fixture, "duplicate-fields.json");
        File.WriteAllText(duplicateJson, "{\"schemaVersion\":2,\"schemaVersion\":2,\"platform\":\"win-x64\",\"version\":\"v\",\"files\":[],\"directories\":[]}");
        Refuses("retirement rejects duplicate JSON fields", () => Plan(duplicateJson));
        string fileToDirectory = Manifest("file-to-directory.json", [], ["retire.bin"]);
        check("candidate type migration never becomes file retirement", Plan(fileToDirectory).Files.All(f => f.RelativePath != "retire.bin"));
        string implicitDirectory = Manifest("implicit-directory.json", [Row("retire.bin/future.dll", "future")], []);
        check("implicit candidate directory migration remains retained", Plan(implicitDirectory).Files.All(f => f.RelativePath != "retire.bin"));
        check("pure rules preserve implicit file-to-directory candidate paths", UpgradeRetirementPlanner.CreateRules(File.ReadAllBytes(previous), Hash(previous), File.ReadAllBytes(implicitDirectory), Hash(implicitDirectory)).Files.All(f => f.RelativePath != "retire.bin"));
        using (var cancelled = new CancellationTokenSource())
        {
            cancelled.Cancel(); bool stopped = false;
            try { UpgradeRetirementPlanner.Plan(installed, previous, Hash(previous), candidate, Hash(candidate), cancelled.Token); } catch (OperationCanceledException) { stopped = true; }
            check("retirement cancellation is preserved", stopped && File.Exists(Path.Combine(installed, "retire.bin")));
        }
        string link = Path.Combine(installed, "linked.bin");
        if (!CreateHardLink(link, Path.Combine(installed, "retire.bin"), IntPtr.Zero)) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        var hardlinked = Plan();
        check("retirement preserves hard-linked predecessor file", hardlinked.Files.Count == 0 && hardlinked.Retained.Any(d => d.RelativePath == "retire.bin" && d.Code == "Linked"));
        string outside = Path.Combine(fixture, "outside"); Directory.CreateDirectory(outside); File.WriteAllText(Path.Combine(outside, "keep.txt"), "outside");
        try
        {
            Directory.CreateSymbolicLink(Path.Combine(installed, "linked-directory"), outside);
            var linkedPlan = Plan();
            check("retirement refuses reparse traversal", linkedPlan.Retained.Any(d => d.RelativePath == "linked-directory" && d.Code == "Linked") && !linkedPlan.Retained.Any(d => d.RelativePath.StartsWith("linked-directory/", StringComparison.Ordinal)) && File.ReadAllText(Path.Combine(outside, "keep.txt")) == "outside");
        }
        catch (UnauthorizedAccessException) { Console.WriteLine("SKIP: symbolic-link creation requires an unavailable privilege; no elevation attempted."); }
        catch (IOException error) when ((error.HResult & 0xffff) == 1314) { Console.WriteLine("SKIP: symbolic-link creation requires privilege1314; no elevation attempted."); }
        File.WriteAllText(Path.Combine(fixture, "README.txt"), "Owned retirement inspection fixture. No installer or packaged app ran; no fixture cleanup was attempted.");
        Console.WriteLine("Retirement fixture retained: " + fixture);
    }

    [DllImport("kernel32.dll", EntryPoint = "CreateHardLinkW", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)] private static extern bool CreateHardLink(string name, string existing, IntPtr security);
}
