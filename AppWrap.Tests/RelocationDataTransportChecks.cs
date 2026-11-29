using System.Collections.Immutable;
using System.Security.Cryptography;
using System.Text;
using AppWrap.Build.Audit;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;

/// <summary>Original inert relocation-transport fixtures. Synthetic checkpoints do not qualify boxed execution.</summary>
internal static class RelocationDataTransportChecks
{
    internal static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "relocation-data-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        var box = Path.Combine(root, "box"); Directory.CreateDirectory(box);
        var sourcePackage = Path.Combine(root, "source-package"); Directory.CreateDirectory(sourcePackage);
        var destination = Path.Combine(root, "relocated-package"); Directory.CreateDirectory(destination);
        var sourceData = Path.Combine(sourcePackage, "Data");
        var destinationData = Path.Combine(destination, "Data");
        var limits = new PortabilizationLimits();
        var lease = new SandboxCaptureLease(Guid.NewGuid(), "AW_" + Guid.NewGuid().ToString("N")[..29],
            new(box, @"\Registry\OwnedTransportFixture", @"\Sandbox\OwnedTransportFixture"));
        var at = DateTimeOffset.UtcNow;
        byte[] preferences = Encoding.UTF8.GetBytes("[Preferences]\r\nLaunchCount=4\r\nTheme=dark\r\nShowTips=true\r\n");
        byte[] marker = Encoding.ASCII.GetBytes(new string('M',38));
        byte[] receipt = Encoding.ASCII.GetBytes("excluded issued receipt, not application data");
        static string Hash(byte[] bytes) => Convert.ToHexString(SHA256.HashData(bytes));
        async Task<SandboxCapturedFile> FileRecord(string physicalRelative, string logical, byte[] bytes)
        {
            var physical = Path.Combine(box, physicalRelative); Directory.CreateDirectory(Path.GetDirectoryName(physical)!);
            await File.WriteAllBytesAsync(physical, bytes);
            return new(physical, physicalRelative, logical, Hash(bytes), bytes.Length);
        }
        var pref = await FileRecord(Path.Combine("source", "settings.ini"), Path.Combine(sourceData, "settings1", "settings.ini"), preferences);
        var tokenFile = await FileRecord(Path.Combine("source", "marker.txt"), Path.Combine(sourceData, "settings1", "marker.txt"), marker);
        var issued = await FileRecord(Path.Combine("source", "issued.reg"), Path.Combine(sourceData, "AppWrap", "ValidationReceipts", "issued.reg"), receipt);
        bool IsIssued(string? path) => string.Equals(path, issued.LogicalPath, StringComparison.OrdinalIgnoreCase);
        SandboxCaptureCheckpoint Snapshot(IReadOnlyList<SandboxCapturedFile> files, DateTimeOffset when) =>
            new(lease.LeaseId, lease.BoxName, lease.Roots, PortabilizationStage.Validating, when, files, [], [], true);
        var source = Snapshot([pref, tokenFile, issued], at);
        string Seed(string label) => Path.Combine(root, "seed-" + label + "-" + Guid.NewGuid().ToString("N"));
        PortabilizationService.RelocationDataManifest Stage(SandboxCaptureCheckpoint checkpoint, string seed,
            PortabilizationLimits? budget = null, CancellationToken token = default) =>
            PortabilizationService.StageRelocationData(lease, checkpoint, sourcePackage, destination, seed, budget ?? limits, IsIssued, token);
        static bool ExpectedRefusal(Exception error) => error is IOException or InvalidDataException or UnauthorizedAccessException or UserInputException or OperationCanceledException
            || error.GetType().Name == "IncompleteCapture";
        bool StageRefused(SandboxCaptureCheckpoint checkpoint, string label, PortabilizationLimits? budget = null, CancellationToken token = default)
        {
            try { Stage(checkpoint, Seed(label), budget, token); return false; }
            catch (Exception error) when (ExpectedRefusal(error)) { return true; }
        }
        var manifest = Stage(source, Seed("valid"));
        check("staging uses captured owned bytes even when the logical host Data files do not exist",
            !File.Exists(pref.LogicalPath) && manifest.Files.Length == 2 && ReferenceEquals(manifest.Source, source)
            && File.ReadAllBytes(Path.Combine(manifest.SeedRoot, "settings1", "settings.ini")).SequenceEqual(preferences)
            && File.ReadAllBytes(Path.Combine(manifest.SeedRoot, "settings1", "marker.txt")).SequenceEqual(marker));
        check("only the exact already-issued diagnostic receipt is excluded from the immutable seed",
            !manifest.Files.Any(file => file.LogicalPath == issued.LogicalPath)
            && !File.Exists(Path.Combine(manifest.SeedRoot, "AppWrap", "ValidationReceipts", "issued.reg"))
            && manifest.SourceDataRoot == sourceData && manifest.DestinationDataRoot == destinationData
            && !manifest.SeedRoot.Equals(manifest.SourceDataRoot, StringComparison.OrdinalIgnoreCase));
        Directory.CreateDirectory(Path.GetDirectoryName(pref.LogicalPath!)!);
        await File.WriteAllBytesAsync(pref.LogicalPath!, Encoding.ASCII.GetBytes("unboxed decoy, not checkpoint bytes"));
        var decoyManifest = Stage(source, Seed("host-decoy"));
        check("an owned unboxed same-name decoy cannot replace the latest captured preference bytes",
            File.ReadAllBytes(Path.Combine(decoyManifest.SeedRoot,"settings1","settings.ini")).SequenceEqual(preferences));
        foreach (var item in new (string Name, SandboxCaptureCheckpoint Value)[] {
            ("duplicate logical source", source with { Files = new[] { pref, pref, tokenFile } }),
            ("case duplicate logical source", source with { Files = new[] { pref, pref with { LogicalPath = pref.LogicalPath!.ToUpperInvariant() }, tokenFile } }),
            ("wrong captured source hash", source with { Files = new[] { pref with { Sha256 = new string('0',64) }, tokenFile } }),
            ("wrong captured source bytes", source with { Files = new[] { pref with { Bytes = pref.Bytes + 1 }, tokenFile } }),
            ("foreign source lease", source with { LeaseId = Guid.NewGuid() }),
            ("foreign source box", source with { BoxName = "AW_" + new string('a',29) }),
            ("foreign source roots", source with { Roots = lease.Roots with { KeyRoot = @"\Registry\Foreign" } }),
            ("active source", source with { Quiescent = false }),
            ("wrong source phase", source with { Stage = PortabilizationStage.Installing }),
            ("unmapped source identity", source with { Files = new[] { pref with { LogicalPath = null }, tokenFile } }),
            ("directory as captured content", source with { Files = new[] { pref with { PhysicalPath = Path.GetDirectoryName(pref.PhysicalPath)! }, tokenFile } }),
            ("mandatory source capture failure", source with { CoverageIssues = new[] { new CoverageIssue("Registry", "", "incomplete inert fixture") } }),
            ("logical traversal", source with { Files = new[] { pref with { LogicalPath = Path.Combine(sourceData,"settings1","..","settings1","settings.ini") }, tokenFile } }) })
            check("transport source preparation refuses " + item.Name, StageRefused(item.Value, "bad-source"));
        check("selected Data count, byte and relative-depth limits are enforced before execution",
            StageRefused(source, "count", limits with { MaxFiles = 1 })
            && StageRefused(source, "bytes", limits with { MaxCaptureBytes = preferences.Length + marker.Length - 1 })
            && StageRefused(source, "depth", limits with { MaxDepth = 1 }));
        var outside = Path.Combine(root, "outside-box.ini"); await File.WriteAllBytesAsync(outside, preferences);
        check("identical bytes outside the positively owned physical capture root are not transport inputs",
            StageRefused(source with { Files = new[] { pref with { PhysicalPath = outside }, tokenFile } }, "outside"));
        var changed = (byte[])preferences.Clone(); changed[0] ^= 1; await File.WriteAllBytesAsync(pref.PhysicalPath, changed);
        check("a stale checkpoint cannot silently transport changed physical source bytes", StageRefused(source, "changed"));
        await File.WriteAllBytesAsync(pref.PhysicalPath, preferences);
        File.Delete(pref.PhysicalPath);
        check("a disappeared captured source cannot fall back to the same-name unboxed Data file", StageRefused(source, "disappeared"));
        await File.WriteAllBytesAsync(pref.PhysicalPath, preferences);
        using var cancelled = new CancellationTokenSource(); cancelled.Cancel();
        bool cancellationIdentity = false;
        try { Stage(source, Seed("cancel"), token: cancelled.Token); }
        catch (OperationCanceledException error) when (error.CancellationToken == cancelled.Token) { cancellationIdentity = true; }
        check("source staging preserves the caller cancellation token", cancellationIdentity);
        foreach (var overlap in new[] { sourceData, destinationData, Path.Combine(sourceData,"seed"), Path.Combine(destinationData,"seed") })
        {
            bool refused = false;
            try { Stage(source, overlap); }
            catch (Exception error) when (ExpectedRefusal(error)) { refused = true; }
            check("source, destination and seed must remain disjoint owned transport locations", refused);
        }
        var occupied = Seed("occupied"); Directory.CreateDirectory(occupied);
        bool occupiedRefused = false;
        try { Stage(source, occupied); }
        catch (Exception error) when (ExpectedRefusal(error)) { occupiedRefused = true; }
        check("an occupied seed is preserved rather than overwritten", occupiedRefused && Directory.Exists(occupied));

