using System.ComponentModel;
using System.Diagnostics;
using System.Text;

namespace AppWrap.Build;

public sealed record ProcessResult(int ExitCode, string Log);

public static partial class ProcessRunner
{
    public static Task<ProcessResult> RunAsync(string executable, IEnumerable<string> arguments, string workingDirectory, CancellationToken cancellationToken, TimeSpan? timeout = null, IReadOnlyDictionary<string, string?>? environment = null) =>
        RunWithRootExitAsync(executable, arguments, workingDirectory, cancellationToken, timeout, environment, null);

    /// <summary>Internal trusted observer separates root exit from descendant-held pipe EOF without changing the public ABI.</summary>
    internal static Task<ProcessResult> RunWithRootExitAsync(string executable, IEnumerable<string> arguments, string workingDirectory,
        CancellationToken cancellationToken, TimeSpan? timeout, IReadOnlyDictionary<string, string?>? environment, Action<int>? rootExited) =>
        RunCoreAsync(executable, arguments, workingDirectory, cancellationToken, timeout, environment, rootExited, isolatedEnvironment: false);

    internal static Task<ProcessResult> RunIsolatedWithRootExitAsync(string executable, IEnumerable<string> arguments, string workingDirectory,
        CancellationToken cancellationToken, TimeSpan? timeout, IReadOnlyDictionary<string, string?> environment, Action<int>? rootExited) =>
        RunCoreAsync(executable, arguments, workingDirectory, cancellationToken, timeout, environment, rootExited, isolatedEnvironment: true);

    /// <summary>Only the closed Sandboxie serializer supplies raw modifiers. Private values never enter ordinary invocation records.</summary>
    internal static Task<ProcessResult> RunIsolatedRawWithRootExitAsync(string executable, string rawArguments, string workingDirectory,
        CancellationToken cancellationToken, TimeSpan? timeout, IReadOnlyDictionary<string, string?> environment, Action<int>? rootExited) =>
        RunCoreAsync(executable, [], workingDirectory, cancellationToken, timeout, environment, rootExited, isolatedEnvironment: true, rawArguments: rawArguments);

    // Per-invocation, internal-only qualification seam. Production entry points always pass null.
    internal enum ChildLaunchStage { Prepared, CreatedSuspendedAndJobBound, MembershipVerified, BeforeResume, Resumed, RootExited, OwnedJobMember, Drained, Released }
    internal sealed record ChildLaunchMilestone(ChildLaunchStage Stage, int ProcessId, long CreationFileTime, bool ExactJobMembership);
    internal static Task<ProcessResult> RunObservedAsync(string executable, IEnumerable<string> arguments, string workingDirectory,
        CancellationToken cancellationToken, TimeSpan? timeout, IReadOnlyDictionary<string, string?>? environment,
        Action<ChildLaunchMilestone> observer, bool isolatedEnvironment = false, string? rawArguments = null, Action<int>? rootExited = null) =>
        RunCoreAsync(executable, arguments, workingDirectory, cancellationToken, timeout, environment, rootExited, isolatedEnvironment, rawArguments, observer);

