using System.Collections.Immutable;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using AppWrap.Build.Pipeline;
using AppWrap.Build.Audit;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;

/// <summary>Original inert V2 mode/mask grammar fixtures. No native API, hive, process or registry access.</summary>
internal static class RegistryDeletionJournalChecks
{
    internal static void Run(Action<string, bool> check)
    {
        const string sid = "S-1-5-21-100-200-300-1001", branch = @"HKCU\Software\OriginalV2Fixture";
        const string canonical = @"HKEY_CURRENT_USER\SOFTWARE\ORIGINALV2FIXTURE";
        const string backup = @"Software\PortableApps.com\Keys\HKCU\Software\OriginalV2Fixture";
        var spec = SandboxieBoxSpec.PackagedValidation(@"C:\OwnedV2Fixture", ImmutableArray.Create(branch));
        var limits = new PortabilizationLimits();
        static byte[] Bytes(string value) => new UnicodeEncoding(false, false, true).GetBytes(value);
        string Line(string suffix, string flags = "1", string identity = sid) => @"\REGISTRY\USER\" + identity + "\\" + suffix + "|" + flags + "\r\n";
        SandboxRegistryDeletionJournal Parse(string text, PortabilizationLimits? budget = null, CancellationToken token = default) =>
            RegistryDeletionJournal.Parse(Bytes(text), spec, sid, budget ?? limits, token);
        bool Refuses(byte[] bytes, PortabilizationLimits? budget = null, CancellationToken token = default)
        {
            try { RegistryDeletionJournal.Parse(bytes, spec, sid, budget ?? limits, token); return false; }
            catch (Exception error) when (error is InvalidDataException or UserInputException or OperationCanceledException) { return true; }
        }
        check("existing box constructors and profiling/leak factories retain legacy deletion semantics",
            new SandboxieBoxSpec("owned", @"C:\owned").RegistryDeletionMode == RegistryDeletionMode.LegacyRetained
            && SandboxieBoxSpec.Profiling(@"C:\owned").RegistryDeletionMode == RegistryDeletionMode.LegacyRetained
            && SandboxieBoxSpec.LeakTest(@"C:\owned").RegistryDeletionMode == RegistryDeletionMode.LegacyRetained
            && SandboxieBoxSpec.LeakTest(@"C:\owned").RegistryValidationBranches.IsEmpty);
        check("explicit validation mode freezes canonical immutable restrictions without changing box-name ownership format",
            spec.RegistryDeletionMode == RegistryDeletionMode.PackagedValidationV2 && spec.RegistryValidationBranches.SequenceEqual(new[] { canonical })
            && spec.BoxName.StartsWith("AW_", StringComparison.Ordinal) && spec.BoxName.Length == 32);
        var atScopeLimit = SandboxieBoxSpec.PackagedValidation(spec.FileRootPath,
            Enumerable.Range(0, 62).Select(index => @"HKCU\Software\App" + index).ToImmutableArray());
        bool overScopeRefused = false;
        try { SandboxieBoxSpec.PackagedValidation(spec.FileRootPath, Enumerable.Range(0, 63).Select(index => @"HKCU\Software\App" + index).ToImmutableArray()); }
        catch (UserInputException) { overScopeRefused = true; }
        check("app and exact PAL backup/ancestor scopes share the finite 128-path budget", atScopeLimit.RegistryValidationBranches.Length == 62 && overScopeRefused);
        foreach (var branches in new[] { ImmutableArray<string>.Empty, ImmutableArray.Create(branch, branch.ToUpperInvariant()),
            ImmutableArray.Create(@"HKLM\Software\OriginalV2Fixture"), ImmutableArray.Create(@"HKCU\Software"),
            ImmutableArray.Create(@"HKCU\Software\Classes\CLSID"), ImmutableArray.Create(@"HKCU\Software\PortableApps.com"),
            ImmutableArray.Create(@"HKCU\Software\..\Other"), ImmutableArray.Create(@"HKCU\Software\Bad%Expansion%"),
            ImmutableArray.Create("HKCU\\Software\\bad\ud800"), ImmutableArray.Create(@"HKCU\Software\trailing.") })
        {
            bool refused = false; try { SandboxieBoxSpec.PackagedValidation(@"C:\OwnedV2Fixture", branches); } catch (UserInputException) { refused = true; }
            check("validation factory refuses empty, duplicate, unsupported or ambiguous app restrictions", refused);
        }
        var strict = typeof(SandboxieProvider).GetMethod("StrictSettings", BindingFlags.NonPublic | BindingFlags.Static)!;
        Dictionary<string, string> Settings(SandboxieBoxSpec value) => (Dictionary<string, string>)strict.Invoke(null, [value])!;
        check("only the explicit validation box selects registry V2 and all other strict security settings stay identical",
            Settings(spec)["UseRegDeleteV2"] == "y" && Settings(SandboxieBoxSpec.LeakTest(spec.FileRootPath))["UseRegDeleteV2"] == "n"
            && Settings(spec).Where(pair => pair.Key != "UseRegDeleteV2" && pair.Key is not ("KeyRootPath" or "IpcRootPath"))
                .All(pair => Settings(new SandboxieBoxSpec(spec.BoxName, spec.FileRootPath))[pair.Key] == pair.Value));
        var validatePolicy = typeof(SandboxieProvider).GetMethod("ValidateEffectivePolicyPaths", BindingFlags.NonPublic | BindingFlags.Static)!;
        var policy = Settings(spec).ToDictionary(pair => pair.Key, pair => (IReadOnlyList<string>)(pair.Value.Length == 0 ? Array.Empty<string>() : new[] { pair.Value }), StringComparer.OrdinalIgnoreCase);
        policy["ClosedIpcPath"] = (string[])typeof(SandboxieProvider).GetField("RequiredBlockedIpc", BindingFlags.Static | BindingFlags.NonPublic)!.GetValue(null)!;
        policy["ClosedFilePath"] = (string[])typeof(SandboxieProvider).GetField("RequiredBlockedFiles", BindingFlags.Static | BindingFlags.NonPublic)!.GetValue(null)!;
        bool ModeReadback(IReadOnlyList<string> actual)
        {
            policy["UseRegDeleteV2"] = actual;
            Func<string, string, IReadOnlyList<string>> read = (section, key) => section == "TemplateNetworkPaths" && key == "ClosedFilePath"
                ? new[] { @"\Device\afd*", @"\Device\ip", @"\Device\ip6", @"\Device\udp", @"\Device\udp6", @"\Device\tcp", @"\Device\tcp6", @"\Device\http\*", @"\Device\rawip", @"\Device\rawip6", @"\Device\nsi" }
                : policy.GetValueOrDefault(key, Array.Empty<string>());
            Func<string, string?> noNativePathLookup = _ => null;
            try { validatePolicy.Invoke(null, [read, spec, noNativePathLookup]); return true; }
            catch (TargetInvocationException error) when (error.InnerException is IOException) { return false; }
        }
        check("effective policy readback requires the exact issued V2 value rather than accepting missing, legacy or duplicate entries",
            ModeReadback(new[] { "y" }) && !ModeReadback(new[] { "n" }) && !ModeReadback(Array.Empty<string>()) && !ModeReadback(new[] { "y", "y" }));
        foreach (var invalid in new[] { spec with { RegistryDeletionMode = (RegistryDeletionMode)99 },
            spec with { RegistryValidationBranches = ImmutableArray.Create(branch) }, spec with { RegistryDeletionMode = RegistryDeletionMode.LegacyRetained } })
        {
            bool refused = false; try { Settings(invalid); } catch (TargetInvocationException error) when (error.InnerException is UserInputException) { refused = true; }
            check("provider refuses undefined, uncanonical or mode-inconsistent restrictions before configuration", refused);
        }

        var raw = Bytes(Line(@"Software\OriginalV2Fixture") + Line(@"Software\OriginalV2Fixture\$Named") + Line(@"Software\OriginalV2Fixture\$")
            + Line(backup) + Line(@"Software\PortableApps.com\Keys\HKCU\Software") + Line(@"Software\PortableApps.com\Keys\HKCU")
            + Line(@"Software\PortableApps.com\Keys") + Line(@"Software\PortableApps.com"));
        var parsed = RegistryDeletionJournal.Parse(raw, spec, sid, limits, default);
        check("private V2 journal retains exact bytes/hash and separate named/default host-fallback masks with finite scopes",
            parsed.Status == "Parsed" && parsed.Mode == RegistryDeletionMode.PackagedValidationV2 && parsed.Version == 1
            && parsed.Bytes == raw.Length && parsed.RawBytes.SequenceEqual(raw) && parsed.Sha256 == Convert.ToHexString(SHA256.HashData(raw))
            && parsed.Records.Length == 8 && parsed.ObservedKeyRecords == 6 && parsed.ObservedValueRecords == 2
            && parsed.Records.Any(row => row.LogicalKeyPath == canonical && row.ValueName == null && row.Scope == SandboxRegistryDeletionScope.AppBranch)
            && parsed.Records.Any(row => row.ValueName == "Named" && row.View == "Shared") && parsed.Records.Any(row => row.ValueName == "")
            && parsed.Records.Count(row => row.Scope == SandboxRegistryDeletionScope.BackupKey) == 1
            && parsed.Records.Count(row => row.Scope == SandboxRegistryDeletionScope.BackupAncestor) == 4);
        var dedup = Parse(Line(@"Software\OriginalV2Fixture") + Line(@"software\originalv2fixture", "00000001")
            + Line(@"Software\OriginalV2Fixture\$Named") + Line(@"software\originalv2fixture\$NAMED"));
        check("case-insensitive flag1 OR deduplication never avoids charging all observed key/value records",
            dedup.Records.Length == 2 && dedup.ObservedKeyRecords == 2 && dedup.ObservedValueRecords == 2
            && Refuses(Bytes(Line(@"Software\OriginalV2Fixture") + Line(@"Software\OriginalV2Fixture")), limits with { MaxRegistryKeys = 1 }));
        var empty = Parse("");
        check("a present stable empty journal is distinct from explicit pre-lifetime absence",
            empty.Status == "Parsed" && empty.Bytes == 0 && empty.Sha256 == Convert.ToHexString(SHA256.HashData(Array.Empty<byte>()))
            && empty.Records.IsEmpty && RegistryDeletionJournal.AbsentBaseline(false, false).Status == "AbsentBaseline"
            && RegistryDeletionJournal.AbsentBaseline(false, false).Sha256 == null);
        foreach (var state in new[] { (Attempted: true, Observed: false), (Attempted: false, Observed: true), (Attempted: true, Observed: true) })
        {
            bool refused = false; try { RegistryDeletionJournal.AbsentBaseline(state.Attempted, state.Observed); } catch (IOException) { refused = true; }
            check("absence cannot replace an already observed or post-attempt journal", refused);
        }
        var invalidRows = new[]
        {
            Line(@"Software\OriginalV2Fixture", "0"), Line(@"Software\OriginalV2Fixture", "2"), Line(@"Software\OriginalV2Fixture", "3"),
            Line(@"Software\OriginalV2Fixture", "ffffffff"), Line(@"Software\OriginalV2Fixture", "1|\\REGISTRY\\USER\\Other"),
            Line(@"Software\OriginalV2Fixture", "g"), Line(@"Software\OriginalV2Fixture", "+1"), Line(@"Software\OriginalV2Fixture", "100000001"),
            Line(@"Software\OriginalV2Fixture", identity: "S-1-5-21-900-900-900-1001"),
            "\\REGISTRY\\MACHINE\\SOFTWARE\\OriginalV2Fixture|1\r\n", Line(@"Software\Other"), Line(@"Software\OriginalV2FixtureOther"),
            Line(@"Software\Classes\CLSID"), Line(@"Software\PortableApps.com\Unrelated"), Line(@"Software\PortableApps.com\Keys\HKEY_CURRENT_USER\SOFTWARE\OriginalV2Fixture"),
            Line(@"Software\PortableApps.com\Keys\HKCU\Software\Other"), Line(@"Software\PortableApps.com\$value"),
            Line(@"Software\OriginalV2Fixture\..\Other"), Line(@"Software\OriginalV2Fixture\\Child"), Line(@"Software\OriginalV2Fixture\child."),
            Line(@"Software\OriginalV2Fixture\child "), Line(@"Software\OriginalV2Fixture\%expansion%"), Line(@"Software\OriginalV2Fixture\$value\more"),
            Line(@"Software\OriginalV2Fixture\$$ambiguous"), Line(@"Software\OriginalV2Fixture\$bad|value"),
            Line(@"Software\OriginalV2Fixture") + "\r\n", Line(@"Software\OriginalV2Fixture").Replace("\r\n", "\n", StringComparison.Ordinal),
            Line(@"Software\OriginalV2Fixture")[..^2], Line(@"Software\OriginalV2Fixture\" + new string('x',257)),
            Line(@"Software\OriginalV2Fixture\$" + new string('x',1025)),
            Line(@"Software\OriginalV2Fixture" + string.Concat(Enumerable.Repeat(@"\a",30)))
        };
        foreach (var value in invalidRows) check("unsupported, unbound, ambiguous or outside journal records remain mandatory refusal", Refuses(Bytes(value)));
        var valid = Bytes(Line(@"Software\OriginalV2Fixture"));
        var malformed = (byte[])valid.Clone(); malformed[0] = 0; malformed[1] = 0xd8;
        check("journal encoding never accepts BOM, malformed UTF16, odd bytes or oversized input",
            Refuses([255,254,..valid]) && Refuses(malformed) && Refuses(valid[..^1]) && Refuses(new byte[RegistryDeletionJournal.MaximumBytes + 2]));
        check("journal row and value budgets remain bounded before deduplication",
            Refuses(Bytes(string.Concat(Enumerable.Repeat(Line(@"Software\OriginalV2Fixture"), RegistryDeletionJournal.MaximumRecords + 1))))
            && Refuses(Bytes(Line(@"Software\OriginalV2Fixture\$a") + Line(@"Software\OriginalV2Fixture\$a")), limits with { MaxRegistryValues = 1 }));
        using var cancelled = new CancellationTokenSource(); cancelled.Cancel();
        check("journal decode respects cancellation without returning partial or empty success", Refuses(valid, token: cancelled.Token) && Refuses([], token: cancelled.Token));
        var capture = typeof(SandboxieProvider).Assembly.GetType("AppWrap.Build.Pipeline.SandboxRegistryCapture", true)!;
        var project = capture.GetMethod("ProjectRetainedValue", BindingFlags.NonPublic | BindingFlags.Static)!;
        var copy = (SandboxCapturedRegistryValue)project.Invoke(null, [canonical, "LaunchCount", 4u, BitConverter.GetBytes(1u), "Shared", false])!;
        var unusual = (SandboxCapturedRegistryValue)project.Invoke(null, [canonical, "", 0x786F6273u, Array.Empty<byte>(), "Shared", false])!;
        check("V2 host masks never erase present copy values or reinterpret legacy-shaped value types as absence",
            copy.DeletionState == "Present" && copy.Kind == "DWord" && (uint)copy.Data! == 1u && parsed.Records.Any(row => row.ValueName == null && row.LogicalKeyPath == canonical)
            && unusual.DeletionState == "Present" && unusual.Kind == "Unsupported-2020565619");
        var decodeOwned = typeof(SandboxieProvider).GetMethod("DecodeOwnedRegistryJournal", BindingFlags.Static | BindingFlags.NonPublic)!;
        var requireCapture = typeof(PortabilizationService).GetMethod("RequireCapture", BindingFlags.Static | BindingFlags.NonPublic)!;
        var lease = new SandboxCaptureLease(Guid.NewGuid(), spec.BoxName, new(spec.FileRootPath, @"\Registry\User\OwnedFixture", @"\Sandbox\OwnedFixture"));
        var validIssues = new List<CoverageIssue>(); var validDiagnostics = new RegistryCaptureDiagnostics();
        var accepted = (SandboxRegistryDeletionJournal)decodeOwned.Invoke(null, [lease, spec, sid, valid, limits, CancellationToken.None, validIssues, validDiagnostics])!;
        check("the same provider parser boundary preserves supported complete journal evidence without adding failure coverage",
            accepted.Status == "Parsed" && accepted.RawBytes.SequenceEqual(valid) && accepted.Records.Length == 1
            && validIssues.Count == 0 && validDiagnostics.Snapshot().IsEmpty);
        foreach (var badBytes in new[] { Bytes(Line(@"Software\OriginalV2Fixture", "2")), Bytes(Line(@"Software\OutsideIssuedBranch")), malformed })
        {
            var issues = new List<CoverageIssue>(); var diagnostics = new RegistryCaptureDiagnostics();
            var failed = (SandboxRegistryDeletionJournal)decodeOwned.Invoke(null, [lease, spec, sid, badBytes, limits, CancellationToken.None, issues, diagnostics])!;
            var checkpoint = new SandboxCaptureCheckpoint(lease.LeaseId, lease.BoxName, lease.Roots, PortabilizationStage.Validating,
                DateTimeOffset.UtcNow, [], [], issues.ToImmutableArray(), true)
                { RegistryDeletionJournal = failed, PrivateDiagnostics = diagnostics.Snapshot() };
            bool mandatory = false;
            try { requireCapture.Invoke(null, [checkpoint]); }
            catch (TargetInvocationException error) when (error.InnerException?.GetType().Name == "IncompleteCapture") { mandatory = true; }
            check("actual parser refusal becomes a mandatory incomplete private checkpoint with exact complete-byte provenance",
                failed.Status == "Incomplete" && failed.Records.IsEmpty && failed.RawBytes.SequenceEqual(badBytes)
                && failed.Bytes == badBytes.Length && failed.Sha256 == Convert.ToHexString(SHA256.HashData(badBytes))
                && issues.Any(issue => issue.Area == "Registry") && mandatory
                && checkpoint.PrivateDiagnostics.Single().Code == "RegistryJournalIncomplete"
                && checkpoint.PrivateDiagnostics.Single().ExceptionType == typeof(InvalidDataException).FullName);
        }
        var cancelIssues = new List<CoverageIssue>(); var cancelDiagnostics = new RegistryCaptureDiagnostics(); bool cancellationPreserved = false;
        try { decodeOwned.Invoke(null, [lease, spec, sid, valid, limits, cancelled.Token, cancelIssues, cancelDiagnostics]); }
        catch (TargetInvocationException error) when (error.InnerException is OperationCanceledException cancellation && cancellation.CancellationToken == cancelled.Token)
        { cancellationPreserved = true; }
        check("the provider parser boundary never converts original cancellation into a journal receipt",
            cancellationPreserved && cancelIssues.Count == 0 && cancelDiagnostics.Snapshot().IsEmpty);
        bool unrelatedFaultPreserved = false;
        try { decodeOwned.Invoke(null, [lease, spec, sid, null, limits, CancellationToken.None, cancelIssues, cancelDiagnostics]); }
        catch (TargetInvocationException error) when (error.InnerException is NullReferenceException or ArgumentNullException) { unrelatedFaultPreserved = true; }
        check("unrelated programmer faults are not swallowed by the narrow malformed-journal boundary",
            unrelatedFaultPreserved && cancelIssues.Count == 0 && cancelDiagnostics.Snapshot().IsEmpty);
        var outcome = new SandboxRunOutcome(0,false,TimeSpan.Zero);
        check("additive process observations keep legacy outcome construction empty and descriptive", outcome.OwnedProcesses.IsEmpty && !outcome.OwnedProcessObservationsTruncated);
        BootstrapCases(spec, sid, limits, check);
    }

    private static void BootstrapCases(SandboxieBoxSpec spec, string sid, PortabilizationLimits limits, Action<string, bool> check)
    {
        static byte[] Bytes(string text) => new UnicodeEncoding(false, false, true).GetBytes(text);
        // Independent literals from the exact pinned Custom_OpenWith call sites, not the production allowlist.
        string[] commands = [@"Undecided\shell\open\command", @"Unknown\shell\Open\command",
            @"Unknown\shell\openas\command", @"Unknown\shell\OpenWithSetDefaultOn\command"];
        string Row(string command) => @"\registry\machine\software\Classes\" + command + @"\$DelegateExecute|1" + "\r\n";
        var text = string.Concat(commands.Select(Row)); var raw = Bytes(text);
        SandboxRegistryDeletionJournal Parse(string source, PortabilizationLimits? budget = null) =>
            RegistryDeletionJournal.Parse(Bytes(source), spec, sid, budget ?? limits, default);
        bool Rejected(string source)
        {
            try { Parse(source); return false; }
            catch (InvalidDataException) { return true; }
        }
        var parsed = Parse(text);
        check("the exact four source-proven engine value masks remain private Unknown-view observations with complete raw provenance",
            parsed.Records.Length == 4 && parsed.Records.All(row => row.Scope == SandboxRegistryDeletionScope.EngineBootstrap
                && row.View == "Unknown" && row.ValueName == "DelegateExecute" && row.LogicalKeyPath.StartsWith(@"HKEY_LOCAL_MACHINE\SOFTWARE\CLASSES\", StringComparison.Ordinal))
            && parsed.ObservedValueRecords == 4 && parsed.ObservedKeyRecords == 0 && parsed.RawBytes.SequenceEqual(raw)
            && parsed.Sha256 == Convert.ToHexString(SHA256.HashData(raw)));
        var duplicate = Parse(text + Row(commands[0]).ToUpperInvariant());
        bool budgetRefused = false;
        try { Parse(text + Row(commands[0]), limits with { MaxRegistryValues = 4 }); }
        catch (InvalidDataException) { budgetRefused = true; }
        check("bootstrap dedup preserves case-insensitive OR semantics while charging every observed row",
            duplicate.Records.Length == 4 && duplicate.ObservedValueRecords == 5 && budgetRefused);
        var first = Row(commands[0]);
        foreach (var bad in new[] {
            first.Replace(@"\$DelegateExecute", "", StringComparison.Ordinal),
            first.Replace(@"\$DelegateExecute", @"\$", StringComparison.Ordinal),
            first.Replace("DelegateExecute", "OtherValue", StringComparison.Ordinal),
            first.Replace("DelegateExecute", "DelegateExecuteOther", StringComparison.Ordinal),
            first.Replace(@"\command\$", @"\command\child\$", StringComparison.Ordinal),
            first.Replace("Undecided", "UndecidedOther", StringComparison.Ordinal),
            first.Replace(@"\registry\machine\", @"HKLM\", StringComparison.Ordinal),
            first.Replace(@"\Classes\", @"\Classes\\", StringComparison.Ordinal),
            first.Replace("|1", "|2", StringComparison.Ordinal), first.Replace("|1", "|1|relocation", StringComparison.Ordinal),
            text + @"\REGISTRY\USER\S-1-5-21-999-999-999-1001\Software\OriginalV2Fixture|1" + "\r\n" })
            check("the engine category never grants key/default/neighbor/child/alias/relocation or foreign-SID permissions", Rejected(bad));

        var lease = new SandboxCaptureLease(Guid.NewGuid(), spec.BoxName, new(spec.FileRootPath, @"\Registry\User\BootstrapFixture", @"\Sandbox\BootstrapFixture"));
        var time = new DateTimeOffset(2026,11,29,0,0,0,TimeSpan.Zero);
        SandboxCaptureCheckpoint Checkpoint(SandboxRegistryDeletionJournal journal, DateTimeOffset capturedAt) =>
            new(lease.LeaseId, lease.BoxName, lease.Roots, PortabilizationStage.Validating, capturedAt, [], [], [], true)
                { CheckpointId = Guid.NewGuid(), RegistryDeletionJournal = journal };
        var before = Checkpoint(parsed, time);
        var baseline = RegistryDeletionJournal.BindBootstrapBaseline(null, before, lease, RegistryDeletionJournal.BootstrapEngineIdentity, false);
        var after = Checkpoint(duplicate, time.AddSeconds(1));
        check("only the completed pre-PAL checkpoint enrolls the exact engine, source, journal, checkpoint and lease identity",
            baseline.LeaseId == lease.LeaseId && baseline.BoxName == lease.BoxName && baseline.Roots == lease.Roots
            && baseline.EngineIdentity == RegistryDeletionJournal.BootstrapEngineIdentity && baseline.SourceIdentity == RegistryDeletionJournal.BootstrapSourceIdentity
            && baseline.JournalSha256 == parsed.Sha256 && baseline.CheckpointId == before.CheckpointId && baseline.CapturedAt == before.CapturedAt
            && baseline.Records.SequenceEqual(RegistryDeletionJournal.BootstrapRecords)
            && ReferenceEquals(baseline, RegistryDeletionJournal.BindBootstrapBaseline(baseline, after, lease, baseline.EngineIdentity, true)));
        bool BindingRejected(SandboxRegistryEngineBootstrapBaseline? binding, SandboxCaptureCheckpoint checkpoint, SandboxCaptureLease issued,
            string engine, bool launched)
        {
            try { RegistryDeletionJournal.BindBootstrapBaseline(binding, checkpoint, issued, engine, launched); return false; }
            catch (InvalidDataException) { return true; }
        }
        check("missing baseline cannot be enrolled after a PAL attempt even when all four addresses are recognized",
            BindingRejected(null, after, lease, baseline.EngineIdentity, true));
        foreach (var invalid in new[] {
            before with { Quiescent = false }, before with { CheckpointId = Guid.Empty },
            before with { CoverageIssues = new[] { new CoverageIssue("Registry", "", "incomplete fixture") } },
            before with { CoverageIssues = new[] { new CoverageIssue("Registry consistency", "", "changed fixture") } },
            before with { LeaseId = Guid.NewGuid() }, before with { BoxName = "AW_foreign" },
            before with { Roots = before.Roots with { KeyRoot = @"\Registry\Foreign" } },
            before with { RegistryDeletionJournal = parsed with { Status = "Incomplete" } },
            before with { RegistryDeletionJournal = Parse("") },
            before with { RegistryDeletionJournal = Parse(string.Concat(commands.Skip(1).Select(Row))) } })
            check("partial, empty, foreign or unsuccessful checkpoint facts cannot establish the four-record baseline",
                BindingRejected(null, invalid, lease, baseline.EngineIdentity, false));
        foreach (var invalid in new[] {
            baseline with { LeaseId = Guid.NewGuid() }, baseline with { BoxName = "AW_foreign" },
            baseline with { Roots = baseline.Roots with { FileRoot = @"C:\Foreign" } },
            baseline with { Roots = baseline.Roots with { IpcRoot = @"\Sandbox\Foreign" } },
            baseline with { EngineIdentity = new string('0',64) }, baseline with { SourceIdentity = "foreign source" },
            baseline with { CheckpointId = Guid.Empty }, baseline with { CapturedAt = after.CapturedAt.AddSeconds(1) },
            baseline with { Records = baseline.Records.RemoveAt(0) },
            baseline with { Records = baseline.Records.Add(baseline.Records[0]) } })
            check("later checkpoints cannot replace foreign, missing, reordered or changed immutable enrollment facts",
                BindingRejected(invalid, after, lease, baseline.EngineIdentity, false));
        check("a changed or removed mask is never re-enrolled at a later pre-PAL or post-PAL checkpoint",
            BindingRejected(baseline, after with { RegistryDeletionJournal = Parse(string.Concat(commands.Skip(1).Select(Row))) }, lease, baseline.EngineIdentity, false)
            && BindingRejected(baseline, after with { RegistryDeletionJournal = Parse("") }, lease, baseline.EngineIdentity, true)
            && BindingRejected(null, before, lease, new string('0',64), false));
        // Unknown physical content remains in the checkpoint; the binding does not erase it or pretend it is Shared.
        var physical = new SandboxCapturedRegistryValue(@"HKLM\Software\Classes\Undecided\shell\open\command", "", "String", "original fixture content", "Unknown");
        var unknown = after with { Registry = new[] { physical }, CoverageIssues = new[] { new CoverageIssue("Registry view", "", "Unknown fixture view") } };
        check("known engine-mask binding preserves independent physical copy values and Unknown-view coverage",
            ReferenceEquals(baseline, RegistryDeletionJournal.BindBootstrapBaseline(baseline, unknown, lease, baseline.EngineIdentity, true))
            && ReferenceEquals(unknown.Registry.Single(), physical) && unknown.CoverageIssues.Single().Area == "Registry view");
        BootstrapOwnershipCases(lease, spec, limits, sid, baseline, check);
    }

    private static void BootstrapOwnershipCases(SandboxCaptureLease lease, SandboxieBoxSpec spec, PortabilizationLimits limits,
        string sid, SandboxRegistryEngineBootstrapBaseline baseline, Action<string, bool> check)
    {
        // Exercise only the actual in-memory reference guard with synthetic private state.
        // Skip the provider constructor entirely: no locator, native module, API, process or
        // real lease is created, and this fixture is not vendor/issuance qualification.
        var providerType = typeof(SandboxieProvider);
        var provider = (SandboxieProvider)System.Runtime.CompilerServices.RuntimeHelpers.GetUninitializedObject(providerType);
        var stateType = providerType.GetNestedType("CaptureState", BindingFlags.NonPublic)!;
        var state = Activator.CreateInstance(stateType, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic, null,
            new object?[] { lease, spec, limits, null, 0UL, sid }, null)!;
        stateType.GetField("RegistryEngineBootstrapBaseline", BindingFlags.Instance | BindingFlags.NonPublic)!.SetValue(state, baseline);
        var capturesField = providerType.GetField("captures", BindingFlags.Instance | BindingFlags.NonPublic)!;
        var captures = (System.Collections.IDictionary)Activator.CreateInstance(capturesField.FieldType)!;
        captures.Add(lease.LeaseId, state); capturesField.SetValue(provider, captures);
        providerType.GetField("owned", BindingFlags.Instance | BindingFlags.NonPublic)!.SetValue(provider,
            new Dictionary<string, SandboxieBoxSpec>(StringComparer.OrdinalIgnoreCase) { [spec.BoxName] = spec });
        check("the sealed provider in-memory guard rejects a field-identical imported baseline object",
            provider.OwnsRegistryEngineBootstrapBaseline(lease, baseline)
            && !provider.OwnsRegistryEngineBootstrapBaseline(lease, baseline with { }));
        bool refusedLease = false;
        try { provider.OwnsRegistryEngineBootstrapBaseline(lease with { }, baseline); }
        catch (UserInputException) { refusedLease = true; }
        check("the same in-memory guard refuses a copied lease even with identical descriptive identities", refusedLease);
        captures.Clear(); bool closedRefused = false;
        try { provider.OwnsRegistryEngineBootstrapBaseline(lease, baseline); }
        catch (UserInputException) { closedRefused = true; }
        check("closing the synthetic in-memory endpoint prevents further issuer validation", closedRefused);
    }
}
