using System.Diagnostics;
using System.Text.Json;
using AppWrap.Build;

internal static partial class NativeChildChecks
{
    internal static void PureCases(Action<string, bool> check)
    {
        var path = @"C:\Program Files\AppWrap\tool.exe";
        var samples = new[] { "", "plain", "two words", "éλ漢字", "a\"b", "ends\\", "slashes\\\\\"tail\\" };
        check("native argument encoder preserves quoted empty and trailing slashes", ProcessRunner.EncodeWindowsArgument("") == "\"\""
            && ProcessRunner.EncodeWindowsArgument("ends\\") == "\"ends\\\\\"");
        check("native raw suffix remains exactly the authorized characters", ProcessRunner.EncodeCommandLine(path, [], "/env:TEST=\"two words\" /wait \"C:\\App.exe\"")
            == "\"" + path + "\" /env:TEST=\"two words\" /wait \"C:\\App.exe\"");
        var prefix = ProcessRunner.EncodeCommandLine(path, []);
        check("native ordinary literals preserve ArgumentList minimal spelling for explicit cmd flags", ProcessRunner.EncodeCommandLine(path, ["/d", "/c", "mklink", "/J"])
            == prefix + " /d /c mklink /J");
        check("native ordinary Unicode and literal trailing backslashes remain unquoted", ProcessRunner.EncodeCommandLine(path, ["plain", "éλ漢字", "ends\\"])
            == prefix + " plain éλ漢字 ends\\");
        check("native ordinary empty space and tab tokens are quoted", ProcessRunner.EncodeCommandLine(path, ["", "two words", "a\tb"])
            == prefix + " \"\" \"two words\" \"a\tb\"");
        check("native ordinary embedded quote retains original escape rule", ProcessRunner.EncodeCommandLine(path, ["a\"b"])
            == prefix + " \"a\\\"b\"");
        check("native ordinary quoted trailing slash run remains doubled", ProcessRunner.EncodeCommandLine(path, ["two words\\"])
            == prefix + " \"two words\\\\\"");
        int acceptedRaw = 32766 - prefix.Length - 1;
        check("native final UTF16 boundary includes argv0 quotes separator and NUL", ProcessRunner.EncodeCommandLine(path, [], new string('a', acceptedRaw)).Length == 32766);
        Reject<ArgumentException>("native final boundary rejects one extra WCHAR", () => ProcessRunner.EncodeCommandLine(path, [], new string('a', acceptedRaw + 1)), check);
        Reject<ArgumentException>("native argument NUL refuses before creation", () => ProcessRunner.EncodeCommandLine(path, ["a\0b"]), check);
        Reject<ArgumentException>("native raw NUL refuses before creation", () => ProcessRunner.EncodeCommandLine(path, [], "x\0y"), check);
        var block = ProcessRunner.EncodeEnvironment(new Dictionary<string, string?> { ["z"] = "last", ["A"] = "first" }, false);
        check("native environment is ordered and double terminated", block == "A=first\0z=last\0\0");
        check("native empty environment is double terminated", ProcessRunner.EncodeEnvironment([], true) == "\0\0");
        foreach (System.Collections.DictionaryEntry inherited in Environment.GetEnvironmentVariables())
        {
            var name = (string)inherited.Key; var value = (string)inherited.Value!;
            if (name.Length == 3 && name[0] == '=' && char.IsAsciiLetter(name[1]) && name[2] == ':')
            {
                check("native existing drive pseudo variable retains exact inherited value", ProcessRunner.EncodeEnvironment([new(name, value)], false) == name + "=" + value + "\0\0");
                Reject<ArgumentException>("native isolated environment refuses even inherited drive pseudo variables", () => ProcessRunner.EncodeEnvironment([new(name, value)], true), check);
            }
        }
        Reject<ArgumentException>("native environment duplicate case refuses", () => ProcessRunner.EncodeEnvironment([new("PATH", "a"), new("Path", "b")], false), check);
        var unownedDrive = (Environment.GetEnvironmentVariables()["=Z:"] as string ?? "Z:\\invented") + "-different";
        Reject<ArgumentException>("native environment new drive pseudo variable refuses", () => ProcessRunner.EncodeEnvironment([new("=Z:", unownedDrive)], false), check);
        Reject<ArgumentException>("native environment invalid name refuses", () => ProcessRunner.EncodeEnvironment([new("A=B", "c")], false), check);
        Reject<ArgumentException>("native environment NUL refuses", () => ProcessRunner.EncodeEnvironment([new("A", "b\0c")], false), check);
        Reject<ArgumentException>("native environment allocation bound refuses", () => ProcessRunner.EncodeEnvironment([new("A", new string('x', 524288))], false), check);
        check("native representative argument serialization is bounded", ProcessRunner.EncodeCommandLine(path, samples).Length < 32767);
    }
    private static void Reject<T>(string name, Action action, Action<string, bool> check) where T : Exception
    { try { action(); } catch (T) { check(name, true); return; } check(name, false); }

