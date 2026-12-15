using System.Diagnostics;
using System.IO;
using System.Text;
using System.Windows;
using GlassDock.Models;

namespace GlassDock.Native;

public static class WindowEnumerator
{
    private static readonly uint SelfProcessId = (uint)Environment.ProcessId;

    private static readonly HashSet<string> ExcludedClassNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow",
        "Windows.UI.Core.CoreWindow",
        "ForegroundStaging",
        "MultitaskingViewFrame",
        "TaskListThumbnailWnd"
    };

    public static List<RunningWindowInfo> GetRunningTaskbarWindows()
    {
        var results = new List<RunningWindowInfo>();
        IntPtr shellWindow = Win32Native.GetShellWindow();
        IntPtr foregroundHwnd = Win32Native.GetForegroundWindow();

        Win32Native.EnumWindows((hwnd, _) =>
        {
            if (hwnd == shellWindow || !IsTaskbarWindow(hwnd))
                return true;

            Win32Native.GetWindowThreadProcessId(hwnd, out uint pid);
            if (pid == 0 || pid == SelfProcessId)
                return true;

            string title = GetWindowTitle(hwnd);
            if (string.IsNullOrWhiteSpace(title))
                return true;

            string exePath = GetProcessExecutablePath(pid);

            // Handle UWP apps hosted inside ApplicationFrameHost.exe
            if (!string.IsNullOrEmpty(exePath) &&
                exePath.EndsWith("ApplicationFrameHost.exe", StringComparison.OrdinalIgnoreCase))
            {
                uint realPid = FindUwpChildProcessId(hwnd, pid);
                if (realPid != 0 && realPid != pid)
                {
                    string uwpExe = GetProcessExecutablePath(realPid);
                    if (!string.IsNullOrEmpty(uwpExe))
                    {
                        exePath = uwpExe;
                        pid = realPid;
                    }
                }
            }

            bool isMinimized = Win32Native.IsIconic(hwnd);
            bool isForeground = hwnd == foregroundHwnd;

            results.Add(new RunningWindowInfo(hwnd, pid, title, exePath, isMinimized, isForeground));
            return true;
        }, IntPtr.Zero);

        return results;
    }

    private static bool IsTaskbarWindow(IntPtr hwnd)
    {
        if (!Win32Native.IsWindowVisible(hwnd))
            return false;

        // Skip cloaked windows (background UWP apps, other virtual desktops)
        if (Win32Native.DwmGetWindowAttribute(hwnd, Win32Native.DWMWA_CLOAKED, out int cloaked, sizeof(int)) == 0 &&
            cloaked != 0)
        {
            return false;
        }

        uint exStyle = (uint)Win32Native.GetWindowLongPtr(hwnd, Win32Native.GWL_EXSTYLE).ToInt64();
        if ((exStyle & Win32Native.WS_EX_TOOLWINDOW) != 0)
            return false;

        bool hasAppWindowStyle = (exStyle & Win32Native.WS_EX_APPWINDOW) != 0;
        if (!hasAppWindowStyle)
        {
            IntPtr owner = Win32Native.GetWindow(hwnd, Win32Native.GW_OWNER);
            if (owner != IntPtr.Zero)
                return false;
        }

        string className = GetClassName(hwnd);
        if (ExcludedClassNames.Contains(className))
            return false;

        int titleLen = Win32Native.GetWindowTextLength(hwnd);
        if (titleLen <= 0)
            return false;

        return true;
    }

    private static uint FindUwpChildProcessId(IntPtr parentHwnd, uint hostPid)
    {
        uint foundPid = 0;
        Win32Native.EnumChildWindows(parentHwnd, (childHwnd, _) =>
        {
            Win32Native.GetWindowThreadProcessId(childHwnd, out uint childPid);
            if (childPid != 0 && childPid != hostPid)
            {
                foundPid = childPid;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return foundPid;
    }

    public static string GetWindowTitle(IntPtr hwnd)
    {
        int len = Win32Native.GetWindowTextLength(hwnd);
        if (len <= 0) return string.Empty;
        var sb = new StringBuilder(len + 1);
        Win32Native.GetWindowText(hwnd, sb, sb.Capacity);
        return sb.ToString();
    }

    public static string GetClassName(IntPtr hwnd)
    {
        var sb = new StringBuilder(128);
        Win32Native.GetClassName(hwnd, sb, sb.Capacity);
        return sb.ToString();
    }

    public static string GetProcessExecutablePath(uint pid)
    {
        IntPtr hProcess = Win32Native.OpenProcess(Win32Native.PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
        if (hProcess == IntPtr.Zero)
            return string.Empty;

        try
        {
            var sb = new StringBuilder(1024);
            uint size = (uint)sb.Capacity;
            if (Win32Native.QueryFullProcessImageName(hProcess, 0, sb, ref size))
                return sb.ToString();
        }
        finally
        {
            Win32Native.CloseHandle(hProcess);
        }

        return string.Empty;
    }

    public static void ActivateWindow(IntPtr hwnd)
    {
        if (hwnd == IntPtr.Zero || !Win32Native.IsWindow(hwnd))
            return;

        if (Win32Native.IsIconic(hwnd))
        {
            Win32Native.ShowWindow(hwnd, Win32Native.SW_RESTORE);
        }

        IntPtr foreground = Win32Native.GetForegroundWindow();
        uint currentThread = Win32Native.GetCurrentThreadId();
        uint fgThread = foreground != IntPtr.Zero
            ? Win32Native.GetWindowThreadProcessId(foreground, out _)
            : 0;
        uint targetThread = Win32Native.GetWindowThreadProcessId(hwnd, out _);

        bool attachedFg = false;
        bool attachedTarget = false;
        try
        {
            if (fgThread != 0 && fgThread != currentThread)
                attachedFg = Win32Native.AttachThreadInput(currentThread, fgThread, true);
            if (targetThread != 0 && targetThread != currentThread && targetThread != fgThread)
                attachedTarget = Win32Native.AttachThreadInput(currentThread, targetThread, true);

            Win32Native.BringWindowToTop(hwnd);
            Win32Native.SetForegroundWindow(hwnd);
        }
        finally
        {
            if (attachedTarget)
                Win32Native.AttachThreadInput(currentThread, targetThread, false);
            if (attachedFg)
                Win32Native.AttachThreadInput(currentThread, fgThread, false);
        }
    }

    public static void MinimizeWindowImmediate(IntPtr hwnd)
    {
        if (hwnd != IntPtr.Zero && Win32Native.IsWindow(hwnd))
        {
            Win32Native.ShowWindowAsync(hwnd, Win32Native.SW_MINIMIZE);
        }
    }

    public static void CloseWindow(IntPtr hwnd)
    {
        if (hwnd != IntPtr.Zero && Win32Native.IsWindow(hwnd))
        {
            Win32Native.PostMessage(hwnd, Win32Native.WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
        }
    }

    public static bool IsForegroundMaximizedOrOverlapping(Rect dockScreenPixels)
    {
        IntPtr fg = Win32Native.GetForegroundWindow();
        if (fg == IntPtr.Zero || fg == Win32Native.GetShellWindow())
            return false;

        Win32Native.GetWindowThreadProcessId(fg, out uint pid);
        if (pid == SelfProcessId)
            return false;

        string cls = GetClassName(fg);
        if (ExcludedClassNames.Contains(cls))
            return false;

        if (Win32Native.IsIconic(fg))
            return false;

        if (Win32Native.IsZoomed(fg))
            return true;

        if (GetExtendedBounds(fg, out Win32Native.RECT rect))
        {
            var winRect = new Rect(rect.Left, rect.Top, Math.Max(0, rect.Width), Math.Max(0, rect.Height));
            return winRect.IntersectsWith(dockScreenPixels);
        }

        return false;
    }

    internal static bool GetExtendedBounds(IntPtr hwnd, out Win32Native.RECT rect)
    {
        int hr = Win32Native.DwmGetWindowAttribute(
            hwnd,
            Win32Native.DWMWA_EXTENDED_FRAME_BOUNDS,
            out rect,
            System.Runtime.InteropServices.Marshal.SizeOf<Win32Native.RECT>());

        if (hr == 0 && rect.Width > 0 && rect.Height > 0)
            return true;

        return Win32Native.GetWindowRect(hwnd, out rect);
    }

    public static string GetFriendlyAppName(string? executablePath, string fallbackTitle)
    {
        if (!string.IsNullOrWhiteSpace(executablePath))
        {
            try
            {
                if (File.Exists(executablePath))
                {
                    var info = FileVersionInfo.GetVersionInfo(executablePath);
                    if (!string.IsNullOrWhiteSpace(info.FileDescription))
                        return info.FileDescription.Trim();
                    if (!string.IsNullOrWhiteSpace(info.ProductName))
                        return info.ProductName.Trim();
                }

                string fileName = Path.GetFileNameWithoutExtension(executablePath);
                if (!string.IsNullOrWhiteSpace(fileName))
                    return char.ToUpperInvariant(fileName[0]) + fileName[1..];
            }
            catch
            {
                // Fall back to window title
            }
        }

        return fallbackTitle;
    }
}
