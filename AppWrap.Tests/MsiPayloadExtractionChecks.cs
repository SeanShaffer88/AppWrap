using System.Collections.Immutable;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using AppWrap.Build.Pipeline;
using AppWrap.Core;

/// <summary>Original static engine-closure fixtures; never starts an extractor, installer or Sandboxie.</summary>
internal static class MsiPayloadExtractionChecks
{
    private static bool Refuses(Action action)
    {
        try { action(); return false; }
        catch (Exception error) when (error is IOException or InvalidDataException or UnauthorizedAccessException or Win32Exception or UserInputException) { return true; }
    }

    internal static void Run(Action<string, bool> check)
    {
        check("canonical lessMSI arguments preserve a source with spaces and trailing target separator",
            EngineBackend.LessMsiArguments(@"C:\owned\input with spaces.msi", @"C:\owned\output").SequenceEqual(new[] { "x", @"C:\owned\input with spaces.msi", "C:\\owned\\output\\" }));
        check("canonical lessMSI target separator is added exactly once",
            EngineBackend.LessMsiArguments(@"C:\owned\input.msi", "C:\\owned\\output\\").SequenceEqual(new[] { "x", @"C:\owned\input.msi", "C:\\owned\\output\\" }));
        if (!OperatingSystem.IsWindows()) throw new PlatformNotSupportedException("Owned engine pin fixtures require Windows.");
        var parent = Path.Combine(Path.GetTempPath(), "AppWrap.MsiCohort." + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(parent);
        string Root(string label)
        {
            var root = Path.Combine(parent, label); Directory.CreateDirectory(root);
            File.WriteAllText(Path.Combine(root, "lessmsi.exe"), "Original inert fixture, not a PE or executable payload.");
            return root;
        }
        try
        {
            var root = Root("identity"); Directory.CreateDirectory(Path.Combine(root, "empty"));
            var dependency = Path.Combine(root, "dependency.dll"); File.WriteAllBytes(dependency, [1, 2, 3]);
            var snapshot = MsiExtractorCohort.Capture(root);
            var entry = snapshot.Files.Single(x => x.RelativePath == "dependency.dll");
            check("MSI cohort captures exact dependency bytes/hash and empty-directory identity", entry.Bytes == 3
                && entry.Sha256 == Convert.ToHexString(SHA256.HashData(new byte[] { 1, 2, 3 })) && snapshot.Directories.Contains("empty"));
            using (var pin = MsiExtractorCohort.Hold(snapshot))
            {
                pin.Verify();
                check("unchanged MSI cohort verifies while files and directories remain pinned", true);
                check("held MSI dependency refuses concurrent write", Refuses(() => { using var writer = File.Open(dependency, FileMode.Open, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete); }));
                check("held MSI dependency refuses deletion", Refuses(() => File.Delete(dependency)));
                check("held cohort root refuses rename", Refuses(() => Directory.Move(root, root + "-moved")));
                check("held empty dependency directory refuses deletion", Refuses(() => Directory.Delete(Path.Combine(root, "empty"))));
            }
            File.WriteAllBytes(dependency, [4]); Directory.Move(root, root + "-released"); Directory.Move(root + "-released", root);
            check("MSI cohort disposal releases file and root handles", File.ReadAllBytes(dependency).SequenceEqual(new byte[] { 4 }));

            var changed = Root("changed"); var changedSnapshot = MsiExtractorCohort.Capture(changed);
            File.AppendAllText(Path.Combine(changed, "lessmsi.exe"), "changed");
            check("changed executable refuses before tool launch", Refuses(() => { using var pin = MsiExtractorCohort.Hold(changedSnapshot); }));
            var missing = Root("missing"); var missingSnapshot = MsiExtractorCohort.Capture(missing); File.Delete(Path.Combine(missing, "lessmsi.exe"));
            check("missing executable refuses before tool launch", Refuses(() => { using var pin = MsiExtractorCohort.Hold(missingSnapshot); }));
            var added = Root("added"); var addedSnapshot = MsiExtractorCohort.Capture(added); File.WriteAllText(Path.Combine(added, "injected.config"), "extra");
            check("new config file cannot enter an old cohort", Refuses(() => { using var pin = MsiExtractorCohort.Hold(addedSnapshot); }));
            var emptyAdded = Root("empty-added"); var emptyAddedSnapshot = MsiExtractorCohort.Capture(emptyAdded); Directory.CreateDirectory(Path.Combine(emptyAdded, "new-empty"));
            check("new empty directory invalidates an old cohort", Refuses(() => { using var pin = MsiExtractorCohort.Hold(emptyAddedSnapshot); }));
            var emptyRemoved = Root("empty-removed"); Directory.CreateDirectory(Path.Combine(emptyRemoved, "old-empty")); var emptyRemovedSnapshot = MsiExtractorCohort.Capture(emptyRemoved);
            Directory.Delete(Path.Combine(emptyRemoved, "old-empty"));
            check("removed empty directory invalidates an old cohort", Refuses(() => { using var pin = MsiExtractorCohort.Hold(emptyRemovedSnapshot); }));
            var during = Root("during-pin"); var duringSnapshot = MsiExtractorCohort.Capture(during);
            using (var pin = MsiExtractorCohort.Hold(duringSnapshot))
            {
                File.WriteAllText(Path.Combine(during, "late.dll"), "late");
                check("membership is rechecked while original files remain held", Refuses(() => pin.Verify()));
            }
            var duringDirectory = Root("during-directory-pin"); var duringDirectorySnapshot = MsiExtractorCohort.Capture(duringDirectory);
            using (var pin = MsiExtractorCohort.Hold(duringDirectorySnapshot))
            {
                Directory.CreateDirectory(Path.Combine(duringDirectory, "late-empty"));
                check("empty directory membership is rechecked before child invocation", Refuses(() => pin.Verify()));
            }
            var identitySnapshot = MsiExtractorCohort.Capture(root);
            var stableEntry = identitySnapshot.Files.Single(x => x.RelativePath == "dependency.dll");
            var duplicate = identitySnapshot with { Files = identitySnapshot.Files.Add(stableEntry with { RelativePath = "DEPENDENCY.DLL" }) };
            check("case-colliding file identity cannot be adopted", Refuses(() => { using var pin = MsiExtractorCohort.Hold(duplicate); }));
            var directoryCollision = identitySnapshot with { Directories = identitySnapshot.Directories.Add("EMPTY") };
            check("case-colliding directory identity cannot be adopted", Refuses(() => { using var pin = MsiExtractorCohort.Hold(directoryCollision); }));
            var escape = identitySnapshot with { Files = ImmutableArray.Create(stableEntry with { RelativePath = "../outside.dll" }) };
            check("escaping relative file identity refuses", Refuses(() => { using var pin = MsiExtractorCohort.Hold(escape); }));
            using (var cancelled = new CancellationTokenSource())
            {
                cancelled.Cancel(); bool captureCancelled = false, holdCancelled = false;
                try { _ = MsiExtractorCohort.Capture(root, cancelled.Token); } catch (OperationCanceledException error) { captureCancelled = error.CancellationToken == cancelled.Token; }
                try { using var pin = MsiExtractorCohort.Hold(MsiExtractorCohort.Capture(root), cancelled.Token); } catch (OperationCanceledException error) { holdCancelled = error.CancellationToken == cancelled.Token; }
                check("cohort Capture and Hold preserve original cancellation token", captureCancelled && holdCancelled);
            }
            var fileLimit = Root("file-count");
            for (int i = 0; i < 1024; i++) File.WriteAllText(Path.Combine(fileLimit, "entry-" + i.ToString("D4")), "");
            check("1025 real files exceed finite MSI engine file cap", Refuses(() => MsiExtractorCohort.Capture(fileLimit)));
            var oversize = Root("oversize"); using (var file = File.Create(Path.Combine(oversize, "large.bin"))) file.SetLength(32L * 1024 * 1024 + 1);
            check("oversized MSI member refuses on metadata before hashing", Refuses(() => MsiExtractorCohort.Capture(oversize)));
            var total = Root("aggregate");
            for (int i = 0; i < 5; i++) { using var file = File.Create(Path.Combine(total, "large-" + i)); file.SetLength(32L * 1024 * 1024); }
            check("aggregate MSI engine bytes cannot exceed128MiB", Refuses(() => MsiExtractorCohort.Capture(total)));
            var depth = Root("depth"); string deepest = depth;
            for (int i = 0; i < 33; i++) { deepest = Path.Combine(deepest, "d"); Directory.CreateDirectory(deepest); }
            check("empty directory nesting still has a finite depth limit", Refuses(() => MsiExtractorCohort.Capture(depth)));
            var directories = Root("entry-count");
            for (int i = 0; i < 4097; i++) Directory.CreateDirectory(Path.Combine(directories, "d" + i.ToString("D4")));
            check("empty directories count toward total engine entry limit", Refuses(() => MsiExtractorCohort.Capture(directories)));
            var linkedRoot = Root("linked"); var target = Root("owned-link-target"); var link = Path.Combine(linkedRoot, "linked-dir");
            if (CreateSymbolicLinkW(link, target, 3))
            {
                try { check("linked engine directory refuses before traversal", Refuses(() => MsiExtractorCohort.Capture(linkedRoot))); }
                finally { Directory.Delete(link); }
            }
            else
            {
                int error = Marshal.GetLastPInvokeError();
                if (error is not (5 or 1314)) throw new Win32Exception(error, "Original owned symbolic-link fixture setup failed.");
                Console.WriteLine("UNSUPPORTED: actual MSI cohort symbolic-link fixture requires existing permission; native error=" + error);
            }
            var release = Root("failure-release"); var releaseSnapshot = MsiExtractorCohort.Capture(release); File.WriteAllText(Path.Combine(release, "extra"), "x");
            _ = Refuses(() => { using var pin = MsiExtractorCohort.Hold(releaseSnapshot); });
            Directory.Move(release, release + "-released"); Directory.Move(release + "-released", release);
            check("failed cohort acquisition releases all earlier directory pins", Directory.Exists(release));
        }
        finally
        {
            var canonical = Path.GetFullPath(parent);
            if (!canonical.StartsWith(Path.GetFullPath(Path.GetTempPath()), StringComparison.OrdinalIgnoreCase) || !Path.GetFileName(canonical).StartsWith("AppWrap.MsiCohort.", StringComparison.Ordinal))
                throw new IOException("Original cohort fixture cleanup boundary changed.");
            Directory.Delete(canonical, true);
        }
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] [return: MarshalAs(UnmanagedType.U1)]
    private static extern bool CreateSymbolicLinkW(string link, string target, uint flags);
}