    internal static async Task RuntimeCasesAsync(string evidence, Action<string, bool> check)
    {
        if (!OperatingSystem.IsWindowsVersionAtLeast(10)) throw new PlatformNotSupportedException("Native child cases require Windows 10+.");
        foreach (var stage in new[] { ProcessRunner.ChildLaunchStage.Prepared, ProcessRunner.ChildLaunchStage.CreatedSuspendedAndJobBound,
            ProcessRunner.ChildLaunchStage.MembershipVerified, ProcessRunner.ChildLaunchStage.BeforeResume })
        {
            var (id, folder) = NewCase(evidence);
            Process? held = null;
            ProcessRunner.ChildLaunchMilestone? identity = null;
            try
            {
                bool rejected = false;
                Exception? primary = null;
                try
                {
                    await ProcessRunner.RunObservedAsync(Environment.ProcessPath!, Args("hold", id, folder), folder, CancellationToken.None, TimeSpan.FromSeconds(6), null, point => {
                        if (point.Stage != stage) return;
                        identity = point;
                        if (point.ProcessId > 0) held = Hold(new(point.ProcessId, point.CreationFileTime));
                        if (stage >= ProcessRunner.ChildLaunchStage.MembershipVerified && !point.ExactJobMembership) throw new IOException("Missing exact membership.");
                        throw new InvalidDataException("Original deterministic pre-resume fault.");
                    });
                }
                catch (InvalidDataException error)
                { primary = error; rejected = error.Message == "Original deterministic pre-resume fault." && OperationCleanup.GetOutcome(error)?.Status == "Removed"; }
                catch (Exception error)
                {
                    RecordPreResumeOutcome(folder, stage, identity, held, error, rejected);
                    throw;
                }
                RecordPreResumeOutcome(folder, stage, identity, held, primary, rejected);
                check("native pre-resume " + stage + " fails without fixture code or survivor", rejected && !File.Exists(Path.Combine(folder, "started.json"))
                    && (identity?.ProcessId is null or 0 || held != null && await Exited(held)));
            }
            finally { await StopHeld(held); }
        }
        await CancelBeforeResume(evidence, check);
        await ResumeCountFault(evidence, check);
        await ArgumentsEnvironmentAndInheritance(evidence, check);
        await DescendantsAndObserver(evidence, check);
        await ParentDeath(evidence, "suspended", check);
        await ParentDeath(evidence, "resumed", check);
        await ParentDeath(evidence, "grandchild", check);
        await IncompatibleJob(evidence, check);
        var (shortId, shortFolder) = NewCase(evidence);
        using var current = Process.GetCurrentProcess();
        int before = current.HandleCount;
        for (int index = 0; index < 20; index++)
        {
            var (caseId, caseFolder) = NewCase(evidence);
            await ProcessRunner.RunAsync(Environment.ProcessPath!, Args("signed-exit", caseId, caseFolder), caseFolder, CancellationToken.None, TimeSpan.FromSeconds(5));
        }
        current.Refresh(); int after = current.HandleCount;
        check("native repeated owned launches retain bounded handle delta (tolerance12)", after - before <= 12);
        Receipt(shortFolder, "handle-measurement", new { Before = before, After = after, Delta = after - before, Runs = 20, Tolerance = 12 });
    }

