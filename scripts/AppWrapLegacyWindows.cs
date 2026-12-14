using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace AppWrapLegacyMigration {
    public static class Native {
        const uint ShareRead=1, ShareWrite=2;
        const uint Read=0x80000000, Delete=0x00010000;
        const uint OpenExisting=3, OpenReparsePoint=0x00200000, BackupSemantics=0x02000000;
        const uint Directory=0x10, ReparsePoint=0x400;

        [StructLayout(LayoutKind.Sequential)]
        struct FileInfo {
            public uint Attributes;
            public System.Runtime.InteropServices.ComTypes.FILETIME Created, Accessed, Written;
            public uint Volume, SizeHigh, SizeLow, Links, IndexHigh, IndexLow;
        }

        [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
        static extern SafeFileHandle CreateFileW(string path, uint access, uint share, IntPtr security,
            uint mode, uint flags, IntPtr template);
        [DllImport("kernel32.dll", SetLastError=true)]
        static extern bool GetFileInformationByHandle(SafeFileHandle handle, out FileInfo info);
        [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
        static extern uint GetFinalPathNameByHandleW(SafeFileHandle handle, StringBuilder result, uint length, uint flags);
        [DllImport("kernel32.dll", SetLastError=true)]
        static extern bool SetFileInformationByHandle(SafeFileHandle handle, int kind, IntPtr info, uint length);
        [DllImport("advapi32.dll", CharSet=CharSet.Unicode)]
        static extern int RegRenameKey(SafeRegistryHandle parent, string oldName, string newName);

        public static SafeFileHandle Open(string path, bool directory, bool move) {
            uint access = directory ? 0U : Read | (move ? Delete : 0U);
            uint share = directory ? ShareRead | ShareWrite : ShareRead;
            var h = CreateFileW(path, access, share, IntPtr.Zero, OpenExisting,
                OpenReparsePoint | (directory ? BackupSemantics : 0U), IntPtr.Zero);
            if (h.IsInvalid) {
                int err = Marshal.GetLastWin32Error();
                h.Dispose();
                throw new Win32Exception(err, "Cannot open " + path);
            }
            try {
                FileInfo info;
                if (!GetFileInformationByHandle(h, out info)) throw new Win32Exception(Marshal.GetLastWin32Error());
                if ((info.Attributes & ReparsePoint) != 0 ||
                    directory != ((info.Attributes & Directory) != 0) ||
                    (!directory && info.Links != 1))
                    throw new InvalidOperationException("Linked path, unexpected type, or hard-linked file: " + path);
                var actual = new StringBuilder(32768);
                uint n = GetFinalPathNameByHandleW(h, actual, (uint)actual.Capacity, 0);
                if (n == 0 || n >= (uint)actual.Capacity) throw new Win32Exception(Marshal.GetLastWin32Error());
                if (!String.Equals(actual.ToString(), @"\\?\" + path, StringComparison.OrdinalIgnoreCase))
                    throw new InvalidOperationException("The path resolves to another location: " + path);
                return h;
            } catch { h.Dispose(); throw; }
        }

        public static string Hash(SafeFileHandle handle) {
            // Hash the open file, not a mutable file name.
            using (var borrowed = new SafeFileHandle(handle.DangerousGetHandle(), false))
            using (var stream = new FileStream(borrowed, FileAccess.Read))
            using (var hash = SHA256.Create()) {
                stream.Seek(0, SeekOrigin.Begin);
                if (stream.Length > 64L * 1024L * 1024L)
                    throw new InvalidOperationException("Unexpected legacy release image size.");
                return BitConverter.ToString(hash.ComputeHash(stream)).Replace("-", "").ToLowerInvariant();
            }
        }

        public static void Move(SafeFileHandle source, string destination) {
            // FILE_RENAME_INFO for x64. ReplaceIfExists is false.
            // Change the name of the verified object, not another file at its former name.
            if (IntPtr.Size != 8) throw new PlatformNotSupportedException("Requires an x64 process.");
            byte[] name = Encoding.Unicode.GetBytes(destination);
            int size = checked(20 + name.Length + 2);
            var info = Marshal.AllocHGlobal(size);
            try {
                Marshal.Copy(new byte[size], 0, info, size);
                Marshal.WriteInt32(info, 16, name.Length);
                Marshal.Copy(name, 0, IntPtr.Add(info, 20), name.Length);
                if (!SetFileInformationByHandle(source, 3, info, (uint)size))
                    throw new Win32Exception(Marshal.GetLastWin32Error(), "Cannot rename the verified AppWrap program");
            } finally { Marshal.FreeHGlobal(info); }
        }

        public static void RenameKey(SafeRegistryHandle parent, string source, string dest) {
            int code = RegRenameKey(parent, source, dest);
            if (code != 0) throw new Win32Exception(code, "Cannot move the AppWrap registration");
        }
    }
}

