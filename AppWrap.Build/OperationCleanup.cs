using AppWrap.Core.TestHarness;

namespace AppWrap.Build;

/// <summary>Cleanup evidence is attached to the original exception so cancellation/failure identity survives.</summary>
public static class OperationCleanup
{
    public const string DataKey = "AppWrap.Cleanup";
    public static CleanupOutcome? GetOutcome(Exception error) => error.Data[DataKey] as CleanupOutcome;
    internal static void Attach(Exception error, CleanupOutcome outcome) => error.Data[DataKey] =
        GetOutcome(error) is { } previous ? Merge(previous, outcome) : outcome;

    internal static Exception CancellationPrimary(Exception error, CancellationToken token, string retainedPath)
    {
        if (!token.IsCancellationRequested || error is OperationCanceledException) return error;
        var cancellation = new OperationCanceledException("The operation was cancelled; secondary failure details are preserved in cleanup evidence.", error, token);
        Attach(cancellation, new("Unknown", [retainedPath], [error.GetType().Name + ": " + error.Message]));
        return cancellation;
    }

    /// <summary>Reconcile only a caller-proven owned-tree removal; warnings and unrelated uncertainty remain.</summary>
    public static CleanupOutcome ReconcileRemovedParent(CleanupOutcome previous, string ownedParent, CleanupOutcome removal)
    {
        if (removal.Status != "Removed" || removal.RetainedPaths.Count != 0) return Merge(previous, removal);
        if (!Path.IsPathFullyQualified(ownedParent)) throw new ArgumentException("Use the exact absolute owned parent path.", nameof(ownedParent));
        var parent = Path.GetFullPath(ownedParent).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
        if (parent.Equals(Path.GetPathRoot(Path.GetFullPath(ownedParent))!.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar), StringComparison.OrdinalIgnoreCase))
            throw new ArgumentException("A filesystem root cannot be an owned cleanup subtree.", nameof(ownedParent));
        bool Removed(string retained)
        {
            try
            {
                var full = Path.GetFullPath(retained);
                return full.Equals(parent, StringComparison.OrdinalIgnoreCase)
                    || full.StartsWith(parent + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase);
            }
            catch (Exception error) when (error is ArgumentException or NotSupportedException or PathTooLongException) { return false; }
        }
        var paths = previous.RetainedPaths.Where(path => !Removed(path)).ToArray();
        return new(previous.Status == "Removed" && paths.Length == 0 ? "Removed" : "Incomplete", paths,
            previous.Warnings.Concat(removal.Warnings).ToArray());
    }

    public static void RecordOwnedTreeCleanup(Exception error, string ownedParent, CleanupOutcome removal) =>
        error.Data[DataKey] = GetOutcome(error) is { } previous ? ReconcileRemovedParent(previous, ownedParent, removal) : removal;

    internal static CleanupOutcome DeleteOwnedTree(string root)
    {
        try
        {
            Directory.Delete(root, recursive: true);
            return new("Removed", [], []);
        }
        catch (DirectoryNotFoundException) { return new("Removed", [], []); }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        { return new("Retained", [root], ["Owned scratch cleanup failed: " + error.Message]); }
    }

    internal static CleanupOutcome Merge(CleanupOutcome first, CleanupOutcome second) => new(
        first.Status == "Removed" && second.Status == "Removed" ? "Removed" : "Incomplete",
        first.RetainedPaths.Concat(second.RetainedPaths).Distinct(StringComparer.OrdinalIgnoreCase).ToArray(),
        first.Warnings.Concat(second.Warnings).ToArray());
}