    // Private qualification evidence only. A diagnostic failure must never mask the
    // original exception/assertion, and no SafeHandle/full Exception is serialized.
    private static void RecordPreResumeOutcome(string folder, ProcessRunner.ChildLaunchStage stage,
        ProcessRunner.ChildLaunchMilestone? identity, Process? held, Exception? primary, bool rejected)
    {
        try
        {
            static string Bound(string value, int maximum = 512) => value.Length <= maximum ? value : value[..maximum] + " [truncated]";
            bool? heldExited = null; string? heldReadError = null;
            try { if (held != null) heldExited = held.HasExited; }
            catch (Exception error) { heldReadError = Bound(error.GetType().Name); }
            var actual = primary == null ? null : OperationCleanup.GetOutcome(primary);
            var cleanup = actual == null ? null : new AppWrap.Core.TestHarness.CleanupOutcome(Bound(actual.Status, 80),
                actual.RetainedPaths.Take(8).Select(path => Bound(path)).ToArray(), actual.Warnings.Take(16).Select(warning => Bound(warning)).ToArray());
            Receipt(folder, "pre-resume-outcome", new {
                SchemaVersion = 1, Stage = stage.ToString(), PrimaryType = primary?.GetType().FullName,
                PrimaryMessage = primary == null ? null : Bound(primary.Message), Cleanup = cleanup,
                IssuedIdentity = identity, MarkerExistsBeforeAssertion = File.Exists(Path.Combine(folder, "started.json")),
                HeldProcessPresent = held != null, HeldExitedBeforeAssertion = heldExited, HeldReadError = heldReadError,
                OriginalRejectionPredicate = rejected, Boundary = "Before original assertion and before test finally StopHeld"
            });
        }
        catch { /* Diagnostic-only failure cannot change the original qualification outcome. */ }
    }

    private static async Task CancelBeforeResume(string evidence, Action<string, bool> check)
    {
        var (id, folder) = NewCase(evidence); using var cancel = new CancellationTokenSource(); Process? held = null;
        bool rejected = false;
        try
        {
            try
            {
                await ProcessRunner.RunObservedAsync(Environment.ProcessPath!, Args("hold", id, folder), folder, cancel.Token, TimeSpan.FromSeconds(5), null,
                    point => { if (point.Stage == ProcessRunner.ChildLaunchStage.BeforeResume) { held = Hold(new(point.ProcessId, point.CreationFileTime)); cancel.Cancel(); } });
            }
            catch (OperationCanceledException error) { rejected = OperationCleanup.GetOutcome(error)?.Status == "Removed"; }
            check("native cancellation before resume executes no fixture code", rejected && !File.Exists(Path.Combine(folder, "started.json")) && held != null && await Exited(held));
        }
        finally { await StopHeld(held); }
        using var pre = new CancellationTokenSource(); pre.Cancel();
        bool preCancelled = false; try { await ProcessRunner.RunAsync(Environment.ProcessPath!, [], folder, pre.Token); } catch (OperationCanceledException) { preCancelled = true; }
        check("native pre-cancel refuses allocation/creation", preCancelled);
        bool missing = false; try { await ProcessRunner.RunAsync(Path.Combine(folder, "missing.exe"), [], folder, CancellationToken.None); }
        catch (System.ComponentModel.Win32Exception error) { missing = OperationCleanup.GetOutcome(error)?.Status == "Removed"; }
        check("native failed CreateProcess does not adopt undefined outputs", missing);
    }
    private static async Task ResumeCountFault(string evidence, Action<string, bool> check)
    {
        var (id, folder) = NewCase(evidence); Process? held = null; bool refused = false;
        try
        {
            try
            {
                await ProcessRunner.RunObservedAsync(Environment.ProcessPath!, Args("hold", id, folder), folder, CancellationToken.None, TimeSpan.FromSeconds(5), null,
                    point => { if (point.Stage == ProcessRunner.ChildLaunchStage.BeforeResume) { held = Hold(new(point.ProcessId, point.CreationFileTime)); NativeFixture.AddOwnedSuspension(held, point.CreationFileTime); } });
            }
            catch (IOException error) { refused = error.Message.Contains("exactly one creation suspension", StringComparison.Ordinal) && OperationCleanup.GetOutcome(error)?.Status == "Removed"; }
            check("native resume count greater than one refuses without clearing foreign suspension", refused && held != null && await Exited(held) && !File.Exists(Path.Combine(folder, "started.json")));
        }
        finally { await StopHeld(held); }
    }