    private static async Task<ProcessResult> RunCoreAsync(string executable, IEnumerable<string> arguments, string workingDirectory,
        CancellationToken cancellationToken, TimeSpan? timeout, IReadOnlyDictionary<string, string?>? environment, Action<int>? rootExited, bool isolatedEnvironment,
        string? rawArguments = null, Action<ChildLaunchMilestone>? observer = null)
    {
        cancellationToken.ThrowIfCancellationRequested();
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        limit.CancelAfter(timeout ?? TimeSpan.FromMinutes(10));
        var argumentArray = arguments.ToArray();
        var start = new ProcessStartInfo(executable) { WorkingDirectory = workingDirectory };
        ValidateEnvironmentOverrides(environment);
        ConfigureEnvironment(start, isolatedEnvironment, workingDirectory, environment);
        var line = EncodeCommandLine(executable, argumentArray, rawArguments);
        var block = EncodeEnvironment(start.Environment, isolatedEnvironment);
        // The native child owner survives a late-returning CreateProcess call. Cancellation cannot
        // abandon its allocations or close handles while Windows is still consuming them.
        using var child = new WindowsChild(observer);
        Task? completion = null;
        try
        {
            await Task.Run(async () =>
            {
                await child.StartAsync(executable, line, workingDirectory, block, limit.Token,
                    () => CompilerInvocationEvidence.Record(executable, rawArguments == null ? argumentArray : ["[private boxed application arguments omitted]"])).ConfigureAwait(false);
            }).ConfigureAwait(false);
            async Task RootExit()
            {
                await child.RootExit.ConfigureAwait(false);
                var exitCode = child.ExitCode;
                child.Report(ChildLaunchStage.RootExited);
                rootExited?.Invoke(exitCode);
            }
            var root = RootExit();
            completion = Task.WhenAll(root, child.Stdout, child.Stderr);
            // Task.WhenAll alone postpones an observer/reader failure until all pipe writers
            // exit. Signal the first fault immediately, then perform the same owned cleanup.
            var failure = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            _ = failure.Task.ContinueWith(static failed => _ = failed.Exception,
                CancellationToken.None, TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously, TaskScheduler.Default);
            foreach (var task in new Task[] { root, child.Stdout, child.Stderr })
                _ = task.ContinueWith(static (finished, state) => {
                    var signal = (TaskCompletionSource)state!;
                    if (finished.IsFaulted) signal.TrySetException(finished.Exception!.InnerExceptions);
                    else if (finished.IsCanceled) signal.TrySetCanceled();
                }, failure, CancellationToken.None, TaskContinuationOptions.ExecuteSynchronously, TaskScheduler.Default);
            var ready = await Task.WhenAny(completion, failure.Task).WaitAsync(limit.Token).ConfigureAwait(false);
            await ready.ConfigureAwait(false);
            var cleanup = await child.StopAndDrainAsync().ConfigureAwait(false);
            if (cleanup.Status != "Removed")
            {
                var error = new IOException("Packaging process cleanup is incomplete.");
                OperationCleanup.Attach(error, cleanup);
                throw error;
            }
            child.Report(ChildLaunchStage.Drained);
            var result = new ProcessResult(child.ExitCode, child.Stdout.Result + "\n" + child.Stderr.Result);
            var released = child.Release();
            if (released.Status != "Removed")
            {
                var error = new IOException("Packaging native resources could not all be released.");
                OperationCleanup.Attach(error, released); throw error;
            }
            child.Report(ChildLaunchStage.Released);
            return result;
        }
        catch (Exception error)
        {
            bool timedOut = limit.IsCancellationRequested;
            limit.Cancel();
            var cleanup = await child.StopAndDrainAsync(preservePrimary: true).ConfigureAwait(false);
            var readerCleanup = child.CloseReaders();
            if (!await WaitBounded(completion ?? Task.WhenAll(child.Stdout, child.Stderr)).ConfigureAwait(false))
                cleanup = OperationCleanup.Merge(cleanup, new("Incomplete", [], ["CleanupIncomplete: cancelled owned output/exit tasks did not settle within two seconds; their eventual faults remain observed."]));
            cleanup = OperationCleanup.Merge(cleanup, OperationCleanup.Merge(readerCleanup, child.Release()));
            Exception primary = error;
            if (cancellationToken.IsCancellationRequested && (error is not OperationCanceledException cancelled || cancelled.CancellationToken != cancellationToken))
                primary = new OperationCanceledException("Packaging was cancelled.", error, cancellationToken);
            else if (!cancellationToken.IsCancellationRequested && timedOut && error is OperationCanceledException)
                primary = new TimeoutException("Packaging took too long. Try a smaller application folder.", error);
            if (OperationCleanup.GetOutcome(error) is { } earlier && !ReferenceEquals(primary, error)) OperationCleanup.Attach(primary, earlier);
            OperationCleanup.Attach(primary, cleanup);
            if (!ReferenceEquals(primary, error)) throw primary;
            throw;
        }
    }
    private static void ConfigureEnvironment(ProcessStartInfo start, bool isolated, string qualifiedToolDirectory, IReadOnlyDictionary<string, string?>? overrides)
    {
        if (isolated)
        {
            var clean = IsolatedEnvironment(qualifiedToolDirectory, overrides ?? new Dictionary<string, string?>());
            start.Environment.Clear();
            foreach (var (key, value) in clean) start.Environment[key] = value;
        }
        else if (overrides != null) foreach (var (key, value) in overrides)
        { if (value == null) start.Environment.Remove(key); else start.Environment[key] = value; }
    }

