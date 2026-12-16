using System.Collections.Concurrent;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace GlassDock.Native;

public sealed record ShortcutTarget(
    string TargetPath,
    string Arguments,
    string WorkingDirectory,
    string IconPath,
    string DisplayName);

public static class IconExtractor
{
    private static readonly ConcurrentDictionary<string, ImageSource> PathCache = new(StringComparer.OrdinalIgnoreCase);

    public static void ClearCache() => PathCache.Clear();

    public static ImageSource? GetStockIcon(int stockIconId)
    {
        string key = $"stock:{stockIconId}";
        if (PathCache.TryGetValue(key, out var cached))
            return cached;

        try
        {
            var info = new Win32Native.SHSTOCKICONINFO
            {
                cbSize = (uint)Marshal.SizeOf<Win32Native.SHSTOCKICONINFO>()
            };

            // Try high-res Jumbo/ExtraLarge via system image list index first
            if (Win32Native.SHGetStockIconInfo(stockIconId, Win32Native.SHGSI_SYSICONINDEX, ref info) == 0)
            {
                var jumbo = GetIconFromShellImageList(info.iSysImageIndex, Win32Native.SHIL_JUMBO);
                if (jumbo != null && !IsMostlyTinyInJumbo(jumbo))
                {
                    PathCache[key] = jumbo;
                    return jumbo;
                }

                var extraLarge = GetIconFromShellImageList(info.iSysImageIndex, Win32Native.SHIL_EXTRALARGE);
                if (extraLarge != null)
                {
                    PathCache[key] = extraLarge;
                    return extraLarge;
                }
            }

            // Fallback to direct SHGSI_ICON | SHGSI_LARGEICON
            info = new Win32Native.SHSTOCKICONINFO
            {
                cbSize = (uint)Marshal.SizeOf<Win32Native.SHSTOCKICONINFO>()
            };
            if (Win32Native.SHGetStockIconInfo(stockIconId, Win32Native.SHGSI_ICON | Win32Native.SHGSI_LARGEICON, ref info) == 0 &&
                info.hIcon != IntPtr.Zero)
            {
                try
                {
                    var bmp = ConvertHIconToFrozenBitmap(info.hIcon);
                    if (bmp != null)
                        PathCache[key] = bmp;
                    return bmp;
                }
                finally
                {
                    Win32Native.DestroyIcon(info.hIcon);
                }
            }
        }
        catch
        {
            // Ignore stock icon lookup failures
        }

        return null;
    }

    public static long GetRecycleBinItemCount()
    {
        try
        {
            var info = new Win32Native.SHQUERYRBINFO
            {
                cbSize = Marshal.SizeOf<Win32Native.SHQUERYRBINFO>()
            };
            if (Win32Native.SHQueryRecycleBin(null, ref info) == 0)
                return Math.Max(0, info.i64NumItems);
        }
        catch
        {
            // Ignore query failures
        }
        return 0;
    }

    public static void EmptyRecycleBin(IntPtr ownerHwnd = default)
    {
        try
        {
            Win32Native.SHEmptyRecycleBin(
                ownerHwnd,
                null,
                Win32Native.SHERB_NOCONFIRMATION | Win32Native.SHERB_NOPROGRESSUI);
        }
        catch
        {
            // Ignore shell empty failures
        }
    }

    public static ImageSource? GetIconForFile(string? filePath)
    {
        if (string.IsNullOrWhiteSpace(filePath))
            return null;

        string normalized = Environment.ExpandEnvironmentVariables(filePath.Trim());
        if (PathCache.TryGetValue(normalized, out var cached))
            return cached;

        ImageSource? icon = ExtractHighResShellIcon(normalized);
        if (icon != null)
        {
            if (PathCache.Count > 256)
                PathCache.Clear();
            PathCache[normalized] = icon;
        }
        return icon;
    }