    private static async Task ArgumentsEnvironmentAndInheritance(string evidence, Action<string, bool> check)
    {
        var (id, folder) = NewCase(evidence);
        var values = new[] { "", "plain", "two words", "éλ漢字", "a\"b", "ends\\", "slashes\\\\\"tail\\" };
        var result = await ProcessRunner.RunAsync(Environment.ProcessPath!, Args("echo", id, folder).Concat(values), folder, CancellationToken.None,
            TimeSpan.FromSeconds(5), new Dictionary<string, string?> { ["APPWRAP_NATIVE_ENV_SENTINEL"] = "original nonsecret fixture" });
        var echo = ReadFixtureEcho(folder, result);
        check("native actual argv quote/slash/empty/Unicode parity and stdinEOF", result.ExitCode == 0 && echo.Arguments.SequenceEqual(values) && echo.StdinEof && echo.Sentinel == "original nonsecret fixture");
        var (sentinelId, sentinelFolder) = NewCase(evidence); using var sentinel = NativeFixture.Sentinel(sentinelId);
        result = await ProcessRunner.RunAsync(Environment.ProcessPath!, Args("echo", sentinelId, sentinelFolder).Concat(["sentinel", sentinel.DangerousGetHandle().ToString(System.Globalization.CultureInfo.InvariantCulture)]),
            sentinelFolder, CancellationToken.None, TimeSpan.FromSeconds(5));
        echo = ReadFixtureEcho(sentinelFolder, result);
        check("native exact HANDLE_LIST excludes an extra inheritable sentinel object", !echo.SentinelInherited && echo.StdinEof);
        var old = Environment.GetEnvironmentVariable("APPWRAP_NATIVE_ENV_SENTINEL");
        try
        {
            Environment.SetEnvironmentVariable("APPWRAP_NATIVE_ENV_SENTINEL", "must not reach isolated child");
            var (cleanId, cleanFolder) = NewCase(evidence);
            var raw = string.Join(' ', Args("echo", cleanId, cleanFolder).Concat(values).Select(ProcessRunner.EncodeWindowsArgument));
            result = await ProcessRunner.RunObservedAsync(Environment.ProcessPath!, [], cleanFolder, CancellationToken.None, TimeSpan.FromSeconds(5),
                new Dictionary<string, string?> { ["TEMP"] = cleanFolder, ["TMP"] = cleanFolder }, _ => { }, isolatedEnvironment: true, rawArguments: raw);
            echo = ReadFixtureEcho(cleanFolder, result);
            check("native isolated RAW retains arguments and excludes inherited poison", echo.Sentinel == null && echo.Arguments.SequenceEqual(values));
        }
        finally { Environment.SetEnvironmentVariable("APPWRAP_NATIVE_ENV_SENTINEL", old); }
        var (floodId, floodFolder) = NewCase(evidence);
        result = await ProcessRunner.RunAsync(Environment.ProcessPath!, Args("flood", floodId, floodFolder), floodFolder, CancellationToken.None, TimeSpan.FromSeconds(5));
        check("native output drains concurrently with per-stream bounded tails", result.Log.Count(c => c == 'x') == 131072 && result.Log.Count(c => c == 'y') == 131072
            && result.Log.Contains("[earlier log output truncated]", StringComparison.Ordinal));
        var (exitId, exitFolder) = NewCase(evidence);
        check("native negative process exit code preserves signed semantics", (await ProcessRunner.RunAsync(Environment.ProcessPath!, Args("signed-exit", exitId, exitFolder), exitFolder, CancellationToken.None)).ExitCode == -7);
        var concurrent = await Task.WhenAll(Enumerable.Range(0, 4).Select(async index => {
            var (caseId, caseFolder) = NewCase(evidence);
            var run = await ProcessRunner.RunAsync(Environment.ProcessPath!, Args("echo", caseId, caseFolder).Concat([index.ToString()]), caseFolder, CancellationToken.None);
            return ReadFixtureEcho(caseFolder, run).Arguments.Single() == index.ToString();
        }));
        check("native concurrent private pipes do not exchange output", concurrent.All(value => value));
    }

