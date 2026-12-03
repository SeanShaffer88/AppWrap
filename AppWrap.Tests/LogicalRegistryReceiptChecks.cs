using System.Collections.Immutable;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;

/// <summary>Original inert owned-file and private-proof boundary fixtures. No native qualification.</summary>
internal static class LogicalRegistryReceiptChecks
{
    internal static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "logical-receipt-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var box = Path.Combine(root, "box"); Directory.CreateDirectory(box);
        var logical = Path.Combine(root, "not-on-host", "Data", "receipt.reg");
        var physical = Path.Combine(box, "receipt.reg");
        const string branch = @"HKCU\Software\OriginalReceiptFixture";
        var canonical = LogicalRegistryExport.Branch(branch);
        const string sentinelName = "SyntheticSentinel", sentinel = "Original-é-Ж-界-🙂";
        var content = new byte[] { 255, 254 }.Concat(Encoding.Unicode.GetBytes("Windows Registry Editor Version 5.00\r\n\r\n[" + canonical + "]\r\n\"" + sentinelName + "\"=\"" + sentinel + "\"\r\n")).ToArray();
        await File.WriteAllBytesAsync(physical, content);
        var hash = Convert.ToHexString(SHA256.HashData(content));
        var lease = new SandboxCaptureLease(Guid.NewGuid(), "AW_" + Guid.NewGuid().ToString("N")[..29], new(box, @"\Registry\OwnedFixture", @"\Sandbox\OwnedFixture"));
        var file = new SandboxCapturedFile(physical, "receipt.reg", logical, hash, content.Length);
        var now = DateTimeOffset.UtcNow;
        SandboxCaptureCheckpoint Snapshot(IReadOnlyList<SandboxCapturedFile> files) => new(lease.LeaseId, lease.BoxName, lease.Roots,
            PortabilizationStage.Validating, now, files, [], [], true);
        var checkpoint = Snapshot([file]);
        byte[] Export(SandboxCaptureCheckpoint snapshot, string label, CancellationToken token = default) =>
            PortabilizationService.ExportLogicalRegistryReceipt(lease, snapshot, logical, Path.Combine(root, label), new PortabilizationLimits(), token);
        bool Refuses(SandboxCaptureCheckpoint snapshot, string label, CancellationToken token = default)
        {
            try { Export(snapshot, label, token); return false; }
            catch (Exception error) when (error is IOException or OperationCanceledException or AppWrap.Core.UserInputException) { return true; }
        }
        var exported = Export(checkpoint, "valid-export");
        check("an exact positively owned receipt is copied and hash-verified without a host logical-path fallback",
            exported.SequenceEqual(content) && File.ReadAllBytes(Path.Combine(root, "valid-export", "receipt.reg")).SequenceEqual(content)
            && !File.Exists(logical));
        Directory.CreateDirectory(Path.GetDirectoryName(logical)!); await File.WriteAllBytesAsync(logical, content);
        check("an unboxed same-name decoy cannot replace an absent checkpoint receipt", Refuses(Snapshot([]), "reject-host-decoy"));
        var invalid = new (string Name, SandboxCaptureCheckpoint Snapshot)[]
        {
            ("missing", Snapshot([])), ("duplicate", Snapshot([file, file])),
            ("deleted", Snapshot([file with { DeletionState = "DeletedNativeMarker" }])),
            ("wrong-lease", checkpoint with { LeaseId = Guid.NewGuid() }), ("wrong-box", checkpoint with { BoxName = "AW_" + new string('a',29) }),
            ("wrong-roots", checkpoint with { Roots = lease.Roots with { KeyRoot = @"\Registry\Other" } }),
            ("not-quiescent", checkpoint with { Quiescent = false }),
            ("bad-hash", Snapshot([file with { Sha256 = new string('0',64) }])),
            ("wrong-bytes", Snapshot([file with { Bytes = content.Length + 1 }])),
            ("too-small", Snapshot([file with { Bytes = 1 }])),
            ("too-large", Snapshot([file with { Bytes = LogicalRegistryExport.MaximumBytes + 1 }]))
        };
        foreach (var item in invalid) check("owned receipt export refuses " + item.Name, Refuses(item.Snapshot, "reject-" + item.Name));
        var outside = Path.Combine(root, "outside-box.reg"); await File.WriteAllBytesAsync(outside, content);
        check("an identical file outside the positively owned physical root is refused", Refuses(Snapshot([file with { PhysicalPath = outside }]), "reject-outside"));
        using var cancelled = new CancellationTokenSource(); cancelled.Cancel();
        check("private receipt copying preserves caller cancellation", Refuses(checkpoint, "reject-cancelled", cancelled.Token));

