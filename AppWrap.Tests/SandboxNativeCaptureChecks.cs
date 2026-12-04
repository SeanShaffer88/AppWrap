using System.Reflection;
using System.Runtime.InteropServices;
using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;
using System.ComponentModel;
using Microsoft.Win32.SafeHandles;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;

/// <summary>Deferred source/contract regression cases. No vendor DLL is loaded by these cases.</summary>
internal static class SandboxNativeCaptureChecks
{
    private delegate int EnumFixture(uint[] pids, ref uint count);
    public static void PublisherIdentityCases(Action<string, bool> check)
    {
        var native = typeof(SandboxieProvider).Assembly.GetType("AppWrap.Build.Pipeline.PortabilizationSandboxNative", true)!;
        var predicate = native.GetMethod("IsExpectedPublisher", BindingFlags.Static | BindingFlags.NonPublic)!;
        bool Accept(string role, string subject, string issuer, string certificate) =>
            (bool)predicate.Invoke(null, [role, subject, issuer, certificate])!;
        const string userSubject = @"CN=NOVASYNC LABS PTE. LTD., O=NOVASYNC LABS PTE. LTD., STREET=""10 Selegie Road, #01-45, Selegie House"", L=SINGAPORE, S=SINGAPORE, C=SG, OID.1.3.6.1.4.1.311.60.2.1.3=SG, SERIALNUMBER=202406244E, OID.2.5.4.15=Private Organization";
        const string userIssuer = @"CN=GlobalSign GCC R45 EV CodeSigning CA 2020, O=GlobalSign nv-sa, C=BE";
        const string userCertificate = "03AF7D9987F6737C9FF309A69BF2B3B1BB55B7752322A23546CA49F55D7DE78A";
        const string driverSubject = @"CN=Microsoft Windows Hardware Compatibility Publisher, O=Microsoft Corporation, L=Redmond, S=Washington, C=US";
        const string driverIssuer = @"CN=Microsoft Windows Third Party Component CA 2014, O=Microsoft Corporation, L=Redmond, S=Washington, C=US";
        const string driverCertificate = "735521239659D359CC4AAEF67A4432D36CA585B4DB26E93593905A77F5B3EFA4";
        check("official user-mode signer is accepted only for the four exact core roles",
            new[] { "Start.exe", "SbieIni.exe", "SbieDll.dll", "SbieSvc.exe" }.All(role => Accept(role, userSubject, userIssuer, userCertificate)));
        check("official hardware signer is accepted for the exact pinned driver role", Accept("SbieDrv.sys", driverSubject, driverIssuer, driverCertificate));
        check("hardware signing identity never authorizes user-mode tools",
            new[] { "Start.exe", "SbieIni.exe", "SbieDll.dll", "SbieSvc.exe" }.All(role => !Accept(role, driverSubject, driverIssuer, driverCertificate)));
        check("user-mode signer never authorizes a driver", !Accept("SbieDrv.sys", userSubject, userIssuer, userCertificate));
        check("unrecognized names and full paths cannot acquire a supported publisher role",
            !Accept("Other.exe", userSubject, userIssuer, userCertificate) && !Accept(@"C:\foreign\Start.exe", userSubject, userIssuer, userCertificate)
            && !Accept(@"32\SbieDll.dll", userSubject, userIssuer, userCertificate) && !Accept("32/SbieDll.dll", userSubject, userIssuer, userCertificate));
        check("correct publisher words do not bypass exact certificate, subject and issuer binding",
            !Accept("Start.exe", userSubject, userIssuer, new string('0', 64))
            && !Accept("Start.exe", userSubject + "Other", userIssuer, userCertificate)
            && !Accept("Start.exe", userSubject, userIssuer + "Other", userCertificate)
            && !Accept("Start.exe", "CN=Xanasoft David Xanatos", userIssuer, userCertificate));
        check("unrecognized hardware certificate cannot authorize the pinned driver role",
            !Accept("SbieDrv.sys", driverSubject, driverIssuer, new string('0', 64)));
        var pins = (IReadOnlyDictionary<string, string>)native.GetField("KnownHashes", BindingFlags.Static | BindingFlags.NonPublic)!.GetValue(null)!;
        var roles = (string[])native.GetProperty("ToolNames", BindingFlags.Static | BindingFlags.NonPublic)!.GetValue(null)!;
        check("every supported relative native dependency has a fixed official core cohort hash", pins.Count == 6 && roles.Length == 6
            && roles.Distinct(StringComparer.OrdinalIgnoreCase).Count() == 6
            && roles.All(role => pins.TryGetValue(role, out var hash) && hash.Length == 64 && hash.All(char.IsAsciiHexDigit)));
        check("the official package Win32 DLL pin remains distinct from the top-level x64 DLL identity",
            pins[@"32\SbieDll.dll"] == "A938B81BE83A13C4A239A19E5BAC2CB4137DAC3540BCB132920C5A045E631E9D"
            && !pins[@"32\SbieDll.dll"].Equals(pins["SbieDll.dll"], StringComparison.OrdinalIgnoreCase));
        QualificationInventoryCases(native, check);
    }
    private static void QualificationInventoryCases(Type native, Action<string, bool> check)
    {
        var machine = native.GetMethod("ValidateToolMachine", BindingFlags.Static | BindingFlags.NonPublic)!;
        bool AcceptMachine(string relativeName, ushort value)
        {
            try { machine.Invoke(null, [relativeName, value]); return true; }
            catch (TargetInvocationException error) when (error.InnerException is IOException) { return false; }
        }
        check("only the exact relative Win32 dependency accepts x86 while every existing role remains x64",
            AcceptMachine(@"32\SbieDll.dll", 0x014c) && !AcceptMachine(@"32\SbieDll.dll", 0x8664)
            && new[] { "Start.exe", "SbieIni.exe", "SbieDll.dll", "SbieDrv.sys", "SbieSvc.exe" }
                .All(role => AcceptMachine(role, 0x8664) && !AcceptMachine(role, 0x014c))
            && !AcceptMachine("Other.dll", 0x014c) && !AcceptMachine(@"32\SbieDll.dll", 0xaa64));
        var resolve = native.GetMethod("ResolveToolPaths", BindingFlags.Static | BindingFlags.NonPublic)!;
        var root = Path.Combine(Path.GetTempPath(), "AppWrap.NativePinFixture." + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        string[] files = ["Start.exe", "SbieIni.exe", "SbieDll.dll", "SbieDrv.sys", "SbieSvc.exe"];
        try
        {
            // Inert zero-byte files test the real presence preflight, not PE/signature trust.
            foreach (var file in files) File.WriteAllBytes(Path.Combine(root, file), []);
            bool missing = false;
            try { resolve.Invoke(null, [root]); }
            catch (TargetInvocationException error) when (error.InnerException is IOException) { missing = true; }
            check("an otherwise present top-level cohort cannot hide the missing Win32 injected dependency", missing);
            Directory.CreateDirectory(Path.Combine(root, "32"));
            File.WriteAllBytes(Path.Combine(root, @"32\SbieDll.dll"), []);
            var paths = (IReadOnlyDictionary<string, string>)resolve.Invoke(null, [root])!;
            check("presence preflight preserves unique relative identities without flattening equal DLL basenames",
                paths.Count == 6 && paths["SbieDll.dll"] == Path.Combine(root, "SbieDll.dll")
                && paths[@"32\SbieDll.dll"] == Path.Combine(root, @"32\SbieDll.dll")
                && !paths["SbieDll.dll"].Equals(paths[@"32\SbieDll.dll"], StringComparison.OrdinalIgnoreCase));
        }
        finally
        {
            var leaf = Path.Combine(root, @"32\SbieDll.dll"); if (File.Exists(leaf)) File.Delete(leaf);
            var child = Path.Combine(root, "32"); if (Directory.Exists(child)) Directory.Delete(child);
            foreach (var file in files) File.Delete(Path.Combine(root, file));
            Directory.Delete(root);
        }
    }
    public static async Task RunAsync(Action<string, bool> check)
    {
        ActiveInventoryChecks.Run(check);
        ActiveInventoryHandleChecks.Run(check);
        LongDirectoryPinCases(check);
        MsiSerializationChecks.Run(check);
        MsiPayloadExtractionChecks.Run(check);
        PublisherIdentityCases(check);
        var assembly = typeof(SandboxieProvider).Assembly;
        var native = assembly.GetType("AppWrap.Build.Pipeline.PortabilizationSandboxNative", throwOnError: true)!;
        var length = native.GetMethod("ValidateLength", BindingFlags.NonPublic | BindingFlags.Static)!;
        bool Rejected(uint bytes)
        {
            try { length.Invoke(null, [bytes]); return false; }
            catch (TargetInvocationException error) when (error.InnerException is IOException) { return true; }
        }
        check("native root lengths reject zero, odd, oversized and integer-overflow values",
            new uint[] { 0, 1, 3, 65531, uint.MaxValue }.All(Rejected));
        length.Invoke(null, [2u]); length.Invoke(null, [65530u]);
        check("native root lengths accept only bounded even byte capacities", true);
        var readPath = native.GetMethod("ReadPath", BindingFlags.NonPublic | BindingFlags.Static)!;
        var unterminated = Marshal.AllocHGlobal(8);
        try
        {
            Marshal.Copy(new byte[] { 65, 0, 66, 0, 67, 0, 68, 0 }, 0, unterminated, 8);
            bool refused = false;
            try { readPath.Invoke(null, [unterminated, 8u]); }
            catch (TargetInvocationException error) when (error.InnerException is IOException) { refused = true; }
            check("native returned root requires an in-buffer UTF-16 terminator", refused);
        }
        finally { Marshal.FreeHGlobal(unterminated); }
        var rootsCall = native.GetNestedType("QueryBoxPath", BindingFlags.NonPublic)!.GetMethod("Invoke")!;
        check("native queried-root ABI uses three by-reference 32-bit BYTE lengths",
            rootsCall.GetParameters().Skip(4).All(parameter => parameter.ParameterType == typeof(uint).MakeByRefType()));
        var enumCall = native.GetNestedType("EnumProcess", BindingFlags.NonPublic)!.GetMethod("Invoke")!;
        check("native membership ABI marshals ULONG arrays rather than pointer-sized PID arrays",
            enumCall.GetParameters()[3].ParameterType == typeof(uint[]) && enumCall.GetParameters()[4].ParameterType == typeof(uint).MakeByRefType());
        check("native explicit-count enumeration declares capacity INOUT rather than output-only", !enumCall.GetParameters()[4].IsOut);
        MembershipProtocolCases(native, check);
        var oldRunner = typeof(ProcessRunner).GetMethod("RunAsync", BindingFlags.Static | BindingFlags.Public);
        check("process runner preserves original six-parameter public CLR contract",
            oldRunner?.GetParameters().Length == 6 && oldRunner.ReturnType == typeof(Task<ProcessResult>));
        var box = SandboxieBoxSpec.Profiling(@"C:\AppWrapCaptureRegression\newbox");
        check("generated native box names fit both documented and actual output buffers",
            box.BoxName.Length == 32 && box.BoxName.StartsWith("AW_", StringComparison.Ordinal) && box.BoxName[3..].All(char.IsAsciiHexDigit));
        PolicyCases(box, check);
        PolicyFilePathCases(check);
        PolicyRefusalCases(box, check);
        LifecycleCases(box, check);
        EnvironmentCases(check);
        RegistryViewCases(check);
        RegistryMappingCases(check);
        RegistryValueMarkerCases(check);
        RegistryExportArchitectureCases(check);
        RegistryDirectoryCases(check);
        ApplicationLaunchCases(box, check);
        StartReconstructionCases(box, check);
        await EnvironmentLaunchCases(check);
        var provider = new SandboxieProvider();
        var fake = new SandboxCaptureLease(Guid.NewGuid(), box.BoxName, new(@"\Device\Unowned", @"\Registry\User\Unowned", @"\Sandbox\Unowned"));
        async Task<bool> Refuses(Func<Task> action)
        {
            try { await action().WaitAsync(TimeSpan.FromSeconds(2)); return false; }
            catch (UserInputException) { return true; }
        }
        check("fabricated checkpoint lease grants no native access", await Refuses(() => provider.CaptureAsync(fake, PortabilizationStage.CapturingRuntime, default)));
        check("fabricated close lease grants no configuration/termination action", await Refuses(() => provider.CloseCaptureAsync(fake, default)));
        check("fabricated run lease is rejected and releases operation semaphore", await Refuses(() => provider.RunCapturedAsync(fake, @"C:\Unowned\app.exe", [], new Dictionary<string, string>(), TimeSpan.FromSeconds(1), default)));
        check("repeated fabricated run lease cannot deadlock provider", await Refuses(() => provider.RunCapturedAsync(fake with { }, @"C:\Unowned\app.exe", [], new Dictionary<string, string>(), TimeSpan.FromSeconds(1), default)));
        check("application-only environment route rejects fabricated leases before any launch", await Refuses(() => provider.RunApplicationWithEnvironmentAsync(fake,
            @"C:\Unowned\fixture.exe", [], new Dictionary<string, string> { ["APPWRAP_FIXTURE"] = "nonsecret" }, new Dictionary<string, string>(), TimeSpan.FromSeconds(1), default)));
    }

    private static void LongDirectoryPinCases(Action<string, bool> check)
    {
        static bool Refuses(Action action)
        {
            try { action(); return false; }
            catch (Exception error) when (error is IOException or Win32Exception or UnauthorizedAccessException) { return true; }
        }
        int invalidIndex = 0;
        foreach (string invalid in new[] { "relative", @"C:relative", @"\rooted", @"\\server\share\folder", @"\\?\C:\owned", @"\\.\C:\owned",
            @"C:\owned\..\other", @"C:\owned\.\other", @"C:\owned\\other", @"C:\owned\file:stream", @"C:\owned\wild*", @"C:\owned\question?",
            @"C:\owned\trailing.", @"C:\owned\trailing ", @"C:\owned\NUL", "C:\\owned\\bad\nname", "C:\\owned\\bad\ud800", "C:\\" + new string('x', 32760) })
            check("native directory prefix rejects unsupported spelling case " + invalidIndex++,
                Refuses(() => PortabilizationSandboxNative.InventoryKernelDirectoryPath(invalid)));
        const string normal = @"C:\owned\日本語-😀";
        check("kernel-only prefix retains exact canonical Unicode DOS identity",
            PortabilizationSandboxNative.InventoryKernelDirectoryPath(normal) == @"\\?\" + normal);
        if (!OperatingSystem.IsWindows()) throw new PlatformNotSupportedException("Original long directory pin fixtures require Windows.");
        string root = Directory.CreateTempSubdirectory("AppWrap.LongDirectoryPin.").FullName;
        string child = root;
        for (int index = 0; index < 5; index++) child = Path.Combine(child, "日本語-" + index + "-" + new string('x', 46));
        string leaf = Path.Combine(child, "évidence-😀.txt");
        string relative = Path.GetRelativePath(root, child);
        try
        {
            Directory.CreateDirectory(child); File.WriteAllText(leaf, "owned");
            check("long native fixture exceeds observed 269-character physical boundary", child.Length > 269);
            foreach (bool exclusive in new[] { false, true })
                using (var pin = PortabilizationSandboxNative.PinDirectory(child, exclusive, relative))
                {
                    var entries = PortabilizationSandboxNative.ReadDirectoryInventory(pin, child, root, default, () => { }).ToArray();
                    check("long quiescent directory keeps normal identity and exact Unicode entries; exclusive=" + exclusive,
                        entries.Any(entry => entry.Name == Path.GetFileName(leaf) && entry.Length == 5));
                }
            using (var pin = PortabilizationSandboxNative.PinActiveDirectory(child, root, relative))
                check("long active directory keeps normal identity and exact Unicode entries",
                    PortabilizationSandboxNative.ReadDirectoryInventory(pin, child, root, default, () => { }).Any(entry => entry.Name == Path.GetFileName(leaf)));
            using (var deleteAccess = OpenLongDirectory(PortabilizationSandboxNative.InventoryKernelDirectoryPath(child), 0x10080, 7, 0, 3, 0x02200000, 0))
            {
                if (deleteAccess.IsInvalid) throw new Win32Exception(Marshal.GetLastPInvokeError(), "Original long directory DELETE fixture failed.");
                check("long quiescent pin retains no-delete sharing", Refuses(() => { using var pin = PortabilizationSandboxNative.PinDirectory(child, true); }));
                using var active = PortabilizationSandboxNative.PinActiveDirectory(child, root, relative);
                check("long active pin retains delete-compatible sharing", !active.IsInvalid);
            }
            check("long regular file is refused by both directory pin routes",
                Refuses(() => { using var pin = PortabilizationSandboxNative.PinDirectory(leaf, false); })
                && Refuses(() => { using var pin = PortabilizationSandboxNative.PinActiveDirectory(leaf, root, Path.GetRelativePath(root, leaf)); }));
            string absent = Path.Combine(child, "absent", "child");
            foreach (bool active in new[] { false, true })
            {
                bool nativeMissing = false;
                try { using var pin = active ? PortabilizationSandboxNative.PinActiveDirectory(absent, root, Path.GetRelativePath(root, absent)) : PortabilizationSandboxNative.PinDirectory(absent, false); }
                catch (Win32Exception error) when (error.NativeErrorCode is 2 or 3) { nativeMissing = true; }
                check("long directory absence remains native failure; active=" + active, nativeMissing);
            }
            string link = Path.Combine(root, "link");
            if (CreateDirectorySymbolicLink(link, PortabilizationSandboxNative.InventoryKernelDirectoryPath(child), 3))
            {
                try
                {
                    check("reparse directory remains refused by both native pin routes",
                        Refuses(() => { using var pin = PortabilizationSandboxNative.PinDirectory(link, false); })
                        && Refuses(() => { using var pin = PortabilizationSandboxNative.PinActiveDirectory(link, root, "link"); }));
                }
                finally { Directory.Delete(link); }
            }
            else
            {
                int error = Marshal.GetLastPInvokeError();
                if (error != 1314) throw new Win32Exception(error, "Original directory symbolic-link fixture failed.");
                Console.WriteLine("UNSUPPORTED: long-directory reparse fixture requires symbolic-link privilege (1314).");
            }
            string renamed = child + "-released"; Directory.Move(child, renamed); Directory.Move(renamed, child);
            check("long directory success and failure release all no-delete pins", Directory.Exists(child));
        }
        finally
        {
            string full = Path.GetFullPath(root);
            if (!full.StartsWith(Path.GetFullPath(Path.GetTempPath()), StringComparison.OrdinalIgnoreCase)
                || !Path.GetFileName(full).StartsWith("AppWrap.LongDirectoryPin.", StringComparison.Ordinal))
                throw new IOException("Original long directory fixture cleanup boundary changed.");
            Directory.Delete(full, true);
        }
    }
    [DllImport("kernel32.dll", EntryPoint = "CreateFileW", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle OpenLongDirectory(string path, uint access, uint share, nint security, uint disposition, uint flags, nint template);
    [DllImport("kernel32.dll", EntryPoint = "CreateSymbolicLinkW", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.U1)] private static extern bool CreateDirectorySymbolicLink(string link, string target, uint flags);

    private static void MembershipProtocolCases(Type native, Action<string, bool> check)
    {
        var method = native.GetMethod("QueryMemberIds", BindingFlags.NonPublic | BindingFlags.Static)!;
        var type = native.GetNestedType("EnumerateOwnedPids", BindingFlags.NonPublic)!;
        uint[] Query(EnumFixture fixture) => (uint[])method.Invoke(null, [Delegate.CreateDelegate(type, fixture.Target, fixture.Method)])!;
        bool Refuses(EnumFixture fixture)
        {
            try { Query(fixture); return false; }
            catch (TargetInvocationException error) when (error.InnerException is IOException) { return true; }
        }
        uint requested = 0; int bufferLength = 0;
        var none = Query((uint[] pids, ref uint count) => { requested = count; bufferLength = pids.Length; pids[0] = 99999; count = 0; return 0; });
        check("native enumeration supplies512 input capacity and uses returned zero count instead of a PID header",
            requested == 512 && bufferLength == 512 && none.Length == 0);
        var actual = Query((uint[] pids, ref uint count) => { pids[0] = 4004; pids[1] = 5005; count = 2; return 0; });
        check("explicit-count membership decodes the first PID at index zero without a legacy header", actual.SequenceEqual(new uint[] { 4004, 5005 }));
        var capacities = new List<uint>();
        EnumFixture repeated = (uint[] pids, ref uint count) => { capacities.Add(count); pids[0] = 73; count = 1; return 0; };
        var first = Query(repeated); var second = Query(repeated);
        check("every enumeration resets input capacity rather than reusing a prior returned count", capacities.SequenceEqual(new uint[] { 512, 512 })
            && first.SequenceEqual(new uint[] { 73 }) && second.SequenceEqual(first));
        var below = Query((uint[] pids, ref uint count) => { for (uint index = 0; index < 511; index++) pids[index] = index + 1; count = 511; return 0; });
        check("membership accepts a complete positive result strictly below finite capacity", below.Length == 511 && below[0] == 1 && below[^1] == 511);
        foreach (var returned in new uint[] { 512, 513, uint.MaxValue })
            check("membership refuses saturation or impossible returned counts before indexing: " + returned,
                Refuses((uint[] pids, ref uint count) => { for (uint index = 0; index < pids.Length; index++) pids[index] = index + 1; count = returned; return 0; }));
        check("membership refuses zero PID entries within the returned count", Refuses((uint[] pids, ref uint count) => { pids[0] = 0; pids[1] = 42; count = 2; return 0; }));
        check("membership refuses duplicate PID entries within the returned count", Refuses((uint[] pids, ref uint count) => { pids[0] = 42; pids[1] = 42; count = 2; return 0; }));
        check("native enumeration failure never turns into a successful empty membership", Refuses((uint[] pids, ref uint count) => { count = 0; return unchecked((int)0xC0000001); }));
    }

    private static void PolicyRefusalCases(SandboxieBoxSpec box, Action<string, bool> check)
    {
        var validate = typeof(SandboxieProvider).GetMethod("ValidateEffectivePolicy", BindingFlags.NonPublic | BindingFlags.Static)!;
        const string privateValue = @"C:\PRIVATE-POLICY-FIXTURE\Desktop";
        var actual = new List<string> { privateValue, @"C:\PRIVATE-POLICY-FIXTURE\Downloads" };
        int failedReads = 0, levelReads = 0;
        Func<string, string, IReadOnlyList<string>> reader = (section, key) =>
        {
            if (section != box.BoxName) throw new InvalidDataException("Fixture expected the issued box only.");
            if (key == "ConfigLevel") { levelReads++; return new[] { "0" }; }
            if (key == "RecoverFolder") { failedReads++; return actual; }
            return Array.Empty<string>();
        };
        PolicyRefusalException? refusal = null;
        try { validate.Invoke(null, [reader, box]); }
        catch (TargetInvocationException error) when (error.InnerException is PolicyRefusalException captured) { refusal = captured; }
        check("policy refusal retains the exact guard read with no replacement query", refusal != null && failedReads == 1 && levelReads == 1
            && refusal.Snapshot.Key == "RecoverFolder" && refusal.Snapshot.ExpectedEmpty && refusal.Snapshot.Actual.OriginalCount == 2
            && refusal.Snapshot.Actual.Values[0].Text == privateValue && refusal.Snapshot.Expected.OriginalCount == 0
            && refusal.Snapshot.ObservedConfigLevel?.Values[0].Text == "0"
            && refusal.Snapshot.ConfigLevelSamplingPoint == "BeforeFirstGuardSeparateSample" && refusal.Snapshot.ConfigLevelSampleStatus == "Observed");
        actual[0] = "mutated after refusal";
        check("private policy snapshot is immutable and raw values never enter ordinary failure text", refusal != null
            && refusal.Snapshot.Actual.Values[0].Text == privateValue && !refusal.Message.Contains(privateValue, StringComparison.Ordinal)
            && !refusal.ToString().Contains(privateValue, StringComparison.Ordinal));
        reader = (_, key) => key == "ConfigLevel" ? throw new IOException("Unobservable fixture context")
            : key == "RecoverFolder" ? new[] { privateValue } : Array.Empty<string>();
        PolicyRefusalException? unknown = null;
        try { validate.Invoke(null, [reader, box]); }
        catch (TargetInvocationException error) when (error.InnerException is PolicyRefusalException captured) { unknown = captured; }
        check("failed diagnostic context remains Unknown without replacing the actual policy refusal", unknown != null
            && unknown.Snapshot.Key == "RecoverFolder" && unknown.Snapshot.ObservedConfigLevel == null
            && unknown.Snapshot.ConfigLevelSampleStatus == "Unknown" && unknown.Snapshot.Actual.Values[0].Text == privateValue);
        var boundary = PolicyRefusalSnapshot.Capture(Guid.NewGuid(), "RecoverFolder", "Fixture", new[] { new string('x', 1023) + char.ConvertFromUtf32(0x1F642) }, [], true, null);
        check("private policy truncation never splits a UTF16 surrogate pair", boundary.Actual.Values[0].Text.Length == 1023
            && boundary.Actual.Values[0].OriginalUnits == 1025 && boundary.Actual.Values[0].Truncated && boundary.Truncated);
        var many = Enumerable.Repeat(new string('\u0001', 2200), 140).ToArray();
        var bounded = PolicyRefusalSnapshot.Capture(Guid.NewGuid(), "RecoverFolder", "Fixture", many,
            Enumerable.Repeat(new string('e', 1500), 10).ToArray(), true, Enumerable.Repeat(new string('c', 300), 10).ToArray(), "BeforeFirstGuardSeparateSample");
        var allText = bounded.Actual.Values.Concat(bounded.Expected.Values).Concat(bounded.ObservedConfigLevel!.Values);
        check("private policy evidence reports count and text truncation within aggregate escaped-byte bounds",
            bounded.Actual.Values.Length == 64 && bounded.Actual.OriginalCount == 140 && bounded.Actual.EntriesTruncated
            && bounded.Actual.Values.All(value => value.Text.Length <= 1024 && value.OriginalUnits == 2200 && value.Truncated)
            && bounded.Expected.Values.Length <= 8 && bounded.ObservedConfigLevel.Values.Length <= 8
            && bounded.ObservedConfigLevel.Values.All(value => value.Text.Length <= 256 && value.OriginalUnits == 300)
            && allText.Sum(value => value.Text.Length) <= 60000 && bounded.Truncated
            && System.Text.Json.JsonSerializer.SerializeToUtf8Bytes(bounded).Length <= 512 * 1024);
        if (refusal == null) return;
        var cleanup = new AppWrap.Core.TestHarness.CleanupOutcome("Retained", new[] { "owned fixture scratch" }, new[] { "fixture cleanup uncertainty" });
        OperationCleanup.Attach(refusal, cleanup);
        var directory = Directory.CreateTempSubdirectory("aw-policy-refusal-").FullName;
        var path = Path.Combine(directory, "policy-refusal-" + refusal.Snapshot.VerificationId.ToString("N") + ".private.json");
        try
        {
            PortabilizationService.PersistPolicyRefusal(directory, refusal);
            var originalBytes = File.ReadAllBytes(path);
            using var json = System.Text.Json.JsonDocument.Parse(originalBytes);
            check("canonical private refusal writer preserves actual values and original cleanup before result construction",
                json.RootElement.GetProperty("Actual").GetProperty("Values")[0].GetProperty("Text").GetString() == privateValue
                && json.RootElement.GetProperty("Key").GetString() == "RecoverFolder" && ReferenceEquals(OperationCleanup.GetOutcome(refusal), cleanup));
            PortabilizationService.PersistPolicyRefusal(directory, refusal);
            check("private refusal evidence collision preserves original bytes and primary exception cleanup",
                File.ReadAllBytes(path).SequenceEqual(originalBytes) && ReferenceEquals(OperationCleanup.GetOutcome(refusal), cleanup)
                && Equals(refusal.Data["AppWrap.PolicyRefusalReceiptWriteFailure"], refusal.Snapshot.VerificationId.ToString("N")));
        }
        finally { if (File.Exists(path)) File.Delete(path); Directory.Delete(directory); }
    }

    private static void PolicyFilePathCases(Action<string, bool> check)
    {
        var method = typeof(SandboxieProvider).GetMethod("ExactPolicyFilePath", BindingFlags.NonPublic | BindingFlags.Static)!;
        const string expected = @"C:\Owned\Data\settings.ini", device = @"\Device\HarddiskVolume3";
        var drives = new List<string>();
        string? Resolve(string drive) { drives.Add(drive); return drive == "C:" ? device : null; }
        bool Match(string actual, string authorized = expected, Func<string, string?>? resolver = null) =>
            (bool)method.Invoke(null, [actual, authorized, resolver ?? Resolve])!;
        check("exact DOS policy spelling requires no native path lookup", Match(expected) && drives.Count == 0);
        check("policy path accepts only the expected drive current NT device plus unchanged full suffix",
            Match(device + expected[2..]) && drives.SequenceEqual(new[] { "C:" }));
        check("policy path comparison preserves Windows case semantics without rewriting components",
            Match(@"\device\harddiskvolume3\owned\data\SETTINGS.ini"));
        foreach (var actual in new[] { @"\Device\HarddiskVolume4\Owned\Data\settings.ini", @"\Device\HarddiskVolume30\Owned\Data\settings.ini",
            @"\Device\HarddiskVolume3\Other\Data\settings.ini", @"\Device\HarddiskVolume3\Owned\Other\settings.ini",
            @"\Device\HarddiskVolume3\Owned\Data\other.ini", @"D:\Owned\Data\settings.ini" })
            check("policy path refuses wrong device, DOS alias or complete suffix: " + actual, !Match(actual));
        foreach (var actual in new[] { @"\??\C:\Owned\Data\settings.ini", @"\\?\C:\Owned\Data\settings.ini", @"\\server\Owned\Data\settings.ini",
            @"\DeviceX\HarddiskVolume3\Owned\Data\settings.ini", @"\Device\HarddiskVolume3\Owned\..\Owned\Data\settings.ini",
            @"\Device\HarddiskVolume3\Owned\.\Data\settings.ini", @"\Device\HarddiskVolume3\Owned\\Data\settings.ini",
            @"\Device\HarddiskVolume3\Owned\Data\settings.ini ", @"\Device\HarddiskVolume3\Owned\Data\settings.ini.",
            @"\Device\HarddiskVolume3\Owned\Data\settings.ini:stream", @"\Device\HarddiskVolume3\Owned\Data\settings.ini*",
            @"\Device\HarddiskVolume3\Owned\%Data%\settings.ini", @"\Device\HarddiskVolume3\Owned\$Data\settings.ini",
            @"\Device\HarddiskVolume3\Owned\DATA~1\settings.ini", "app.exe," + device + expected[2..], device + expected[2..] + "\n" })
        {
            int before = drives.Count;
            check("malformed policy readback refuses before mapping: " + actual, !Match(actual) && drives.Count == before);
        }
        foreach (var invalid in new[] { @"C:\Owned\..\Owned\Data\settings.ini", @"C:\Owned\Data\settings.ini.", @"C:\Owned\Data\settings.ini ",
            @"C:\Owned\\Data\settings.ini", @"C:\Owned\Data\settings.ini:stream", @"C:\Owned\%Data%\settings.ini", @"C:\Owned\DATA~1\settings.ini" })
            check("matching malformed DOS literals never bypass validation: " + invalid, !Match(invalid, invalid));
        foreach (var unsupported in new string?[] { null, "", @"\??\D:\Alias", @"\Device\HarddiskVolume3\Alias", device + "\0" + @"\Device\Historical" })
            check("unknown, alias, multi-string or ambiguous resolver output refuses", !Match(device + expected[2..], resolver: _ => unsupported));
    }

    private static void PolicyCases(SandboxieBoxSpec box, Action<string, bool> check)
    {
        var flags = BindingFlags.Static | BindingFlags.NonPublic;
        var validate = typeof(SandboxieProvider).GetMethod("ValidateEffectivePolicy", flags)!;
        var validatePaths = typeof(SandboxieProvider).GetMethod("ValidateEffectivePolicyPaths", flags)!;
        var strict = (Dictionary<string, string>)typeof(SandboxieProvider).GetMethod("StrictSettings", flags)!.Invoke(null, [box])!;
        var commands = (string[][])typeof(SandboxieProvider).GetMethod("CaptureConfigurationCommands", flags)!.Invoke(null, [box])!;
        check("fresh capture initializes its owned section before Enabled or every other setting",
            commands[0].SequenceEqual(new[] { "set", box.BoxName, "ConfigLevel", "10" })
            && commands.Count(command => command[2] == "ConfigLevel") == 1
            && commands.Skip(1).All(command => command[0] == "set" && command[1] == box.BoxName && command[2] != "ConfigLevel")
            && commands.Length == strict.Count);
        const string ipc = @"\RPC Control\webcache_*", counter = @"*\BaseNamedObjects\windows_webcache_counters_*";
        const string clsid = "{0358B920-0AC7-461F-98F4-58E32CD89148}";
        const string uia = @"\Device\NamedPipe\UIA_PIPE_*", wb = @"\Device\NamedPipe\WBServer*";
        string[] requiredIpc = [ipc, counter, @"\RPC Control\OSPPCTransportEndpoint-*", @"\RPC Control\SPPCTransportEndpoint-*",
            @"*\BaseNamedObjects*\UIA_CONNECT_EVENT_*", @"*\BaseNamedObjects*\UIA_PIPEREADY_EVENT_*",
            @"*\BaseNamedObjects*\WB_WAIT", @"\RPC Control\LiveIdSvc"];
        var edgePath = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Microsoft", "Edge", "User Data", "Default", "Secure Preferences");
        Dictionary<string, IReadOnlyList<string>> Baseline()
        {
            var values = strict.ToDictionary(pair => pair.Key,
                pair => (IReadOnlyList<string>)(pair.Value.Length == 0 ? Array.Empty<string>() : new[] { pair.Value }), StringComparer.OrdinalIgnoreCase);
            values["ClosedIpcPath"] = requiredIpc;
            values["ClosedClsid"] = new[] { clsid, "{0F87369F-A4E5-4CFC-BD3E-73E6154572DD}" };
            values["ClosedFilePath"] = new[] { "InternetAccessDevices", uia, wb, @"*\unrelated-denied.exe" };
            values["OpenFilePath"] = new[] { uia }; values["OpenPipePath"] = new[] { wb };
            values["OpenIpcPath"] = requiredIpc; values["OpenClsid"] = new[] { clsid };
            values["BreakoutDocumentProcess"] = new[] { "explorer.exe,y" };
            values["FakeAdminRights"] = new[] { "explorer.exe,n", "CredentialUIBroker.exe,n" };
            return values;
        }
        bool Accept(Dictionary<string, IReadOnlyList<string>> values, IReadOnlyList<string>? networkDevices = null)
        {
            Func<string, string, IReadOnlyList<string>> reader = (section, key) =>
                section == "TemplateNetworkPaths" && key == "ClosedFilePath"
                    ? networkDevices ?? new[] { @"\Device\afd*", @"\Device\ip", @"\Device\ip6", @"\Device\udp", @"\Device\udp6", @"\Device\tcp", @"\Device\tcp6", @"\Device\http\*", @"\Device\rawip", @"\Device\rawip6", @"\Device\nsi" }
                    : values.GetValueOrDefault(key, Array.Empty<string>());
            Func<string, string?> map = drive => drive.Equals(Path.GetPathRoot(box.FileRootPath)![..2], StringComparison.OrdinalIgnoreCase) ? @"\Device\RegressionVolume" : null;
            try { validatePaths.Invoke(null, [reader, box, map]); return true; }
            catch (TargetInvocationException error) when (error.InnerException is IOException) { return false; }
        }
        check("stock cache openings require exact paired denies while unrelated denies remain permitted", Accept(Baseline()));
        foreach (var levels in new[] { Array.Empty<string>(), new[] { "0" }, new[] { "9" }, new[] { "010" }, new[] { "10", "10" }, new[] { "10", "0" } })
        {
            var invalidLevel = Baseline(); invalidLevel["ConfigLevel"] = levels;
            check("effective owned ConfigLevel requires a single exact initialized value: " + string.Join("/", levels), !Accept(invalidLevel));
        }
        var ntRoot = @"\Device\RegressionVolume" + Path.GetFullPath(box.FileRootPath)[2..];
        var ntChanged = Baseline(); ntChanged["FileRootPath"] = new[] { ntRoot };
        check("effective singleton NT file root is equivalent only to the owned expected drive and complete suffix", Accept(ntChanged));
        foreach (var roots in new[] { Array.Empty<string>(), new[] { ntRoot, ntRoot }, new[] { ntRoot + "\\other" }, new[] { @"\Device\ForeignVolume" + Path.GetFullPath(box.FileRootPath)[2..] } })
        {
            ntChanged = Baseline(); ntChanged["FileRootPath"] = roots;
            check("effective file root refuses absence, duplicate, expanded suffix or foreign mapping", !Accept(ntChanged));
        }
        ntChanged = Baseline(); ntChanged["KeyRootPath"] = new[] { strict["KeyRootPath"], strict["KeyRootPath"] };
        check("file representation handling never relaxes registry-root cardinality", !Accept(ntChanged));
        ntChanged = Baseline(); ntChanged["NormalFilePath"] = new[] { "msedge.exe," + edgePath };
        ntChanged["ClosedFilePath"] = ntChanged["ClosedFilePath"].Concat(new[] { @"\Device\RegressionVolume" + edgePath[2..] }).ToArray();
        check("recognized Edge rule accepts the exact expected-drive NT denial representation", Accept(ntChanged));
        ntChanged["ClosedFilePath"] = Baseline()["ClosedFilePath"].Concat(new[] { "msedge.exe," + @"\Device\RegressionVolume" + edgePath[2..] }).ToArray();
        check("NT Edge denial with a process qualifier cannot satisfy the unqualified pair", !Accept(ntChanged));
        ntChanged["ClosedFilePath"] = Baseline()["ClosedFilePath"].Concat(new[] { @"\Device\ForeignVolume" + edgePath[2..] }).ToArray();
        check("NT Edge denial on another device cannot satisfy the known pair", !Accept(ntChanged));
        var changed = Baseline(); changed["UseRuleSpecificity"] = new[] { "y", "n" };
        check("rule specificity must have n as its actual first effective value", !Accept(changed));
        changed = Baseline(); changed["UseRuleSpecificity"] = new[] { "n", "y" };
        check("first effective specificity n governs inherited later boolean entries", Accept(changed));
        changed = Baseline(); changed["ClosedIpcPath"] = new[] { ipc };
        check("cache counter deny is mandatory even when other IPC deny is present", !Accept(changed));
        changed = Baseline(); changed["ClosedClsid"] = Array.Empty<string>();
        check("cache COM opening never survives a missing identical CLSID deny", !Accept(changed));
        changed = Baseline(); changed["OpenIpcPath"] = new[] { ipc, counter, @"\RPC Control\unapproved_*" };
        check("unknown inherited IPC openings refuse before execution", !Accept(changed));
        changed = Baseline(); changed["OpenIpcPath"] = new[] { "app.exe," + ipc };
        check("process selectors cannot broaden the sparse IPC exception", !Accept(changed));
        changed = Baseline(); changed["OpenIpcPath"] = new[] { ipc + " " };
        check("IPC exception comparison does not trim or normalize alternate patterns", !Accept(changed));
        changed = Baseline(); changed["OpenClsid"] = new[] { clsid, "{00000000-0000-0000-0000-000000000000}" };
        check("additional inherited COM openings remain refused", !Accept(changed));
        changed = Baseline(); changed["BreakoutDocument"] = new[] { @"C:\*.txt" };
        check("stock Explorer selector is refused if any breakout document path exists", !Accept(changed));
        changed = Baseline(); changed["BreakoutDocumentProcess"] = new[] { "other.exe,y" };
        check("only the exact inert Explorer selector is permitted", !Accept(changed));
        changed = Baseline(); changed["OpenCredentials"] = new[] { "y" };
        check("CredentialUIBroker fake-admin reduction is never an OpenCredentials exception", !Accept(changed));
        changed = Baseline(); changed["ClosedFilePath"] = new[] { @"*\unrelated-denied.exe" };
        check("cache neutralization never replaces the mandatory internet device block", !Accept(changed));
        check("known interop never substitutes for a complete actual network device denial", !Accept(Baseline(), new[] { @"\Device\afd*" }));
        changed = Baseline(); changed["OpenClsid"] = new[] { clsid, "{00000000-0000-0000-0000-000000000000}" };
        changed["ClosedClsid"] = changed["ClosedClsid"].Concat(new[] { "{00000000-0000-0000-0000-000000000000}" }).ToArray();
        check("an arbitrary matched deny cannot authorize an unknown COM opening", !Accept(changed));
        check("stronger inherited modes are never hidden by local false writes",
            new[] { "UseSecurityMode", "RestrictDevices", "UsePrivacyMode" }.All(key => !strict.ContainsKey(key)));
        foreach (var mode in new[] { "UseSecurityMode", "RestrictDevices", "UsePrivacyMode" })
        {
            changed = Baseline(); changed[mode] = new[] { "n", "y" };
            check(mode + " actual first n preserves classical matching", Accept(changed));
            foreach (var unsupported in new[] { "y", "y,n", "app.exe,n", "unknown", " n", "" })
            {
                changed = Baseline(); changed[mode] = new[] { unsupported };
                check(mode + " positive or unknown first input refuses despite UseRuleSpecificity n: " + unsupported, !Accept(changed));
            }
        }
        foreach (var missing in requiredIpc)
        {
            changed = Baseline(); changed["ClosedIpcPath"] = requiredIpc.Where(path => path != missing).ToArray();
            check("every known host IPC opening requires its exact own deny: " + missing, !Accept(changed));
        }
        foreach (var pair in new[] { (Key: "OpenFilePath", Path: uia), (Key: "OpenPipePath", Path: wb) })
        {
            changed = Baseline(); changed["ClosedFilePath"] = new[] { "InternetAccessDevices", pair.Path == uia ? wb : uia };
            changed["ClosedPipePath"] = new[] { pair.Path };
            check(pair.Key + " requires real ClosedFilePath, not guessed ClosedPipePath", !Accept(changed));
            foreach (var spoof in new[] { "app.exe," + pair.Path, "!app.exe," + pair.Path, pair.Path + " ", pair.Path + "*" })
            {
                changed = Baseline(); changed[pair.Key] = new[] { spoof };
                changed["ClosedFilePath"] = changed["ClosedFilePath"].Concat(new[] { spoof }).ToArray();
                check(pair.Key + " altered selector/wildcard/whitespace refuses even with arbitrary deny: " + spoof, !Accept(changed));
            }
        }
        changed = Baseline(); changed["NormalFilePath"] = new[] { "msedge.exe," + edgePath };
        check("known host Edge normal rule cannot appear later without its paired denial", !Accept(changed));
        changed["ClosedFilePath"] = changed["ClosedFilePath"].Concat(new[] { edgePath }).ToArray();
        check("only exact real KnownFolder Edge rule with unqualified paired close is accepted", Accept(changed));
        changed = Baseline(); changed["NormalFilePath"] = new[] { "msedge.exe," + edgePath };
        changed["ClosedFilePath"] = changed["ClosedFilePath"].Concat(new[] { "msedge.exe," + edgePath }).ToArray();
        check("Edge neutralization requires its unqualified close rather than only a process selector", !Accept(changed));
        int edgeSpoof = 0;
        foreach (var spoof in new[] { "other.exe," + edgePath, "!msedge.exe," + edgePath, "msedge.exe," + edgePath + "*", "msedge.exe," + edgePath + " ", "msedge.exe," + edgePath.Replace("Secure Preferences", "Other Preferences", StringComparison.Ordinal), "msedge.exe," + edgePath.Insert(3, @"OtherProfile\") })
        {
            changed = Baseline(); changed["NormalFilePath"] = new[] { spoof }; changed["ClosedFilePath"] = changed["ClosedFilePath"].Concat(new[] { edgePath, spoof }).ToArray();
            check("unknown Edge selector/suffix/other-profile path cannot acquire a Normal exception case " + ++edgeSpoof, !Accept(changed));
        }
        var literalPath = typeof(SandboxieProvider).GetMethod("EdgePreferencePath", flags)!;
        foreach (var unsafeRoot in new[] { "", @"relative\Local", @"\\server\profile\Local", @"\\?\C:\Users\Local", @"C:\Users\x,y\Local", @"C:\Users\%x%\Local", @"C:\Users\$x\Local", @"C:\Users\x*\Local", @"C:\Users\x?\Local", @"C:\Users\x\..\Local", @"C:\Users\x.\Local", @"C:\Users\x~1\Local", "C:\\Users\\x\n\\Local" })
        {
            bool refused = false; try { literalPath.Invoke(null, [unsafeRoot]); } catch (TargetInvocationException error) when (error.InnerException is IOException) { refused = true; }
            check("unsafe KnownFolder literal refuses without target read: " + unsafeRoot.Replace('\n', '_'), refused);
        }
        check("literal KnownFolder denial uses only the exact fixed Edge suffix", (string)literalPath.Invoke(null, [@"C:\Users\Fixture\AppData\Local"])!
            == @"C:\Users\Fixture\AppData\Local\Microsoft\Edge\User Data\Default\Secure Preferences");
        var nowChanged = Baseline(); bool changedMode = false;
        Func<string, string, IReadOnlyList<string>> movingPolicy = (section, key) => key == "UsePrivacyMode" && changedMode ? new[] { "y" }
            : section == "TemplateNetworkPaths" && key == "ClosedFilePath" ? new[] { @"\Device\afd*", @"\Device\ip", @"\Device\ip6", @"\Device\udp", @"\Device\udp6", @"\Device\tcp", @"\Device\tcp6", @"\Device\http\*", @"\Device\rawip", @"\Device\rawip6", @"\Device\nsi" }
            : nowChanged.GetValueOrDefault(key, Array.Empty<string>());
        validate.Invoke(null, [movingPolicy, box]); changedMode = true; bool modeChangeRefused = false;
        try { validate.Invoke(null, [movingPolicy, box]); } catch (TargetInvocationException error) when (error.InnerException is IOException) { modeChangeRefused = true; }
        check("fresh policy read refuses a stronger mode introduced after initial validation", modeChangeRefused);
    }

    private static void LifecycleCases(SandboxieBoxSpec box, Action<string, bool> check)
    {
        var flags = BindingFlags.Static | BindingFlags.NonPublic;
        var stop = typeof(SandboxieProvider).GetMethod("ValidateStopIdentity", flags)!;
        var policy = typeof(SandboxieProvider).GetMethod("ValidateEffectivePolicy", flags)!;
        var lease = new SandboxCaptureLease(Guid.NewGuid(), box.BoxName, new(@"\Device\Owned", @"\Registry\User\Owned", @"\Sandbox\Owned"));
        bool StopAllowed(SandboxCaptureLease presented, SandboxCaptureRoots roots, params (uint Pid, ulong Created)[] members)
        {
            try { stop.Invoke(null, [lease, presented, roots, members, 100ul]); return true; }
            catch (TargetInvocationException error) when (error.InnerException is IOException) { return false; }
        }
        bool policyRejected = false;
        Func<string, string, IReadOnlyList<string>> nowUnsafe = (section, key) => key == "OpenFilePath" ? new[] { @"C:\Host\*" } : Array.Empty<string>();
        try { policy.Invoke(null, [nowUnsafe, box]); }
        catch (TargetInvocationException error) when (error.InnerException is IOException) { policyRejected = true; }
        check("start-policy rejection does not veto stopping the exact issued identity", policyRejected && StopAllowed(lease, lease.Roots, (123, 101)));
        check("owned stop still refuses changed native roots", !StopAllowed(lease, lease.Roots with { KeyRoot = @"\Registry\User\Foreign" }, (123, 101)));
        check("owned stop refuses copied lease, old process identity and duplicate membership",
            !StopAllowed(lease with { }, lease.Roots, (123, 101)) && !StopAllowed(lease, lease.Roots, (123, 99))
            && !StopAllowed(lease, lease.Roots, (123, 101), (123, 101)));
        var end = typeof(SandboxieProvider).GetMethod("EndCaptureResources", flags)!;
        var calls = new List<string>();
        Action hiveFailure = () => { calls.Add("hive"); throw new IOException("synthetic reader-close failure"); };
        Action nativeRelease = () => calls.Add("native"); Action leaseEnd = () => calls.Add("lease");
        var errors = (IReadOnlyList<string>)end.Invoke(null, [hiveFailure, nativeRelease, leaseEnd])!;
        check("failed-close endpoint still releases native reader and ends issued lease", calls.SequenceEqual(new[] { "hive", "native", "lease" }) && errors.Count == 1);
        calls.Clear(); Action nativeFailure = () => { calls.Add("native"); throw new IOException("synthetic native-close failure"); };
        errors = (IReadOnlyList<string>)end.Invoke(null, [(Action)(() => calls.Add("hive")), nativeFailure, leaseEnd])!;
        check("native reader failure still closes lease and reports recovery", calls.SequenceEqual(new[] { "hive", "native", "lease" }) && errors.Count == 1);
    }

    private static void EnvironmentCases(Action<string, bool> check)
    {
        var configure = typeof(ProcessRunner).GetMethod("ConfigureEnvironment", BindingFlags.NonPublic | BindingFlags.Static)!;
        var privateTemp = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "AppWrap", "deferred-owned-temp");
        var overrides = new Dictionary<string, string?> { ["TEMP"] = privateTemp, ["TMP"] = privateTemp };
        var start = new ProcessStartInfo();
        start.Environment["AW_NATIVE_ENV_SENTINEL"] = "nonsecret-fixture";
        start.Environment["COR_PROFILER"] = "nonsecret-fixture";
        start.Environment["DOTNET_STARTUP_HOOKS"] = "nonsecret-fixture";
        start.Environment["APPWRAP_AUTONOMY_CONFIG"] = "nonsecret-fixture";
        configure.Invoke(null, [start, true, Environment.SystemDirectory, overrides]);
        check("isolated launch removes inherited nonsecret sentinel and runtime-loader overrides",
            !start.Environment.ContainsKey("AW_NATIVE_ENV_SENTINEL") && !start.Environment.ContainsKey("COR_PROFILER") && !start.Environment.ContainsKey("DOTNET_STARTUP_HOOKS")
            && !start.Environment.ContainsKey("APPWRAP_AUTONOMY_CONFIG"));
        check("isolated launch retains real known profile folders without fake AppData",
            start.Environment["APPDATA"] == Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData)
            && start.Environment["USERPROFILE"] == Environment.GetFolderPath(Environment.SpecialFolder.UserProfile)
            && start.Environment["TEMP"] == privateTemp);
        var normal = new ProcessStartInfo(); normal.Environment["AW_NATIVE_ENV_SENTINEL"] = "nonsecret-fixture";
        configure.Invoke(null, [normal, false, Environment.SystemDirectory, null]);
        check("ordinary compiler environment behavior preserves inherited sentinel", normal.Environment.ContainsKey("AW_NATIVE_ENV_SENTINEL"));
        bool refused = false;
        try { configure.Invoke(null, [start, true, Environment.SystemDirectory, new Dictionary<string, string?> { ["TEMP"] = privateTemp, ["TMP"] = privateTemp, ["PATH"] = "unapproved" }]); }
        catch (TargetInvocationException error) when (error.InnerException is IOException) { refused = true; }
        check("isolated environment cannot import arbitrary caller overrides", refused);
    }

    private static void RegistryViewCases(Action<string, bool> check)
    {
        var capture = typeof(SandboxieProvider).Assembly.GetType("AppWrap.Build.Pipeline.SandboxRegistryCapture", throwOnError: true)!;
        var view = capture.GetMethod("RegistryViewForLogicalKey", BindingFlags.NonPublic | BindingFlags.Static)!;
        string Classify(string path) => (string)view.Invoke(null, [path])!;
        check("canonical machine Software Wow6432Node prefix identifies supported 32-bit storage", Classify(@"HKLM\Software\Wow6432Node\Example\Preferences") == "Registry32");
        check("ordinary nested Wow6432Node under app-owned HKCU stays documented shared view", Classify(@"HKCU\Software\Example\Wow6432Node\Preferences") == "Shared");
        check("nested machine Wow6432Node does not invent a redirected view", Classify(@"HKLM\Software\Example\Wow6432Node\Preferences") == "Unknown");
        check("unmodeled Classes aliases and machine Software never default to Registry64",
            Classify(@"HKCU\Software\Classes\CLSID\Example") == "Unknown" && Classify(@"HKLM\Software\Wow6432Node\Classes\Example") == "Unknown"
            && Classify(@"HKLM\Software\Example\Preferences") == "Unknown");
    }

    private static void RegistryMappingCases(Action<string, bool> check)
    {
        var capture = typeof(SandboxieProvider).Assembly.GetType("AppWrap.Build.Pipeline.SandboxRegistryCapture", throwOnError: true)!;
        var mapping = capture.GetMethod("LogicalKey", BindingFlags.NonPublic | BindingFlags.Static)!;
        const string currentSid = "S-1-5-21-100-200-300-1001";
        string? Map(string path, string? sid = currentSid) => (string?)mapping.Invoke(null, [path, sid]);
        check("owned hive USER CURRENT maps exact current-user app leaf", Map(@"USER\CURRENT\Software\Example\Settings") == @"HKCU\Software\Example\Settings");
        check("owned hive actual current SID remains supported", Map(@"USER\" + currentSid + @"\Software\Example") == @"HKCU\Software\Example");
        check("CURRENT alias requires established current-user identity", Map(@"USER\CURRENT\Software\Example", null) == null && Map(@"USER\CURRENT\Software\Example", "") == null);
        check("foreign SID and similar CURRENT names never become current-user mappings", Map(@"USER\S-1-5-21-900-900-900-1001\Software\Example") == null
            && Map(@"USER\CURRENTLY\Software\Example") == null && Map(@"USER\CURRENT_Classes_other\Example") == null);
        var classes = Map(@"USER\CURRENT_Classes\Example");
        var view = capture.GetMethod("RegistryViewForLogicalKey", BindingFlags.NonPublic | BindingFlags.Static)!;
        check("owned physical current-user Classes maps exactly while retaining conservative view evidence",
            classes == @"HKCU\Software\Classes\Example" && (string)view.Invoke(null, [classes])! == "Unknown");
        check("CURRENT is recognized only directly under the owned USER subtree", Map(@"OTHER\USER\CURRENT\Software\Example") == null
            && Map(@"USER\" + currentSid + @"\Software\CURRENT\Example") == @"HKCU\Software\CURRENT\Example");
    }

    private static void RegistryValueMarkerCases(Action<string, bool> check)
    {
        var capture = typeof(SandboxieProvider).Assembly.GetType("AppWrap.Build.Pipeline.SandboxRegistryCapture", true)!;
        var project = capture.GetMethod("ProjectValue", BindingFlags.NonPublic | BindingFlags.Static)!;
        const string key = @"HKCU\Software\OriginalFixture";
        SandboxCapturedRegistryValue Value(string name, uint type, byte[] data, string view = "Shared") =>
            (SandboxCapturedRegistryValue)project.Invoke(null, [key, name, type, data, view])!;
        foreach (var name in new[] { "", "NamedValue" })
        {
            var deleted = Value(name, 0x786F6273, [], "Registry32");
            check("exact zero-data engine value tombstone preserves name, key and view: " + (name == "" ? "default" : "named"),
                deleted.LogicalKeyPath == key && deleted.Name == name && deleted.View == "Registry32"
                && deleted.Kind == "Value" && deleted.Data == null && deleted.DeletionState == "DeletedNativeMarker");
        }
        var emptyString = Value("text", 1, []); var emptyNone = Value("none", 0, []); var unknown = Value("unknown", 0x786F6272, []);
        check("ordinary empty values and other unknown kinds remain present rather than becoming tombstones",
            emptyString.Kind == "String" && (string)emptyString.Data! == "" && emptyString.DeletionState == "Present"
            && emptyNone.Kind == "None" && emptyNone.DeletionState == "Present"
            && unknown.Kind == "Unsupported-2020565618" && unknown.DeletionState == "Present");
        var nonzero = Value("retained", 0x786F6273, [1, 2]);
        check("a nonzero-data engine-shaped unknown value is retained without a deletion waiver",
            nonzero.Kind == "Unsupported-2020565619" && nonzero.DeletionState == "Present" && ((byte[])nonzero.Data!).SequenceEqual(new byte[] { 1, 2 }));
    }

    private static void RegistryDirectoryCases(Action<string, bool> check)
    {
        const string native = @"C:\WINDOWS\system32", wow64 = @"C:\WINDOWS\SysWOW64";
        var firstBuffers = new List<StringBuilder>();
        string Get(string path) => BoxedRegistryTools.QueryDirectory((buffer, capacity) =>
        {
            firstBuffers.Add(buffer);
            if (capacity != 260 || buffer.Length != 0) throw new InvalidDataException("Each initial query needs its own empty 260-character buffer.");
            buffer.Append(path); return (uint)path.Length;
        }, default);
        check("native and WOW64 directory queries use independent short buffers and exact copied counts",
            Get(native) == native && Get(wow64) == wow64 && firstBuffers.Count == 2 && !ReferenceEquals(firstBuffers[0], firstBuffers[1]));
        var capacities = new List<uint>(); var buffers = new List<StringBuilder>();
        var grown = BoxedRegistryTools.QueryDirectory((buffer, capacity) =>
        {
            capacities.Add(capacity); buffers.Add(buffer);
            if (capacities.Count == 1) { buffer.Append("discarded partial"); return 400; }
            buffer.Append(wow64); return (uint)wow64.Length;
        }, default);
        check("insufficient-buffer results grow by checked returned-size-plus-one using a fresh buffer",
            grown == wow64 && capacities.SequenceEqual(new uint[] { 260, 401 }) && !ReferenceEquals(buffers[0], buffers[1]));
        capacities.Clear();
        var atCapacity = BoxedRegistryTools.QueryDirectory((buffer, capacity) =>
        {
            capacities.Add(capacity); if (capacities.Count == 1) return capacity;
            buffer.Append(native); return (uint)native.Length;
        }, default);
        check("a returned count equal to capacity requires growth rather than accepting truncation", atCapacity == native && capacities.SequenceEqual(new uint[] { 260, 261 }));
        static bool Refuses(Func<StringBuilder, uint, uint> callback)
        {
            try { BoxedRegistryTools.QueryDirectory(callback, default); return false; }
            catch (IOException) { return true; }
        }
        int calls = 0;
        check("zero API result fails immediately", Refuses((_, _) => { calls++; return 0; }) && calls == 1);
        calls = 0;
        check("positive empty text is a failure and is never retried", Refuses((_, _) => { calls++; return 20; }) && calls == 1);
        calls = 0;
        check("copied count and actual text length must match without normalization or retry",
            Refuses((buffer, _) => { calls++; buffer.Append(native); return (uint)native.Length - 1; }) && calls == 1);
        check("checked overflow, excessive size and a 32768-character request are refused without clamping",
            Refuses((_, _) => uint.MaxValue) && Refuses((_, _) => 32768) && Refuses((_, _) => 32767));
        calls = 0;
        var largest = BoxedRegistryTools.QueryDirectory((buffer, capacity) =>
        {
            if (++calls == 1) return 32766;
            if (capacity != 32767) throw new InvalidDataException("Expected the exact largest allowed grown buffer.");
            buffer.Append(wow64); return (uint)wow64.Length;
        }, default);
        check("growth may use the exact 32767-character bound when the next result is consistent", largest == wow64 && calls == 2);
        capacities.Clear();
        check("changing insufficient-size reports cannot run past three bounded calls", Refuses((_, capacity) => { capacities.Add(capacity); return capacity; })
            && capacities.SequenceEqual(new uint[] { 260, 261, 262 }));
        calls = 0;
        check("a nonprogressing required-size report cannot turn empty text into success",
            Refuses((_, _) => { calls++; return 400; }) && calls == 2);
        using var cancelled = new CancellationTokenSource(); cancelled.Cancel(); calls = 0; bool stopped = false;
        try { BoxedRegistryTools.QueryDirectory((_, _) => { calls++; return 0; }, cancelled.Token); } catch (OperationCanceledException) { stopped = true; }
        check("cancellation is checked before any directory callback", stopped && calls == 0);
        using var between = new CancellationTokenSource(); calls = 0; stopped = false;
        try { BoxedRegistryTools.QueryDirectory((_, _) => { calls++; between.Cancel(); return 400; }, between.Token); } catch (OperationCanceledException) { stopped = true; }
        check("cancellation between growth attempts prevents another API callback", stopped && calls == 1);
        var control = BoxedRegistryTools.QueryDirectory((buffer, capacity) =>
        {
            if (capacity >= 32768) return (uint)wow64.Length; // Models the observed inconsistent large-buffer result; it must never be requested.
            buffer.Append(wow64); return (uint)wow64.Length;
        }, default);
        check("a callback modeling the observed 32768 empty-text boundary succeeds only through the valid 260 route", control == wow64);
    }

    private static void RegistryExportArchitectureCases(Action<string, bool> check)
    {
        static byte[] Image(ushort machine, ushort magic)
        {
            var bytes = new byte[512];
            void U16(int offset, ushort value) => System.Buffers.Binary.BinaryPrimitives.WriteUInt16LittleEndian(bytes.AsSpan(offset), value);
            U16(0, 0x5a4d); System.Buffers.Binary.BinaryPrimitives.WriteInt32LittleEndian(bytes.AsSpan(0x3c), 128);
            System.Buffers.Binary.BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(128), 0x4550);
            U16(132, machine); U16(148, 224); U16(150, 2); U16(152, magic); return bytes;
        }
        static bool Accept(byte[] bytes, string view)
        {
            try { using var image = new MemoryStream(bytes, writable: false); BoxedRegistryTools.ValidateImageArchitecture(image, view); return true; }
            catch (IOException) { return false; }
        }
        var x64 = Image(0x8664, 0x20b); var x86 = Image(0x14c, 0x10b);
        check("inert PE fixtures require explicit x64/Registry64 and x86/Registry32 agreement",
            Accept(x64, "Registry64") && Accept(x86, "Registry32") && !Accept(x64, "Registry32") && !Accept(x86, "Registry64"));
        check("unrecognized view and wrong optional-header architecture cannot qualify an exporter",
            !Accept(x64, "Shared") && !Accept(Image(0x8664, 0x10b), "Registry64") && !Accept(Image(0xaa64, 0x20b), "Registry64"));
        var dll = (byte[])x64.Clone(); System.Buffers.Binary.BinaryPrimitives.WriteUInt16LittleEndian(dll.AsSpan(150), 0x2002);
        var badOffset = (byte[])x64.Clone(); System.Buffers.Binary.BinaryPrimitives.WriteInt32LittleEndian(badOffset.AsSpan(0x3c), int.MaxValue);
        var badMagic = (byte[])x64.Clone(); badMagic[128] = 0;
        check("DLL, truncated, malformed PE and out-of-bounds image fixtures fail closed",
            !Accept(dll, "Registry64") && !Accept(x64[..100], "Registry64") && !Accept(badOffset, "Registry64") && !Accept(badMagic, "Registry64"));
        // No test above calls Qualify, opens an OS executable or starts a process.
    }

    private static void ApplicationLaunchCases(SandboxieBoxSpec box, Action<string, bool> check)
    {
        var serialize = typeof(SandboxieProvider).GetMethod("SerializeBoxedApplicationLaunch", BindingFlags.NonPublic | BindingFlags.Static)!;
        const string start = @"C:\Program Files\Sandboxie-Plus\Start.exe", target = @"C:\owned project\App\Fixture.exe";
        string Serialize(IReadOnlyDictionary<string, string> environment, params string[] arguments) =>
            (string)serialize.Invoke(null, [start, box.BoxName, target, arguments, environment])!;
        bool Refuses(IReadOnlyDictionary<string, string> environment)
        {
            try { _ = Serialize(environment); return false; }
            catch (TargetInvocationException error) when (error.InnerException is UserInputException) { return true; }
        }
        var variables = new Dictionary<string, string> { ["APPWRAP_FIXTURE"] = @"C:\owned project\Data\settings.ini" };
        var raw = Serialize(variables, "--echo", "value with spaces", "a \"quote\"", @"C:\trailing\");
        check("raw Start serializer puts env VALUE quotes after equals inside the boxed branch",
            raw.StartsWith("/box:" + box.BoxName + " /wait \"" + start + "\" /wait /env:APPWRAP_FIXTURE=\"C:\\owned project\\Data\\settings.ini\" \"" + target + "\"", StringComparison.Ordinal)
            && !raw.Contains("\"/env:", StringComparison.Ordinal));
        check("boxed target argument quoting preserves spaces, embedded quotes and trailing slashes",
            raw.EndsWith("\"--echo\" \"value with spaces\" \"a \\\"quote\\\"\" \"C:\\trailing\\\\\"", StringComparison.Ordinal));
        check("boxed variable parser accepts exact bounded NAME and VALUE including reserved parser units",
            !Refuses(new Dictionary<string, string> { [new string('A', 127)] = new string('x', 124) }));
        check("boxed variable parser refuses overflow before any native launch",
            Refuses(new Dictionary<string, string> { [new string('A', 128)] = "x" }) && Refuses(new Dictionary<string, string> { ["A"] = new string('x', 125) }));
        check("boxed variable parser rejects empty, quoted, controlled and invalid-name inputs",
            Refuses(new Dictionary<string, string> { ["A"] = "" }) && Refuses(new Dictionary<string, string> { ["A"] = "a\"b" })
            && Refuses(new Dictionary<string, string> { ["A"] = "a\nb" }) && Refuses(new Dictionary<string, string> { ["A=B"] = "x" })
            && Refuses(new Dictionary<string, string> { ["1A"] = "x" }));
        check("boxed application variables reject case-insensitive duplicate names",
            Refuses(new Dictionary<string, string>(StringComparer.Ordinal) { ["APP"] = "one", ["app"] = "two" }));
        raw = Serialize(new Dictionary<string, string> { ["APPWRAP_FIXTURE"] = @"C:\owned project\Data\" });
        check("native env VALUE uses literal trailing slash rather than CRT token escaping", raw.Contains("/env:APPWRAP_FIXTURE=\"C:\\owned project\\Data\\\" ", StringComparison.Ordinal));
        bool tooLong = false;
        try { _ = Serialize(variables, new string('x', 32767)); }
        catch (TargetInvocationException error) when (error.InnerException is UserInputException) { tooLong = true; }
        check("boxed application raw command retains the vendor-specific aggregate command-line bound", tooLong);
    }

    private static void StartReconstructionCases(SandboxieBoxSpec box, Action<string, bool> check)
    {
        var flags = BindingFlags.NonPublic | BindingFlags.Static;
        var bound = typeof(SandboxieProvider).GetMethod("ValidateStartReconstruction", flags)!;
        const string start = @"C:\Program Files\Sandboxie-Plus\Start.exe", cwd = @"C:\Program Files\Sandboxie-Plus";
        var prefix = "\"" + start + "\" /env:00000000_SANDBOXIE_CURRENT_DIRECTORY=\"" + cwd + "\" /env:=Refresh /wait /elevate /box:" + box.BoxName + " ";
        bool Accept(string tail, string directory = cwd, string launcher = start)
        {
            try { bound.Invoke(null, [launcher, directory, box.BoxName, tail]); return true; }
            catch (TargetInvocationException error) when (error.InnerException is UserInputException) { return false; }
        }
        var maximumTail = 16384 - prefix.Length - 1;
        check("Start native reconstruction accepts exact prefix plus tail plus NUL capacity", Accept(new string('x', maximumTail)));
        check("Start native reconstruction rejects one-character overflow and excludes raw-only Windows sizing", !Accept(new string('x', maximumTail + 1)) && !Accept(new string('x', 16383)));
        check("Start native reconstruction includes actual CWD and module native buffer limits", !Accept("x", new string('x', 1020)) && !Accept("x", cwd, new string('x', 260)));
        var ordinary = typeof(SandboxieProvider).GetMethod("SerializeOrdinaryStartLaunch", flags)!;
        bool ordinaryRejected = false;
        try { ordinary.Invoke(null, [start, box.BoxName, @"C:\fixture.exe", new[] { new string('x', 16300) }, null]); }
        catch (TargetInvocationException error) when (error.InnerException is UserInputException) { ordinaryRejected = true; }
        check("ordinary sandbox launches share the native reconstruction bound before Start creation", ordinaryRejected);
    }

    /// <summary>Deferred trusted original Probe.cpp contract only. The qualification controller supplies
    /// its issued lease, captured fixture/run identity and owned paths after the independent execution gate.</summary>
    internal static async Task<SandboxCaptureCheckpoint> RunTrustedApplicationEnvironmentFixtureAsync(ISandboxNativeLaunchProvider provider,
        SandboxCaptureLease lease, string capturedFixtureExecutable, string compiledRunId, string appName, string configurationPath,
        string privateTemporaryPath, TimeSpan timeout, Action<string, bool> check, CancellationToken token)
    {
        var outcome = await provider.RunApplicationWithEnvironmentAsync(lease, capturedFixtureExecutable, ["--fixture-run", compiledRunId],
            new Dictionary<string, string> { ["APPWRAP_AUTONOMY_CONFIG"] = configurationPath },
            new Dictionary<string, string> { ["TEMP"] = privateTemporaryPath, ["TMP"] = privateTemporaryPath }, timeout, token);
        check("trusted boxed app-environment fixture has observed launcher/target identities and normal exit",
            outcome.ExitCode == 0 && outcome.LifetimeComplete && !outcome.TimedOut && !outcome.ForcedTermination);
        var checkpoint = await provider.CaptureAsync(lease, PortabilizationStage.CapturingRuntime, token);
        string? Receipt(string suffix)
        {
            var expectedLogical = Path.Combine(privateTemporaryPath, appName + suffix);
            var matches = checkpoint.Files.Where(file => file.DeletionState == "Present" && string.Equals(file.LogicalPath, expectedLogical, StringComparison.OrdinalIgnoreCase)).ToArray();
            if (matches.Length != 1) return null;
            var file = matches[0]; InputRules.SafePath(file.PhysicalPath);
            using var stream = new FileStream(file.PhysicalPath, FileMode.Open, FileAccess.Read, FileShare.Read);
            var verify = typeof(SandboxieProvider).Assembly.GetType("AppWrap.Build.BrandingAssets", throwOnError: true)!
                .GetMethod("VerifyOpenedFile", BindingFlags.NonPublic | BindingFlags.Static)!;
            verify.Invoke(null, [stream, file.PhysicalPath]);
            if (stream.Length > 8192 || stream.Length != file.Bytes) throw new IOException("The owned trusted fixture receipt exceeds its capture bound.");
            var bytes = new byte[checked((int)stream.Length)]; stream.ReadExactly(bytes);
            if (!Convert.ToHexString(SHA256.HashData(bytes)).Equals(file.Sha256, StringComparison.OrdinalIgnoreCase)) throw new IOException("The trusted fixture receipt changed after capture.");
            return Encoding.UTF8.GetString(bytes);
        }
        bool Has(string? receipt, string line) => receipt?.Split('\n').Any(value => value.TrimEnd('\r').Equals(line, StringComparison.Ordinal)) == true;
        var parent = Receipt(".receipt.txt"); var child = Receipt(".child.receipt.txt");
        check("trusted boxed parent receives only the declared native configuration path", Has(parent, "native=true") && Has(parent, "config=" + configurationPath) && Has(parent, "childInherited=true"));
        check("trusted boxed child inherits declared app environment without an arbitrary environment dump", Has(child, "run=" + compiledRunId) && Has(child, "config=" + configurationPath) && Has(child, "inherited=true"));
        check("native fixture configuration write remains inside the owned captured inventory", checkpoint.Files.Any(file => file.DeletionState == "Present" && string.Equals(file.LogicalPath, configurationPath, StringComparison.OrdinalIgnoreCase)));
        return checkpoint;
    }

    /// <summary>Deferred real trusted-OS-child sentinel check; no Sandboxie/native vendor call.</summary>
    private static async Task EnvironmentLaunchCases(Action<string, bool> check)
    {
        const string sentinel = "AW_NATIVE_ENV_SENTINEL";
        var previous = Environment.GetEnvironmentVariable(sentinel);
        var temp = Path.Combine(Path.GetTempPath(), "AppWrap-native-env-" + Guid.NewGuid().ToString("N"));
        AppWrap.Core.InputRules.SafePath(temp); Directory.CreateDirectory(temp);
        try
        {
            Environment.SetEnvironmentVariable(sentinel, "nonsecret-fixture"); // This test process only; restored in finally.
            var executable = Path.Combine(Environment.SystemDirectory, "cmd.exe");
            string[] arguments = ["/d", "/c", "if defined AW_NATIVE_ENV_SENTINEL (exit /b 23) else (exit /b 0)"];
            var ordinary = await ProcessRunner.RunAsync(executable, arguments, Environment.SystemDirectory, default, TimeSpan.FromSeconds(5));
            check("ordinary trusted child retains process sentinel under original compiler behavior", ordinary.ExitCode == 23);
            var method = typeof(ProcessRunner).GetMethod("RunIsolatedWithRootExitAsync", BindingFlags.NonPublic | BindingFlags.Static)!;
            var environment = new Dictionary<string, string?> { ["TEMP"] = temp, ["TMP"] = temp };
            var task = (Task<ProcessResult>)method.Invoke(null, [executable, arguments, Environment.SystemDirectory, CancellationToken.None, (TimeSpan?)TimeSpan.FromSeconds(5), environment, null])!;
            var isolated = await task;
            check("real isolated trusted child receives no invoking-process sentinel", isolated.ExitCode == 0);
        }
        finally
        {
            Environment.SetEnvironmentVariable(sentinel, previous);
            AppWrap.Core.InputRules.SafePath(temp); Directory.Delete(temp, recursive: false);
        }
    }
}