    private static Echo ReadFixtureEcho(string folder, ProcessResult result)
    {
        // Only this original controlled fixture's output enters the private receipt.
        // A receipt failure never masks the actual child exit/protocol failure.
        try
        {
            const int maximum = 8192;
            Receipt(folder, "child-result", new { SchemaVersion = 1, result.ExitCode,
                CapturedCharacters = result.Log.Length, LogTruncated = result.Log.Length > maximum,
                LogTail = result.Log.Length <= maximum ? result.Log : result.Log[^maximum..] });
        }
        catch { }
        if (result.ExitCode != 0) throw new IOException("The owned native child fixture exited " + result.ExitCode + "; inspect its private child-result receipt.");
        return JsonSerializer.Deserialize<Echo>(result.Log.Trim()) ?? throw new IOException("The owned native child fixture returned an empty JSON response; inspect its private child-result receipt.");
    }

    private static async Task DescendantsAndObserver(string evidence, Action<string, bool> check)
    {
        var (id, folder) = NewCase(evidence); Process? grandchild = null; var members = new List<ProcessRunner.ChildLaunchMilestone>();
        bool rootExited = false, timedOut = false;
        var run = ProcessRunner.RunObservedAsync(Environment.ProcessPath!, Args("spawn-exit", id, folder), folder, CancellationToken.None, TimeSpan.FromSeconds(2), null,
            point => { if (point.Stage == ProcessRunner.ChildLaunchStage.OwnedJobMember) members.Add(point); }, rootExited: _ => rootExited = true);
        try
        {
            grandchild = Hold(await WaitReceipt<Identity>(folder, "spawned"));
            try { await run; } catch (TimeoutException error) { timedOut = OperationCleanup.GetOutcome(error)?.Status == "Removed"; }
            check("native root exit observer precedes inherited output EOF and job cleanup", rootExited && timedOut && await Exited(grandchild)
                && members.Any(point => point.ProcessId == grandchild.Id && point.CreationFileTime == grandchild.StartTime.ToUniversalTime().ToFileTimeUtc() && point.ExactJobMembership));
        }
        finally { await StopHeld(grandchild); try { await run; } catch { } }
        var (faultId, faultFolder) = NewCase(evidence); bool original = false;
        try
        {
            await ProcessRunner.RunObservedAsync(Environment.ProcessPath!, Args("spawn-exit", faultId, faultFolder), faultFolder, CancellationToken.None, TimeSpan.FromSeconds(5), null, _ => { },
                rootExited: _ => throw new InvalidDataException("owned root observer fault"));
        }
        catch (InvalidDataException error) { original = error.Message == "owned root observer fault" && OperationCleanup.GetOutcome(error)?.Status == "Removed"; }
        check("native observer failure remains primary while descendant-held pipes are stopped", original);
        var (cancelId, cancelFolder) = NewCase(evidence); using var cancel = new CancellationTokenSource(); Process? cancelledChild = null;
        var cancelling = ProcessRunner.RunAsync(Environment.ProcessPath!, Args("spawn-hold", cancelId, cancelFolder), cancelFolder, cancel.Token, TimeSpan.FromSeconds(10));
        try
        {
            cancelledChild = Hold(await WaitReceipt<Identity>(cancelFolder, "spawned")); cancel.Cancel();
            bool cancelled = false; try { await cancelling; } catch (OperationCanceledException) { cancelled = true; }
            check("native cancellation stops verified held immediate grandchild", cancelled && await Exited(cancelledChild));
        }
        finally { await StopHeld(cancelledChild); try { await cancelling; } catch { } }
    }

