using System.ComponentModel;
using AppWrap.Build.Pipeline;
using AppWrap.Core;

internal static partial class PortabilizationOwnedChecks
{
    internal static string ExpectedPauseTemporaryRoot(string root, string launcherFile)
    {
        if (Path.GetFileName(launcherFile) != launcherFile || !launcherFile.EndsWith(".exe", StringComparison.Ordinal)
            || launcherFile[..^4].Length == 0 || launcherFile[..^4].Any(c => !char.IsAsciiLetterOrDigit(c)))
            throw new IOException("An exact owned launcher filename is required for pause discovery.");
        return Path.GetFullPath(Path.Combine(root, "user", "current", "AppData", "Local", "Temp", launcherFile[..^4] + "Temp"));
    }

    internal static bool IsVanishedPauseTemporary(int error, string path, string root, string temporary)
        => (error is 2 or 3) && InputRules.IsWithin(path, root)
            && !Path.GetFullPath(path).Equals(Path.GetFullPath(root), StringComparison.OrdinalIgnoreCase)
            && (Path.GetFullPath(path).Equals(temporary, StringComparison.OrdinalIgnoreCase) || InputRules.IsWithin(path, temporary));

    // Active marker discovery only. Immutable manifests keep the original strict Enumerate implementation.
    internal static IEnumerable<string> EnumeratePauseCandidates(string root, string launcherFile, CancellationToken token,
        Action<string>? beforeDirectory = null, PortabilizationSandboxNative.DirectoryInventoryQuery? query = null)
    {
        root = Path.GetFullPath(root); InputRules.SafePath(root); token.ThrowIfCancellationRequested();
        var temporary = ExpectedPauseTemporaryRoot(root, launcherFile);
        using var rootPin = PortabilizationSandboxNative.PinDirectory(root, exclusive: false);
        int count = 0, queries = 0;
        var pending = new Stack<(string Path, int Depth)>(); pending.Push((root, 0));
        while (pending.TryPop(out var item))
        {
            token.ThrowIfCancellationRequested();
            if (item.Depth > 40 || (item.Depth != 0 && !InputRules.IsWithin(item.Path, root)))
                throw new IOException("Owned active pause path escaped its bounded root.");
            InputRules.SafePath(item.Path); beforeDirectory?.Invoke(item.Path); token.ThrowIfCancellationRequested();
            Microsoft.Win32.SafeHandles.SafeFileHandle? child = null;
            if (item.Depth != 0)
            {
                try { child = PortabilizationSandboxNative.PinActiveDirectory(item.Path, root, Path.GetRelativePath(root, item.Path)); }
                catch (Win32Exception error) when (IsVanishedPauseTemporary(error.NativeErrorCode, item.Path, root, temporary)) { continue; }
            }
            using (child)
            using (var entries = PortabilizationSandboxNative.ReadDirectoryInventory(child ?? rootPin, item.Path, root, token,
                () => { if (++queries > 20000) throw new IOException("Owned active pause query count exceeded."); }, query: query).GetEnumerator())
            {
                while (true)
                {
                    bool moved;
                    try { moved = entries.MoveNext(); }
                    catch (Win32Exception error) when (item.Depth != 0 && IsVanishedPauseTemporary(error.NativeErrorCode, item.Path, root, temporary)) { break; }
                    if (!moved) break;
                    token.ThrowIfCancellationRequested();
                    if (++count > 20000) throw new IOException("Owned active pause entry count exceeded.");
                    var entry = entries.Current;
                    if (entry.Name is "." or "..") continue; // Charge native dot entries without traversing their aliases.
                    if ((entry.Attributes & FileAttributes.ReparsePoint) != 0) throw new IOException("Linked active pause entries are refused.");
                    var path = Path.GetFullPath(Path.Combine(item.Path, entry.Name));
                    if (!InputRules.IsWithin(path, root)) throw new IOException("Owned active pause entry escaped its root.");
                    if ((entry.Attributes & FileAttributes.Directory) != 0) pending.Push((path, item.Depth + 1));
                    else yield return path;
                }
            }
        }
    }
}
