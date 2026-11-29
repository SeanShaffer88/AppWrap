using System.Collections.Immutable;
using System.Reflection;
using AppWrap.Build.Audit;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;

/// <summary>Inert private-proof boundary fixtures, not a provider or native capture qualification.</summary>
internal static class ValidationRegistryProofChecks
{
    internal static void Run(Action<string, bool> check)
    {
        var host = typeof(PortabilizationService);
        Type Nested(string name) => host.GetNestedType(name, BindingFlags.NonPublic)!;
        object New(Type type, params object[] args) => Activator.CreateInstance(type,
            BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic, null, args, null)!;
        var verify = host.GetMethod("VerifyControlRestoration", BindingFlags.Static | BindingFlags.NonPublic)!;
        const string app = @"HKEY_CURRENT_USER\SOFTWARE\VENDOR\APP";
        var requirements = ValidationRegistryMetadata.Derive([app]);
        var scope = ValidationRegistryMetadata.ScopeHash(requirements); var nonce = new string('a', 32); var sha = new string('A', 64);
        var probe = new ValidationRegistryMetadata.Probe(@"C:\OwnedMetadata\metadata.exe", sha, sha, sha, sha,
            @"C:\OwnedMetadata\receipts", nonce, scope, requirements);
        var rows = requirements.SelectMany(item => new[] { "Registry32", "Registry64" }.Select(view =>
            new ValidationRegistryMetadata.Row(item.Key, view, ValidationRegistryMetadata.State.Absent, 2, 0, 0, 0, 0, 0, 0))).ToImmutableArray();
        var firstState = new ValidationRegistryMetadata.Receipt(nonce, scope, 101, rows) { CreatedFileTime = 1001 };
        var lastState = new ValidationRegistryMetadata.Receipt(nonce, scope, 102, rows) { CreatedFileTime = 1002 };
        var time = DateTimeOffset.Parse("2026-11-29T12:00:00Z", System.Globalization.CultureInfo.InvariantCulture);
        var roots = new SandboxCaptureRoots(@"C:\OwnedMetadata\box", @"\Registry\User\AppWrap_fixture", @"\Sandbox\AppWrap\fixture");
        var lease = new SandboxCaptureLease(Guid.Parse("11111111-1111-1111-1111-111111111111"), "AW_" + new string('a', 29), roots);
        var before = new SandboxCaptureCheckpoint(lease.LeaseId, lease.BoxName, roots, PortabilizationStage.Validating, time, [], [], [], true)
        { RegistryDeletionJournal = new("AbsentBaseline", null, 0, []) };
        var after = before with { CapturedAt = time.AddSeconds(1), RegistryDeletionJournal = new("Parsed",
            "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855", 0, []) };
        var beforeFile = new SandboxCapturedFile(@"C:\OwnedMetadata\box\drive\c\OwnedMetadata\receipts\before.tmp", "owned-before", @"C:\OwnedMetadata\receipts\before.tmp", sha, 64);
        var afterFile = new SandboxCapturedFile(@"C:\OwnedMetadata\box\drive\c\OwnedMetadata\receipts\after.tmp", "owned-after", @"C:\OwnedMetadata\receipts\after.tmp", sha, 64);
        var beforeObserved = before with { CapturedAt = time.AddMilliseconds(200), Files = [beforeFile] };
        var afterObserved = after with { CapturedAt = time.AddMilliseconds(1200), Files = [afterFile] };
        object Metadata(bool post, ValidationRegistryMetadata.Receipt? state = null, SandboxCaptureCheckpoint? boundary = null,
            SandboxCaptureCheckpoint? observed = null, ImmutableArray<SandboxObservedProcess>? processes = null) => New(Nested("ControlMetadataReceipt"),
                boundary ?? (post ? after : before), observed ?? (post ? afterObserved : beforeObserved), probe,
                state ?? (post ? lastState : firstState), post ? @"C:\OwnedMetadata\receipts\after.tmp" : @"C:\OwnedMetadata\receipts\before.tmp", sha, 64L,
                processes ?? ImmutableArray.Create(new SandboxObservedProcess(post ? 102u : 101u, post ? 1002ul : 1001ul)),
                time.AddMilliseconds(post ? 1100 : 100));
        object ReceiptSet(bool post)
        {
            // The app proof is a separate already-minted private boundary. Its full typed
            // export/sentinel mint is exercised by LogicalRegistryReceiptChecks, not fabricated as native evidence here.
            var state = new LogicalRegistryExport.Snapshot([app], []) { AuthorizedBranch = app };
            var type = Nested("RegistryReceipt"); var array = Array.CreateInstance(type, 2);
            int index = 0;
            foreach (var view in new[] { "Registry32", "Registry64" }) array.SetValue(New(type, app, view, sha, sha, post ? after.CapturedAt : before.CapturedAt, state), index++);
            var method = typeof(ImmutableArray).GetMethods(BindingFlags.Public | BindingFlags.Static)
                .Single(item => item.Name == "Create" && item.IsGenericMethodDefinition && item.GetParameters().Length == 1 && item.GetParameters()[0].ParameterType.IsArray);
            return method.MakeGenericMethod(type).Invoke(null, [array])!;
        }
        var appProof = New(Nested("LogicalRestorationProof"), before, after, ReceiptSet(false), ReceiptSet(true));
        object Verify(object? first = null, object? last = null, SandboxCaptureLease? selectedLease = null) =>
            verify.Invoke(null, [selectedLease ?? lease, before, after, appProof, first ?? Metadata(false), last ?? Metadata(true), null])!;
        bool Refuses(Func<object> action)
        {
            try { _ = action(); return false; }
            catch (TargetInvocationException error) when (error.InnerException?.GetType().Name == "IncompleteCapture" || error.InnerException is InvalidDataException) { return true; }
        }
        var proof = Verify();
        var covers = proof.GetType().GetMethod("Covers", BindingFlags.Instance | BindingFlags.NonPublic)!;
        bool Covers(string key, string view = "Shared", SandboxCaptureCheckpoint? selectedAfter = null) =>
            (bool)covers.Invoke(proof, [before, selectedAfter ?? after, new SandboxCapturedRegistryValue(key, "", "String", null, view)])!;
        var leaf = requirements.Single(item => item.BackupLeaf).Key;
        check("private metadata proof accepts only paired complete absent control state", Covers(leaf) && Covers(leaf + "\\Child"));
        check("control metadata proof cannot exclude unknown views or outside namespaces", !Covers(leaf, "Unknown") && !Covers(@"HKCU\Software\AnotherApp")
            && !Covers(@"HKCU\Software\PortableApps.com\Foreign") && !Covers(@"HKCU\Software"));
        check("source-proven engine masks never exempt raw Unknown/default machine rows", !Covers(@"HKEY_LOCAL_MACHINE\SOFTWARE\CLASSES\UNKNOWN\SHELL\OPEN\COMMAND", "Unknown")
            && !Covers(@"HKEY_LOCAL_MACHINE\SOFTWARE\CLASSES\UNKNOWN\SHELL\OPEN\COMMAND", "Shared"));
        check("private metadata proof binds exact checkpoint instances and actual lease", !Covers(leaf, selectedAfter: after with { })
            && Refuses(() => Verify(selectedLease: lease with { LeaseId = Guid.NewGuid() }))
            && Refuses(() => Verify(last: Metadata(true, boundary: after with { }))));
        check("private metadata proof rejects changed roots and backwards chronology",
            Refuses(() => Verify(last: Metadata(true, observed: afterObserved with { Roots = roots with { KeyRoot = @"\Registry\Foreign" } })))
            && Refuses(() => Verify(last: Metadata(true, observed: afterObserved with { CapturedAt = time }))));
        check("private proof requires one exact present receipt path, digest and byte count in its observed checkpoint",
            Refuses(() => Verify(last: Metadata(true, observed: afterObserved with { Files = [] })))
            && Refuses(() => Verify(last: Metadata(true, observed: afterObserved with { Files = [afterFile, afterFile] })))
            && Refuses(() => Verify(last: Metadata(true, observed: afterObserved with { Files = [afterFile with { Sha256 = new string('B',64) }] })))
            && Refuses(() => Verify(last: Metadata(true, observed: afterObserved with { Files = [afterFile with { LogicalPath = @"C:\OwnedMetadata\receipts\different.tmp" }] })))
            && Refuses(() => Verify(last: Metadata(true, observed: afterObserved with { Files = [afterFile with { Bytes = 66 }] })))
            && Refuses(() => Verify(last: Metadata(true, observed: afterObserved with { Files = [afterFile with { PhysicalPath = @"C:\Foreign\receipt.tmp" }] })))
            && Refuses(() => Verify(last: Metadata(true, observed: afterObserved with { Files = [afterFile with { DeletionState = "AbsentSincePreviousCheckpoint" }] }))));
        check("mandatory capture and complete parsed post journal cannot be replaced by metadata success",
            Refuses(() => Verify(last: Metadata(true, observed: afterObserved with { CoverageIssues = [new("Registry", "owned", "original inert failure")] })))
            && Refuses(() => Verify(last: Metadata(true, observed: afterObserved with { RegistryDeletionJournal = null })))
            && Refuses(() => Verify(last: Metadata(true, observed: afterObserved with { RegistryDeletionJournal = new("AbsentBaseline", null, 0, []) })))
            && Refuses(() => Verify(last: Metadata(true, observed: afterObserved with { RegistryDeletionJournal = after.RegistryDeletionJournal! with { Sha256 = new string('B', 64) } }))));
        check("probe header requires actual unique owned PID and creation observation",
            Refuses(() => Verify(last: Metadata(true, processes: [])))
            && Refuses(() => Verify(last: Metadata(true, processes: [new(102, 9999)])))
            && Refuses(() => Verify(last: Metadata(true, processes: [new(102, 1002), new(102, 1002)])))
            && Refuses(() => Verify(last: Metadata(true, processes: [new(102, 1002), new(102, 9999)]))));
        check("probe scope and nonce cannot be replaced by matching path labels",
            Refuses(() => Verify(last: Metadata(true, lastState with { Nonce = new string('b', 32) })))
            && Refuses(() => Verify(last: Metadata(true, lastState with { ScopeSha256 = new string('B', 64) }))));
        var present = rows.SetItem(Enumerable.Range(0, rows.Length).Single(index => rows[index].Key == leaf && rows[index].View == "Registry64"),
            new(leaf, "Registry64", ValidationRegistryMetadata.State.RegularNonempty, 0, 2, 0, 0, 0, 0, 1));
        check("global post proof rejects an unmasked remaining64-bit backup leaf", Refuses(() => Verify(last: Metadata(true, lastState with { Rows = present }))));
        var errorRows = rows.SetItem(0, rows[0] with { State = ValidationRegistryMetadata.State.Error, OpenError = 5 });
        check("global post proof rejects any unmasked metadata error", Refuses(() => Verify(last: Metadata(true, lastState with { Rows = errorRows }))));
        var ancestor = requirements.First(item => !item.BackupLeaf).Key;
        var preexisting = rows.Select(row => row.Key == ancestor ? row with { State = ValidationRegistryMetadata.State.RegularEmpty, OpenError = 0, TypeError = 2 } : row).ToImmutableArray();
        check("deleting a preexisting empty ancestor is a failure without any journal mask", Refuses(() => Verify(first: Metadata(false, firstState with { Rows = preexisting }))));

        var source = ValidationRegistryMetadata.GenerateSource(requirements, lease.BoxName, nonce, scope, @"C:\OwnedMetadata\metadata.exe", @"C:\OwnedMetadata\receipts");
        check("fixed metadata source proves its injected box before any query or write",
            source.IndexOf("SbieApi_QueryProcessEx2", StringComparison.Ordinal) < source.IndexOf("GetTempFileName", StringComparison.Ordinal)
            && source.IndexOf("Sleep 500", StringComparison.Ordinal) < source.IndexOf("RegOpenKeyExW", StringComparison.Ordinal)
            && source.Contains("_SbieApi_QueryProcessEx2@28", StringComparison.Ordinal) && !source.Contains("i.r7?c", StringComparison.Ordinal) && source.Contains("StrCmpS $6 $R2", StringComparison.Ordinal));
        check("closed probe has no registry mutation, enumeration or argument dispatcher",
            !new[] { "RegCreate", "RegSet", "RegDelete", "RegEnum", "$CMDLINE", "LoadLibrary", "ExecWait", "ReadRegStr" }.Any(item => source.Contains(item, StringComparison.Ordinal))
            && source.Contains("i 0,*i .r4,i 0,i 0", StringComparison.Ordinal));
        var systemCalls = source.Split("\r\n").Where(line => line.StartsWith("System::Call ", StringComparison.Ordinal)).ToArray();
        check("pinned x86 System calls use legacy i pointers and preserve 64-bit FILETIME outputs",
            !systemCalls.Any(line => System.Text.RegularExpressions.Regex.IsMatch(line, @"[\s,(]\*?p[\s.]") || line.Contains(")p.", StringComparison.Ordinal))
            && source.Contains("GetProcessTimes(i -1,*l .R2,*l .R3,*l .R4,*l .R5)i.R6", StringComparison.Ordinal)
            && source.Contains("GetProcAddress(i R0,m \"_SbieApi_QueryProcessEx2@28\")i.R1", StringComparison.Ordinal)
            && source.Contains("::$R1(i r0,i 1024,w .r2,w .r3,w .r4,*i .r5,*l .r6)i.r7", StringComparison.Ordinal));
        foreach (var register in new[] { "$R0", "$R1", "$R6" })
            check("module, export and BOOL guard require canonical numeric nonzero: " + register,
                source.Contains("IntFmt $cm_numeric \"%d\" " + register + "\r\nStrCmpS $cm_numeric " + register + " 0 cm_fail_no_file\r\nStrCmp " + register + " 0 cm_fail_no_file", StringComparison.Ordinal));
        check("BOOL guard accepts any canonical nonzero instead of requiring exactly one",
            !source.Contains("StrCmp $R6 1", StringComparison.Ordinal));
        foreach (var register in new[] { "$5", "$6" })
            check("metadata counts require canonical nonnegative int32: " + register,
                source.Contains("StrCmpS $cm_numeric " + register + " 0 cm_", StringComparison.Ordinal)
                && source.Contains("IntCmp " + register + " 0 0 cm_", StringComparison.Ordinal));
        check("native call failures cannot reuse prior successful pointer, BOOL, status or count values",
            source.Contains("StrCpy $R0 error\r\nSystem::Call", StringComparison.Ordinal)
            && source.Contains("StrCpy $R1 error\r\nSystem::Call", StringComparison.Ordinal)
            && source.Contains("StrCpy $R6 error\r\nStrCpy $R2 0", StringComparison.Ordinal)
            && source.Contains("StrCpy $1 0\r\nStrCpy $2 error\r\nSystem::Call", StringComparison.Ordinal)
            && source.Contains("StrCpy $5 0\r\nStrCpy $6 0\r\nStrCpy $7 error\r\nSystem::Call", StringComparison.Ordinal));
        // Inert contract examples, not a claim of executing the NSIS interpreter.
        static bool CanonicalNonzero(string raw) => int.TryParse(raw, System.Globalization.NumberStyles.AllowLeadingSign,
            System.Globalization.CultureInfo.InvariantCulture, out var value) && value != 0
            && value.ToString(System.Globalization.CultureInfo.InvariantCulture) == raw;
        check("numeric guard contract accepts negative pointer/BOOL values and positive non-one BOOLs",
            CanonicalNonzero("-2147483648") && CanonicalNonzero("-1") && CanonicalNonzero("2") && CanonicalNonzero("2147483647"));
        check("numeric guard contract rejects System errors, junk, zero, noncanonical and overflow values",
            new[] { "error", "error 5", "1junk", "0", "01", "+1", " 1", "2147483648", "-2147483649" }.All(raw => !CanonicalNonzero(raw)));
        var phases = Enumerable.Range(71, 13).Select(code => ValidationRegistryMetadata.DescribeFailure(new SandboxRunOutcome(code, false, TimeSpan.Zero))).ToArray();
        check("every fixed metadata failure phase has one distinct description and emitted phase code",
            phases.All(phase => phase != null) && phases.Distinct(StringComparer.Ordinal).Count() == 13
            && Enumerable.Range(71, 13).All(code => source.Contains("StrCpy $cm_failure " + code, StringComparison.Ordinal))
            && source.Contains("SetErrorLevel $cm_failure", StringComparison.Ordinal) && !source.Contains("SetErrorLevel 4", StringComparison.Ordinal));
        check("unknown metadata exits remain unknown rather than inventing a native cause",
            ValidationRegistryMetadata.DescribeFailure(new SandboxRunOutcome(4, false, TimeSpan.Zero)) == "unknown metadata helper exit"
            && ValidationRegistryMetadata.DescribeFailure(new SandboxRunOutcome(999, false, TimeSpan.Zero)) == "unknown metadata helper exit");
        check("metadata phase descriptions cannot override success, timeout, forced, incomplete or reboot precedence",
            ValidationRegistryMetadata.DescribeFailure(new SandboxRunOutcome(0, false, TimeSpan.Zero)) == null
            && ValidationRegistryMetadata.DescribeFailure(new SandboxRunOutcome(71, true, TimeSpan.Zero)) == null
            && ValidationRegistryMetadata.DescribeFailure(new SandboxRunOutcome(71, false, TimeSpan.Zero) { ForcedTermination = true }) == null
            && ValidationRegistryMetadata.DescribeFailure(new SandboxRunOutcome(71, false, TimeSpan.Zero) { LifetimeComplete = false }) == null
            && ValidationRegistryMetadata.DescribeFailure(new SandboxRunOutcome(3010, false, TimeSpan.Zero)) == null);
        check("failed key opens never transfer their output into handle ownership",
            source.Contains("_parent_closed:\r\nStrCpy $0 0\r\nStrCpy $R0 $2", StringComparison.Ordinal)
            && source.Contains("_own_child:\r\nIntFmt $cm_numeric \"%d\" $1\r\nStrCmpS $cm_numeric $1 0 ", StringComparison.Ordinal));
    }
}
