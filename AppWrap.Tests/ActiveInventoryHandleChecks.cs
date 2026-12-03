using System.Buffers.Binary;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.Audit;

/// <summary>Original bounded metadata fixtures; no Sandboxie, payload, installer or inspected DLL is loaded.</summary>
internal static class ActiveInventoryHandleChecks
{
    private static byte[] Record(string name, long length = 0, FileAttributes attributes = FileAttributes.Normal, int padding = 0)
    {
        var nameBytes = Encoding.Unicode.GetBytes(name);
        var bytes = new byte[checked(68 + nameBytes.Length + padding)];
        BinaryPrimitives.WriteInt64LittleEndian(bytes.AsSpan(40), length);
        BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(56), (uint)attributes);
        BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(60), (uint)nameBytes.Length);
        nameBytes.CopyTo(bytes, 68);
        return bytes;
    }

    private static bool Refuses(Action action)
    {
        try { action(); return false; }
        catch (Exception error) when (error is IOException or InvalidDataException or UnauthorizedAccessException or Win32Exception or UserInputException) { return true; }
    }

    internal static void Run(Action<string, bool> check)
    {
        var one = PortabilizationSandboxNative.DecodeDirectoryInventory(Record("one", 123));
        check("handle inventory decodes filename at offset68 and signed EOF at40", one.Count == 1 && one[0].Name == "one" && one[0].Length == 123);
        var first = Record("a", 7, padding: 2); // 72 bytes, next record is 8-byte aligned.
        BinaryPrimitives.WriteUInt32LittleEndian(first, (uint)first.Length);
        var second = Record("b", 9);
        var chain = first.Concat(second).ToArray();
        var pair = PortabilizationSandboxNative.DecodeDirectoryInventory(chain);
        check("handle inventory follows relative aligned record offsets", pair.Count == 2 && pair[0].Name == "a" && pair[1].Name == "b" && pair.Sum(x => x.Length) == 16);
        var boundary = Record("a", 1, padding: 65536 - 70);
        check("terminal record within exact64KiB buffer remains bounded", PortabilizationSandboxNative.DecodeDirectoryInventory(boundary).Count == 1);
        check("short header refuses", Refuses(() => PortabilizationSandboxNative.DecodeDirectoryInventory(new byte[67])));
        check("oversized native buffer refuses", Refuses(() => PortabilizationSandboxNative.DecodeDirectoryInventory(new byte[65537])));
        foreach (uint size in new uint[] { 0, 1, 3, uint.MaxValue, 1000 })
        {
            var bad = Record("one"); BinaryPrimitives.WriteUInt32LittleEndian(bad.AsSpan(60), size);
            check("invalid filename byte length refuses " + size, Refuses(() => PortabilizationSandboxNative.DecodeDirectoryInventory(bad)));
        }
        foreach (uint next in new uint[] { 8, 68, 71, 73, uint.MaxValue })
        {
            var bad = chain.ToArray(); BinaryPrimitives.WriteUInt32LittleEndian(bad, next);
            check("invalid next-record boundary refuses " + next, Refuses(() => PortabilizationSandboxNative.DecodeDirectoryInventory(bad)));
        }
        var crossesNext = chain.ToArray(); BinaryPrimitives.WriteUInt32LittleEndian(crossesNext.AsSpan(60), 8);
        check("name cannot extend into next record", Refuses(() => PortabilizationSandboxNative.DecodeDirectoryInventory(crossesNext)));
        foreach (string leaf in new[] { "a/b", "a\\b", "a:b", "a\0b", "a.", "a ", "...", "CON", "nul.txt", "PRN", "AUX.dat", "COM1", "LPT9.log", "COM¹.txt", "COM²", "COM³", "LPT¹", "LPT².txt", "LPT³" })
            check("pure filename policy refuses ambiguous leaf " + leaf.Replace('\0', '?'), Refuses(() => PortabilizationSandboxNative.DecodeDirectoryInventory(Record(leaf))));
        var invalidUnicode = Record("x"); invalidUnicode[68] = 0; invalidUnicode[69] = 0xd8;
        check("unpaired UTF16 surrogate refuses", Refuses(() => PortabilizationSandboxNative.DecodeDirectoryInventory(invalidUnicode)));
        check("negative EOF refuses", Refuses(() => PortabilizationSandboxNative.DecodeDirectoryInventory(Record("bad", -1))));
        check("reparse entry refuses", Refuses(() => PortabilizationSandboxNative.DecodeDirectoryInventory(Record("link", 0, FileAttributes.ReparsePoint))));
        check("literal dot records remain visible to accounting", PortabilizationSandboxNative.DecodeDirectoryInventory(Record(".", 0, FileAttributes.Directory))[0].Name == "."
            && PortabilizationSandboxNative.DecodeDirectoryInventory(Record("..", 0, FileAttributes.Directory))[0].Name == "..");
        check("strict valid Unicode leaf preserves characters", PortabilizationSandboxNative.DecodeDirectoryInventory(Record("日本語-😀.dat"))[0].Name == "日本語-😀.dat");
        check("255-unit leaf remains bounded", PortabilizationSandboxNative.DecodeDirectoryInventory(Record(new string('a', 255))).Count == 1);
        check("256-unit leaf refuses", Refuses(() => PortabilizationSandboxNative.DecodeDirectoryInventory(Record(new string('a', 256)))));
        using (var cancel = new CancellationTokenSource())
        {
            cancel.Cancel(); bool correct = false;
            try { _ = PortabilizationSandboxNative.DecodeDirectoryInventory(chain, cancel.Token); }
            catch (OperationCanceledException error) { correct = error.CancellationToken == cancel.Token; }
            check("pure parser preserves original cancellation token", correct);
        }

        if (!OperatingSystem.IsWindows()) throw new PlatformNotSupportedException("Original owned-directory fixtures require Windows.");
        var parent = Path.Combine(Path.GetTempPath(), "AppWrap.HandleInventory." + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(parent);
        string Root(string label) { string root = Path.Combine(parent, label); Directory.CreateDirectory(root); return root; }
        var limits = new PortabilizationLimits();
        try
        {
            var empty = Root("empty"); int emptyQueries = 0;
            using (var handle = PortabilizationSandboxNative.PinDirectory(empty, false))
            {
                var entries = PortabilizationSandboxNative.ReadDirectoryInventory(handle, empty, empty, default, () => emptyQueries++).ToArray();
                check("actual native empty directory terminates without fabricated files", entries.All(x => x.Name is "." or "..") && emptyQueries > 0);
                int calls = 0; var classes = new List<int>(); bool sameHandle = true;
                bool Query(SafeFileHandle observed, int informationClass, nint buffer, uint bytes, out int error)
                {
                    sameHandle &= observed.DangerousGetHandle() == handle.DangerousGetHandle(); classes.Add(informationClass);
                    if (calls++ == 0) { Marshal.Copy(Record("fixed", 17), 0, buffer, 78); error = 0; return true; }
                    error = 18; return false;
                }
                var synthetic = PortabilizationSandboxNative.ReadDirectoryInventory(handle, empty, empty, default, () => { }, query: Query).ToArray();
                check("same held handle uses restart15 then continuation14 and native18 ends", sameHandle && classes.SequenceEqual(new[] { 15, 14 }) && synthetic.Length == 1 && synthetic[0].Length == 17);
                foreach (int code in new[] { 0, 2, 3, 5, 32, 87, 303 })
                {
                    bool Fail(SafeFileHandle h, int kind, nint buffer, uint bytes, out int error)
                    { Marshal.Copy(Record("ignored", 500), 0, buffer, 82); error = code; return false; }
                    check("failed query never parses data or swallows native" + code, Refuses(() => PortabilizationSandboxNative.ReadDirectoryInventory(handle, empty, empty, default, () => { }, query: Fail).ToArray()));
                }
                bool End(SafeFileHandle h, int kind, nint buffer, uint bytes, out int error)
                { Marshal.Copy(Record("not-returned", 200), 0, buffer, 92); error = 18; return false; }
                check("native18 never promotes failed-call buffer into an entry", !PortabilizationSandboxNative.ReadDirectoryInventory(handle, empty, empty, default, () => { }, query: End).Any());
                using (var queryCancel = new CancellationTokenSource())
                {
                    bool queryRan = false, sameToken = false;
                    bool Never(SafeFileHandle h, int kind, nint buffer, uint bytes, out int error) { queryRan = true; error = 18; return false; }
                    try { _ = PortabilizationSandboxNative.ReadDirectoryInventory(handle, empty, empty, queryCancel.Token, () => { }, () => queryCancel.Cancel(), Never).ToArray(); }
                    catch (OperationCanceledException error) { sameToken = error.CancellationToken == queryCancel.Token; }
                    check("cancellation at query boundary prevents native dispatch", sameToken && !queryRan);
                }
                int repeat = 0;
                bool Repeat(SafeFileHandle h, int kind, nint buffer, uint bytes, out int error)
                { Marshal.Copy(Record(".", 0, FileAttributes.Directory), 0, buffer, 70); error = 0; return true; }
                check("every successful dot-only batch charges finite caller query cap", Refuses(() => PortabilizationSandboxNative.ReadDirectoryInventory(handle, empty, empty, default,
                    () => { if (++repeat > 3) throw new IOException("Original finite query fixture"); }, query: Repeat).ToArray()) && repeat == 4);
            }

            var many = Root("multibatch"); const int expectedFiles = 1500;
            for (int i = 0; i < expectedFiles; i++) File.WriteAllBytes(Path.Combine(many, "entry-" + i.ToString("D4") + ".dat"), [(byte)i]);
            int batches = 0;
            using (var handle = PortabilizationSandboxNative.PinDirectory(many, false))
            {
                var entries = PortabilizationSandboxNative.ReadDirectoryInventory(handle, many, many, default, () => batches++).Where(x => x.Name is not ("." or "..")).ToArray();
                check("actual native multibatch preserves every known filename and EOF", batches > 2 && entries.Length == expectedFiles && entries.Select(x => x.Name).Distinct(StringComparer.Ordinal).Count() == expectedFiles
                    && entries.All(x => x.Length == 1 && x.Name.StartsWith("entry-", StringComparison.Ordinal)));
            }
            SandboxieProvider.EnforceActiveInventoryBudget(many, limits, default);
            check("metadata walk accounts actual multibatch files", true);
            check("active file count cap refuses actual excess", Refuses(() => SandboxieProvider.EnforceActiveInventoryBudget(many, limits with { MaxFiles = 1 }, default)));
            var bytesRoot = Root("bytes"); File.WriteAllBytes(Path.Combine(bytesRoot, "eight"), new byte[8]);
            check("active byte cap uses sampled EOF and subtraction bounds", Refuses(() => SandboxieProvider.EnforceActiveInventoryBudget(bytesRoot, limits with { MaxCaptureBytes = 7 }, default)));
            check("decoder preserves maximum positive signed EOF without truncation", PortabilizationSandboxNative.DecodeDirectoryInventory(Record("huge", long.MaxValue))[0].Length == long.MaxValue);
            var singleRoot = Root("single-file-budget"); File.WriteAllText(Path.Combine(singleRoot, "one"), "a");
            SandboxieProvider.EnforceActiveInventoryBudget(singleRoot, limits with { MaxFiles = 1 }, default);
            check("MaxFiles1 counts one real file rather than charging dot entries as real discoveries", true);
            File.WriteAllText(Path.Combine(singleRoot, "two"), "b");
            check("MaxFiles1 still refuses second real file", Refuses(() => SandboxieProvider.EnforceActiveInventoryBudget(singleRoot, limits with { MaxFiles = 1 }, default)));
            var depthRoot = Root("depth"); Directory.CreateDirectory(Path.Combine(depthRoot, "a", "b"));
            check("active depth cap remains enforced", Refuses(() => SandboxieProvider.EnforceActiveInventoryBudget(depthRoot, limits with { MaxDepth = 1 }, default)));
            check("missing owner root remains failure", Refuses(() => SandboxieProvider.EnforceActiveInventoryBudget(Path.Combine(parent, "absent"), limits, default)));
            var disappearRoot = Root("queued-disappearance"); var disappearing = Path.Combine(disappearRoot, "gone"); Directory.CreateDirectory(disappearing);
            File.WriteAllText(Path.Combine(disappearRoot, "survivor"), "kept"); bool disappeared = false;
            SandboxieProvider.EnforceActiveInventoryBudget(disappearRoot, limits, default, beforeDirectoryPin: (path, depth) =>
            { if (depth == 1) { Directory.Delete(path); disappeared = true; } });
            check("active handle walk retains exact queued descendant disappearance2or3 handling", disappeared && File.Exists(Path.Combine(disappearRoot, "survivor")));
            var lostRoot = Root("root-loss"); bool rootRemoved = false;
            check("root loss before mandatory pin never becomes empty success", Refuses(() => SandboxieProvider.EnforceActiveInventoryBudget(lostRoot, limits, default,
                beforeDirectoryPin: (path, depth) => { if (depth == 0) { Directory.Delete(path); rootRemoved = true; } })) && rootRemoved);

            var concurrent = Root("delete-compatible"); var child = Path.Combine(concurrent, "child"); Directory.CreateDirectory(child); File.WriteAllText(Path.Combine(child, "one"), "owned");
            using (var deleteAccess = CreateFileW(child, 0x10080, 7, 0, 3, 0x02200000, 0))
            {
                if (deleteAccess.IsInvalid) throw new Win32Exception(Marshal.GetLastPInvokeError(), "Original DELETE-access directory fixture failed.");
                SandboxieProvider.EnforceActiveInventoryBudget(concurrent, limits, default);
                check("active child enumeration permits an existing DELETE-access handle", true);
                check("quiescent no-delete directory pin still refuses incompatible DELETE sharing", Refuses(() => { using var pin = PortabilizationSandboxNative.PinDirectory(child, true); }));
            }
            bool rootMoveDenied = false;
            SandboxieProvider.EnforceActiveInventoryBudget(concurrent, limits, default, afterDirectoryPin: (path, depth) =>
            {
                if (depth != 0) return;
                try { Directory.Move(path, path + "-moved"); }
                catch (IOException) { rootMoveDenied = true; }
            });
            check("owner root remains no-delete for entire active pass", rootMoveDenied && Directory.Exists(concurrent));
            var renameRoot = Root("rename-refusal"); var renameChild = Path.Combine(renameRoot, "child"); Directory.CreateDirectory(renameChild); bool moved = false;
            bool renameRefused = Refuses(() => SandboxieProvider.EnforceActiveInventoryBudget(renameRoot, limits, default, afterDirectoryPin: (path, depth) =>
            { if (depth == 1) { Directory.Move(path, path + "-renamed"); moved = true; } }));
            check("renamed child held handle cannot be consumed as old in-root identity", moved && renameRefused);
            using (var cancelled = new CancellationTokenSource())
            {
                bool preserved = false;
                try { SandboxieProvider.EnforceActiveInventoryBudget(concurrent, limits, cancelled.Token, afterDirectoryPin: (_, _) => cancelled.Cancel()); }
                catch (OperationCanceledException error) { preserved = error.CancellationToken == cancelled.Token; }
                check("active held-handle cancellation preserves token", preserved);
            }
            Directory.Move(concurrent, concurrent + "-released"); Directory.Move(concurrent + "-released", concurrent);
            check("success and cancellation release owner pins", Directory.Exists(concurrent));
            SandboxieProvider.EnforceActiveInventoryBudget(empty, limits, default); // Warm native path before sampling.
            if (!GetProcessHandleCount(GetCurrentProcess(), out uint before)) throw new Win32Exception(Marshal.GetLastPInvokeError());
            for (int i = 0; i < 20; i++)
            {
                SandboxieProvider.EnforceActiveInventoryBudget(empty, limits, default);
                _ = Refuses(() => SandboxieProvider.EnforceActiveInventoryBudget(bytesRoot, limits with { MaxCaptureBytes = 0 }, default));
            }
            if (!GetProcessHandleCount(GetCurrentProcess(), out uint after)) throw new Win32Exception(Marshal.GetLastPInvokeError());
            check("twenty success/failure loops show no sustained directory handle growth", after <= before + 4);
        }
        finally
        {
            var resolved = Path.GetFullPath(parent);
            if (!resolved.StartsWith(Path.GetFullPath(Path.GetTempPath()), StringComparison.OrdinalIgnoreCase) || !Path.GetFileName(resolved).StartsWith("AppWrap.HandleInventory.", StringComparison.Ordinal))
                throw new IOException("Original fixture cleanup boundary changed.");
            Directory.Delete(resolved, true);
        }
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(string path, uint access, uint share, nint security, uint disposition, uint flags, nint template);
    [DllImport("kernel32.dll")] private static extern nint GetCurrentProcess();
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetProcessHandleCount(nint process, out uint count);
}
