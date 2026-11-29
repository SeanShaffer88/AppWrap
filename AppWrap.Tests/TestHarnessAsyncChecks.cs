using System.IO;
using AppWrap.Build;
using AppWrap.Core.TestHarness;

/// <summary>
/// Phase 4 real end-to-end launch checks — Windows-only, like PalChecks.Async:
/// they launch actual processes through ProcessTestRunner, so they run only in
/// the real Windows test suite (Program.cs), never in the portable harness.
/// The fixture apps are this test executable copied under Fixture* names;
/// Program.Main dispatches on that name before doing anything else (see the
/// FixtureClean / FixtureLeaky / FixtureHang branches there).
/// </summary>
internal static class TestHarnessAsyncChecks
{
    public static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        var work = Path.Combine(evidence, "test-harness-real"); Directory.CreateDirectory(work);

        string MakePackage(string name, string exeName)
        {
            var package = Path.Combine(work, name);
            Directory.CreateDirectory(Path.Combine(package, "App", "AppInfo"));
            File.Copy(Environment.ProcessPath!, Path.Combine(package, exeName));
            // The renamed framework-dependent apphost still requests its original managed entry DLL.
            // Copy the current owned test build's complete flat managed closure, not just its EXE.
            var entry = typeof(TestHarnessAsyncChecks).Assembly.Location;
            if (string.IsNullOrWhiteSpace(entry)) throw new NotSupportedException("These framework-dependent fixture checks require the actual test build entry assembly.");
            var entryName = Path.GetFileNameWithoutExtension(entry);
            var support = Directory.EnumerateFiles(AppContext.BaseDirectory, "*.dll", SearchOption.TopDirectoryOnly)
                .Concat(new[] { Path.Combine(AppContext.BaseDirectory, entryName + ".deps.json"), Path.Combine(AppContext.BaseDirectory, entryName + ".runtimeconfig.json") }).ToArray();
            if (support.Length > 128 || support.Sum(path => new FileInfo(path).Length) > 128L * 1024 * 1024)
                throw new InvalidOperationException("Owned runtime fixture closure exceeds its file/byte budget.");
            foreach (var path in support) File.Copy(path, Path.Combine(package, Path.GetFileName(path)));
            check("real fixture includes its original entry DLL and framework-dependent host metadata", File.Exists(Path.Combine(package, Path.GetFileName(entry)))
                && File.Exists(Path.Combine(package, entryName + ".deps.json")) && File.Exists(Path.Combine(package, entryName + ".runtimeconfig.json")));
            File.WriteAllText(Path.Combine(package, "App", "AppInfo", "appinfo.ini"),
                "[Format]\nType=PortableApps.comFormat\nVersion=3.9\n[Details]\nName=Fixture App\nAppID=FixtureAppPortable\n[Control]\nStart=" + exeName + "\n");
            return package;
        }
        string ReportPath(string name) => Path.Combine(work, "reports", name, "test-report.json");
        HashSet<string> SandboxDirs() => Directory.EnumerateDirectories(Path.GetTempPath(), "appwrap-test-*").ToHashSet(StringComparer.OrdinalIgnoreCase);
        var sandboxesBefore = SandboxDirs();

        var unsafePackage = MakePackage("unsafe-path-probe", "FixtureLeakyProbe.exe");
        var invalidRoot = Path.Combine(work, "invalid-fixture-environment");
        var invalidProfile = Path.Combine(invalidRoot, "profile"); var invalidRoaming = Path.Combine(invalidRoot, "roaming");
        var invalidLocal = Path.Combine(invalidRoot, "local"); var invalidTemp = Path.Combine(invalidRoot, "temp");
        foreach (var folder in new[] { invalidProfile, invalidRoaming, invalidLocal, invalidTemp }) Directory.CreateDirectory(folder);
        var refused = await ProcessRunner.RunAsync(Path.Combine(unsafePackage, "FixtureLeakyProbe.exe"), [], unsafePackage, CancellationToken.None,
            timeout: TimeSpan.FromSeconds(10), environment: new Dictionary<string, string?>
            { ["USERPROFILE"] = invalidProfile, ["APPDATA"] = invalidRoaming, ["LOCALAPPDATA"] = invalidLocal, ["TEMP"] = invalidTemp, ["TMP"] = invalidTemp });
        File.WriteAllText(Path.Combine(work, "unsafe-path-probe.log"), refused.Log);
        check("leaky fixture refuses an explicitly owned invalid environment before any write", refused.ExitCode == 4
            && !File.Exists(Path.Combine(unsafePackage, "Data", "settings.ini")) && !Directory.Exists(Path.Combine(invalidRoaming, "FixtureApp")));

        var clean = await TestHarness.RunAsync(new TestRunRequest("Fixture App", TestRunMode.Portable, MakePackage("clean", "FixtureClean.exe"), ReportPath("clean")), CancellationToken.None);
        check("real clean fixture records tracked lifetime and limited host observation", clean.Report.Verdict == TestVerdict.Incomplete && clean.Report.ExitCode == 0
            && clean.Report.Boundary == ObservationBoundary.HostObservation && clean.Report.LifetimeComplete
            && clean.Report.CoverageIssues!.Any(issue => issue.Area == "Filesystem")
            && clean.Report.DetectedWrites.Any(w => w.Path == "Data/settings.ini" && w.Category == WriteCategory.PortableData));
        check("real clean fixture report is on disk", File.Exists(clean.ReportPath));

        var leaky = await TestHarness.RunAsync(new TestRunRequest("Fixture App", TestRunMode.Portable, MakePackage("leaky", "FixtureLeaky.exe"), ReportPath("leaky")), CancellationToken.None);
        check("real leaky fixture is flagged with a portability violation", leaky.Report.Verdict == TestVerdict.Fail
            && leaky.Report.Violations.Any(w => w.Root == WatchedRootKind.Profile && w.Path == "AppData/Roaming/FixtureApp/settings.ini" && w.Category == WriteCategory.ProfileLeakage));

        var watch = System.Diagnostics.Stopwatch.StartNew();
        var hung = await TestHarness.RunAsync(new TestRunRequest("Fixture App", TestRunMode.Portable, MakePackage("hang", "FixtureHang.exe"), ReportPath("hang"), Timeout: TimeSpan.FromSeconds(2)), CancellationToken.None);
        watch.Stop();
        check("real hanging fixture times out and fails", hung.Report.TimedOut && hung.Report.Verdict == TestVerdict.Fail && watch.Elapsed < TimeSpan.FromSeconds(20));
        check("real runs clean their sandboxes, including after a timeout kill", SandboxDirs().SetEquals(sandboxesBefore));
    }
}
