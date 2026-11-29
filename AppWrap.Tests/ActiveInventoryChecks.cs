using System.ComponentModel;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.Audit;

/// <summary>Original deterministic owned-directory fixtures. No Sandboxie module, box or payload is used.</summary>
internal static class ActiveInventoryChecks
{
    internal static void Run(Action<string, bool> check)
    {
        if (!OperatingSystem.IsWindows()) throw new PlatformNotSupportedException("Owned directory-pin fixtures require Windows.");
        var parent = Path.Combine(Path.GetTempPath(), "AppWrap.ActiveInventory." + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(parent);
        var limits = new PortabilizationLimits();
        string Root(string label) { var value = Path.Combine(parent,label); Directory.CreateDirectory(value); return value; }
        static bool Same(string a, string b) => a.Equals(b, StringComparison.OrdinalIgnoreCase);
        static bool IoFailure(Action action)
        {
            try { action(); return false; }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException or Win32Exception or UserInputException) { return true; }
        }
        try
        {
            var active = Root("active"); var gone = Path.Combine(active,"gone"); var survivor = Path.Combine(active,"survivor");
            Directory.CreateDirectory(gone); Directory.CreateDirectory(survivor);
            var alive = Path.Combine(survivor,"alive.txt"); File.WriteAllText(alive,"original owned sibling");
            bool removed = false;
            var observed = SandboxieProvider.EnumerateFiles(active, limits, default, false, (path,depth) =>
            {
                if (depth == 1 && Same(path,gone)) { Directory.Delete(path); removed = true; }
            }).ToArray();
            check("active inventory skips the exact queued disappearing child and still observes the surviving sibling",
                removed && observed.Length == 1 && Same(observed[0],alive) && !Directory.Exists(gone));

            var strict = Root("exclusive"); var strictChild = Path.Combine(strict,"gone"); Directory.CreateDirectory(strictChild);
            int? missingCode = null;
            try
            {
                _ = SandboxieProvider.EnumerateFiles(strict, limits, default, true, (path,depth) =>
                { if (depth == 1 && Same(path,strictChild)) Directory.Delete(path); }).ToArray();
            }
            catch (Win32Exception error) { missingCode = error.NativeErrorCode; }
            check("the same actual missing-directory native2/3 remains a refusal in exclusive capture",
                missingCode is 2 or 3 && !Directory.Exists(strictChild));

            foreach (bool exclusive in new[] { false, true })
            {
                var missingRoot = Path.Combine(parent,"never-created-" + exclusive);
                int? rootCode = null;
                try { _ = SandboxieProvider.EnumerateFiles(missingRoot,limits,default,exclusive).ToArray(); }
                catch (Win32Exception error) { rootCode = error.NativeErrorCode; }
                check("an absent owner root is never an empty successful inventory", rootCode is 2 or 3);
            }
            var beforePin = Root("root-disappears-before-pin"); int? initialCode = null; bool initialCallback = false;
            try
            {
                _ = SandboxieProvider.EnumerateFiles(beforePin,limits,default,false,(path,depth) =>
                { if (depth == 0) { Directory.Delete(path); initialCallback = true; } }).ToArray();
            }
            catch (Win32Exception error) { initialCode = error.NativeErrorCode; }
            check("a root removed at the initial callback still fails its mandatory first pin", initialCallback && initialCode is 2 or 3);

            var retained = Root("retained-owner"); var retainedChild = Path.Combine(retained,"child"); Directory.CreateDirectory(retainedChild);
            File.WriteAllText(Path.Combine(retainedChild,"one.txt"),"one");
            var moved = retained + "-moved"; bool renameDenied = false;
            _ = SandboxieProvider.EnumerateFiles(retained,limits,default,false,(path,depth) =>
            {
                if (depth == 1) renameDenied = IoFailure(() => Directory.Move(retained,moved));
            }).ToArray();
            check("the verified owner root denies rename while a queued child is about to be pinned",
                renameDenied && Directory.Exists(retained) && !Directory.Exists(moved));
            Directory.Move(retained,moved); Directory.Move(moved,retained);
            check("completed inventory releases the root handle for ordinary rename", Directory.Exists(retained));

            var deleting = Root("root-delete-denied"); Directory.CreateDirectory(Path.Combine(deleting,"child"));
            bool deleteDenied = false;
            _ = SandboxieProvider.EnumerateFiles(deleting,limits,default,false,(path,depth) =>
            {
                if (depth == 1) deleteDenied = IoFailure(() => Directory.Delete(deleting,true));
            }).ToArray();
            check("the retained root prevents deletion even if its already-queued empty child disappears",
                deleteDenied && Directory.Exists(deleting));
            Directory.Delete(deleting,true);
            check("the same owner directory can be removed after the completed pass releases its pin", !Directory.Exists(deleting));

            var replacement = Root("file-replacement"); var replacedChild = Path.Combine(replacement,"queued"); Directory.CreateDirectory(replacedChild);
            bool replaced = false;
            bool fileRefused = IoFailure(() =>
            {
                _ = SandboxieProvider.EnumerateFiles(replacement,limits,default,false,(path,depth) =>
                {
                    if (depth == 1) { Directory.Delete(path); File.WriteAllText(path,"a file is not a directory"); replaced = true; }
                }).ToArray();
            });
            check("replacement by a regular file cannot satisfy the directory-pin guard", replaced && fileRefused && File.Exists(replacedChild));
            Directory.Move(replacement,replacement + "-released"); Directory.Move(replacement + "-released",replacement);
            check("directory-type refusal also releases the retained root handle", Directory.Exists(replacement));

            var classifierRoot = Root("classifier"); var inside = Path.Combine(classifierRoot,"child");
            foreach (int code in new[] { 2, 3 })
            {
                check("only active proper descendants can classify native disappearance" ,
                    SandboxieProvider.IsActiveInventoryDisappearance(classifierRoot,inside,1,false,code)
                    && !SandboxieProvider.IsActiveInventoryDisappearance(classifierRoot,inside,1,true,code)
                    && !SandboxieProvider.IsActiveInventoryDisappearance(classifierRoot,classifierRoot,1,false,code)
                    && !SandboxieProvider.IsActiveInventoryDisappearance(classifierRoot,inside,0,false,code)
                    && !SandboxieProvider.IsActiveInventoryDisappearance(classifierRoot,Path.Combine(parent,"outside"),1,false,code)
                    && !SandboxieProvider.IsActiveInventoryDisappearance(classifierRoot,classifierRoot + "-other",1,false,code)
                    && !SandboxieProvider.IsActiveInventoryDisappearance(classifierRoot,Path.Combine(classifierRoot,"child","..","child"),1,false,code));
            }
            foreach (int code in new[] { 0, 5, 32, 87, 1234, -1 })
                check("access, sharing, unknown and non-error codes are never treated as disappearance",
                    !SandboxieProvider.IsActiveInventoryDisappearance(classifierRoot,inside,1,false,code));

            // The first queued child is chosen by the actual traversal, so these cases do
            // not depend on NTFS enumeration order, timing sleeps or background workers.
            var budget = Root("entry-budget"); var ba = Path.Combine(budget,"a"); var bb = Path.Combine(budget,"b");
            Directory.CreateDirectory(ba); Directory.CreateDirectory(bb); bool budgetSkipped = false;
            bool budgetRefused = false;
            try
            {
                _ = SandboxieProvider.EnumerateFiles(budget,limits with { MaxFiles = 1 },default,false,(path,depth) =>
                {
                    if (depth == 1 && !budgetSkipped)
                    {
                        Directory.Delete(path); budgetSkipped = true;
                        File.WriteAllText(Path.Combine(Same(path,ba) ? bb : ba,"beyond-budget.txt"),"charged");
                    }
                }).ToArray();
            }
            catch (IOException error) when (error.Message.Contains("entry budget",StringComparison.Ordinal)) { budgetRefused = true; }
            check("skipping a child never refunds its already-charged discovery entry budget", budgetSkipped && budgetRefused);

            var depthRoot = Root("depth-budget"); var da = Path.Combine(depthRoot,"a"); var db = Path.Combine(depthRoot,"b");
            Directory.CreateDirectory(da); Directory.CreateDirectory(db); bool depthSkipped = false;
            bool depthRefused = false;
            try
            {
                _ = SandboxieProvider.EnumerateFiles(depthRoot,limits with { MaxDepth = 1 },default,false,(path,depth) =>
                {
                    if (depth == 1 && !depthSkipped)
                    {
                        Directory.Delete(path); depthSkipped = true;
                        Directory.CreateDirectory(Path.Combine(Same(path,da) ? db : da,"too-deep"));
                    }
                }).ToArray();
            }
            catch (IOException error) when (error.Message.Contains("depth budget",StringComparison.Ordinal)) { depthRefused = true; }
            check("depth limits remain enforced after a permitted child disappearance", depthSkipped && depthRefused);

            using var cancelled = new CancellationTokenSource();
            var cancelRoot = Root("cancel-release"); Directory.CreateDirectory(Path.Combine(cancelRoot,"a")); Directory.CreateDirectory(Path.Combine(cancelRoot,"b"));
            int cancelChildren = 0; bool originalCancellation = false;
            try
            {
                _ = SandboxieProvider.EnumerateFiles(cancelRoot,limits,cancelled.Token,false,(path,depth) =>
                {
                    if (depth != 1) return;
                    if (++cancelChildren == 1) Directory.Delete(path); else cancelled.Cancel();
                }).ToArray();
            }
            catch (OperationCanceledException error) when (error.CancellationToken == cancelled.Token) { originalCancellation = true; }
            Directory.Move(cancelRoot,cancelRoot + "-released"); Directory.Move(cancelRoot + "-released",cancelRoot);
            check("cancellation after one skipped child preserves the token and releases the root pin", cancelChildren == 2 && originalCancellation);
            bool rootCallbackAfterCancellation = false; bool preCancelled = false;
            try { _ = SandboxieProvider.EnumerateFiles(Path.Combine(parent,"missing-pre-cancel"),limits,cancelled.Token,false,
                (_,_) => rootCallbackAfterCancellation = true).ToArray(); }
            catch (OperationCanceledException error) when (error.CancellationToken == cancelled.Token) { preCancelled = true; }
            check("pre-cancellation wins before initial callback or missing-root IO", preCancelled && !rootCallbackAfterCancellation);

            var faultRoot = Root("fault-release"); Directory.CreateDirectory(Path.Combine(faultRoot,"a")); Directory.CreateDirectory(Path.Combine(faultRoot,"b"));
            var originalFault = new InvalidOperationException("original owned fixture callback fault"); int faultChildren = 0; bool sameFault = false;
            try
            {
                _ = SandboxieProvider.EnumerateFiles(faultRoot,limits,default,false,(path,depth) =>
                {
                    if (depth != 1) return;
                    if (++faultChildren == 1) Directory.Delete(path); else throw originalFault;
                }).ToArray();
            }
            catch (InvalidOperationException error) when (ReferenceEquals(error,originalFault)) { sameFault = true; }
            Directory.Move(faultRoot,faultRoot + "-released"); Directory.Move(faultRoot + "-released",faultRoot);
            check("a later callback fault stays primary and releases the root after a skipped child", faultChildren == 2 && sameFault);
            // Existing path/reparse/final-identity guards remain independently source-reviewed;
            // these fixtures do not create junctions or claim unrun reparse qualification.
        }
        finally
        {
            var full = Path.GetFullPath(parent);
            if (!Path.GetDirectoryName(full)!.Equals(Path.GetFullPath(Path.GetTempPath()).TrimEnd(Path.DirectorySeparatorChar),StringComparison.OrdinalIgnoreCase)
                || !Path.GetFileName(full).StartsWith("AppWrap.ActiveInventory.",StringComparison.Ordinal))
                throw new IOException("Refused cleanup outside the exact original inventory fixture root.");
            if (Directory.Exists(full)) Directory.Delete(full,true);
        }
    }
}