    private static async Task ParentDeath(string evidence, string state, Action<string, bool> check)
    {
        var (id, folder) = NewCase(evidence);
        using var blocker = new EventWaitHandle(false, EventResetMode.ManualReset, "Local\\AppWrap.NativeTest." + id);
        using var controller = Process.Start(new ProcessStartInfo(Environment.ProcessPath!) { UseShellExecute = false, CreateNoWindow = true,
            ArgumentList = { "--native-child-fixture", "controller-" + state, id, folder } }) ?? throw new IOException("Owned controller did not start.");
        long controllerCreation = controller.StartTime.ToUniversalTime().ToFileTimeUtc();
        Process? child = null, grandchild = null;
        try
        {
            var point = await WaitReceipt<ProcessRunner.ChildLaunchMilestone>(folder, "controller-child");
            if (!point.ExactJobMembership) throw new IOException("Controller did not prove exact child job membership.");
            child = Hold(new(point.ProcessId, point.CreationFileTime));
            if (state == "grandchild") grandchild = Hold(await WaitReceipt<Identity>(folder, "spawned"));
            if (controller.StartTime.ToUniversalTime().ToFileTimeUtc() != controllerCreation) throw new IOException("Owned controller identity changed.");
            controller.Kill(entireProcessTree: false);
            bool exited = await Exited(controller) && await Exited(child) && (grandchild == null || await Exited(grandchild));
            check("native atomic birth/noninherited job survives controller death: " + state, exited && (state != "suspended" || !File.Exists(Path.Combine(folder, "started.json"))));
        }
        finally { blocker.Set(); await StopHeld(child); await StopHeld(grandchild); await StopHeld(controller, dispose: false); }
    }
    private static async Task IncompatibleJob(string evidence, Action<string, bool> check)
    {
        var (id, folder) = NewCase(evidence); using var blocker = new EventWaitHandle(false, EventResetMode.ManualReset, "Local\\AppWrap.NativeTest." + id);
        using var controller = Process.Start(new ProcessStartInfo(Environment.ProcessPath!) { UseShellExecute = false, CreateNoWindow = true,
            ArgumentList = { "--native-child-fixture", "controller-incompatible", id, folder } }) ?? throw new IOException("Owned controller did not start.");
        _ = controller.SafeHandle;
        try
        {
            await controller.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(8));
            check("native incompatible nested job fails closed without fixture execution", controller.ExitCode == 0 && !File.Exists(Path.Combine(folder, "started.json")));
        }
        finally { await StopHeld(controller, dispose: false); }
    }
    private static (string Id, string Folder) NewCase(string evidence)
    {
        var id = Guid.NewGuid().ToString("N"); var folder = Path.Combine(evidence, "aw-native-" + id);
        Directory.CreateDirectory(folder); File.WriteAllText(Path.Combine(folder, "owner.txt"), id); return (id, folder);
    }
    private static string[] Args(string mode, string id, string folder) => ["--native-child-fixture", mode, id, folder];
    private static Process Hold(Identity identity)
    {
        var process = Process.GetProcessById(identity.Pid);
        try { _ = process.SafeHandle; if (process.StartTime.ToUniversalTime().ToFileTimeUtc() != identity.Creation) throw new IOException("Owned fixture PID creation mismatch."); return process; }
        catch { process.Dispose(); throw; }
    }
    private static async Task<bool> Exited(Process process)
    { try { await process.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(3)); return true; } catch (TimeoutException) { return false; } }
    private static async Task StopHeld(Process? process, bool dispose = true)
    {
        if (process == null) return;
        try { if (!process.HasExited) { process.Kill(entireProcessTree: false); await process.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(3)); } }
        finally { if (dispose) process.Dispose(); }
    }
    private static async Task<T> WaitReceipt<T>(string folder, string name)
    {
        var target = Path.Combine(folder, name + ".json");
        using var watcher = new FileSystemWatcher(folder) { Filter = name + ".json", NotifyFilter = NotifyFilters.FileName };
        var ready = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        watcher.Created += (_, _) => ready.TrySetResult(); watcher.Renamed += (_, _) => ready.TrySetResult();
        watcher.EnableRaisingEvents = true;
        if (!File.Exists(target)) await ready.Task.WaitAsync(TimeSpan.FromSeconds(8));
        AppWrap.Core.InputRules.SafePath(target);
        using var file = File.OpenRead(target); if (file.Length > 16384) throw new IOException("Oversized fixture receipt.");
        return await JsonSerializer.DeserializeAsync<T>(file) ?? throw new IOException("Invalid fixture receipt.");
    }
}

