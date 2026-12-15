using System.Runtime.InteropServices;

namespace GlassDock.Native;

public static class FullscreenDetector
{
    private static readonly uint SelfProcessId = (uint)Environment.ProcessId;

    private static readonly HashSet<string> DesktopClasses = new(StringComparer.OrdinalIgnoreCase)
    {
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd"
    };

    public static bool IsFullscreenAppActive()
    {
        try
        {
            // 1. Check Shell notification state (catches Direct3D exclusive games & presentations)
            if (Win32Native.SHQueryUserNotificationState(out var state) == 0)
            {
                if (state == Win32Native.QUERY_USER_NOTIFICATION_STATE.QUNS_RUNNING_D3D_FULL_SCREEN ||
                    state == Win32Native.QUERY_USER_NOTIFICATION_STATE.QUNS_PRESENTATION_MODE)
                {
                    return true;
                }
            }

            // 2. Check if the active foreground window covers its entire monitor (borderless fullscreen / YouTube / games)
            IntPtr fg = Win32Native.GetForegroundWindow();
            if (fg == IntPtr.Zero || fg == Win32Native.GetShellWindow())
                return false;

            Win32Native.GetWindowThreadProcessId(fg, out uint pid);
            if (pid == SelfProcessId)
                return false;

            string className = WindowEnumerator.GetClassName(fg);
            if (DesktopClasses.Contains(className))
                return false;

            if (Win32Native.IsIconic(fg))
                return false;

            if (!Win32Native.GetWindowRect(fg, out Win32Native.RECT winRect))
                return false;

            IntPtr hMonitor = Win32Native.MonitorFromWindow(fg, Win32Native.MONITOR_DEFAULTTONEAREST);
            if (hMonitor == IntPtr.Zero)
                return false;

            var monInfo = new Win32Native.MONITORINFO
            {
                cbSize = (uint)Marshal.SizeOf<Win32Native.MONITORINFO>()
            };

            if (!Win32Native.GetMonitorInfo(hMonitor, ref monInfo))
                return false;

            var mon = monInfo.rcMonitor;
            const int tolerance = 2;

            bool coversFullMonitor =
                winRect.Left <= mon.Left + tolerance &&
                winRect.Top <= mon.Top + tolerance &&
                winRect.Right >= mon.Right - tolerance &&
                winRect.Bottom >= mon.Bottom - tolerance;

            return coversFullMonitor;
        }
        catch
        {
            return false;
        }
    }
}