        // Inert files stand in for a future observed boxed destination. This tests only
        // verification and never starts robocopy, PAL, a fixture process or a vendor API.
        var arrivedPref = await FileRecord(Path.Combine("destination", "settings.ini"), Path.Combine(destinationData,"settings1","settings.ini"), preferences);
        var arrivedMarker = await FileRecord(Path.Combine("destination", "marker.txt"), Path.Combine(destinationData,"settings1","marker.txt"), marker);
        var observed = Snapshot([arrivedPref, arrivedMarker], at.AddSeconds(1));
        PortabilizationService.VerifyRelocationData(manifest, lease, observed, limits);
        check("the synthetic destination precondition verifies every selected byte without changing counter4 or marker content",
            File.ReadAllBytes(arrivedPref.PhysicalPath).SequenceEqual(preferences)
            && File.ReadAllBytes(arrivedMarker.PhysicalPath).SequenceEqual(marker));
        bool VerifyRefused(SandboxCaptureCheckpoint checkpoint, PortabilizationService.RelocationDataManifest? value = null,
            SandboxCaptureLease? issuedLease = null, PortabilizationLimits? budget = null)
        {
            try { PortabilizationService.VerifyRelocationData(value ?? manifest, issuedLease ?? lease, checkpoint, budget ?? limits); return false; }
            catch (Exception error) when (ExpectedRefusal(error)) { return true; }
        }
        var extra = await FileRecord(Path.Combine("destination", "extra.txt"), Path.Combine(destinationData,"unexpected.txt"), Encoding.ASCII.GetBytes("unexpected"));
        var unissued = await FileRecord(Path.Combine("destination","unissued.reg"),
            Path.Combine(destinationData,"AppWrap","ValidationReceipts","unissued.reg"), receipt);
        foreach (var item in new (string Name, SandboxCaptureCheckpoint Value)[] {
            ("missing marker", observed with { Files = new[] { arrivedPref } }),
            ("missing preferences", observed with { Files = new[] { arrivedMarker } }),
            ("wrong bytes", observed with { Files = new[] { arrivedPref with { Bytes = arrivedPref.Bytes + 1 }, arrivedMarker } }),
            ("wrong sha", observed with { Files = new[] { arrivedPref with { Sha256 = new string('0',64) }, arrivedMarker } }),
            ("duplicate destination", observed with { Files = new[] { arrivedPref, arrivedMarker, arrivedMarker } }),
            ("extra Data file", observed with { Files = new[] { arrivedPref, arrivedMarker, extra } }),
            ("unissued diagnostic-looking Data", observed with { Files = new[] { arrivedPref, arrivedMarker, unissued } }),
            ("deleted destination", observed with { Files = new[] { arrivedPref, arrivedMarker with { DeletionState = "DeletedNativeMarker" } } }),
            ("null logical mapping", observed with { Files = new[] { arrivedPref, arrivedMarker with { LogicalPath = null } } }),
            ("logical alias", observed with { Files = new[] { arrivedPref, arrivedMarker with { LogicalPath = Path.Combine(destinationData,"settings1","..","settings1","marker.txt") } } }),
            ("foreign physical root", observed with { Files = new[] { arrivedPref with { PhysicalPath = outside }, arrivedMarker } }),
            ("foreign lease", observed with { LeaseId = Guid.NewGuid() }),
            ("foreign box", observed with { BoxName = "AW_" + new string('b',29) }),
            ("foreign roots", observed with { Roots = lease.Roots with { FileRoot = Path.Combine(root,"foreign-box") } }),
            ("earlier checkpoint", observed with { CapturedAt = at.AddTicks(-1) }),
            ("wrong phase", observed with { Stage = PortabilizationStage.Installing }),
            ("not quiescent", observed with { Quiescent = false }),
            ("incomplete destination capture", observed with { CoverageIssues = new[] { new CoverageIssue("Files", "", "incomplete fixture") } }) })
            check("pre-PAL destination verification refuses " + item.Name, VerifyRefused(item.Value));
        check("a copied descriptive lease cannot change the issued checkpoint identity fields",
            VerifyRefused(observed, issuedLease: lease with { LeaseId = Guid.NewGuid() }));
        check("destination verification retains selected byte and file budgets",
            VerifyRefused(observed, budget: limits with { MaxFiles = 1 })
            && VerifyRefused(observed, budget: limits with { MaxCaptureBytes = preferences.Length + marker.Length - 1 }));
        var seedPreference = Path.Combine(manifest.SeedRoot,"settings1","settings.ini");
        await File.WriteAllBytesAsync(seedPreference, changed);
        check("mutation of the private seed is detected even when the synthetic destination hashes match", VerifyRefused(observed));
        await File.WriteAllBytesAsync(seedPreference, preferences);
        var injected = Path.Combine(manifest.SeedRoot,"not-in-manifest.txt");
        await File.WriteAllBytesAsync(injected, Encoding.ASCII.GetBytes("foreign seed injection"));
        check("the private seed's entire file set is checked rather than only expected file hashes", VerifyRefused(observed));
        File.Delete(injected);
        PortabilizationService.VerifyRelocationData(manifest, lease, observed, limits);
        var absentSeed = Path.Combine(root,"absent-seed-cancellation-priority");
        bool verificationCancellation = false;
        try
        {
            // This seed does not exist. Opening or enumerating it before honoring the
            // pre-cancelled token would produce an IO failure rather than the required OCE.
            PortabilizationService.VerifyRelocationData(manifest with { SeedRoot = absentSeed }, lease,
                observed, limits, cancelled.Token);
        }
        catch (OperationCanceledException error) when (error.CancellationToken == cancelled.Token)
        { verificationCancellation = true; }
        check("pre-cancelled destination verification preserves caller cancellation before any missing-seed IO",
            verificationCancellation && !Directory.Exists(absentSeed) && !File.Exists(absentSeed));
        check("all refused fixtures leave the original marker and preference bytes intact for recovery",
            File.ReadAllBytes(tokenFile.PhysicalPath).SequenceEqual(marker)
            && File.ReadAllBytes(pref.PhysicalPath).SequenceEqual(preferences));
    }
}