    public static ImageSource? GetIconForWindow(IntPtr hwnd, string? executablePath)
    {
        // Prefer high-resolution shell icon from executable path first (much crisper than 32x32 WM_GETICON)
        if (!string.IsNullOrWhiteSpace(executablePath) && File.Exists(executablePath))
        {
            var exeIcon = GetIconForFile(executablePath);
            if (exeIcon != null)
                return exeIcon;
        }

        if (hwnd == IntPtr.Zero)
            return null;

        IntPtr hIcon = IntPtr.Zero;
        if (Win32Native.SendMessageTimeout(hwnd, Win32Native.WM_GETICON, new IntPtr(Win32Native.ICON_BIG), IntPtr.Zero,
                Win32Native.SMTO_ABORTIFHUNG, 80, out IntPtr result) != IntPtr.Zero && result != IntPtr.Zero)
        {
            hIcon = result;
        }
        else if (Win32Native.SendMessageTimeout(hwnd, Win32Native.WM_GETICON, new IntPtr(Win32Native.ICON_SMALL2), IntPtr.Zero,
                     Win32Native.SMTO_ABORTIFHUNG, 80, out result) != IntPtr.Zero && result != IntPtr.Zero)
        {
            hIcon = result;
        }
        else
        {
            hIcon = Win32Native.GetClassLongPtr(hwnd, Win32Native.GCLP_HICON);
            if (hIcon == IntPtr.Zero)
                hIcon = Win32Native.GetClassLongPtr(hwnd, Win32Native.GCLP_HICONSM);
        }

        if (hIcon == IntPtr.Zero)
            return null;

        // Note: WM_GETICON / GCLP_HICON handles are owned by the target window class; do NOT destroy them!
        return ConvertHIconToFrozenBitmap(hIcon);
    }

    private static ImageSource? ExtractHighResShellIcon(string path)
    {
        try
        {
            bool exists = File.Exists(path) || Directory.Exists(path);
            uint flags = Win32Native.SHGFI_SYSICONINDEX;
            if (!exists)
                flags |= Win32Native.SHGFI_USEFILEATTRIBUTES;

            var shfi = new Win32Native.SHFILEINFO();
            IntPtr res = Win32Native.SHGetFileInfo(
                path,
                Win32Native.FILE_ATTRIBUTE_NORMAL,
                ref shfi,
                (uint)Marshal.SizeOf<Win32Native.SHFILEINFO>(),
                flags);

            if (res != IntPtr.Zero)
            {
                // Try ExtraLarge (48x48) or Jumbo (256x256)
                var jumbo = GetIconFromShellImageList(shfi.iIcon, Win32Native.SHIL_JUMBO);
                if (jumbo != null && !IsMostlyTinyInJumbo(jumbo))
                    return jumbo;

                var extraLarge = GetIconFromShellImageList(shfi.iIcon, Win32Native.SHIL_EXTRALARGE);
                if (extraLarge != null)
                    return extraLarge;

                if (jumbo != null)
                    return jumbo;
            }

            // Fallback: standard SHGFI_ICON | SHGFI_LARGEICON
            shfi = new Win32Native.SHFILEINFO();
            uint iconFlags = Win32Native.SHGFI_ICON | Win32Native.SHGFI_LARGEICON;
            if (!exists)
                iconFlags |= Win32Native.SHGFI_USEFILEATTRIBUTES;

            Win32Native.SHGetFileInfo(
                path,
                Win32Native.FILE_ATTRIBUTE_NORMAL,
                ref shfi,
                (uint)Marshal.SizeOf<Win32Native.SHFILEINFO>(),
                iconFlags);

            if (shfi.hIcon != IntPtr.Zero)
            {
                try
                {
                    return ConvertHIconToFrozenBitmap(shfi.hIcon);
                }
                finally
                {
                    Win32Native.DestroyIcon(shfi.hIcon);
                }
            }
        }
        catch
        {
            // Ignore shell icon extraction failures
        }

        return null;
    }

    private static BitmapSource? GetIconFromShellImageList(int iconIndex, int shilType)
    {
        Guid iid = Win32Native.IID_IImageList;
        int hr = Win32Native.SHGetImageList(shilType, ref iid, out Win32Native.IImageList? imgList);
        if (hr != 0 || imgList == null)
            return null;

        IntPtr hIcon = IntPtr.Zero;
        try
        {
            if (imgList.GetIcon(iconIndex, Win32Native.ILD_TRANSPARENT, out hIcon) == 0 && hIcon != IntPtr.Zero)
            {
                return ConvertHIconToFrozenBitmap(hIcon);
            }
        }
        finally
        {
            if (hIcon != IntPtr.Zero)
                Win32Native.DestroyIcon(hIcon);
            Marshal.ReleaseComObject(imgList);
        }

        return null;
    }

