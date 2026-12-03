using System.Collections.Immutable;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;

/// <summary>Inert bootstrap field/binding tests. A field-consistent DTO is explicitly NOT provider issuance.</summary>
internal static class EngineBootstrapProofChecks
{
    internal static void Run(Action<string, bool> check)
    {
        var expected = RegistryDeletionJournal.BootstrapRecords;
        var raw = new UnicodeEncoding(false, false, true).GetBytes(string.Concat(RegistryDeletionJournal.BootstrapMachinePaths
            .Select(path => @"\REGISTRY\MACHINE\" + path + @"\$DelegateExecute|1" + "\r\n")));
        var hash = Convert.ToHexString(SHA256.HashData(raw));
        var journal = new SandboxRegistryDeletionJournal("Parsed", hash, raw.Length, expected) { RawBytes = raw.ToImmutableArray() };
        var time = DateTimeOffset.Parse("2026-11-29T12:00:00Z", System.Globalization.CultureInfo.InvariantCulture);
        var roots = new SandboxCaptureRoots(@"C:\OriginalBootstrapFixture\box", @"\Registry\User\AppWrap_fixture", @"\Sandbox\fixture");
        var lease = new SandboxCaptureLease(Guid.Parse("11111111-1111-1111-1111-111111111111"), "AW_" + new string('a', 29), roots);
        var first = new SandboxCaptureCheckpoint(lease.LeaseId, lease.BoxName, roots, PortabilizationStage.Validating, time, [], [], [], true)
        { CheckpointId = Guid.Parse("22222222-2222-2222-2222-222222222222"), RegistryDeletionJournal = journal };
        var baseline = new SandboxRegistryEngineBootstrapBaseline(lease.LeaseId, lease.BoxName, roots,
            RegistryDeletionJournal.BootstrapEngineIdentity, RegistryDeletionJournal.BootstrapSourceIdentity, hash, first.CheckpointId, time, expected);
        first = first with { RegistryEngineBootstrapBaseline = baseline };
        var snapshots = new[] { first,
            first with { CheckpointId = Guid.Parse("33333333-3333-3333-3333-333333333333"), CapturedAt = time.AddSeconds(1) },
            first with { CheckpointId = Guid.Parse("44444444-4444-4444-4444-444444444444"), CapturedAt = time.AddSeconds(2) },
            first with { CheckpointId = Guid.Parse("55555555-5555-5555-5555-555555555555"), CapturedAt = time.AddSeconds(3) } };
        PortabilizationService.ValidateEngineBootstrapBaselineFields(baseline, lease, first, snapshots);
        check("exact four unknown-view engine masks have consistent original checkpoint fields without granting issuance", expected.Length == 4
            && expected.All(record => record.View == "Unknown" && record.ValueName == "DelegateExecute" && record.Scope == SandboxRegistryDeletionScope.EngineBootstrap));
        static bool Refuses(Action action)
        { try { action(); return false; } catch (InvalidDataException) { return true; } }
        bool Changed(SandboxRegistryEngineBootstrapBaseline changed)
        {
            var rebound = snapshots.Select(snapshot => snapshot with { RegistryEngineBootstrapBaseline = changed }).ToArray();
            return Refuses(() => PortabilizationService.ValidateEngineBootstrapBaselineFields(changed, lease, rebound[0], rebound));
        }
        check("bootstrap baseline rejects foreign lease, box and roots", Changed(baseline with { LeaseId = Guid.NewGuid() })
            && Changed(baseline with { BoxName = "AW_" + new string('b',29) }) && Changed(baseline with { Roots = roots with { KeyRoot = @"\Registry\Foreign" } }));
        check("bootstrap baseline requires both pinned engine and source identities", Changed(baseline with { EngineIdentity = new string('B',64) })
            && Changed(baseline with { SourceIdentity = "another source" }));
        check("bootstrap baseline binds original checkpoint identity, time and journal digest", Changed(baseline with { CheckpointId = Guid.NewGuid() })
            && Changed(baseline with { CapturedAt = time.AddSeconds(1) }) && Changed(baseline with { JournalSha256 = new string('B',64) }));
        check("baseline field consistency refuses partial, duplicate or imported replacement sets", Changed(baseline with { Records = expected.RemoveAt(0) })
            && Changed(baseline with { Records = expected.Add(expected[0]) })
            && Refuses(() => PortabilizationService.ValidateEngineBootstrapBaselineFields(baseline, lease, first,
                snapshots.Select(snapshot => snapshot with { RegistryEngineBootstrapBaseline = baseline with { } }).ToArray())));
        bool ChangedCurrent(SandboxCaptureCheckpoint changed)
        { var rows = snapshots.ToArray(); rows[3] = changed; return Refuses(() => PortabilizationService.ValidateEngineBootstrapBaselineFields(baseline, lease, first, rows)); }
        check("no later checkpoint may enroll a new or missing engine mask", ChangedCurrent(snapshots[3] with { RegistryDeletionJournal = journal with { Records = expected.RemoveAt(0) } })
            && ChangedCurrent(snapshots[3] with { RegistryDeletionJournal = journal with { Records = expected.Add(expected[0] with { ValueName = "Neighbor" }) } }));
        foreach (var changed in new[] { expected[0] with { ValueName = null }, expected[0] with { ValueName = "" },
            expected[0] with { ValueName = "Neighbor" }, expected[0] with { LogicalKeyPath = expected[0].LogicalKeyPath + "\\Child" },
            expected[0] with { View = "Shared" }, expected[0] with { Scope = SandboxRegistryDeletionScope.AppBranch } })
            check("key/default/neighbor/child/view/scope changes never become engine initialization authority",
                ChangedCurrent(snapshots[3] with { RegistryDeletionJournal = journal with { Records = expected.SetItem(0, changed) } }));
        check("bootstrap snapshots require quiescence, complete identity and preserved raw journal", ChangedCurrent(snapshots[3] with { Quiescent = false })
            && ChangedCurrent(snapshots[3] with { CheckpointId = first.CheckpointId })
            && ChangedCurrent(snapshots[3] with { RegistryDeletionJournal = journal with { Sha256 = new string('B',64) } })
            && ChangedCurrent(snapshots[3] with { RegistryDeletionJournal = null })
            && ChangedCurrent(snapshots[3] with { CapturedAt = time.AddSeconds(-1) }));

        // Actual issuer confirmation is a separate mandatory production boundary.
        // No Sandboxie instance, DLL, process or registry operation is used here.
        var require = typeof(PortabilizationService).GetMethod("RequireEngineBootstrapBaseline", BindingFlags.Static | BindingFlags.NonPublic)!;
        bool rejected = false;
        try { require.Invoke(null, [null, lease, first, snapshots]); }
        catch (TargetInvocationException error) when (error.InnerException?.GetType().Name == "IncompleteCapture") { rejected = true; }
        check("even field-consistent imported bootstrap DTOs cannot mint proof without an actual issuing provider", rejected);
    }
}
