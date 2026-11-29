using System.Runtime.InteropServices;
using System.Text;
using AppWrap.Core;
using AppWrap.Core.TestHarness;

namespace AppWrap.Build.Audit;

/// <summary>
/// The production <see cref="IRegistrySnapshotProvider"/>: enumerates the
/// requested registry roots through advapi32 (RegOpenKeyEx / RegEnumKeyEx /
/// RegEnumValue / RegQueryValueEx), read-only, no impersonation and no
/// writes. Unreadable keys, depth limits, enumeration failures and aggregate
/// resource limits produce coverage issues. Bounds: 12 levels, 500,000 values,
/// 50,000 keys, a conservative 32 MiB retained-byte budget and 256 detailed issues.
/// Windows-only at runtime; on other platforms it throws. Runtime behavior
/// on Windows is Unverified.
/// </summary>
public sealed class WindowsRegistrySnapshotProvider : IRegistrySnapshotProvider
{
    private const int MaxDepth = 12;
    private const int MaxValues = 500_000;
    private const int MaxKeys = 50_000;
    private const long MaxCaptureBytes = 32 * 1024 * 1024;
    private const int MaxIssues = 256;

    private static readonly Dictionary<string, nint> Hives = new(StringComparer.OrdinalIgnoreCase)
    {
        ["HKCR"] = unchecked((nint)0x80000000), ["HKEY_CLASSES_ROOT"] = unchecked((nint)0x80000000),
        ["HKCU"] = unchecked((nint)0x80000001), ["HKEY_CURRENT_USER"] = unchecked((nint)0x80000001),
        ["HKLM"] = unchecked((nint)0x80000002), ["HKEY_LOCAL_MACHINE"] = unchecked((nint)0x80000002),
        ["HKU"] = unchecked((nint)0x80000003), ["HKEY_USERS"] = unchecked((nint)0x80000003),
        ["HKCC"] = unchecked((nint)0x80000005), ["HKEY_CURRENT_CONFIG"] = unchecked((nint)0x80000005),
    };

    public RegistrySnapshot Capture(IReadOnlyList<string> roots, CancellationToken token)
    {
        if (!OperatingSystem.IsWindows())
            throw new UserInputException("Registry observation needs Windows. The file half of the harness still works on this machine.");
        var keys = new Dictionary<string, IReadOnlyDictionary<string, RegistryValueSnapshot>>(StringComparer.OrdinalIgnoreCase);
        var count = new Counter();
        var issues = new List<CoverageIssue>();
        foreach (var root in roots)
        {
            token.ThrowIfCancellationRequested();
            if (count.Exhausted) break;
            var normalized = RegistrySnapshot.NormalizeKeyPath(root);
            var cut = normalized.IndexOf('\\');
            var hiveName = cut < 0 ? normalized : normalized[..cut];
            if (!Hives.TryGetValue(hiveName, out var hive))
                throw new UserInputException("Unknown registry root: " + root + ". Use a root such as HKCU\\Software.");
            var subPath = cut < 0 ? "" : normalized[(cut + 1)..];
            var openStatus = RegOpenKeyEx(hive, subPath, 0, KeyRead, out var handle);
            if (openStatus != 0) { RecordIssue(issues, count, new("Registry", normalized, "Open failed, Windows status " + openStatus)); continue; }
            try { Walk(handle, normalized, 0, keys, count, issues, token); }
            finally { _ = RegCloseKey(handle); }
        }
        return new RegistrySnapshot(keys, issues);
    }

    private sealed class Counter { public int Values, Keys; public long Bytes; public bool Exhausted; }

    private static void RecordIssue(List<CoverageIssue> issues, Counter count, CoverageIssue issue)
    {
        if (issues.Count < MaxIssues) issues.Add(issue);
        else if (!count.Exhausted) { issues.Add(new("Registry", "Capture", "Coverage issue budget exhausted; further capture stopped.")); count.Exhausted = true; }
    }

