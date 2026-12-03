using System.Text.Json;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;

/// <summary>Original exact-path and injected optional-copy fixtures; no vendor native API or process is started.</summary>
internal static class NativeIdentityRecoveryChecks
{
    internal static void Run(string evidence, Action<string, bool> check)
    {
        check("boxed target exact identity normalizes both slash forms and case",
            SandboxieProvider.SameApplicationImage(@"C:\owned\App\bin\Fixture.exe", "c:/OWNED/App/bin/Fixture.exe")
            && SandboxieProvider.SameApplicationImage("C:/owned/App/bin/Fixture.exe", @"C:\owned\App\bin\Fixture.exe"));
        check("boxed target canonical dot components retain exact whole-path identity",
            SandboxieProvider.SameApplicationImage(@"C:\owned\App\bin\Fixture.exe", @"C:\owned\App\.\bin\..\bin\Fixture.exe"));
        check("same executable basename in another directory never proves boxed identity",
            !SandboxieProvider.SameApplicationImage(@"C:\other\Fixture.exe", @"C:\owned\Fixture.exe"));
        check("boxed Start and target identities remain separate exact executable paths",
            !SandboxieProvider.SameApplicationImage(@"C:\owned\Fixture.exe", @"C:\Program Files\Sandboxie-Plus\Start.exe"));
        foreach (var invalid in new string?[] { null, "", "bin/Fixture.exe", @"C:Fixture.exe", "C:/owned/a\n.exe", "C:/owned/*.exe",
            @"C:\owned\Fixture.exe:stream", @"\\server\share\Fixture.exe", "//server/share/Fixture.exe", @"\\?\C:\owned\Fixture.exe", "C:/owned/a|b.exe" })
            check("invalid or unsupported observed identity refuses without a whole-path match",
                !SandboxieProvider.SameApplicationImage(invalid, @"C:\owned\Fixture.exe")
                && !SandboxieProvider.SameApplicationImage(@"C:\owned\Fixture.exe", invalid ?? ""));
        var root = Path.Combine(evidence, "native-recovery-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var source = Path.Combine(root, "native-box"); Directory.CreateDirectory(source); File.WriteAllText(Path.Combine(source, "original.txt"), "original inert recovery bytes");
        var privateEvidence = Path.Combine(root, "evidence"); Directory.CreateDirectory(privateEvidence);
        var cleanup = new List<CleanupOutcome>();
        var lease = new SandboxCaptureLease(Guid.NewGuid(), "AW_inert_recovery", new(source, "owned-inert-key", "owned-inert-ipc"));
        PortabilizationService.CompleteNativeCaptureRecovery(new("Removed", [], []), null, lease, source, privateEvidence, cleanup, () =>
        { Directory.CreateDirectory(Path.Combine(privateEvidence, "native-box.private")); throw new IOException(new string('x', 4096)); });
        using (var document = JsonDocument.Parse(File.ReadAllBytes(Path.Combine(privateEvidence, "native-recovery-copy.private.json"))))
            check("optional raw copy IO failure retains owned source and partial destination with bounded private secondary diagnostics",
                cleanup.Count == 2 && cleanup[1].Status == "Retained" && cleanup[1].RetainedPaths.SequenceEqual(new[] { source, Path.Combine(privateEvidence, "native-box.private") })
                && File.ReadAllText(Path.Combine(source, "original.txt")) == "original inert recovery bytes"
                && document.RootElement.GetProperty("Code").GetString() == "NativeRawRecoveryCopyUnavailable"
                && document.RootElement.GetProperty("OwnedLease").GetProperty("LeaseId").GetGuid() == lease.LeaseId
                && document.RootElement.GetProperty("ErrorType").GetString() == "System.IO.IOException"
                && document.RootElement.EnumerateObject().Count() == 7 && !document.RootElement.GetRawText().Contains(new string('x', 100)));
        var successful = new List<CleanupOutcome>(); bool copied = false;
        PortabilizationService.CompleteNativeCaptureRecovery(new("Removed", [], []), null, lease, source, privateEvidence, successful, () => copied = true);
        check("successful optional recovery copy retains existing Removed cleanup behavior", copied && successful.Count == 1 && successful[0].Status == "Removed");
        bool failedClose = false; copied = false;
        try { PortabilizationService.CompleteNativeCaptureRecovery(new("Retained", [source], ["close failed"]), null, lease, source, privateEvidence, [], () => copied = true); }
        catch (Exception error) when (error.GetType().Name == "IncompleteCapture") { failedClose = true; }
        check("failed native close still stops before any optional copy", failedClose && !copied);
        var original = new IOException("original uncaught native failure");
        PortabilizationService.CompleteNativeCaptureRecovery(new("Retained", [source], ["close failed"]), original, lease, source, privateEvidence, [], () => throw new Exception("must not copy"));
        check("native close recovery remains attached to the original uncaught failure", OperationCleanup.GetOutcome(original)?.RetainedPaths.Contains(source) == true);
        using var cancellation = new CancellationTokenSource(); cancellation.Cancel(); bool preserved = false;
        try { PortabilizationService.CompleteNativeCaptureRecovery(new("Removed", [], []), null, lease, source, privateEvidence, [], () => throw new OperationCanceledException(cancellation.Token)); }
        catch (OperationCanceledException error) { preserved = error.CancellationToken == cancellation.Token; }
        check("optional native recovery never contains or replaces cancellation", preserved);
        var deniedEvidence = Path.Combine(root, "access-denied-evidence"); Directory.CreateDirectory(deniedEvidence);
        var deniedCleanup = new List<CleanupOutcome>();
        PortabilizationService.CompleteNativeCaptureRecovery(new("Removed", [], []), null, lease, source, deniedEvidence, deniedCleanup,
            () => throw new UnauthorizedAccessException("inert injected access refusal"));
        using (var denied = JsonDocument.Parse(File.ReadAllBytes(Path.Combine(deniedEvidence, "native-recovery-copy.private.json"))))
            check("optional raw copy access refusal has the same retained boundary and exact private exception identity",
                deniedCleanup.Last().Status == "Retained" && denied.RootElement.GetProperty("ErrorType").GetString() == "System.UnauthorizedAccessException");
        bool unexpectedPreserved = false;
        try { PortabilizationService.CompleteNativeCaptureRecovery(new("Removed", [], []), null, lease, source, privateEvidence, [], () => throw new InvalidOperationException("inert unexpected fault")); }
        catch (InvalidOperationException error) { unexpectedPreserved = error.Message == "inert unexpected fault"; }
        check("optional native recovery does not absorb unexpected programming errors", unexpectedPreserved);
    }
}