    /// <summary>
    /// Windows SHIL_JUMBO places 32x32/48x48 icons in the top-left corner of a 256x256 transparent canvas
    /// when no 256px resource exists. Detect that case so we fall back to crisp 48x48 SHIL_EXTRALARGE instead.
    /// </summary>
    private static bool IsMostlyTinyInJumbo(BitmapSource bmp)
    {
        if (bmp.PixelWidth < 128 || bmp.PixelHeight < 128)
            return false;

        try
        {
            // Check bottom-right quadrant alpha values
            int sampleSize = 64;
            int x = bmp.PixelWidth / 2;
            int y = bmp.PixelHeight / 2;
            var cropped = new CroppedBitmap(bmp, new Int32Rect(x, y, sampleSize, sampleSize));
            int stride = sampleSize * 4;
            byte[] pixels = new byte[stride * sampleSize];
            cropped.CopyPixels(pixels, stride, 0);

            for (int i = 3; i < pixels.Length; i += 16)
            {
                if (pixels[i] > 16)
                    return false; // Has real pixels in lower-right quadrant -> true high-res icon
            }
            return true;
        }
        catch
        {
            return false;
        }
    }

    private static BitmapSource? ConvertHIconToFrozenBitmap(IntPtr hIcon)
    {
        try
        {
            var src = Imaging.CreateBitmapSourceFromHIcon(
                hIcon,
                Int32Rect.Empty,
                BitmapSizeOptions.FromEmptyOptions());

            // Downscale oversized 256x256 jumbo bitmaps to crisp 112x112 to cut memory footprint ~5x
            // while remaining razor-sharp even at 2.2x magnification on 150% DPI displays
            if (src.PixelWidth > 128 || src.PixelHeight > 128)
            {
                double scale = 112.0 / Math.Max(src.PixelWidth, src.PixelHeight);
                var scaled = new TransformedBitmap(src, new ScaleTransform(scale, scale));
                scaled.Freeze();
                return scaled;
            }

            src.Freeze();
            return src;
        }
        catch
        {
            return null;
        }
    }

    public static ShortcutTarget? ResolveShortcut(string lnkPath)
    {
        if (!File.Exists(lnkPath))
            return null;

        object? shellLinkObj = null;
        try
        {
            shellLinkObj = new Win32Native.ShellLink();
            var link = (Win32Native.IShellLinkW)shellLinkObj;
            var file = (Win32Native.IPersistFile)shellLinkObj;
            file.Load(lnkPath, 0);

            var targetBuf = new StringBuilder(1024);
            var argsBuf = new StringBuilder(1024);
            var workDirBuf = new StringBuilder(1024);
            var iconBuf = new StringBuilder(1024);

            link.GetPath(targetBuf, targetBuf.Capacity, IntPtr.Zero, 0);
            link.GetArguments(argsBuf, argsBuf.Capacity);
            link.GetWorkingDirectory(workDirBuf, workDirBuf.Capacity);
            link.GetIconLocation(iconBuf, iconBuf.Capacity, out _);

            string target = targetBuf.ToString().Trim();
            if (string.IsNullOrWhiteSpace(target))
                return null;

            string displayName = Path.GetFileNameWithoutExtension(lnkPath);
            string iconPath = iconBuf.ToString().Trim();
            if (string.IsNullOrWhiteSpace(iconPath) || !File.Exists(Environment.ExpandEnvironmentVariables(iconPath)))
                iconPath = target;

            return new ShortcutTarget(
                target,
                argsBuf.ToString().Trim(),
                workDirBuf.ToString().Trim(),
                iconPath,
                displayName);
        }
        catch
        {
            return null;
        }
        finally
        {
            if (shellLinkObj != null)
                Marshal.ReleaseComObject(shellLinkObj);
        }
    }
}
