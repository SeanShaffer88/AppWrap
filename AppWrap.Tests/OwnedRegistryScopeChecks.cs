using System.Text.Json;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;

internal static class OwnedRegistryScopeChecks
{
    internal static async Task RunAsync(Action<string, bool> check)
    {
        const string app = "AWAutonomy7a6d1c64cd8e46c8959705dd6f5fec29";
        var scope = new PortabilizationOwnedChecks.OwnedRegistryScope(app);
        var outside = Enumerable.Range(0, 12).Select(index => new SandboxCapturedRegistryValue("HKLM\\Software\\InertOutside" + index,
            "", "String", "unaltered inert bytes", "Unknown")).ToArray();
        var owned = new SandboxCapturedRegistryValue("HKCU\\Software\\" + app + "\\Shared", "SharedSetting", "String", "inert original", "Shared");
        var diagnostic = new SandboxCapturePrivateDiagnostic("Registry", "RegistryViewUnknown", "ValidateValueData", "native-own",
            "machine\\software\\InertOutside0", null, null, null, null, null);
        var checkpoint = new SandboxCaptureCheckpoint(Guid.NewGuid(), "AW_inert", new("file-own", "native-own", "ipc-own"),
            PortabilizationStage.Validating, DateTimeOffset.UnixEpoch, [], new[] { owned }.Concat(outside).ToArray(),
            [new("Registry view", "native-own", "Unrelated view remains Unknown and unqualified.")], true) { PrivateDiagnostics = [diagnostic] };
        bool Accepted(SandboxCaptureCheckpoint state)
        {
            try { PortabilizationOwnedChecks.PersistOwnedCheckpoint(state, scope, _ => { }); return true; }
            catch (Exception error) when (error is IOException or InvalidDataException) { return false; }
        }
        var before = JsonSerializer.Serialize(checkpoint); SandboxCaptureCheckpoint? persisted = null;
        PortabilizationOwnedChecks.PersistOwnedCheckpoint(checkpoint, scope, state => persisted = state);
        check("owned scoped capture preserves all12 unrelated Unknown rows diagnostics and aggregate limitation unchanged",
            ReferenceEquals(persisted, checkpoint) && JsonSerializer.Serialize(checkpoint) == before
            && checkpoint.Registry.Count(row => row.View == "Unknown") == 12);
        var protectedRows = new[]
        {
            ("HKCU", "root"), ("HKEY_CURRENT_USER", "root alias"), ("HKCU\\Software", "ancestor"),
            ("HKCU\\Software\\" + app, "app ancestor"), ("HKCU\\Software\\" + app + "\\Shared", "SharedSetting"),
            ("HKCU\\Software\\" + app + "\\Shared", "Neighbor"), ("HKCU\\Software\\" + app + "\\Other", "control"),
            ("HKCU\\Software\\" + app + "\\Shared\\Child", "descendant"),
            ("HKCU\\Software\\" + app + "Parents", "parent root"), ("HKCU\\Software\\" + app + "Parents\\Leaf", "parent leaf")
        };
        foreach (var (key, name) in protectedRows)
            check("known Shared complete owned subtrees and broad ancestors remain supported", Accepted(checkpoint with
            { Registry = checkpoint.Registry.Append(owned with { LogicalKeyPath = key, Name = name }).ToArray() }));
        foreach (var (key, name) in protectedRows)
        foreach (var view in new[] { "Unknown", "Registry32", "Registry64" })
        foreach (var deletion in new[] { "Present", "Absent", "DeletedNativeMarker" })
        {
            var row = new SandboxCapturedRegistryValue(key, name, deletion == "Present" ? "String" : "Value", null, view, deletion);
            check("owned target neighbor control ancestor parent and deletion rows require observed Shared view",
                !Accepted(checkpoint with { Registry = checkpoint.Registry.Append(row).ToArray() }));
        }
        foreach (var key in new[] { "hkcu\\SOFTWARE\\" + app.ToLowerInvariant() + "\\Shared", "HKEY_CURRENT_USER\\software\\" + app + "Parents\\Leaf" })
        {
            check("owned registry aliases and casing retain exact protected boundaries", !Accepted(checkpoint with
            { Registry = checkpoint.Registry.Append(owned with { LogicalKeyPath = key, View = "Unknown" }).ToArray() }));
            check("known Shared owned registry aliases remain supported", Accepted(checkpoint with
            { Registry = checkpoint.Registry.Append(owned with { LogicalKeyPath = key }).ToArray() }));
        }
        foreach (var key in new[] { "HKCU\\Software\\" + app + "Suffix\\Shared", "HKCU\\Software\\Other\\Child" })
            check("unrelated sibling names cannot alias the whole-segment owned subtree", Accepted(checkpoint with
            { Registry = checkpoint.Registry.Append(owned with { LogicalKeyPath = key, View = "Unknown" }).ToArray() }));
        foreach (var key in new string?[] { null, "", "HKU\\unmapped\\Software\\Other", "HKCU/Software/Other", "HKCU\\Software\\", "HKCU\\Software\\bad\0" })
            check("null unmapped malformed and ambiguous registry paths never count as outside", !Accepted(checkpoint with
            { Registry = checkpoint.Registry.Append(owned with { LogicalKeyPath = key!, View = "Unknown" }).ToArray() }));
        foreach (var area in new[] { "Registry", "Registry mapping", "Registry consistency", "Registry view ", "Registry other", "Files" })
            check("all non-exact Registryview and mandatory file coverage errors still refuse", !Accepted(checkpoint with
            { CoverageIssues = checkpoint.CoverageIssues.Append(new CoverageIssue(area, "inert", "unavailable")).ToArray() }));
        check("nonquiescent scoped checkpoint still refuses", !Accepted(checkpoint with { Quiescent = false }));
        foreach (var changed in new[] { diagnostic with { Truncated = true }, diagnostic with { DiagnosticsTruncated = true },
            diagnostic with { RelativeOwnedKeyContext = "user\\foreign\\unmapped" },
            diagnostic with { RelativeOwnedKeyContext = "user\\current\\Software\\" + app },
            diagnostic with { RelativeOwnedKeyContext = null! }, diagnostic with { OwnedNativeRoot = "unowned" },
            diagnostic with { RelativeOwnedKeyContext = "machine\\software\\UnrecordedUnknown" } })
            check("truncated unowned unmapped and owned-scope view diagnostics refuse", !Accepted(checkpoint with { PrivateDiagnostics = [changed] }));
        check("aggregate view issue cannot invent missing Unknown evidence", !Accepted(checkpoint with { Registry = [owned] }));
        check("Unknown rows require the exact aggregate metadata", !Accepted(checkpoint with { CoverageIssues = [] }));
        check("Unknown rows require untruncated private diagnostic evidence", !Accepted(checkpoint with { PrivateDiagnostics = [] }));
        var baseline = await PortabilizationOwnedChecks.MissingKeyBaseline(() => Task.FromResult(new SandboxRunOutcome(1, false, TimeSpan.Zero)),
            () => Task.FromResult(checkpoint), scope);
        check("missing-key second predicate uses the same scoped context and preserves unrelated Unknowns", ReferenceEquals(baseline, checkpoint));
        bool wrote = false, queried = false, noScopePersist = false, noScopeQuery = false;
        try { PortabilizationOwnedChecks.PersistOwnedCheckpoint(checkpoint, null!, _ => wrote = true); }
        catch (ArgumentNullException) { noScopePersist = true; }
        try { await PortabilizationOwnedChecks.MissingKeyBaseline(() => { queried = true; return Task.FromResult(new SandboxRunOutcome(1, false, TimeSpan.Zero)); }, () => Task.FromResult(checkpoint), null!); }
        catch (ArgumentNullException) { noScopeQuery = true; }
        check("no unscoped predicate default can grant metadata allowance", noScopePersist && noScopeQuery && !wrote && !queried);
    }
}
