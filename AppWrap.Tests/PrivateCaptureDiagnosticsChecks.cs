using System.Collections.Immutable;
using System.ComponentModel;
using System.Reflection;
using System.Text.Json;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;

/// <summary>Original passive diagnostic fixtures. No registry/vendor capture or completeness is fabricated.</summary>
internal static class PrivateCaptureDiagnosticsChecks
{
    private sealed class LongTraceException(string text) : IOException(text, unchecked((int)0x81234567))
    { public override string StackTrace => new string('\u0001', 20000); }
    public static void Run(string evidence, Action<string, bool> check)
    {
        const string privateRoot = @"\Registry\User\PRIVATE-OWNED-ROOT";
        const string privateKey = @"USER\CURRENT\Software\PRIVATE-KEY";
        static Exception Caught(Exception error) { try { throw error; } catch (Exception original) { return original; } }
        var diagnostics = new RegistryCaptureDiagnostics();
        foreach (var operation in new[] { "OpenOwnedHive", "QueryKeyMetadata", "CheckRegistryLink", "ReadValue", "DecodeValue", "EnumerateChild" })
        {
            var error = Caught(new IOException("PRIVATE original failure at " + operation, unchecked((int)0x80070005)));
            diagnostics.Add("OwnedReadFailure", operation, privateRoot, privateKey, error, "PRIVATE value name", 3, 9876);
            var item = diagnostics.Snapshot()[^1];
            check("private registry diagnostic preserves the exact caught fault and observed context: " + operation,
                item.Area == "Registry" && item.Code == "OwnedReadFailure" && item.Operation == operation
                && item.OwnedNativeRoot == privateRoot && item.RelativeOwnedKeyContext == privateKey
                && item.ExceptionType == error.GetType().FullName && item.Message == error.Message
                && item.HResult == error.HResult && item.NativeErrorCode == null && item.StackTrace == error.StackTrace
                && item.RegistryValueName == "PRIVATE value name" && item.RegistryType == 3 && item.CheckedDataLength == 9876);
        }
        var native = Caught(new Win32Exception(5, "PRIVATE exact Win32 failure"));
        diagnostics.Add("NativeFailure", "LoadOwnedHive", privateRoot, "", native);
        var win32 = diagnostics.Snapshot()[^1];
        check("native error code is retained only from an actual Win32Exception", win32.NativeErrorCode == 5 && win32.HResult == native.HResult);
        foreach (var error in new Exception[] { new IOException("PRIVATE IO", unchecked((int)0x80070005)), new UnauthorizedAccessException("PRIVATE access"), new System.Security.SecurityException("PRIVATE security") })
        {
            diagnostics.Add("Fault", "ReadOwnedKey", privateRoot, privateKey, error);
            check("HRESULT low word is never invented as a Win32 error: " + error.GetType().Name, diagnostics.Snapshot()[^1].NativeErrorCode == null);
        }
        diagnostics.Add("MappingUnavailable", "MapOwnedKey", privateRoot, "unknown");
        var observation = diagnostics.Snapshot()[^1];
        check("mapping/view/consistency observations do not fabricate exceptions or missing value facts",
            observation.ExceptionType == null && observation.Message == null && observation.HResult == null
            && observation.NativeErrorCode == null && observation.StackTrace == null && observation.RegistryValueName == null
            && observation.RegistryType == null && observation.CheckedDataLength == null);
        var prior = diagnostics.Snapshot();
        diagnostics.Add("ViewUnknown", "ClassifyView", privateRoot, privateKey);
        check("captured diagnostic snapshots are immutable copies across later observations", prior.Length + 1 == diagnostics.Snapshot().Length
            && !prior.Any(item => item.Code == "ViewUnknown"));

        using var cancel = new System.Threading.CancellationTokenSource(); cancel.Cancel();
        var originalCancel = new OperationCanceledException("PRIVATE cancellation", null, cancel.Token);
        var cleanup = new CleanupOutcome("Retained", new[] { "PRIVATE recovery" }, new[] { "original cleanup" });
        OperationCleanup.Attach(originalCancel, cleanup);
        originalCancel.Data["PRIVATE-DATA-ONLY-MARKER"] = new byte[] { 11, 22, 33 };
        var formatOnly = new RegistryCaptureDiagnostics();
        formatOnly.Add("FormatterOnly", "ControlledFormatting", privateRoot, privateKey, originalCancel);
        check("passive diagnostic formatting never changes cancellation token or original cleanup attachment",
            originalCancel.CancellationToken == cancel.Token && ReferenceEquals(OperationCleanup.GetOutcome(originalCancel), cleanup));
        check("diagnostics never serialize exception Data or registry value contents",
            !JsonSerializer.Serialize(formatOnly.Snapshot()).Contains("PRIVATE-DATA-ONLY-MARKER", StringComparison.Ordinal));

        var bounded = new RegistryCaptureDiagnostics();
        var control = new string('\u0001', 20000);
        var oversized = Caught(new LongTraceException(control));
        bounded.Add(control, control, control, control, oversized, control, uint.MaxValue, long.MaxValue);
        var limited = bounded.Snapshot()[0];
        check("private registry fields obey UTF16 limits and retain primary typed facts under further escaping limits",
            limited.Area.Length <= 128 && limited.Code.Length <= 128 && limited.Operation.Length <= 128
            && limited.OwnedNativeRoot.Length <= 2048 && limited.RelativeOwnedKeyContext.Length <= 2048
            && limited.ExceptionType?.Length <= 512 && limited.Message?.Length <= 4096 && limited.StackTrace?.Length <= 8192
            && limited.RegistryValueName?.Length <= 1024 && limited.HResult == oversized.HResult
            && limited.ExceptionType == oversized.GetType().FullName && limited.NativeErrorCode == null && limited.Truncated
            && limited.OriginalStringUnits.Values.Contains(control.Length)
            && JsonSerializer.SerializeToUtf8Bytes(limited).Length <= 7800);
        var unicode = new RegistryCaptureDiagnostics();
        var valueBoundary = new string('v', 1023) + char.ConvertFromUtf32(0x1F642);
        unicode.Add("UnicodeBoundary", "ReadValue", "root", "key", valueName: valueBoundary);
        var unicodeItem = unicode.Snapshot()[0];
        check("private registry value-name truncation does not split a valid UTF16 surrogate pair",
            unicodeItem.RegistryValueName is { Length: 1023 } unicodeText && !char.IsHighSurrogate(unicodeText[^1])
            && unicodeItem.Truncated && unicodeItem.OriginalStringUnits.Values.Contains(valueBoundary.Length));
        var cap = new RegistryCaptureDiagnostics();
        for (var i = 0; i < 40; i++) cap.Add("Observation", "MapOwnedKey", privateRoot, privateKey);
        var capped = cap.Snapshot();
        check("private registry diagnostic count cap reports original and captured counts",
            capped.Length == 32 && capped[0].OriginalDiagnosticCount == 40 && capped[0].CapturedDiagnosticCount == 32 && capped[0].DiagnosticsTruncated);
        var primary = Caught(new Win32Exception(87, "PRIVATE primary exception after warning capacity"));
        cap.Add("PrimaryFault", "LoadOwnedHive", privateRoot, privateKey, primary);
        var withPrimary = cap.Snapshot();
        check("a primary fault replaces a capped observation rather than being lost",
            withPrimary.Length == 32 && withPrimary.Any(item => item.Code == "PrimaryFault" && item.NativeErrorCode == 87)
            && withPrimary[0].OriginalDiagnosticCount == 41 && withPrimary[0].DiagnosticsTruncated);
        var worst = new RegistryCaptureDiagnostics();
        for (var i = 0; i < 40; i++) worst.Add("BoundedFault", "ReadOwnedValue", control, control, oversized, control, 3, 20000);
        var worstArray = worst.Snapshot();
        check("control-heavy private diagnostic arrays stay within escaped JSON budget without losing primary identity",
            worstArray.Length == 32 && JsonSerializer.SerializeToUtf8Bytes(worstArray).Length <= 256 * 1024
            && worstArray.All(item => item.ExceptionType == oversized.GetType().FullName && item.HResult == oversized.HResult)
            && worstArray[0].OriginalDiagnosticCount == 40 && worstArray[0].CapturedDiagnosticCount == 32);

        var root = Path.Combine(evidence, "private-registry-diagnostics-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var file = Path.Combine(root, "owned-application-file.txt"); File.WriteAllText(file, "original file preserved");
        var capturedFile = new SandboxCapturedFile(file, @"drive\c\App\settings.ini", @"C:\App\settings.ini",
            Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(File.ReadAllBytes(file))), new FileInfo(file).Length);
        var leaseId = Guid.NewGuid(); var roots = new SandboxCaptureRoots(root, privateRoot, "owned-ipc");
        var at = DateTimeOffset.UtcNow;
        var legacy = new SandboxCaptureCheckpoint(leaseId, "AW_owned", roots, PortabilizationStage.CapturingInstall, at,
            new[] { capturedFile }, Array.Empty<SandboxCapturedRegistryValue>(), new[] { new CoverageIssue("Registry", "", "Required owned registry capture incomplete.") }, true);
        var (oldId, oldBox, oldRoots, oldStage, oldAt, oldFiles, oldRegistry, oldIssues, oldQuiet) = legacy;
        check("legacy checkpoint constructor and positional deconstruction remain unchanged with empty private diagnostics",
            oldId == leaseId && oldBox == legacy.BoxName && ReferenceEquals(oldRoots, roots) && oldStage == legacy.Stage && oldAt == at
            && ReferenceEquals(oldFiles, legacy.Files) && ReferenceEquals(oldRegistry, legacy.Registry) && ReferenceEquals(oldIssues, legacy.CoverageIssues)
            && oldQuiet && legacy.PrivateDiagnostics.Count == 0);
        var checkpoint = legacy with { PrivateDiagnostics = diagnostics.Snapshot() };
        const BindingFlags methods = BindingFlags.Static | BindingFlags.NonPublic;
        var write = typeof(PortabilizationService).GetMethod("WritePrivate", methods, null, new[] { typeof(string), typeof(object) }, null)!;
        var require = typeof(PortabilizationService).GetMethod("RequireCapture", methods, null, new[] { typeof(SandboxCaptureCheckpoint) }, null)!;
        var coverage = typeof(PortabilizationService).GetMethod("Coverage", methods, null, new[] { typeof(SandboxCaptureCheckpoint) }, null)!;
        var saved = Path.Combine(root, "installed.private.json"); write.Invoke(null, new object[] { saved, checkpoint });
        using (var document = JsonDocument.Parse(File.ReadAllBytes(saved)))
            check("existing private checkpoint serializer persists diagnostics before assurance without dropping files",
                document.RootElement.GetProperty("PrivateDiagnostics").GetArrayLength() == checkpoint.PrivateDiagnostics.Count
                && document.RootElement.GetProperty("Files").GetArrayLength() == 1 && File.Exists(file));
        bool incomplete = false;
        try { require.Invoke(null, new object[] { checkpoint }); }
        catch (TargetInvocationException error) when (error.InnerException?.GetType().Name == "IncompleteCapture") { incomplete = true; }
        check("private diagnostics never turn empty incomplete registry capture into success or delete captured files",
            incomplete && checkpoint.Registry.Count == 0 && checkpoint.Files.Count == 1 && File.ReadAllText(file) == "original file preserved");
        var mapped = ((IEnumerable<PortabilizationCoverage>)coverage.Invoke(null, new object[] { checkpoint })!).ToImmutableArray();
        var ordinary = JsonSerializer.Serialize(new PortabilizationResult(PortabilizationStage.Incomplete) { Coverage = mapped });
        check("ordinary result mapping excludes private diagnostics roots messages stack value names and Data",
            !ordinary.Contains(privateRoot, StringComparison.Ordinal) && !ordinary.Contains("PRIVATE", StringComparison.Ordinal)
            && !ordinary.Contains("PrivateDiagnostics", StringComparison.Ordinal) && mapped.Any(item => item.State == PortabilizationCoverageState.Incomplete));
    }
}
