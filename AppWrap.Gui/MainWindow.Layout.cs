using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;

namespace AppWrap.Gui;
public partial class MainWindow
{
    private void ConfigureHorizontalResize()
    {
        var source = HwndSource.FromHwnd(new WindowInteropHelper(this).Handle); source?.AddHook(WindowSizingHook);
        var work = SystemParameters.WorkArea; MinHeight = Math.Min(600, work.Height); Height = work.Height; Top = work.Top;
        WindowState = System.Windows.WindowState.Maximized;
    }
    private IntPtr WindowSizingHook(IntPtr hwnd, int message, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (message == 0x0024)
        {
            var monitor = MonitorFromWindow(hwnd, 2); var info = new MonitorInfo { Size = Marshal.SizeOf<MonitorInfo>() };
            if (GetMonitorInfoW(monitor, ref info))
            {
                var bounds = Marshal.PtrToStructure<MinMaxInfo>(lParam); var height = info.Work.Bottom - info.Work.Top;
                bounds.MinimumTrack.Y = height; bounds.MaximumTrack.Y = height;
                Marshal.StructureToPtr(bounds, lParam, false);
            }
        }
        return IntPtr.Zero;
    }
    [StructLayout(LayoutKind.Sequential)] private struct NativePoint { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] private struct NativeRect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] private struct MinMaxInfo { public NativePoint Reserved, MaximumSize, MaximumPosition, MinimumTrack, MaximumTrack; }
    [StructLayout(LayoutKind.Sequential)] private struct MonitorInfo { public int Size; public NativeRect Monitor, Work; public uint Flags; }
    [DllImport("user32.dll")] private static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool GetMonitorInfoW(IntPtr monitor, ref MonitorInfo information);
}
