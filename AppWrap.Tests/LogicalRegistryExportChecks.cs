using System.Text;
using AppWrap.Build.Audit;

/// <summary>Original inert logical-export grammar/equality cases. No registry or vendor calls.</summary>
internal static class LogicalRegistryExportChecks
{
    private const string Root = @"HKCU\Software\OriginalLogicalFixture";
    private const string FullRoot = @"HKEY_CURRENT_USER\SOFTWARE\ORIGINALLOGICALFIXTURE";
    private const string Header = "Windows Registry Editor Version 5.00\r\n\r\n";
    internal static void Run(Action<string, bool> check)
    {
        static byte[] Bytes(string text) => [255, 254, .. new UnicodeEncoding(false, false, true).GetBytes(text)];
        static string Document(params string[] lines) => Header + string.Join("\r\n", lines) + "\r\n";
        static string Key(string key = Root) => "[" + key + "]";
        static string Sz(string name, string data) => '"' + Escape(name) + "\"=\"" + Escape(data) + '"';
        static string Escape(string value) => value.Replace("\\", "\\\\", StringComparison.Ordinal).Replace("\"", "\\\"", StringComparison.Ordinal);
        static LogicalRegistryExport.Snapshot Parse(string text) => LogicalRegistryExport.Decode(Bytes(text), Root);
        static bool Refuses(byte[] bytes, string branch = Root)
        { try { LogicalRegistryExport.Decode(bytes, branch); return false; } catch (InvalidDataException) { return true; } }
        const string sentinelName = "OriginalSentinel", sentinel = "exact-é-Ж-界-🙂";
        var originalText = Document(Key(), Sz(sentinelName, sentinel), "@=\"default\"", Sz("@", "named at"), Sz("empty", ""),
            Sz("quote\\name\"", "C:\\quoted\" é🙂"), "\"Number\"=dword:ffffffff", Key(Root + "\\Empty"), Key(Root + "\\Nested"), Sz("child", "data"));
        var original = Parse(originalText);
        var reordered = Parse(Document(Key(Root.ToLowerInvariant()), "\"number\"=DWORD:FFFFFFFF", Sz("quote\\name\"", "C:\\quoted\" é🙂"), Sz("empty", ""),
            Sz("@", "named at"), "@=\"default\"", Sz(sentinelName.ToLowerInvariant(), sentinel), Key(Root + "\\Nested"), Sz("CHILD", "data"), Key(Root + "\\Empty")));
        check("typed logical export preserves Unicode, empty and default values, escaped names and complete empty/nested key identities",
            original.Keys.Length == 3 && original.Values.Length == 7
            && original.Values.Any(v => v.Name == "" && v.Kind == "REG_SZ" && v.Text == "default")
            && original.Values.Any(v => v.Name == "@" && v.Text == "named at")
            && original.Values.Any(v => v.Name == "EMPTY" && v.Text == "")
            && original.Values.Any(v => v.Name == "NUMBER" && v.Dword == uint.MaxValue && v.Text == null)
            && original.Values.Any(v => v.Name == "QUOTE\\NAME\"" && v.Text == "C:\\quoted\" é🙂"));
        check("complete logical identity is order-independent and key/name-case-insensitive while typed data remains exact",
            LogicalRegistryExport.Branch(Root.ToLowerInvariant()) == FullRoot
            && LogicalRegistryExport.Restored(original, reordered, sentinelName, sentinel));
        var childOnlyBefore = Parse(Document(Key(), Key(Root + "\\Child"), Sz(sentinelName, sentinel)));
        var childOnlyAfter = Parse(Document(Key(), Key(Root + "\\Child"), Sz(sentinelName, sentinel)));
        check("identical branches with a sentinel only in a child do not prove restoration at the issued root",
            childOnlyBefore.AuthorizedBranch == FullRoot && childOnlyBefore.Keys.Contains(FullRoot)
            && childOnlyBefore.Values.All(value => value.Key != FullRoot)
            && !LogicalRegistryExport.Restored(childOnlyBefore, childOnlyAfter, sentinelName, sentinel));
        check("equal key/value data cannot cross an issued-branch identity boundary",
            !LogicalRegistryExport.Restored(original, original with { AuthorizedBranch = FullRoot + "\\Child" }, sentinelName, sentinel)
            && !LogicalRegistryExport.Restored(original with { AuthorizedBranch = "" }, original with { AuthorizedBranch = "" }, sentinelName, sentinel));
        var baseline = Parse(Document(Key(), Sz(sentinelName, sentinel), "@=\"default\"", "\"Number\"=dword:00000001", Sz("neighbor", "keep"), Key(Root + "\\Empty")));
        var variants = new Dictionary<string, string>
        {
            ["missing empty key"] = Document(Key(), Sz(sentinelName, sentinel), "@=\"default\"", "\"Number\"=dword:00000001", Sz("neighbor", "keep")),
            ["missing default value"] = Document(Key(), Sz(sentinelName, sentinel), "\"Number\"=dword:00000001", Sz("neighbor", "keep"), Key(Root + "\\Empty")),
            ["changed default data"] = Document(Key(), Sz(sentinelName, sentinel), "@=\"changed\"", "\"Number\"=dword:00000001", Sz("neighbor", "keep"), Key(Root + "\\Empty")),
            ["numeric-looking string is not DWORD"] = Document(Key(), Sz(sentinelName, sentinel), "@=\"default\"", Sz("Number", "00000001"), Sz("neighbor", "keep"), Key(Root + "\\Empty")),
            ["changed DWORD"] = Document(Key(), Sz(sentinelName, sentinel), "@=\"default\"", "\"Number\"=dword:00000002", Sz("neighbor", "keep"), Key(Root + "\\Empty")),
            ["changed neighbor"] = Document(Key(), Sz(sentinelName, sentinel), "@=\"default\"", "\"Number\"=dword:00000001", Sz("neighbor", "lost"), Key(Root + "\\Empty")),
            ["unexpected LaunchCount"] = Document(Key(), Sz(sentinelName, sentinel), "@=\"default\"", "\"Number\"=dword:00000001", Sz("neighbor", "keep"), "\"LaunchCount\"=dword:00000001", Key(Root + "\\Empty")),
            ["changed sentinel"] = Document(Key(), Sz(sentinelName, sentinel + "x"), "@=\"default\"", "\"Number\"=dword:00000001", Sz("neighbor", "keep"), Key(Root + "\\Empty"))
        };
        foreach (var item in variants)
            check("an intact sentinel alone never waives exact branch restoration: " + item.Key, !LogicalRegistryExport.Restored(baseline, Parse(item.Value), sentinelName, sentinel));
        check("equal complete branches still require the exact expected sentinel name and string data",
            !LogicalRegistryExport.Restored(baseline, baseline, "missing", sentinel) && !LogicalRegistryExport.Restored(baseline, baseline, sentinelName, sentinel + "x"));

        var invalidDocuments = new Dictionary<string, string>
        {
            ["case-colliding key"] = Document(Key(), Key(Root.ToLowerInvariant())),
            ["case-colliding value"] = Document(Key(), Sz("same", "one"), Sz("SAME", "two")),
            ["default and quoted empty collision"] = Document(Key(), "@=\"one\"", "\"\"=\"two\""),
            ["outside prefix-lookalike key"] = Document(Key(), Key(Root + "Other")),
            ["foreign hive"] = Document(Key(), "[HKEY_LOCAL_MACHINE\\SOFTWARE\\OriginalLogicalFixture]"),
            ["missing root"] = Document(Key(Root + "\\Child")),
            ["value before key"] = Document(Sz("value", "one"), Key()),
            ["key deletion directive"] = Document(Key(), "[-" + Root + "\\Child]"),
            ["value deletion directive"] = Document(Key(), "\"value\"=-"),
            ["unsupported binary"] = Document(Key(), "\"value\"=hex:00,01"),
            ["unsupported expand string"] = Document(Key(), "\"value\"=hex(2):00,00"),
            ["unsupported escape"] = Document(Key(), "\"value\"=\"bad\\q\""),
            ["unterminated literal"] = Document(Key(), "\"value\"=\"unfinished"),
            ["trailing string syntax"] = Document(Key(), "\"value\"=\"one\" extra"),
            ["short DWORD"] = Document(Key(), "\"value\"=dword:1"),
            ["overflow DWORD"] = Document(Key(), "\"value\"=dword:100000000"),
            ["nonhex DWORD"] = Document(Key(), "\"value\"=dword:0000000g"),
            ["NUL data"] = Document(Key(), Sz("value", "a\0b")),
            ["missing header"] = Key() + "\r\n",
            ["partial EOF"] = (Header + Key()),
            ["LF line boundary"] = originalText.Replace("\r\n", "\n", StringComparison.Ordinal),
            ["oversized name"] = Document(Key(), Sz(new string('n', 1025), "x")),
            ["oversized string"] = Document(Key(), Sz("value", new string('x', 4097))),
            ["oversized physical line"] = Document(Key(), Sz("value", new string('x', 8193)))
        };
        foreach (var item in invalidDocuments) check("closed logical export refuses " + item.Key, Refuses(Bytes(item.Value)));
        var validBytes = Bytes(originalText);
        var loneSurrogate = Bytes(Document(Key(), Sz("value", "ok"))); loneSurrogate[^6] = 0; loneSurrogate[^5] = 0xd8;
        check("malformed, odd-length and noncanonical encodings cannot become partial snapshots",
            Refuses(validBytes[..^1]) && Refuses(validBytes[2..]) && Refuses([254, 255, .. validBytes[2..]]) && Refuses(loneSurrogate));
        foreach (var branch in new[] { @"HKLM\Software\Other", @"HKCU\Software\\Other", @"HKCU\Software\" + new string('x', 257), "HKCU\\Software\\bad\0key" })
            check("issued branch scope refuses malformed or foreign identity", Refuses(validBytes, branch));

        var maxName = Parse(Document(Key(), Sz(new string('n', 1024), "x")));
        var maxString = Parse(Document(Key(), Sz("value", new string('x', 4096))));
        check("literal limits accept exactly 1024 name and 4096 string units without truncation", maxName.Values[0].Name.Length == 1024 && maxString.Values[0].Text!.Length == 4096);
        var keys128 = Enumerable.Range(0, 127).Select(i => Key(Root + "\\K" + i)).Prepend(Key()).ToArray();
        check("key budget accepts128 and refuses129 complete keys", Parse(Document(keys128)).Keys.Length == 128 && Refuses(Bytes(Document([.. keys128, Key(Root + "\\overflow")]))));
        var values2048 = Enumerable.Range(0, 2048).Select(i => Sz("N" + i, "x")).Prepend(Key()).ToArray();
        check("value budget accepts2048 and refuses2049 typed values", Parse(Document(values2048)).Values.Length == 2048 && Refuses(Bytes(Document([.. values2048, Sz("overflow", "x")]))));
        var depth32 = Root + string.Concat(Enumerable.Repeat("\\a", 29)); // Root has three components.
        check("registry path depth is bounded without inventing a flattened alias", Parse(Document(Key(), Key(depth32))).Keys.Length == 2 && Refuses(Bytes(Document(Key(), Key(depth32 + "\\a")))));
        check("line-count and byte budgets refuse incomplete oversized exports",
            Refuses(Bytes(Header + Key() + "\r\n" + string.Concat(Enumerable.Repeat("\r\n", 4096))))
            && Refuses(new byte[LogicalRegistryExport.MaximumBytes + 2]));
    }
}