    /// <summary>A closed environment for the trusted isolated launcher, never copied from the caller's environment.
    /// Real Windows known folders are retained so capture keeps the application's real logical path semantics.</summary>
    private static IReadOnlyDictionary<string, string> IsolatedEnvironment(string qualifiedToolDirectory, IReadOnlyDictionary<string, string?> temporary)
    {
        AppWrap.Core.InputRules.SafePath(qualifiedToolDirectory);
        var windows = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        var system = Environment.SystemDirectory;
        var profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        var appData = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
        var localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        var programData = Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData);
        if (!Path.IsPathFullyQualified(qualifiedToolDirectory) || new[] { windows, system, profile, appData, localAppData, programData }.Any(path => !Path.IsPathFullyQualified(path)))
            throw new IOException("The required real Windows/profile known folders are unavailable.");
        if (temporary.Count != 2 || !temporary.ContainsKey("TEMP") || !temporary.ContainsKey("TMP")
            || temporary.Any(pair => pair.Key is not "TEMP" and not "TMP" || string.IsNullOrWhiteSpace(pair.Value) || !Path.IsPathFullyQualified(pair.Value)))
            throw new IOException("Isolated execution requires only validated private TEMP/TMP overrides.");
        foreach (var path in temporary.Values) AppWrap.Core.InputRules.SafePath(path!);
        var profileRoot = Path.GetPathRoot(profile)!;
        return new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase)
        {
            ["SystemRoot"] = windows, ["windir"] = windows, ["SystemDrive"] = Path.GetPathRoot(windows)!.TrimEnd('\\'),
            ["ComSpec"] = Path.Combine(system, "cmd.exe"), ["PATH"] = string.Join(';', system, windows, qualifiedToolDirectory),
            ["USERPROFILE"] = profile, ["APPDATA"] = appData, ["LOCALAPPDATA"] = localAppData, ["PROGRAMDATA"] = programData,
            ["HOMEDRIVE"] = profileRoot.TrimEnd('\\'), ["HOMEPATH"] = "\\" + profile[profileRoot.Length..],
            ["USERNAME"] = Environment.UserName, ["USERDOMAIN"] = Environment.UserDomainName,
            ["ProgramFiles"] = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
            ["ProgramFiles(x86)"] = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86),
            ["ProgramW6432"] = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
            ["CommonProgramFiles"] = Environment.GetFolderPath(Environment.SpecialFolder.CommonProgramFiles),
            ["CommonProgramFiles(x86)"] = Environment.GetFolderPath(Environment.SpecialFolder.CommonProgramFilesX86),
            ["TEMP"] = temporary["TEMP"]!, ["TMP"] = temporary["TMP"]!
        };
    }

    private static async Task<bool> WaitBounded(Task completion)
    {
        try { await completion.WaitAsync(TimeSpan.FromSeconds(2)).ConfigureAwait(false); return true; }
        catch (Exception)
        {
            // Observe any later task fault without retaining a blocking cleanup wait.
            _ = completion.ContinueWith(static task => _ = task.Exception,
                CancellationToken.None, TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously, TaskScheduler.Default);
            return completion.IsCompleted;
        }
    }

    private static async Task<string> Drain(StreamReader reader, CancellationToken token)
    {
        var result = new StringBuilder();
        bool truncated = false;
        var buffer = new char[4096];
        int count;
        while ((count = await reader.ReadAsync(buffer.AsMemory(), token).ConfigureAwait(false)) != 0)
        {
            if (result.Length + count > 131072) truncated = true;
            result.Append(buffer, 0, count);
            if (result.Length > 131072) result.Remove(0, result.Length - 131072);
        }
        return (truncated ? "[earlier log output truncated]\n" : "") + result;
    }

}

