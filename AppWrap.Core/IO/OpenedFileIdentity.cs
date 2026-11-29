using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace AppWrap.Core.IO;

/// <summary>Validates an already opened regular local file against its selected path.
/// Does not open another handle, execute code, follow an accepted alias or grant ownership.</summary>
public static class OpenedFileIdentity
{
    public static void VerifyOpenedFile(FileStream file, string expectedPath)
    {
        ArgumentNullException.ThrowIfNull(file);
        InputRules.SafePath(expectedPath);
        if (GetFileType(file.SafeFileHandle) != 1 || !GetFileInformationByHandleEx(file.SafeFileHandle, 9, out var attributes, 8))
            throw new IOException("Could not establish the opened file's regular local identity.");
        if ((attributes.Attributes & (0x10u | 0x400u)) != 0)
            throw new UserInputException("Choose a regular file without a directory or reparse point.");
        var buffer = new StringBuilder(32768);
        var count = GetFinalPathNameByHandleW(file.SafeFileHandle, buffer, (uint)buffer.Capacity, 0);
        if (count == 0 || count >= buffer.Capacity) throw new IOException("Could not establish the opened file's local identity.");
        var actual = buffer.ToString();
        if (actual.StartsWith(@"\\?\", StringComparison.Ordinal)) actual = actual[4..];
        if (!string.Equals(actual, Path.GetFullPath(expectedPath), StringComparison.OrdinalIgnoreCase))
            throw new UserInputException("The selected file resolves through a link or alias. Choose its regular local file path.");
        InputRules.SafePath(expectedPath);
    }
    [StructLayout(LayoutKind.Sequential)] private struct FileAttributeTag { public uint Attributes; public uint ReparseTag; }
    [DllImport("kernel32.dll", SetLastError = true)] private static extern uint GetFileType(SafeFileHandle handle);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetFileInformationByHandleEx(SafeFileHandle handle, int informationClass, out FileAttributeTag information, uint size);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern uint GetFinalPathNameByHandleW(SafeFileHandle handle, StringBuilder path, uint length, uint flags);
}
