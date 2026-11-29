using AppWrap.Core;
using AppWrap.Core.Projects;

namespace AppWrap.Build;

/// <summary>
/// Existence and content identity of a folder destination, the folder analogue of
/// <see cref="OutputIdentity"/>. Content identity is the deterministic tree hash
/// from <see cref="SourceSnapshot"/>; an existing folder too large to hash is not
/// replaceable, because its contents could not be verified before or after.
/// </summary>
public sealed record FolderOutputIdentity(string Path, bool Exists, string? Hash)
{
    public static FolderOutputIdentity Capture(string path)
    {
        path = System.IO.Path.GetFullPath(path); InputRules.SafePath(path);
        if (File.Exists(path)) throw new UserInputException("A file already uses the package folder name. Choose another destination.");
        if (!Directory.Exists(path)) return new(path, false, null);
        var snapshot = SourceSnapshot.Compute(path);
        if (snapshot.Truncated || snapshot.Sha256 is null) throw new UserInputException("The existing package folder is too large to verify before replacing. Choose a new folder name.");
        return new(path, true, snapshot.Sha256);
    }

    internal void Verify()
    {
        var current = Capture(Path);
        if (current.Exists != Exists || current.Hash != Hash) throw new UserInputException("The destination folder changed while the package was being built. Review the destination and build again.");
    }
}

