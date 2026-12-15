using System.Collections.Concurrent;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace GlassDock.Native;

public sealed record WindowSnapshot(
    BitmapSource Image,
    Rect ScreenBoundsPixels,
    bool WasMaximized);

public static class WindowSnapshotHelper
{
    private static readonly ConcurrentDictionary<IntPtr, WindowSnapshot> CachedSnapshots = new();

    public static WindowSnapshot? CaptureWindow(IntPtr hwnd)
    {
        if (hwnd == IntPtr.Zero || !Win32Native.IsWindow(hwnd) || Win32Native.IsIconic(hwnd))
            return null;

        if (!Win32Native.GetWindowRect(hwnd, out Win32Native.RECT rawRect))
            return null;

        int width = rawRect.Width;
        int height = rawRect.Height;
        if (width <= 8 || height <= 8)
            return null;

        WindowEnumerator.GetExtendedBounds(hwnd, out Win32Native.RECT extRect);
        bool isMaximized = Win32Native.IsZoomed(hwnd);

        IntPtr windowDc = IntPtr.Zero;
        IntPtr memDc = IntPtr.Zero;
        IntPtr hBitmap = IntPtr.Zero;
        IntPtr oldObj = IntPtr.Zero;

        try
        {
            windowDc = Win32Native.GetWindowDC(hwnd);
            if (windowDc == IntPtr.Zero)
                return null;

            memDc = Win32Native.CreateCompatibleDC(windowDc);
            if (memDc == IntPtr.Zero)
                return null;

            hBitmap = Win32Native.CreateCompatibleBitmap(windowDc, width, height);
            if (hBitmap == IntPtr.Zero)
                return null;

            oldObj = Win32Native.SelectObject(memDc, hBitmap);

            // PW_RENDERFULLCONTENT captures DirectComposition/DWM apps (Chrome, VS Code, Electron, WPF)
            bool captured = Win32Native.PrintWindow(hwnd, memDc, Win32Native.PW_RENDERFULLCONTENT);
            if (!captured)
            {
                captured = Win32Native.PrintWindow(hwnd, memDc, 0);
            }

            if (!captured)
                return null;

            var bmpSource = Imaging.CreateBitmapSourceFromHBitmap(
                hBitmap,
                IntPtr.Zero,
                Int32Rect.Empty,
                BitmapSizeOptions.FromEmptyOptions());

            // Crop invisible Windows 10/11 drop-shadow border so the warp matches the visible extended frame
            BitmapSource finalSource = bmpSource;
            int cropLeft = Math.Max(0, extRect.Left - rawRect.Left);
            int cropTop = Math.Max(0, extRect.Top - rawRect.Top);
            int cropW = Math.Min(bmpSource.PixelWidth - cropLeft, extRect.Width);
            int cropH = Math.Min(bmpSource.PixelHeight - cropTop, extRect.Height);

            if (cropW > 16 && cropH > 16 &&
                (cropLeft > 0 || cropTop > 0 || cropW < bmpSource.PixelWidth || cropH < bmpSource.PixelHeight))
            {
                finalSource = new CroppedBitmap(bmpSource, new Int32Rect(cropLeft, cropTop, cropW, cropH));
            }

            finalSource.Freeze();

            var bounds = new Rect(
                extRect.Left,
                extRect.Top,
                Math.Max(1, extRect.Width),
                Math.Max(1, extRect.Height));

            var snapshot = new WindowSnapshot(finalSource, bounds, isMaximized);
            CacheSnapshot(hwnd, snapshot);
            return snapshot;
        }
        catch
        {
            return null;
        }
        finally
        {
            if (oldObj != IntPtr.Zero && memDc != IntPtr.Zero)
                Win32Native.SelectObject(memDc, oldObj);
            if (hBitmap != IntPtr.Zero)
                Win32Native.DeleteObject(hBitmap);
            if (memDc != IntPtr.Zero)
                Win32Native.DeleteDC(memDc);
            if (windowDc != IntPtr.Zero)
                Win32Native.ReleaseDC(hwnd, windowDc);
        }
    }

    public static void CacheSnapshot(IntPtr hwnd, WindowSnapshot snapshot)
    {
        if (CachedSnapshots.Count > 24)
            PruneDeadWindows();
        CachedSnapshots[hwnd] = snapshot;
    }

    public static WindowSnapshot? GetCachedSnapshot(IntPtr hwnd)
    {
        return CachedSnapshots.TryGetValue(hwnd, out var snap) ? snap : null;
    }

    public static Rect GetRestoredBoundsEstimate(IntPtr hwnd)
    {
        var placement = new Win32Native.WINDOWPLACEMENT
        {
            length = Marshal.SizeOf<Win32Native.WINDOWPLACEMENT>()
        };

        if (Win32Native.GetWindowPlacement(hwnd, ref placement))
        {
            // If window will restore maximized, return monitor work area
            if ((placement.flags & 0x0002) != 0) // WPF_RESTORETOMAXIMIZED
            {
                IntPtr hMon = Win32Native.MonitorFromWindow(hwnd, Win32Native.MONITOR_DEFAULTTONEAREST);
                var mon = new Win32Native.MONITORINFO { cbSize = (uint)Marshal.SizeOf<Win32Native.MONITORINFO>() };
                if (Win32Native.GetMonitorInfo(hMon, ref mon))
                {
                    return new Rect(mon.rcWork.Left, mon.rcWork.Top, mon.rcWork.Width, mon.rcWork.Height);
                }
            }

            var r = placement.rcNormalPosition;
            if (r.Width > 32 && r.Height > 32)
            {
                return new Rect(r.Left, r.Top, r.Width, r.Height);
            }
        }

        // Default centered estimate on primary monitor
        return new Rect(160, 100, 1000, 680);
    }

    /// <summary>
    /// Creates a crisp frosted fallback preview card when restoring a window that was minimized
    /// outside GlassDock (so no pre-minimize snapshot was cached).
    /// </summary>
    public static BitmapSource CreateFallbackPreview(string title, ImageSource? appIcon, int width = 640, int height = 420)
    {
        var dv = new DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            var bgBrush = new LinearGradientBrush(
                Color.FromArgb(240, 28, 32, 44),
                Color.FromArgb(245, 16, 19, 28),
                45);
            var borderPen = new Pen(new SolidColorBrush(Color.FromArgb(90, 255, 255, 255)), 2);
            dc.DrawRoundedRectangle(bgBrush, borderPen, new Rect(1, 1, width - 2, height - 2), 14, 14);

            // Title bar shimmer
            dc.DrawRectangle(new SolidColorBrush(Color.FromArgb(22, 255, 255, 255)), null, new Rect(2, 2, width - 4, 38));

            if (appIcon != null)
            {
                double iconSize = 84;
                dc.DrawImage(appIcon, new Rect((width - iconSize) / 2, (height - iconSize) / 2 - 12, iconSize, iconSize));
            }
        }

        var rtb = new RenderTargetBitmap(width, height, 96, 96, PixelFormats.Pbgra32);
        rtb.Render(dv);
        rtb.Freeze();
        return rtb;
    }

    public static void PruneDeadWindows()
    {
        foreach (var key in CachedSnapshots.Keys)
        {
            if (!Win32Native.IsWindow(key))
                CachedSnapshots.TryRemove(key, out _);
        }
    }
}
