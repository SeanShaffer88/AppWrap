using System.Collections.Immutable;
using System.Text;
using AppWrap.Build.Audit;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.PortableProfiles;
using Metadata = AppWrap.Build.Audit.ValidationRegistryMetadata;

/// <summary>Original inert metadata/proof fixtures. No registry, compiler, provider or process access.</summary>
internal static class ValidationRegistryMetadataChecks
{
    internal static void Run(Action<string, bool> check)
    {
        const string prefix = @"HKEY_CURRENT_USER\SOFTWARE\PORTABLEAPPS.COM";
        const string leaf = prefix + @"\KEYS\HKCU\SOFTWARE\VENDOR\APP";
        const string nonce = "0123456789abcdef0123456789abcdef";
        const string creation = "133700000000000000";
        var requirements = Metadata.Derive([@"HKCU\Software\Vendor\App"]);
        // This literal list follows the pinned PAL short-hive backup and its
        // DeleteKeyEmptyParent loop, not a second implementation of Derive.
        Metadata.Requirement[] expected = [
            new(prefix, false), new(prefix + @"\KEYS", false),
            new(prefix + @"\KEYS\HKCU", false), new(prefix + @"\KEYS\HKCU\SOFTWARE", false),
            new(prefix + @"\KEYS\HKCU\SOFTWARE\VENDOR", false), new(leaf, true)
        ];
        check("metadata derives exact short-HKCU PAL backup leaf and only its finite cleanup ancestors",
            requirements.SequenceEqual(expected));
        check("long and short input hive spelling derive the same literal PAL paths",
            Metadata.Derive([@"HKEY_CURRENT_USER\software\vendor\app"]).SequenceEqual(expected));
        check("overlapping app branches retain leaf status while sharing deduplicated ancestors",
            Metadata.Derive([@"HKCU\Software\Vendor\App", @"HKCU\Software\Vendor\App\Child"])
                .Count(item => item.Key == leaf && item.BackupLeaf) == 1);
        check("derived metadata never replaces the PAL short hive suffix with a long hive name",
            requirements.All(item => !item.Key.Contains(@"\KEYS\HKEY_CURRENT_USER", StringComparison.Ordinal)));

        static bool Refuses(Action action)
        {
            try { action(); return false; }
            catch (Exception error) when (error is IOException or InvalidDataException or UserInputException) { return true; }
        }
        var badBranches = new (string Name, ImmutableArray<string> Branches)[]
        {
            ("default collection", default), ("machine hive", [@"HKLM\Software\Vendor\App"]),
            ("bare software", [@"HKCU\Software"]), ("non-Software app", [@"HKCU\Environment\App"]),
            ("case-equivalent duplicate", [@"HKCU\Software\Vendor\App", @"hkcu\software\vendor\APP"]),
            ("empty component", [@"HKCU\Software\\App"]), ("oversized component", [@"HKCU\Software\" + new string('A', 257)]),
            ("control character", ["HKCU\\Software\\App\nOther"]),
            ("too many app branches", Enumerable.Range(0, 17).Select(i => @"HKCU\Software\App" + i).ToImmutableArray()),
            ("backup depth over32", [@"HKCU\Software\" + string.Join('\\', Enumerable.Repeat("A", 27))]),
            ("derived path count over128", Enumerable.Range(0, 16).Select(i => @"HKCU\Software\Vendor" + i + @"\A\B\C\D\E\F\G\H").ToImmutableArray())
        };
        foreach (var item in badBranches)
            check("metadata derivation refuses " + item.Name, Refuses(() => Metadata.Derive(item.Branches)));
        foreach (var special in new[] { "$", "'", "\"", "`", "|", "/" })
            check("metadata fixed compiler literal refuses " + special, Refuses(() => Metadata.Derive([@"HKCU\Software\App" + special])));
        check("metadata allows exactly32 components in its longest backup path",
            Metadata.Derive([@"HKCU\Software\" + string.Join('\\', Enumerable.Repeat("A", 26))]).Max(item => item.Key.Split('\\').Length) == 32);

        var scope = Metadata.ScopeHash(requirements);
        check("scope identity binds exact ordered paths and leaf ownership classification",
            scope != Metadata.ScopeHash(requirements.Reverse().ToImmutableArray())
            && scope != Metadata.ScopeHash(requirements.Select(item => item.Key == leaf ? item with { BackupLeaf = false } : item).ToImmutableArray()));
        check("scope identity refuses duplicate requirements", Refuses(() => Metadata.ScopeHash([requirements[0], requirements[0]])));
        check("scope identity refuses noncanonical paths", Refuses(() => Metadata.ScopeHash([new(@"HKCU\Software\App", true)])));
        var maximumRequirements = Enumerable.Range(0, 128)
            .Select(i => new Metadata.Requirement(@"HKEY_CURRENT_USER\SOFTWARE\OWNEDMETA" + i, false)).ToImmutableArray();
        check("scope accepts128 paths and refuses the129th before receipt decoding",
            Metadata.ScopeHash(maximumRequirements).Length == 64
            && Refuses(() => Metadata.ScopeHash(maximumRequirements.Add(new(@"HKEY_CURRENT_USER\SOFTWARE\OWNEDMETA128", false)))));

        string Text(string firstState = "A|2|0|0|0|0|0|0")
        {
            var lines = new List<string> { $"AWCM1|{nonce}|{scope}|42|{creation}" };
            for (var i = 0; i < requirements.Length; i++)
                foreach (var view in new[] { "Registry32", "Registry64" }) lines.Add($"{i}|{view}|{firstState}");
            return string.Join("\r\n", lines) + "\r\n";
        }
        static byte[] Bytes(string value) => new byte[] { 255, 254 }.Concat(Encoding.Unicode.GetBytes(value)).ToArray();
        Metadata.Receipt Read(string value) => Metadata.Decode(Bytes(value), requirements, nonce, scope);
        var text = Text(); var baseline = Read(text);
        check("strict receipt decodes the complete path set in both explicit views without value data",
            baseline.ProcessId == 42 && baseline.CreatedFileTime == 133700000000000000UL && baseline.Nonce == nonce && baseline.ScopeSha256 == scope
            && baseline.Rows.Length == requirements.Length * 2
            && baseline.Rows.All(row => row.State == Metadata.State.Absent && row.Subkeys == 0 && row.Values == 0));
        check("both documented missing-key errors are accepted as absent",
            Read(Text("A|3|0|0|0|0|0|0")).Rows.All(row => row.State == Metadata.State.Absent));
        check("regular empty metadata is distinct from absence",
            Read(Text("E|0|2|0|0|0|0|0")).Rows.All(row => row.State == Metadata.State.RegularEmpty));
        check("regular nonempty metadata retains independent subkey and value counts",
            Read(Text("N|0|2|0|0|0|2|3")).Rows.All(row => row.Subkeys == 2 && row.Values == 3));
        check("a native query error is never promoted to a usable baseline",
            Refuses(() => Metadata.RequireBaseline(requirements, Read(Text("X|5|0|0|0|0|0|0")))));

        var malformed = new (string Name, string Text)[]
        {
            ("missing record", text.Replace("0|Registry32|A|2|0|0|0|0|0|0\r\n", "", StringComparison.Ordinal)),
            ("duplicate extra record", text + "0|Registry32|A|2|0|0|0|0|0|0\r\n"),
            ("duplicate view", text.Replace("0|Registry64|", "0|Registry32|", StringComparison.Ordinal)),
            ("unknown view", text.Replace("0|Registry32|", "0|Shared|", StringComparison.Ordinal)),
            ("wrong path index", text.Replace("0|Registry32|", "99|Registry32|", StringComparison.Ordinal)),
            ("wrong invocation nonce", text.Replace(nonce, new string('a', 32), StringComparison.Ordinal)),
            ("wrong scope", text.Replace(scope, new string('0', 64), StringComparison.Ordinal)),
            ("wrong version", text.Replace("AWCM1|", "AWCM2|", StringComparison.Ordinal)),
            ("zero PID", text.Replace("|42|", "|0|", StringComparison.Ordinal)),
            ("PID overflow", text.Replace("|42|", "|4294967296|", StringComparison.Ordinal)),
            ("missing creation identity", text.Replace("|" + creation + "\r\n", "\r\n", StringComparison.Ordinal)),
            ("zero creation identity", text.Replace(creation, "0", StringComparison.Ordinal)),
            ("creation identity overflow", text.Replace(creation, "18446744073709551616", StringComparison.Ordinal)),
            ("negative creation identity", text.Replace(creation, "-1", StringComparison.Ordinal)),
            ("extra field", text.Replace("0|Registry32|A|2|0|0|0|0|0|0", "0|Registry32|A|2|0|0|0|0|0|0|extra", StringComparison.Ordinal)),
            ("LF-only lines", text.Replace("\r\n", "\n", StringComparison.Ordinal)),
            ("unterminated line", text[..^2]), ("NUL", text.Replace("AWCM1", "AWCM1\0", StringComparison.Ordinal)),
            ("unknown state", Text("Q|0|0|0|0|0|0|0")),
            ("error with no actual native failure", Text("X|0|0|0|0|0|0|0")),
            ("absent with success-open", Text("A|0|0|0|0|0|0|0")),
            ("absent with close failure", Text("A|2|0|0|0|5|0|0")),
            ("absent with unperformed type result", Text("A|2|5|0|0|0|0|0")),
            ("absent with unperformed info result", Text("A|2|0|0|5|0|0|0")),
            ("absent with link type", Text("A|2|0|6|0|0|0|0")),
            ("absent with contents", Text("A|2|0|0|0|0|1|0")),
            ("empty with a value", Text("E|0|2|0|0|0|0|1")),
            ("nonempty with zero counts", Text("N|0|2|0|0|0|0|0")),
            ("regular symbolic link", Text("E|0|0|6|0|0|0|0")),
            ("missing type query with residual link type", Text("E|0|2|6|0|0|0|0")),
            ("regular open error", Text("E|5|2|0|0|0|0|0")),
            ("type query error", Text("E|0|5|0|0|0|0|0")),
            ("metadata query error", Text("E|0|2|0|5|0|0|0")),
            ("close error", Text("E|0|2|0|0|5|0|0")),
            ("negative status", Text("E|-1|2|0|0|0|0|0")),
            ("count overflow", Text("N|0|2|0|0|0|0|4294967296"))
        };
        foreach (var item in malformed)
            check("metadata receipt refuses " + item.Name, Refuses(() => Read(item.Text)));
        foreach (var item in new (string Name, byte[] Bytes)[] {
            ("missing receipt", []), ("missing BOM", Encoding.Unicode.GetBytes(text)),
            ("odd byte count", Bytes(text).Concat(new byte[] { 0 }).ToArray()),
            ("wrong endian", new byte[] { 254, 255 }.Concat(Encoding.BigEndianUnicode.GetBytes(text)).ToArray()),
            ("unpaired high UTF16 surrogate", [255, 254, 0, 216]),
            ("unpaired low UTF16 surrogate", [255, 254, 0, 220]),
            ("over64KiB", new byte[65538]) })
            check("metadata receipt refuses " + item.Name, Refuses(() => Metadata.Decode(item.Bytes, requirements, nonce, scope)));
        check("metadata receipt cannot be decoded against another fixed scope",
            Refuses(() => Metadata.Decode(Bytes(text), requirements, nonce, new string('0', 64))));

        Metadata.Receipt Change(Metadata.Receipt receipt, string key, string view, Metadata.State state) => receipt with {
            Rows = receipt.Rows.Select(row => row.Key == key && row.View == view ? row with {
                State = state, OpenError = state == Metadata.State.Absent ? 2 : 0,
                TypeError = state == Metadata.State.Absent ? 0 : 2,
                Values = state == Metadata.State.RegularNonempty ? 1u : 0u
            } : row).ToImmutableArray()
        };
        check("absent backup leaf permits a baseline", !Refuses(() => Metadata.RequireBaseline(requirements, baseline)));
        check("preexisting empty backup leaf refuses before PAL", Refuses(() => Metadata.RequireBaseline(requirements, Change(baseline, leaf, "Registry32", Metadata.State.RegularEmpty))));
        check("preexisting nonempty backup leaf refuses before PAL", Refuses(() => Metadata.RequireBaseline(requirements, Change(baseline, leaf, "Registry64", Metadata.State.RegularNonempty))));
        var ancestor = prefix + @"\KEYS";
        var existingAncestor = Change(baseline, ancestor, "Registry64", Metadata.State.RegularEmpty);
        check("preexisting empty ancestor is observed without being declared owned-created",
            !Refuses(() => Metadata.RequireBaseline(requirements, existingAncestor))
            && !Metadata.RestoredAbsent(requirements, existingAncestor, baseline, ancestor, "Shared"));
        check("preexisting nonempty ancestor cannot receive a cleanup-mask exemption",
            !Metadata.RestoredAbsent(requirements, Change(baseline, ancestor, "Registry32", Metadata.State.RegularNonempty), baseline, ancestor, "Registry32"));
        check("control-mask proof requires absence before and after in both shared views",
            Metadata.RestoredAbsent(requirements, baseline, baseline, leaf, "Shared")
            && !Metadata.RestoredAbsent(requirements, baseline, Change(baseline, leaf, "Registry64", Metadata.State.RegularEmpty), leaf, "Shared"));
        check("primitive single-view absence does not claim global post-validation acceptance",
            Metadata.RestoredAbsent(requirements, baseline, Change(baseline, leaf, "Registry64", Metadata.State.RegularEmpty), leaf, "Registry32"));
        check("unknown views and outside control paths never receive an exemption",
            !Metadata.RestoredAbsent(requirements, baseline, baseline, leaf, "Unknown")
            && !Metadata.RestoredAbsent(requirements, baseline, baseline, leaf + "Child", "Shared")
            && !Metadata.RestoredAbsent(requirements, baseline, baseline, @"HKEY_CURRENT_USER\SOFTWARE\Other", "Shared"));
        check("another operation nonce cannot reuse an absence proof",
            !Metadata.RestoredAbsent(requirements, baseline, baseline with { Nonce = new string('b', 32) }, leaf, "Shared"));
        check("wrong scope receipt refuses even with identical rows",
            Refuses(() => Metadata.RestoredAbsent(requirements, baseline, baseline with { ScopeSha256 = new string('0', 64) }, leaf, "Shared")));
        check("missing or duplicate path/view rows cannot establish a baseline",
            Refuses(() => Metadata.RequireBaseline(requirements, baseline with { Rows = baseline.Rows.RemoveAt(0) }))
            && Refuses(() => Metadata.RequireBaseline(requirements, baseline with { Rows = baseline.Rows.SetItem(1, baseline.Rows[0]) })));
        check("metadata proof requires a positive captured PID and process creation identity",
            Refuses(() => Metadata.RequireBaseline(requirements, baseline with { ProcessId = 0 }))
            && Refuses(() => Metadata.RequireBaseline(requirements, baseline with { CreatedFileTime = 0 })));

        const string root = @"C:\OwnedMetadataFixture\box"; // Strings only; never created or opened.
        var legacy = Metadata.Box(root, []);
        var validation = Metadata.Box(root, [@"HKCU\Software\Vendor\App"]);
        check("data-only validation retains legacy mode while registry validation explicitly selects V2",
            legacy.RegistryDeletionMode == RegistryDeletionMode.LegacyRetained && legacy.RegistryValidationBranches.IsEmpty
            && validation.RegistryDeletionMode == RegistryDeletionMode.PackagedValidationV2
            && validation.RegistryValidationBranches.SequenceEqual(new[] { @"HKEY_CURRENT_USER\SOFTWARE\VENDOR\APP" })
            && legacy.BlockNetworkFiles && validation.BlockNetworkFiles);
        check("canonical boxed scope refuses machine, Classes and PortableApps control branches",
            Refuses(() => Metadata.Box(root, [@"HKLM\Software\App"]))
            && Refuses(() => Metadata.Box(root, [@"HKCU\Software\Classes\App"]))
            && Refuses(() => Metadata.Box(root, [@"HKCU\Software\PortableApps.com\Keys\App"])));
        IsolatedProfileSynthesis Profile(string branch) => new(PortableProfile.PackagingOnly() with {
            Launcher = IniDocument.Parse("[RegistryKeys]\r\nsettings=" + branch + "\r\n") }, [], []);
        var branches = Metadata.AppBranches(Profile(@"HKCU\Software\Synthesized"), Profile(@"HKCU\Software\Original"),
            [new(@"HKCU\Software\SharedValue", "Counter", "REG_DWORD", "Shared", PortabilizationValueDisposition.Persistent, "original inert fixture")]);
        check("validation scope preserves actual hooks, retained restoration profile and exact-value branches",
            branches.SequenceEqual(new[] { @"HKEY_CURRENT_USER\SOFTWARE\ORIGINAL", @"HKEY_CURRENT_USER\SOFTWARE\SHAREDVALUE", @"HKEY_CURRENT_USER\SOFTWARE\SYNTHESIZED" }));

        // Activation follows operations the generated launcher will actually
        // execute. Retained baseline rules alone must not turn native mode V2.
        var noRegistry = new IsolatedProfileSynthesis(PortableProfile.PackagingOnly(), [], []);
        var nativeConfigured = noRegistry with { Profile = noRegistry.Profile with {
            Launcher = IniDocument.Parse("[Environment]\r\nAPPWRAP_AUTONOMY_CONFIG=%PAL:DataDir%\\settings\\settings.ini\r\n") } };
        var actualHooks = Profile(@"HKCU\Software\ActualHooks");
        var retainedHooks = Profile(@"HKCU\Software\RetainedHooks");
        PortabilizationValueRule[] valueRules = [new(@"HKCU\Software\ValueOwner", "Counter", "REG_DWORD", "Shared",
            PortabilizationValueDisposition.Persistent, "original inert exact-value fixture")];
        var nativeWithRetained = Metadata.Box(root, nativeConfigured, retainedHooks, null);
        check("native environment with retained-only RegistryKeys keeps legacy deletion semantics",
            !Metadata.Active(nativeConfigured, null) && nativeWithRetained.RegistryDeletionMode == RegistryDeletionMode.LegacyRetained
            && nativeWithRetained.RegistryValidationBranches.IsEmpty);
        var activeBox = Metadata.Box(root, actualHooks, null, null);
        check("actual RegistryKeys hooks explicitly activate packaged V2",
            Metadata.Active(actualHooks, null) && activeBox.RegistryDeletionMode == RegistryDeletionMode.PackagedValidationV2
            && activeBox.RegistryValidationBranches.SequenceEqual(new[] { @"HKEY_CURRENT_USER\SOFTWARE\ACTUALHOOKS" }));
        var nativeWithValue = Metadata.Box(root, nativeConfigured, retainedHooks, valueRules);
        check("native configuration with actual exact-value rules activates V2 with retained and value scope",
            Metadata.Active(nativeConfigured, valueRules) && nativeWithValue.RegistryDeletionMode == RegistryDeletionMode.PackagedValidationV2
            && nativeWithValue.RegistryValidationBranches.SequenceEqual(new[] {
                @"HKEY_CURRENT_USER\SOFTWARE\RETAINEDHOOKS", @"HKEY_CURRENT_USER\SOFTWARE\VALUEOWNER" }));
        var emptyBox = Metadata.Box(root, noRegistry, null, []);
        check("zero actual registry operations preserve the legacy data-only box",
            !Metadata.Active(noRegistry, []) && emptyBox.RegistryDeletionMode == RegistryDeletionMode.LegacyRetained
            && emptyBox.RegistryValidationBranches.IsEmpty);
        var completeScope = Metadata.Box(root, actualHooks, retainedHooks, valueRules);
        check("active V2 scope retains every actual, baseline and exact-value branch",
            completeScope.RegistryValidationBranches.SequenceEqual(new[] {
                @"HKEY_CURRENT_USER\SOFTWARE\ACTUALHOOKS", @"HKEY_CURRENT_USER\SOFTWARE\RETAINEDHOOKS", @"HKEY_CURRENT_USER\SOFTWARE\VALUEOWNER" }));
        var labelledNative = actualHooks with {
            Findings = [new PortabilizationDecision("NativeConfiguration", "An inert label is not an activation override.", false)] };
        check("a native strategy label cannot disable actual registry hooks",
            Metadata.Active(labelledNative, null)
            && Metadata.Box(root, labelledNative, null, null).RegistryDeletionMode == RegistryDeletionMode.PackagedValidationV2);
        // Receipt alone deliberately has no lease/root/phase authority. Those
        // bindings belong to the coordinator's issued checkpoint/probe context.
    }
}