/// <summary>
/// Transactional publication of one prepared folder, mirroring
/// BatchArtifactPublisher's discipline for files: the staged tree is copied to an
/// owned <c>.appwrap-*.tmp</c> folder beside the destination and hash-verified, the
/// previous destination (if any) is moved to an owned <c>.appwrap-*.backup</c>
/// folder, the pending folder is moved into place, and any failure rolls the
/// original back or reports the exact recovery paths. Cancellation is deferred
/// during the short commit/rollback window, as with file publication.
/// </summary>
internal static class FolderArtifactPublisher
{
    internal static async Task<(BuildResult Result, string? Warning)> PublishAsync(
        string stagedFolder, string stagedHash, long stagedBytes, string destination,
        FolderOutputIdentity original, CancellationToken token,
        Action? beforeReplace = null, Action? beforeRollback = null, Action<string>? beforePendingVerification = null)
    {
        InputRules.SafePath(destination);
        if (!BuildPlanningService.Same(destination, original.Path)) throw new UserInputException("The reviewed folder identity names another destination.");
        var parent = System.IO.Path.GetDirectoryName(System.IO.Path.GetFullPath(destination))!;
        string? pending = System.IO.Path.Combine(parent, ".appwrap-" + Guid.NewGuid().ToString("N") + ".tmp");
        var pendingWorkspace = new OwnedBuildWorkspace(parent, pending);
        var backup = original.Exists ? System.IO.Path.Combine(parent, ".appwrap-" + Guid.NewGuid().ToString("N") + ".backup") : null;
        var journal = System.IO.Path.Combine(parent, ".appwrap-publication-" + Guid.NewGuid().ToString("N") + ".json");
        bool committed = false, pendingVerified = false, journalCreated = false, succeeded = false, recoveryRequired = false;
        long? originalBytes = null;
        var retained = new List<string>();
        Exception? failure = null;
        try
        {
            Directory.CreateDirectory(parent);
            pendingWorkspace.CreateUnmarked(token);
            await Task.Run(() => BuildService.Snapshot(stagedFolder, pending, token), token).ConfigureAwait(false);
            beforePendingVerification?.Invoke(pending); // Per-call internal fixture seam; production callers leave it null.
            var copy = SourceSnapshot.Compute(pending, token);
            if (copy.Truncated || copy.Sha256 != stagedHash || copy.TotalBytes != stagedBytes) throw new IOException("Prepared package folder copy did not match its hash.");
            pendingVerified = true;
            pendingWorkspace.ReleaseFence(); // A complete hash identity now governs publication/cleanup.
            token.ThrowIfCancellationRequested();
            original.Verify();
            if (original.Exists)
            {
                var previous = SourceSnapshot.Compute(destination, token);
                if (previous.Truncated || previous.Sha256 != original.Hash) throw new IOException("The prior package folder changed before recovery evidence was captured.");
                originalBytes = previous.TotalBytes;
            }
            PublicationRecovery.Write(journal, "Prepared", [new(destination, pending, backup, original.Exists, original.Hash, stagedHash, stagedBytes)
                { ArtifactKind = PublicationArtifactKind.Folder, OriginalBytes = originalBytes }]);
            journalCreated = true;
            // The typed map is flushed before the first destination mutation; cancellation is deferred through rollback.
            try
            {
                if (original.Exists)
                {
                    original.Verify();
                    Directory.Move(destination, backup!);
                    var kept = SourceSnapshot.Compute(backup!);
                    if (kept.Truncated || kept.Sha256 != original.Hash || kept.TotalBytes != originalBytes)
                        throw new IOException("The prior folder changed during publication; its backup is retained.");
                }
                beforeReplace?.Invoke();
                InputRules.SafePath(destination);
                var ready = SourceSnapshot.Compute(pending);
                if (ready.Truncated || ready.Sha256 != stagedHash || ready.TotalBytes != stagedBytes)
                    throw new IOException("The prepared folder changed before publication; its recovery tree was preserved.");
                Directory.Move(pending, destination);
                pending = null; committed = true; succeeded = true;
            }
            catch (Exception commitFailure)
            {
                var recovery = new List<string>();
                try
                {
                    beforeRollback?.Invoke();
                    if (committed && PresentOrUnknown(destination) && !DeleteOwnedFolder(destination, stagedHash, stagedBytes))
                        throw new IOException("The new destination changed or cannot be verified; automatic rollback will not remove it.");
                    if (backup != null && PresentOrUnknown(backup))
                    {
                        InputRules.SafePath(destination); InputRules.SafePath(backup);
                        var kept = SourceSnapshot.Compute(backup);
                        if (kept.Truncated || kept.Sha256 != original.Hash || kept.TotalBytes != originalBytes) throw new IOException("The recovery backup changed.");
                        Directory.Move(backup, destination);
                        backup = null;
                    }
                    if (!original.Exists && PresentOrUnknown(destination)) throw new IOException("An unreviewed destination appeared; it was preserved.");
                    original.Verify();
                }
                catch (Exception error)
                { recoveryRequired = true; recovery.Add($"Destination: {destination}\nRecovery backup: {backup ?? "none (original destination did not exist)"}\n{error.Message}"); }
                var reported = new BuildFailureException(recovery.Count == 0
                    ? (original.Exists ? "AppWrap couldn’t save the package folder. Your previous folder was restored. Try another destination." : "No package folder was published. Try another destination.")
                    : "AppWrap couldn’t finish saving the package folder. Review the durable recovery map before building again.",
                    commitFailure + (recovery.Count == 0 ? "\nRollback completed." : "\nRollback incomplete:\n" + string.Join('\n', recovery)));
                if (OperationCleanup.GetOutcome(commitFailure) is { } previousCleanup) OperationCleanup.Attach(reported, previousCleanup);
                throw reported;
            }
        }
        catch (Exception error) { failure = error; }
        finally
        {
            if (pendingWorkspace.Created && pending != null)
            {
                // A partial copy never acquired a content identity. Do not recursively remove any of its files.
                bool removed = pendingVerified ? DeleteOwnedFolder(pending, stagedHash, stagedBytes)
                    : pendingWorkspace.Cleanup().Status == "Removed";
                if (!removed) retained.Add(pending);
            }
            pendingWorkspace.ReleaseFence();
            if (backup != null)
            {
                if (succeeded) { if (!DeleteOwnedFolder(backup, original.Hash!, originalBytes)) retained.Add(backup); }
                else if (PresentOrUnknown(backup)) retained.Add(backup);
            }
            if (journalCreated)
            {
                if (retained.Count == 0 && !recoveryRequired)
                {
                    try { InputRules.SafePath(journal); File.Delete(journal); }
                    catch (Exception error) when (error is IOException or UnauthorizedAccessException or UserInputException) { retained.Add(journal); }
                }
                else retained.Add(journal);
            }
        }
        if (failure != null)
        {
            if (retained.Count != 0) OperationCleanup.Attach(failure, new("Retained", retained,
                [!pendingVerified ? "The retained partial package folder was never hash-verified. No tree identity is claimed: review its exact path and every file before manual cleanup; no destination move began."
                    : journalCreated ? "Review the durable folder publication map and exact tree hashes before restoring or removing retained paths. Changed or unknown trees were preserved."
                    : "No complete publication map was created and no destination move began. Keep the retained prepared paths unchanged; their expected tree SHA-256 was " + stagedHash + " with " + stagedBytes + " bytes before cleanup encountered a change or failure."]));
            System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(failure).Throw();
        }
        var warning = retained.Count == 0 ? null : "Publication completed; recovery paths remain:\n" + string.Join('\n', retained);
        return (new BuildResult(destination, stagedHash, stagedBytes, warning), warning);
    }
    private static bool PresentOrUnknown(string path)
    {
        try { _ = File.GetAttributes(path); return true; }
        catch (FileNotFoundException) { return false; }
        catch (DirectoryNotFoundException) { return false; }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException) { return true; }
    }
    private static bool DeleteOwnedFolder(string path, string hash, long? bytes)
    {
        try
        {
            InputRules.SafePath(path);
            _ = File.GetAttributes(path);
            var snapshot = SourceSnapshot.Compute(path);
            if (snapshot.Truncated || snapshot.Sha256 != hash || (bytes != null && snapshot.TotalBytes != bytes)) return false;
            Directory.Delete(path, recursive: true); return true;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or UserInputException) { return !PresentOrUnknown(path); }
    }
}