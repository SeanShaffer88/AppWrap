using System.Text.Json;
using AppWrap.Core.Pipeline;

internal static class OwnedParentDirectoryChecks
{
    internal static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        var roaming = Path.Combine(evidence, "parent-helpers-Ω漢字");
        var parent = Path.Combine(roaming, "AWAutonomy" + new string('a', 32) + "Parents");
        var output = Path.Combine(evidence, "inert-helper.exe");
        var query = PortabilizationOwnedChecks.ParentDirectoryToolSource(roaming, parent, PortabilizationOwnedChecks.ParentDirectoryOperation.QueryParent, output);
        var leaf = PortabilizationOwnedChecks.ParentDirectoryToolSource(roaming, parent, PortabilizationOwnedChecks.ParentDirectoryOperation.QueryLeaf, output);
        var create = PortabilizationOwnedChecks.ParentDirectoryToolSource(roaming, parent, PortabilizationOwnedChecks.ParentDirectoryOperation.CreateParent, output);
        check("parent helpers bake exact Parent or Leaf targets without environment or argument selectors",
            !query.Contains("StrCpy $R1 \"$R0\\Leaf\"", StringComparison.Ordinal)
            && leaf.Contains("StrCpy $R1 \"$R0\\Leaf\"", StringComparison.Ordinal)
            && new[] { query, leaf, create }.All(text => !text.Contains("ReadEnvStr", StringComparison.Ordinal)
                && !text.Contains("cmd.exe", StringComparison.Ordinal) && !text.Contains("GetParameters", StringComparison.Ordinal)));
        check("parent helper revalidates existing directory ancestors with bounded native lexical traversal",
            query.Contains("IntCmp $5 64 0 0 failed", StringComparison.Ordinal)
            && query.Contains("AppWrapLexicalPath:v1:512:Begin:owned_parent_ancestor", StringComparison.Ordinal)
            && query.Contains("IntOp $6 $6 & 0x410", StringComparison.Ordinal)
            && !query.Contains("GetFullPathName $", StringComparison.Ordinal));
        check("parent create requires new native creation and verified target and never adopts existing directory",
            create.Contains("CreateDirectoryW(w R0,i 0)i.r6 ?e'\r\nPop $7\r\nStrCmp $6 1 0 failed", StringComparison.Ordinal)
            && !create.Contains("183", StringComparison.Ordinal) && !create.Contains("SetErrorLevel 1", StringComparison.Ordinal)
            && create.Contains("GetFileAttributesW(w R1)i.r6 ?e", StringComparison.Ordinal));
        check("parent query missing result accepts only captured native two or three and keeps strict type failure",
            query.Contains("missing:\r\nStrCmp $7 2 absent\r\nStrCmp $7 3 0 failed", StringComparison.Ordinal)
            && query.Contains("StrCmp $R5 0 0 failed", StringComparison.Ordinal)
            && query.Contains("failed:\r\nSetErrorLevel 4", StringComparison.Ordinal));
        foreach (var invalid in new[] { "relative", parent + "Suffix", Path.Combine(roaming, "OtherParents"), @"\\server\share\AWAutonomy" + new string('a', 32) + "Parents" })
        {
            bool refused = false;
            try { _ = PortabilizationOwnedChecks.ParentDirectoryToolSource(roaming, invalid, PortabilizationOwnedChecks.ParentDirectoryOperation.QueryParent, output); }
            catch (IOException) { refused = true; }
            check("parent helper rejects unowned or nonlocal baked path: " + invalid, refused);
        }
        bool invalidOperation = false;
        try { _ = PortabilizationOwnedChecks.ParentDirectoryToolSource(roaming, parent, (PortabilizationOwnedChecks.ParentDirectoryOperation)99, output); }
        catch (IOException) { invalidOperation = true; }
        check("parent helper generation rejects any operation beyond the three fixed binaries", invalidOperation);
        var nsis = Path.Combine(evidence, "nsis");
        var prefix = "Processing plugin dlls: \"" + Path.GetFullPath(Path.Combine(nsis, "Plugins")) + "\\*.dll\"\r\n";
        const string payload = "File: \"System.dll\"->\"$PLUGINSDIR\\System.dll\" ";
        const string command = "\r\nPlugin Command: Call kernel32::GetFileAttributesW(w R2)i.r6 ?e\r\n";
        foreach (var size in new[] { "11264 bytes", "[compress] 6396/11264 bytes" })
        {
            PortabilizationOwnedChecks.RequireParentCompilerLog(prefix + payload + size + command, nsis);
            check("parent helper binds actual uncompressed or compressed System payload: " + size, true);
        }
        var valid = prefix + payload + "11264 bytes" + command;
        foreach (var invalid in new[] { valid.Replace("11264 bytes", "11263 bytes", StringComparison.Ordinal), valid + payload + "[compress] 0/11264 bytes" + command,
            valid.Replace("Plugin Command: Call", "Plugin Command: Free", StringComparison.Ordinal), valid.Replace("$PLUGINSDIR\\System.dll", "$PLUGINSDIR\\Other.dll", StringComparison.Ordinal),
            valid.Replace(Path.GetFullPath(Path.Combine(nsis, "Plugins")), nsis + "-other", StringComparison.Ordinal) })
        {
            bool refused = false; try { PortabilizationOwnedChecks.RequireParentCompilerLog(invalid, nsis); } catch (IOException) { refused = true; }
            check("parent helper compiler log rejects changed payload resolution or export", refused);
        }
        var order = new List<string>();
        Task Step(string name) { order.Add(name); return Task.CompletedTask; }
        Task<SandboxRunOutcome> Query(string name, SandboxRunOutcome result) { order.Add(name); return Task.FromResult(result); }
        var exists = new SandboxRunOutcome(0, false, TimeSpan.Zero);
        var absent = new SandboxRunOutcome(1, false, TimeSpan.Zero);
        await PortabilizationOwnedChecks.CreateOwnedEmptyParentKey(() => Step("create"), () => Step("delete-default"),
            () => Query("root", exists));
        check("parent setup deletes only default then proves root present before authoritative native empty checkpoint",
            order.SequenceEqual(new[] { "create", "delete-default", "root" }));
        foreach (var bad in new[] { absent, exists with { LifetimeComplete = false }, exists with { TimedOut = true }, exists with { ForcedTermination = true } })
        {
            order.Clear(); bool refused = false;
            try { await PortabilizationOwnedChecks.CreateOwnedEmptyParentKey(() => Step("create"), () => Step("delete-default"),
                () => Query("root", bad)); }
            catch (IOException) { refused = true; }
            check("invalid root proof stops before dependent native capture", refused && order.SequenceEqual(new[] { "create", "delete-default", "root" }));
        }
        var setupFailure = new IOException("inert delete-default refusal"); Exception? setupObserved = null; order.Clear();
        try { await PortabilizationOwnedChecks.CreateOwnedEmptyParentKey(() => Step("create"), () => throw setupFailure,
            () => Query("root", exists)); }
        catch (Exception error) { setupObserved = error; }
        check("default removal failure preserves primary and prevents all dependent queries", ReferenceEquals(setupFailure, setupObserved) && order.SequenceEqual(new[] { "create" }));
        var cases = new[] { new PortabilizationOwnedChecks.OwnedScenarioIdentity("c30", "Parents", "ParentsAbsent"),
            new PortabilizationOwnedChecks.OwnedScenarioIdentity("c31", "Parents", "ParentsPresent") };
        var executed = new List<int>(); JsonElement summary = default;
        await PortabilizationOwnedChecks.RunClaimedParents2(cases, (index, _) => { executed.Add(index + 30); return Task.FromResult<object>(new { status = "InertExpectedReturn" }); },
            value => summary = JsonSerializer.SerializeToElement(value), default);
        check("fixed parent entry executes exactly c30 and c31 and reports two fresh cases only", executed.SequenceEqual(new[] { 30, 31 })
            && summary.GetProperty("expectedCaseCount").GetInt32() == 2 && summary.GetProperty("completed").GetInt32() == 2
            && summary.GetProperty("status").GetString() == "PassedParentOwnershipScenarios");
        var primary = new IOException("inert parent failure"); Exception? observed = null; executed.Clear();
        try { await PortabilizationOwnedChecks.RunClaimedParents2(cases, (index, _) => { executed.Add(index); throw primary; }, value => summary = JsonSerializer.SerializeToElement(value), default); }
        catch (Exception error) { observed = error; }
        check("fixed parent entry preserves primary and leaves the second case unrun", ReferenceEquals(primary, observed) && executed.Count == 1
            && summary.GetProperty("notRun").GetInt32() == 1 && summary.GetProperty("failures").GetInt32() == 1);
        bool wrong = false;
        try { await PortabilizationOwnedChecks.RunClaimedParents2(cases.Reverse().ToArray(), (_, _) => Task.FromResult<object>(new { }), _ => { }, default); }
        catch (AppWrap.Core.UserInputException) { wrong = true; }
        check("fixed parent entry rejects reordered or arbitrary case scope", wrong);
        using var cancelled = new CancellationTokenSource(); cancelled.Cancel(); observed = null;
        try { await PortabilizationOwnedChecks.RunClaimedParents2(cases, (_, _) => throw new IOException("must not run"), value => summary = JsonSerializer.SerializeToElement(value), cancelled.Token); }
        catch (OperationCanceledException error) { observed = error; }
        check("fixed parent entry preserves cancellation and durably marks both cases unrun", observed is OperationCanceledException cancellation
            && cancellation.CancellationToken == cancelled.Token && summary.GetProperty("notRun").GetInt32() == 2);
        executed.Clear();
        await PortabilizationOwnedChecks.RunClaimedParents1([cases[1]], (index, _) => { executed.Add(31); return Task.FromResult<object>(new { }); },
            value => summary = JsonSerializer.SerializeToElement(value), default);
        check("final parent entry executes c31 only and reports exactly one fresh result", executed.SequenceEqual(new[] { 31 })
            && summary.GetProperty("expectedCaseCount").GetInt32() == 1 && summary.GetProperty("completed").GetInt32() == 1
            && summary.GetProperty("status").GetString() == "PassedPreexistingParentOwnershipScenario");
        wrong = false;
        try { await PortabilizationOwnedChecks.RunClaimedParents1([cases[0]], (_, _) => Task.FromResult<object>(new { }), _ => { }, default); }
        catch (AppWrap.Core.UserInputException) { wrong = true; }
        check("final parent entry refuses c30 and arbitrary selection", wrong);
        observed = null;
        try { await PortabilizationOwnedChecks.RunClaimedParents1([cases[1]], (_, _) => throw primary, value => summary = JsonSerializer.SerializeToElement(value), default); }
        catch (Exception error) { observed = error; }
        check("final parent failure retains original primary and one-case partial summary", ReferenceEquals(primary, observed)
            && summary.GetProperty("failures").GetInt32() == 1 && summary.GetProperty("expectedCaseCount").GetInt32() == 1);
    }
}