    private static void Walk(nint key, string path, int depth, Dictionary<string, IReadOnlyDictionary<string, RegistryValueSnapshot>> keys, Counter count, List<CoverageIssue> issues, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        if (count.Exhausted) return;
        count.Keys++; count.Bytes += path.Length * 2L + 256;
        if (count.Keys > MaxKeys || count.Bytes > MaxCaptureBytes)
        { RecordIssue(issues, count, new("Registry", path, "Aggregate key/byte capture budget exhausted.")); count.Exhausted = true; return; }
        var values = new Dictionary<string, RegistryValueSnapshot>(StringComparer.OrdinalIgnoreCase);
        for (uint index = 0; !count.Exhausted; index++)
        {
            var name = new StringBuilder(16384);
            var nameLength = (uint)name.Capacity;
            var type = 0u;
            var dataLength = 0;
            var status = RegEnumValue(key, index, name, ref nameLength, IntPtr.Zero, ref type, null, ref dataLength);
            if (status == 259) break; // ERROR_NO_MORE_ITEMS
            if (status != 0) { RecordIssue(issues, count, new("Registry", path, "Enumeration failed, Windows status " + status)); break; }
            if (dataLength < 0 || dataLength > 16 * 1024 * 1024)
            { RecordIssue(issues, count, new("Registry", path, "Value exceeded the observation size limit.")); continue; }
            count.Bytes += dataLength * 4L + nameLength * 2L + 256;
            if (count.Bytes > MaxCaptureBytes)
            { RecordIssue(issues, count, new("Registry", path, "Aggregate 32 MiB capture budget exhausted.")); count.Exhausted = true; break; }
            var data = new byte[dataLength];
            var readLength = data.Length;
            var valueName = name.ToString(0, (int)nameLength);
            var text = "";
            if (data.Length > 16 * 1024 * 1024)
            { RecordIssue(issues, count, new("Registry", path, "Value exceeded the 16 MiB observation limit: " + valueName)); continue; }
            if (data.Length > 0)
            {
                var readStatus = RegQueryValueEx(key, valueName, IntPtr.Zero, ref type, data, ref readLength);
                if (readStatus != 0) { RecordIssue(issues, count, new("Registry", path, "Value read failed, Windows status " + readStatus + ": " + valueName)); continue; }
                text = FormatData(type, data, readLength);
            }
            if (++count.Values > MaxValues)
            { RecordIssue(issues, count, new("Registry", path, "Aggregate value-count capture budget exhausted.")); count.Exhausted = true; break; }
            values[valueName] = new RegistryValueSnapshot(valueName, KindName(type), text);
        }
        keys[path] = values;
        if (depth >= MaxDepth)
        {
            var probe = new StringBuilder(256); var length = (uint)probe.Capacity;
            var status = RegEnumKeyEx(key, 0, probe, ref length, IntPtr.Zero, null, IntPtr.Zero, IntPtr.Zero);
            if (status != 259) RecordIssue(issues, count, new("Registry", path, "Descendant observation stopped at depth limit " + MaxDepth));
            return;
        }
        for (uint index = 0; !count.Exhausted; index++)
        {
            var name = new StringBuilder(256);
            var nameLength = (uint)name.Capacity;
            var status = RegEnumKeyEx(key, index, name, ref nameLength, IntPtr.Zero, null, IntPtr.Zero, IntPtr.Zero);
            if (status == 259) break;
            if (status != 0) { RecordIssue(issues, count, new("Registry", path, "Child enumeration failed, Windows status " + status)); break; }
            var childName = name.ToString(0, (int)nameLength);
            var childStatus = RegOpenKeyEx(key, childName, 0, KeyRead, out var child);
            if (childStatus != 0) { RecordIssue(issues, count, new("Registry", path + "\\" + childName, "Child open failed, Windows status " + childStatus)); continue; }
            try { Walk(child, path + "\\" + childName, depth + 1, keys, count, issues, token); }
            finally { _ = RegCloseKey(child); }
        }
    }

    private static string KindName(uint type) => type switch
    {
        1 => "REG_SZ", 2 => "REG_EXPAND_SZ", 3 => "REG_BINARY", 4 => "REG_DWORD",
        6 => "REG_LINK", 7 => "REG_MULTI_SZ", 11 => "REG_QWORD", _ => "REG_NONE",
    };

    private static string FormatData(uint type, byte[] data, int length)
    {
        try
        {
            return type switch
            {
                1 or 2 => Encoding.Unicode.GetString(data, 0, length).TrimEnd('\0'),
                7 => string.Join("\n", Encoding.Unicode.GetString(data, 0, length).Split('\0', StringSplitOptions.RemoveEmptyEntries)),
                4 when length >= 4 => BitConverter.ToUInt32(data, 0).ToString(System.Globalization.CultureInfo.InvariantCulture),
                11 when length >= 8 => BitConverter.ToUInt64(data, 0).ToString(System.Globalization.CultureInfo.InvariantCulture),
                _ => Convert.ToHexString(data, 0, length),
            };
        }
        catch (ArgumentException) { return Convert.ToHexString(data, 0, Math.Min(length, data.Length)); }
    }

    private const int KeyRead = 0x20019; // KEY_READ

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, EntryPoint = "RegOpenKeyExW")]
    private static extern int RegOpenKeyEx(nint hive, string subKey, int options, int samDesired, out nint result);

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, EntryPoint = "RegEnumKeyExW")]
    private static extern int RegEnumKeyEx(nint key, uint index, StringBuilder name, ref uint nameLength, IntPtr reserved, StringBuilder? className, IntPtr classLength, IntPtr lastWrite);

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, EntryPoint = "RegEnumValueW")]
    private static extern int RegEnumValue(nint key, uint index, StringBuilder name, ref uint nameLength, IntPtr reserved, ref uint type, byte[]? data, ref int dataLength);

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, EntryPoint = "RegQueryValueExW")]
    private static extern int RegQueryValueEx(nint key, string valueName, IntPtr reserved, ref uint type, byte[] data, ref int dataLength);

    [DllImport("advapi32.dll")]
    private static extern int RegCloseKey(nint key);
}
