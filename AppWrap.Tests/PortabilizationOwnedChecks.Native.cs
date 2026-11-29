using System.ComponentModel;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using AppWrap.Build.Pipeline;
using AppWrap.Core.Pipeline;
using Microsoft.Win32.SafeHandles;

internal static partial class PortabilizationOwnedChecks
{
    private sealed class OwnedProcessProbe : IDisposable
    {
        private readonly object native;
        private readonly MethodInfo roots, members;
        private readonly SandboxCaptureLease lease;
        private readonly string owner;
        public int TerminationCalls { get; private set; }
        internal OwnedProcessProbe(string installDirectory, SandboxCaptureLease issuedLease, string ownerToken)
        {
            RequireGuid(ownerToken); lease = issuedLease; owner = ownerToken;
            // Assembly SHA is checked by the explicit owned runner before this constructor.
            var type = typeof(SandboxieProvider).Assembly.GetType("AppWrap.Build.Pipeline.PortabilizationSandboxNative", true)!;
            var constructor = type.GetConstructor(BindingFlags.NonPublic | BindingFlags.Instance, binder: null, types: [typeof(string)], modifiers: null)
                ?? throw new IOException("Reviewed native capture constructor changed.");
            roots = type.GetMethod("Roots", BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.DeclaredOnly,
                binder: null, types: [typeof(string)], modifiers: null) ?? throw new IOException("Reviewed roots observer changed.");
            members = type.GetMethod("Members", BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.DeclaredOnly,
                binder: null, types: [typeof(string), typeof(SandboxCaptureRoots), typeof(ulong)], modifiers: null) ?? throw new IOException("Reviewed membership observer changed.");
            if (roots.ReturnType != typeof(SandboxCaptureRoots) || members.ReturnType != typeof(IReadOnlyList<(uint, ulong)>))
                throw new IOException("Reviewed native observer signatures changed.");
            native = constructor.Invoke([installDirectory]);
            try { VerifyRoots(issuedLease, ownerToken); } catch { ((IDisposable)native).Dispose(); throw; }
        }
        private void VerifyRoots(SandboxCaptureLease proposed, string ownerToken)
        {
            if (!ReferenceEquals(lease, proposed) || ownerToken != owner) throw new IOException("Foreign lease or owner token refused.");
            var actual = (SandboxCaptureRoots)roots.Invoke(native, [lease.BoxName])!;
            if (!Same(actual, lease.Roots)) throw new IOException("Owned native roots changed.");
        }
        private static bool Same(SandboxCaptureRoots left, SandboxCaptureRoots right) =>
            left.FileRoot.Equals(right.FileRoot, StringComparison.OrdinalIgnoreCase) && left.KeyRoot.Equals(right.KeyRoot, StringComparison.OrdinalIgnoreCase)
            && left.IpcRoot.Equals(right.IpcRoot, StringComparison.OrdinalIgnoreCase);
        private IReadOnlyList<(uint Pid, ulong Created)> Members() =>
            (IReadOnlyList<(uint, ulong)>)members.Invoke(native, [lease.BoxName, lease.Roots, 0UL])!;
        internal (uint Pid, ulong Created) Observe(uint pid, string exactImage, string expectedSha)
        {
            VerifyRoots(lease, owner);
            var match = Members().SingleOrDefault(member => member.Pid == pid);
            if (match.Pid == 0) throw new IOException("Phase PID is not an actual member of this owned box.");
            using var handle = OpenProcess(0x1000, false, pid);
            VerifyHandle(handle, match.Created, exactImage, expectedSha);
            return match;
        }
        internal void TerminateExact(SandboxCaptureLease proposed, string token, uint pid, ulong created, string exactImage, string expectedSha)
        {
            VerifyRoots(proposed, token);
            if (!Members().Any(member => member.Pid == pid && member.Created == created)) throw new IOException("Wrong or reused process identity refused before action.");
            using var handle = OpenProcess(0x1000 | 0x0001 | 0x00100000, false, pid);
            VerifyHandle(handle, created, exactImage, expectedSha);
            // Keep the same OS handle open across the final independent vendor/root check.
            VerifyRoots(proposed, token);
            if (!Members().Any(member => member.Pid == pid && member.Created == created)) throw new IOException("Owned process identity changed at the action boundary.");
            VerifyHandle(handle, created, exactImage, expectedSha);
            TerminationCalls++;
            if (!TerminateProcess(handle, 99)) throw new Win32Exception(Marshal.GetLastPInvokeError());
            if (WaitForSingleObject(handle, 5000) != 0) throw new IOException("Exact owned PAL process did not exit within its termination deadline.");
        }
        private static void VerifyHandle(SafeProcessHandle handle, ulong created, string exactImage, string sha)
        {
            if (handle.IsInvalid || !GetProcessTimes(handle, out var actual, out _, out _, out _) || unchecked((ulong)actual) != created)
                throw new IOException("Held process creation identity is unknown or reused.");
            var image = new StringBuilder(32768); uint size = (uint)image.Capacity;
            if (!QueryFullProcessImageNameW(handle, 0, image, ref size) || size == 0 || size >= image.Capacity
                || !Path.GetFullPath(image.ToString()).Equals(Path.GetFullPath(exactImage), StringComparison.OrdinalIgnoreCase))
                throw new IOException("Held process image differs from the exact private PAL artifact.");
            if (Hash(ReadBounded(exactImage, 16 * 1024 * 1024)) != sha.ToUpperInvariant()) throw new IOException("Exact owned PAL artifact changed.");
        }
        public void Dispose() => ((IDisposable)native).Dispose();
    }
    [DllImport("kernel32.dll", SetLastError = true)] private static extern SafeProcessHandle OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool GetProcessTimes(SafeProcessHandle process, out long created, out long exited, out long kernel, out long user);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool QueryFullProcessImageNameW(SafeProcessHandle process, uint flags, StringBuilder image, ref uint length);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool TerminateProcess(SafeProcessHandle process, uint exitCode);
    [DllImport("kernel32.dll")] private static extern uint WaitForSingleObject(SafeProcessHandle process, uint milliseconds);
}
