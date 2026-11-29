using System.Reflection;
using System.Text;
using AppWrap.Build.Pipeline;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;

/// <summary>Original pure alias grammar/accounting/mapping fixtures; no hive or link target is opened.</summary>
internal static class KnownRegistryAliasChecks
{
    public static void Run(Action<string, bool> check)
    {
        var type = typeof(SandboxieProvider).Assembly.GetType("AppWrap.Build.Pipeline.SandboxRegistryCapture", true)!;
        const BindingFlags flags = BindingFlags.NonPublic | BindingFlags.Static;
        MethodInfo Method(string name) => type.GetMethod(name, flags) ?? throw new MissingMethodException(name);
        var alias = Method("IsKnownClassesAlias");
        var charge = Method("ChargeAliasMetadata");
        var logical = Method("LogicalKey");
        var view = Method("RegistryViewForLogicalKey");
        var deduplicate = Method("DeduplicateRegistryValues");
        const string root = @"\Registry\User\AppWrap_AW_0123456789abcdef0123456789abc";
        const string leaf = @"user\current\software\classes";
        var target = root + @"\user\current_classes";
        bool Accept(string path, string ownedRoot, byte[] bytes, uint kind = 6, uint children = 0, uint values = 1) =>
            (bool)alias.Invoke(null, [path, ownedRoot, kind, bytes, children, values])!;
        byte[] Bytes(string value) => Encoding.Unicode.GetBytes(value);
        check("known Classes alias accepts exact counted current-root target without terminal NUL", Accept(leaf, root, Bytes(target)));
        check("known Classes alias comparison is ordinal case insensitive", Accept(leaf.ToUpperInvariant(), root.ToUpperInvariant(), Bytes(target.ToUpperInvariant())));
        foreach (var path in new[] { @"user\current\software\classes2", @"user\current_classes", @"user\other\software\classes", @"machine\software\classes", leaf + @"\nested", " " + leaf, leaf.Replace('\\', '/') })
            check("other link source is not the known alias: " + path, !Accept(path, root, Bytes(target)));
        foreach (var wrong in new[] { target + "\\extra", target + " ", " " + target, target + "\0", target.Replace("current_classes", "current"), target.Replace("0123456789abc", "0123456789abd"), @"\Registry\User\S-1-5-21-other\Software\Classes", root + @"\user\current\software\classes", root + @"\user\..\current_classes", "%ROOT%\\user\\current_classes" })
            check("alias cannot normalize, follow or accept another counted target", !Accept(leaf, root, Bytes(wrong)));
        foreach (var wrongRoot in new[] { "", root + "\\", root.Replace("AW_", "OTHER_"), root[..^1], root + "0", root[..^1] + "g", root.Replace("\\Registry", "\\Other") })
            check("alias expected target requires a canonical issued-root shape", !Accept(leaf, wrongRoot, Bytes(wrongRoot + @"\user\current_classes")));
        check("alias refuses app data/subkeys or a non-link value", !Accept(leaf, root, Bytes(target), children: 1) && !Accept(leaf, root, Bytes(target), values: 2) && !Accept(leaf, root, Bytes(target), values: 0) && !Accept(leaf, root, Bytes(target), kind: 1));
        check("alias refuses malformed UTF16 and BOM", !Accept(leaf, root, [0x00]) && !Accept(leaf, root, [0x00, 0xD8]) && !Accept(leaf, root, Encoding.Unicode.GetPreamble().Concat(Bytes(target)).ToArray()));
        check("alias refuses empty, oversized and changed-read byte arrays", !Accept(leaf, root, []) && !Accept(leaf, root, new byte[8194]) && !Accept(leaf, root, Bytes(target)[..^2]));
        (int Count, long Bytes) Charge(uint length, int count, long total, PortabilizationLimits? limits = null)
        {
            object[] args = [length, limits ?? new PortabilizationLimits(), count, total];
            charge.Invoke(null, args);
            return ((int)args[2], (long)args[3]);
        }
        bool Refuses(uint length, int count = 0, long total = 0, PortabilizationLimits? limits = null)
        {
            try { Charge(length, count, total, limits); return false; }
            catch (TargetInvocationException error) when (error.InnerException is IOException) { return true; }
        }
        check("alias metadata consumes value and byte budgets even though not exported", Charge((uint)Bytes(target).Length, 3, 12) == (4, 12L + Bytes(target).Length));
        check("alias metadata permits exact aggregate and value boundaries", Charge(2, 0, 32L * 1024 * 1024 - 2, new(MaxRegistryValues: 1)) == (1, 32L * 1024 * 1024));
        check("alias metadata refuses invalid lengths and resource overflow", new uint[] { 0, 1, 3, 8193, 8194, uint.MaxValue }.All(length => Refuses(length)) && Refuses(2, limits: new(MaxRegistryValues: 0)) && Refuses(2, int.MaxValue) && Refuses(2, total: long.MaxValue) && Refuses(2, total: 32L * 1024 * 1024 - 1));
        string? Map(string path, string? sid = "S-1-5-21-123") => (string?)logical.Invoke(null, [path, sid]);
        check("physical Classes subtree maps once onto current-user logical Classes", Map(@"user\current_classes") == @"HKCU\Software\Classes" && Map(@"USER\CURRENT_CLASSES\Fixture\Child") == @"HKCU\Software\Classes\Fixture\Child");
        check("similar physical prefixes and missing current-user identity remain unmapped", Map(@"user\current_classes_other") == null && Map(@"user\other_classes") == null && Map(@"user\current_classes", null) == null);
        check("physical Classes view remains explicitly Unknown", (string?)view.Invoke(null, [Map(@"user\current_classes\CLSID")]) == "Unknown");
        IReadOnlyList<SandboxCapturedRegistryValue> Dedup(params SandboxCapturedRegistryValue[] values) => (IReadOnlyList<SandboxCapturedRegistryValue>)deduplicate.Invoke(null, [values])!;
        var value = new SandboxCapturedRegistryValue(@"HKCU\Software\Classes\Fixture", "Setting", "Binary", new byte[] { 1, 2 }, "Unknown");
        check("duplicate logical alias values retain exact physical data once", Dedup(value, value with { LogicalKeyPath = value.LogicalKeyPath.ToUpperInvariant(), Name = "SETTING", Data = new byte[] { 1, 2 } }).Count == 1);
        check("different value names/views remain distinct", Dedup(value, value with { Name = "Neighbor" }, value with { View = "Registry32" }).Count == 3);
        var strings = value with { Kind = "MultiString", Data = new[] { "one", "two" } };
        check("typed multisz and scalar duplicate data are retained once", Dedup(strings, strings with { Data = new[] { "one", "two" } }).Count == 1 && Dedup(value with { Kind = "DWord", Data = 3u }, value with { Kind = "DWord", Data = 3u }).Count == 1);
        foreach (var conflict in new[] { value with { Data = new byte[] { 1, 3 } }, value with { Kind = "String", Data = "different" }, value with { DeletionState = "Deleted" } })
        {
            bool refused = false;
            try { Dedup(value, conflict); }
            catch (TargetInvocationException error) when (error.InnerException is IOException) { refused = true; }
            check("conflicting physical aliases cannot silently discard typed content or deletion state", refused);
        }
    }
}
