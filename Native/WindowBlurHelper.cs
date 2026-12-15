using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;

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
    /// Applies Windows 11 Acrylic/Mica backdrop and rounded corners to standard non-layered windows (e.g., SettingsWindow),
    /// with SetWindowCompositionAttribute fallback for Windows 10.
    /// </summary>
    public static void ApplyModernBackdrop(Window window, bool darkTheme, bool useAcrylic = true)
    {
        var hwnd = new WindowInteropHelper(window).Handle;
        if (hwnd == IntPtr.Zero) return;

        try
        {
            int darkMode = darkTheme ? 1 : 0;
            Win32Native.DwmSetWindowAttribute(hwnd, Win32Native.DWMWA_USE_IMMERSIVE_DARK_MODE, ref darkMode, sizeof(int));

            int cornerPref = Win32Native.DWMWCP_ROUND;
            Win32Native.DwmSetWindowAttribute(hwnd, Win32Native.DWMWA_WINDOW_CORNER_PREFERENCE, ref cornerPref, sizeof(int));

            int backdropType = useAcrylic ? Win32Native.DWMSBT_TRANSIENTWINDOW : Win32Native.DWMSBT_MAINWINDOW;
            int hr = Win32Native.DwmSetWindowAttribute(hwnd, Win32Native.DWMWA_SYSTEMBACKDROP_TYPE, ref backdropType, sizeof(int));

            if (hr != 0)
            {
                // Fallback for Windows 10 using SetWindowCompositionAttribute
                uint tintColor = darkTheme ? 0xB8181A22u : 0xC8F0F4FAu; // AABBGGRR
                ApplyAcrylicComposition(hwnd, tintColor);
            }
        }
        catch
        {
            // Graceful degradation if DWM backdrop is unsupported
        }
    }

    /// <summary>
    /// Applies Windows Acrylic blur via undocumented SetWindowCompositionAttribute (Win10/11).
    /// </summary>
    public static void ApplyAcrylicComposition(IntPtr hwnd, uint abgrTintColor)
    {
        if (hwnd == IntPtr.Zero) return;

        var accent = new Win32Native.AccentPolicy
        {
            AccentState = Win32Native.AccentState.ACCENT_ENABLE_ACRYLICBLURBEHIND,
            AccentFlags = 2,
            GradientColor = abgrTintColor,
            AnimationId = 0
        };

        int size = Marshal.SizeOf(accent);
        IntPtr accentPtr = Marshal.AllocHGlobal(size);
        try
        {
            Marshal.StructureToPtr(accent, accentPtr, false);
            var data = new Win32Native.WindowCompositionAttributeData
            {
                Attribute = 19, // WCA_ACCENT_POLICY
                SizeOfData = size,
                Data = accentPtr
            };
            Win32Native.SetWindowCompositionAttribute(hwnd, ref data);
        }
        finally
        {
            Marshal.FreeHGlobal(accentPtr);
        }
    }

    /// <summary>
    /// Applies DWM blur restricted to a rounded rectangle region inside a transparent WPF window
    /// (prevents rectangular blur artifacts behind overflow areas such as magnified dock icons).
    /// Properly frees the GDI HRGN immediately after DWM copies it.
    /// </summary>
    public static void ApplyRoundedBlurRegion(Window window, Rect dipRect, double cornerRadiusDip)
    {
        var hwnd = new WindowInteropHelper(window).Handle;
        if (hwnd == IntPtr.Zero || dipRect.Width <= 1 || dipRect.Height <= 1) return;

        var source = PresentationSource.FromVisual(window);
        if (source?.CompositionTarget == null) return;

        Matrix toDevice = source.CompositionTarget.TransformToDevice;
        int left = (int)Math.Round(dipRect.Left * toDevice.M11);
        int top = (int)Math.Round(dipRect.Top * toDevice.M22);
        int right = (int)Math.Round(dipRect.Right * toDevice.M11);
        int bottom = (int)Math.Round(dipRect.Bottom * toDevice.M22);
        int ellipse = (int)Math.Round(cornerRadiusDip * 2.0 * toDevice.M11);

        IntPtr hrgn = Win32Native.CreateRoundRectRgn(left, top, right, bottom, ellipse, ellipse);
        if (hrgn == IntPtr.Zero) return;

        try
        {
            var bb = new Win32Native.DWM_BLURBEHIND
            {
                dwFlags = Win32Native.DWM_BB_ENABLE | Win32Native.DWM_BB_BLURREGION,
                fEnable = true,
                hRgnBlur = hrgn,
                fTransitionOnMaximized = false
            };
            Win32Native.DwmEnableBlurBehindWindow(hwnd, ref bb);
        }
        finally
        {
            Win32Native.DeleteObject(hrgn);
        }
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
