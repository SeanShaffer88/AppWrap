using System.Buffers.Binary;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using AppWrap.Build.Pipeline;
using Microsoft.Win32.SafeHandles;

internal static class OwnedPauseEnumerationChecks
{
    internal static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        const string launcher = "OwnedPauseFixture.exe";
        var fixture = Path.Combine(evidence, "pause-enumeration"); Directory.CreateDirectory(fixture);
        string Root(string name) { var path = Path.Combine(fixture, name); Directory.CreateDirectory(path); return path; }
        bool Refuses(Action action)
        { try { action(); return false; } catch (Exception error) when (error is IOException or Win32Exception or UnauthorizedAccessException) { return true; } }
        var root = Root("vanishing-temp");
        var temporary = PortabilizationOwnedChecks.ExpectedPauseTemporaryRoot(root, launcher); Directory.CreateDirectory(temporary);
        var marker = Path.Combine(root, "OwnedPause-marker.ini"); File.WriteAllText(marker, "inert exact marker search input");
        bool deleted = false;
        var found = PortabilizationOwnedChecks.EnumeratePauseCandidates(root, launcher, default, path =>
        { if (path == temporary) { Directory.Delete(temporary); deleted = true; } }).ToArray();
        check("queued exact PAL temp disappearance continues bounded marker discovery", deleted && found.Contains(marker) && !Directory.Exists(temporary));
        foreach (int code in new[] { 2, 3, 5, 32, 123 })
            check("only exact native missing errors qualify inside the known PAL temp subtree: " + code,
                PortabilizationOwnedChecks.IsVanishedPauseTemporary(code, temporary, root, temporary) == (code is 2 or 3));
        check("root unrelated child and PAL temp prefix aliases never qualify as harmless disappearance",
            !PortabilizationOwnedChecks.IsVanishedPauseTemporary(3, root, root, temporary)
            && !PortabilizationOwnedChecks.IsVanishedPauseTemporary(3, Path.Combine(root, "other"), root, temporary)
            && !PortabilizationOwnedChecks.IsVanishedPauseTemporary(3, temporary + "Suffix", root, temporary));
        var otherRoot = Root("vanishing-other"); var other = Path.Combine(otherRoot, "other"); Directory.CreateDirectory(other);
        check("missing queued descendants outside PAL temp remain strict failures", Refuses(() =>
            PortabilizationOwnedChecks.EnumeratePauseCandidates(otherRoot, launcher, default, path => { if (path == other) Directory.Delete(other); }).ToArray()));
        check("a missing owned root remains a strict failure", Refuses(() => PortabilizationOwnedChecks.EnumeratePauseCandidates(Path.Combine(fixture, "missing-root"), launcher, default).ToArray()));
        check("native access failure remains strict", Refuses(() => PortabilizationOwnedChecks.EnumeratePauseCandidates(root, launcher, default,
            _ => throw new Win32Exception(5)).ToArray()));
        using (var cancelled = new CancellationTokenSource())
        {
            cancelled.Cancel(); bool sameToken = false;
            try { _ = PortabilizationOwnedChecks.EnumeratePauseCandidates(root, launcher, cancelled.Token).ToArray(); }
            catch (OperationCanceledException error) { sameToken = error.CancellationToken == cancelled.Token; }
            check("active pause cancellation preserves its original token", sameToken);
        }
        byte[] Record(string name, bool follows)
        {
            var text = Encoding.Unicode.GetBytes(name); int length = (68 + text.Length + 7) & ~7;
            var bytes = new byte[length]; if (follows) BinaryPrimitives.WriteUInt32LittleEndian(bytes, (uint)length);
            BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(56), (uint)FileAttributes.Normal);
            BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(60), (uint)text.Length); text.CopyTo(bytes, 68); return bytes;
        }
        var nativeDots = Record(".", true).Concat(Record("..", true)).Concat(Record("marker.ini", false)).ToArray(); int calls = 0;
        bool DotQuery(SafeFileHandle handle, int information, nint buffer, uint capacity, out int error)
        { if (++calls == 1) { Marshal.Copy(nativeDots, 0, buffer, nativeDots.Length); error = 0; return true; } error = 18; return false; }
        var dotRows = PortabilizationOwnedChecks.EnumeratePauseCandidates(root, launcher, default, query: DotQuery).ToArray();
        check("literal native dot metadata is charged but never traversed as root or parent", dotRows.SequenceEqual(new[] { Path.Combine(root, "marker.ini") }) && calls == 2);
        var many = Enumerable.Range(0, 512).SelectMany(index => Record("bounded" + index, index != 511)).ToArray();
        bool ManyQuery(SafeFileHandle handle, int information, nint buffer, uint capacity, out int error)
        { Marshal.Copy(many, 0, buffer, many.Length); error = 0; return true; }
        int observed = 0; bool bounded = false;
        try { foreach (var path in PortabilizationOwnedChecks.EnumeratePauseCandidates(root, launcher, default, query: ManyQuery)) observed++; }
        catch (IOException) { bounded = true; }
        check("active pause raw metadata retains its twenty-thousand entry budget", bounded && observed == 20000);
        var deep = Root("deep"); var leaf = deep;
        for (int index = 0; index < 41; index++) { leaf = Path.Combine(leaf, "d"); Directory.CreateDirectory(leaf); }
        check("active pause walk retains its forty-level depth limit", Refuses(() => PortabilizationOwnedChecks.EnumeratePauseCandidates(deep, launcher, default).ToArray()));
        using (var cancelled = new CancellationTokenSource())
        {
            var cancelling = Root("inflight-cancel"); bool sameToken = false;
            try { _ = PortabilizationOwnedChecks.EnumeratePauseCandidates(cancelling, launcher, cancelled.Token, _ => cancelled.Cancel()).ToArray(); }
            catch (OperationCanceledException error) { sameToken = error.CancellationToken == cancelled.Token; }
            Directory.Move(cancelling, cancelling + "-released");
            check("inflight pause cancellation preserves token and releases the held root", sameToken);
        }
        var linkedRoot = Root("linked"); var target = Root("link-target"); var link = Path.Combine(linkedRoot, "link");
        try
        {
            Directory.CreateSymbolicLink(link, target);
            check("active marker discovery rejects reparse descendants", Refuses(() => PortabilizationOwnedChecks.EnumeratePauseCandidates(linkedRoot, launcher, default).ToArray()));
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        { File.WriteAllText(Path.Combine(fixture, "link-unsupported.txt"), "Unsupported: " + error.GetType().Name); }
        var cases = Enumerable.Range(15, 17).Select(index => new PortabilizationOwnedChecks.OwnedScenarioIdentity("c" + index.ToString("D2"), "inert", "inert")).ToArray();
        JsonElement summary = default; var executed = new List<int>();
        await PortabilizationOwnedChecks.RunClaimedRemaining17(cases, (index, token) => { executed.Add(index + 15); return Task.FromResult<object>(new { status = "InertExpectedReturn" }); },
            value => summary = JsonSerializer.SerializeToElement(value), default);
        check("fixed continuation invokes only c15 through c31 and reports seventeen fresh successes", executed.SequenceEqual(Enumerable.Range(15, 17))
            && summary.GetProperty("expectedCaseCount").GetInt32() == 17 && summary.GetProperty("completed").GetInt32() == 17
            && summary.GetProperty("status").GetString() == "PassedRemainingOwnedScenarios");
        var primary = new IOException("inert first remaining failure"); Exception? actual = null; executed.Clear();
        try { await PortabilizationOwnedChecks.RunClaimedRemaining17(cases, (index, token) => { executed.Add(index); throw primary; }, value => summary = JsonSerializer.SerializeToElement(value), default); }
        catch (Exception error) { actual = error; }
        check("remaining scope preserves first primary and marks sixteen unrun after failure", ReferenceEquals(actual, primary) && executed.Count == 1
            && summary.GetProperty("notRun").GetInt32() == 16 && summary.GetProperty("expectedCaseCount").GetInt32() == 17);
        using (var cancelled = new CancellationTokenSource())
        {
            cancelled.Cancel(); actual = null; executed.Clear();
            try { await PortabilizationOwnedChecks.RunClaimedRemaining17(cases, (index, token) => { executed.Add(index); return Task.FromResult<object>(new { }); }, value => summary = JsonSerializer.SerializeToElement(value), cancelled.Token); }
            catch (OperationCanceledException error) { actual = error; }
            check("pre-cancelled continuation runs no case and durably reports all seventeen unrun", actual is OperationCanceledException cancelledError
                && cancelledError.CancellationToken == cancelled.Token && executed.Count == 0
                && summary.GetProperty("notRun").GetInt32() == 17 && summary.GetProperty("status").GetString() == "Cancelled");
        }
        bool wrongScope = false;
        try { await PortabilizationOwnedChecks.RunClaimedRemaining17(cases.Reverse().ToArray(), (_, _) => Task.FromResult<object>(new { }), _ => { }, default); }
        catch (AppWrap.Core.UserInputException) { wrongScope = true; }
        check("remaining entry refuses arbitrary subsets or reordered identities", wrongScope);
    }
}
