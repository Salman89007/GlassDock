using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;

namespace GlassDock.Native;

public static class WindowBlurHelper
{
    public static void HideFromAltTab(Window window, bool noActivate = false, bool clickThrough = false)
    {
        var hwnd = new WindowInteropHelper(window).Handle;
        if (hwnd == IntPtr.Zero) return;

        var exStyle = (uint)Win32Native.GetWindowLongPtr(hwnd, Win32Native.GWL_EXSTYLE).ToInt64();
        exStyle |= Win32Native.WS_EX_TOOLWINDOW;
        exStyle &= ~Win32Native.WS_EX_APPWINDOW;

        if (noActivate)
            exStyle |= Win32Native.WS_EX_NOACTIVATE;
        if (clickThrough)
            exStyle |= Win32Native.WS_EX_TRANSPARENT | Win32Native.WS_EX_LAYERED;

        Win32Native.SetWindowLongPtr(hwnd, Win32Native.GWL_EXSTYLE, new IntPtr(exStyle));
        SuppressDwmWindowFrameBorder(hwnd);
        DisableLegacyBlurBehind(hwnd);
    }

    public static void SetClickThrough(Window window, bool clickThrough)
    {
        var hwnd = new WindowInteropHelper(window).Handle;
        if (hwnd == IntPtr.Zero) return;

        var exStyle = (uint)Win32Native.GetWindowLongPtr(hwnd, Win32Native.GWL_EXSTYLE).ToInt64();
        if (clickThrough)
            exStyle |= Win32Native.WS_EX_TRANSPARENT;
        else
            exStyle &= ~Win32Native.WS_EX_TRANSPARENT;

        Win32Native.SetWindowLongPtr(hwnd, Win32Native.GWL_EXSTYLE, new IntPtr(exStyle));
    }

    /// <summary>
    /// Ensures Windows 11 DWM never paints a 1px grey window border, shadow frame, or backdrop box
    /// around full-width/transparent layered overlay windows (Dock, Dynamic Island, Magic Lamp).
    /// </summary>
    public static void SuppressDwmWindowFrameBorder(IntPtr hwnd)
    {
        if (hwnd == IntPtr.Zero) return;

        try
        {
            int ncrp = Win32Native.DWMNCRP_DISABLED;
            Win32Native.DwmSetWindowAttribute(hwnd, Win32Native.DWMWA_NCRENDERING_POLICY, ref ncrp, sizeof(int));

            int cornerPref = Win32Native.DWMWCP_DONOTROUND;
            Win32Native.DwmSetWindowAttribute(hwnd, Win32Native.DWMWA_WINDOW_CORNER_PREFERENCE, ref cornerPref, sizeof(int));

            uint borderNone = Win32Native.DWMWA_COLOR_NONE;
            Win32Native.DwmSetWindowAttribute(hwnd, Win32Native.DWMWA_BORDER_COLOR, ref borderNone, sizeof(uint));

            int backdropNone = Win32Native.DWMSBT_NONE;
            Win32Native.DwmSetWindowAttribute(hwnd, Win32Native.DWMWA_SYSTEMBACKDROP_TYPE, ref backdropNone, sizeof(int));
        }
        catch
        {
            // Older Windows 10 builds ignore unsupported DWM attributes gracefully
        }
    }

    /// <summary>
    /// Explicitly disables legacy Win7 DwmEnableBlurBehindWindow on layered WPF overlays,
    /// preventing Windows 10/11 DWM from painting flat greyish bar/rectangle fallback regions.
    /// </summary>
    public static void DisableLegacyBlurBehind(IntPtr hwnd)
    {
        if (hwnd == IntPtr.Zero) return;

        try
        {
            var bb = new Win32Native.DWM_BLURBEHIND
            {
                dwFlags = Win32Native.DWM_BB_ENABLE,
                fEnable = false,
                hRgnBlur = IntPtr.Zero,
                fTransitionOnMaximized = false
            };
            Win32Native.DwmEnableBlurBehindWindow(hwnd, ref bb);
        }
        catch
        {
            // Ignore if DWM composition is unavailable
        }
    }

    public static Rect GetPrimaryMonitorBoundsPixels()
    {
        try
        {
            IntPtr hMon = Win32Native.MonitorFromPoint(new Win32Native.POINT { X = 0, Y = 0 }, Win32Native.MONITOR_DEFAULTTOPRIMARY);
            if (hMon != IntPtr.Zero)
            {
                var info = new Win32Native.MONITORINFO
                {
                    cbSize = (uint)Marshal.SizeOf<Win32Native.MONITORINFO>()
                };
                if (Win32Native.GetMonitorInfo(hMon, ref info) && info.rcMonitor.Width > 0 && info.rcMonitor.Height > 0)
                {
                    return new Rect(info.rcMonitor.Left, info.rcMonitor.Top, info.rcMonitor.Width, info.rcMonitor.Height);
                }
            }
        }
        catch
        {
            // Fallback below
        }

        return new Rect(0, 0, SystemParameters.PrimaryScreenWidth, SystemParameters.PrimaryScreenHeight);
    }

    public static void EnsureTopmostNoActivate(Window window)
    {
        var hwnd = new WindowInteropHelper(window).Handle;
        if (hwnd == IntPtr.Zero) return;

        Win32Native.SetWindowPos(
            hwnd,
            Win32Native.HWND_TOPMOST,
            0, 0, 0, 0,
            Win32Native.SWP_NOMOVE | Win32Native.SWP_NOSIZE | Win32Native.SWP_NOACTIVATE);
    }
}