        // These private objects are constructed solely to exercise the canonical verifier. They
        // cannot enter a public service route or qualify an OS tool or vendor operation.
        var service = typeof(PortabilizationService);
        const BindingFlags members = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance;
        var requirementType = service.GetNestedType("RegistryBranchRequirement", BindingFlags.NonPublic)!;
        var receiptType = service.GetNestedType("RegistryReceipt", BindingFlags.NonPublic)!;
        var contextType = service.GetNestedType("RegistryReceiptContext", BindingFlags.NonPublic)!;
        static object Construct(Type type, params object?[] arguments) => Activator.CreateInstance(type,
            BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance, null, arguments, null)!;
        static object TypedArray(Type element, params object[] items)
        {
            var array = Array.CreateInstance(element, items.Length); for (int i = 0; i < items.Length; i++) array.SetValue(items[i], i);
            var create = typeof(ImmutableArray).GetMethods(BindingFlags.Public | BindingFlags.Static).Single(method => method.Name == "Create"
                && method.IsGenericMethodDefinition && method.GetParameters().Length == 1 && method.GetParameters()[0].ParameterType.IsArray);
            return create.MakeGenericMethod(element).Invoke(null, [array])!;
        }
        var requirement = Construct(requirementType, canonical, ImmutableArray.Create(sentinelName));
        var tools = ImmutableArray.Create(new QualifiedRegistryExportTool("Registry32", Path.Combine(root, "inert32.exe"), new string('3',64), 512),
            new QualifiedRegistryExportTool("Registry64", Path.Combine(root, "inert64.exe"), new string('6',64), 512));
        var context = Construct(contextType, lease, root, "original-inert-operation", TypedArray(requirementType, requirement), tools, new PortabilizationLimits(), CancellationToken.None);
        var row = new SandboxCapturedRegistryValue(branch, "PhysicalOverlayResidue", "DWord", 1u, "Shared");
        var before = Snapshot([]) with { CapturedAt = now.AddSeconds(-3) };
        var after = Snapshot([]) with { CapturedAt = now.AddSeconds(-1), Registry = [row] };
        var state = LogicalRegistryExport.Decode(content, branch);
        object Receipt(string view, DateTimeOffset at, LogicalRegistryExport.Snapshot? value = null, string? pin = null) =>
            Construct(receiptType, canonical, view, pin ?? (view == "Registry32" ? new string('3',64) : new string('6',64)), hash, at, value ?? state);
        var old32 = Receipt("Registry32", now.AddSeconds(-2)); var old64 = Receipt("Registry64", now.AddSeconds(-2));
        var new32 = Receipt("Registry32", now); var new64 = Receipt("Registry64", now);
        var baseline = TypedArray(receiptType, old32, old64); var current = TypedArray(receiptType, new32, new64);
        var verify = contextType.GetMethod("Verify", members)!;
        object Verify(SandboxCaptureCheckpoint first, SandboxCaptureCheckpoint last, object oldReceipts, object newReceipts) =>
            verify.Invoke(context, [first, last, oldReceipts, newReceipts, sentinel])!;
        bool ProofRefused(SandboxCaptureCheckpoint first, SandboxCaptureCheckpoint last, object oldReceipts, object newReceipts)
        {
            try { Verify(first, last, oldReceipts, newReceipts); return false; }
            catch (TargetInvocationException error) when (error.InnerException?.GetType().Name == "IncompleteCapture") { return true; }
        }
        var proof = Verify(before, after, baseline, current);
        const string otherBranch = @"HKCU\Software\DifferentReceiptFixture";
        var otherState = LogicalRegistryExport.Decode(new byte[] { 255,254 }.Concat(Encoding.Unicode.GetBytes(
            "Windows Registry Editor Version 5.00\r\n[" + otherBranch + "]\r\n\"" + sentinelName + "\"=\"" + sentinel + "\"\r\n")).ToArray(), otherBranch);
        check("issued-A receipt metadata cannot mint proof from equal complete decoded-B states with a matching sentinel",
            LogicalRegistryExport.Restored(otherState, otherState, sentinelName, sentinel)
            && otherState.AuthorizedBranch != canonical
            && ProofRefused(before, after,
                TypedArray(receiptType, Receipt("Registry32", now.AddSeconds(-2), otherState), Receipt("Registry64", now.AddSeconds(-2), otherState)),
                TypedArray(receiptType, Receipt("Registry32", now, otherState), Receipt("Registry64", now, otherState))));
        var covers = proof.GetType().GetMethod("Covers", members)!;
        bool Covers(SandboxCaptureCheckpoint first, SandboxCaptureCheckpoint last, SandboxCapturedRegistryValue value) =>
            (bool)covers.Invoke(proof, [first, last, value])!;
        check("only canonical Verify can mint a pair-bound proof for the complete exact both-view logical branch",
            Covers(before, after, row) && Covers(before, after, row with { View = "Registry32" }) && Covers(before, after, row with { View = "Registry64" }));
        foreach (var unknown in new[] { row with { View = "Unknown" }, row with { LogicalKeyPath = @"HKCU\Software" },
            row with { LogicalKeyPath = branch + "Other" }, row with { LogicalKeyPath = @"HKCU\Software\PortableApps.com" } })
            check("logical receipt proof does not cover unknown views, ancestors, outside or backup branches", !Covers(before, after, unknown));
        check("logical proof cannot be reused for cloned checkpoint objects or a foreign lease",
            !Covers(before with { }, after, row) && !Covers(before, after with { }, row)
            && ProofRefused(before, after with { LeaseId = Guid.NewGuid() }, baseline, current));
        check("missing view, old post receipt, altered tool identity and changed typed state cannot mint proof",
            ProofRefused(before, after, baseline, TypedArray(receiptType, new32))
            && ProofRefused(before, after, TypedArray(receiptType, Receipt("Registry32", now.AddSeconds(-4)), old64), current)
            && ProofRefused(before, after, baseline, TypedArray(receiptType, new32, Receipt("Registry64", now.AddSeconds(-2))))
            && ProofRefused(before, after, baseline, TypedArray(receiptType, new32, Receipt("Registry64", now, pin: new string('9',64))))
            && ProofRefused(before, after, TypedArray(receiptType, old32, Receipt("Registry64", now.AddSeconds(-2), pin: new string('9',64))),
                TypedArray(receiptType, new32, Receipt("Registry64", now, pin: new string('9',64))))
            && ProofRefused(before, after, baseline, TypedArray(receiptType, new32, Receipt("Registry64", now,
                LogicalRegistryExport.Decode(new byte[] { 255,254 }.Concat(Encoding.Unicode.GetBytes("Windows Registry Editor Version 5.00\r\n[" + canonical + "]\r\n\"" + sentinelName + "\"=\"changed\"\r\n")).ToArray(), branch)))));
        var unmapped = service.GetMethod("HasUnmappedValidationChangesWithProof", BindingFlags.Static | BindingFlags.NonPublic)!;
        bool Unmapped(SandboxCaptureCheckpoint first, SandboxCaptureCheckpoint last, object? boundProof) =>
            (bool)unmapped.Invoke(null, [first, last, root, boundProof])!;
        check("verified logical proof narrows only its issued registry overlay delta", !Unmapped(before, after, proof) && Unmapped(before, after, null));
        var unrelated = after with { Registry = [row, row with { LogicalKeyPath = @"HKCU\Software\Unrelated" }] };
        check("unrelated registry changes and a proof from another checkpoint pair remain unmapped", Unmapped(before, unrelated, proof));
        var changedFile = new SandboxCapturedFile(physical, "profile/settings.ini", Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "OriginalFixture", "settings.ini"), hash, content.Length);
        var afterWithFile = after with { Files = [changedFile] };
        var fileProof = Verify(before, afterWithFile, baseline, current);
        check("even a fresh logical registry proof never covers a persistent file change", Unmapped(before, afterWithFile, fileProof));
    }
}
