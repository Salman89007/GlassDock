using System.IO;
using System.Runtime.InteropServices;
using System.Text.Json;
using GlassDock.Native;

namespace GlassDock.Services;

/// <summary>
/// Completely hides the Windows 10/11 Taskbar (including Windows 11's auto-hide bottom grey peek line
/// and hover-reveal trigger), reclaims 100% of the monitor WorkArea via ABM_SETSTATE + SPI_SETWORKAREA,
/// installs an out-of-context WinEventHook (EVENT_OBJECT_SHOW) so Explorer cannot flash the taskbar back,
/// and guarantees crash-safe restoration of the user's exact pre-GlassDock taskbar & work area on exit.
/// </summary>
public sealed class TaskbarAutoHideService : IDisposable
{
    private const string PrimaryTrayClass = "Shell_TrayWnd";
    private const string SecondaryTrayClass = "Shell_SecondaryTrayWnd";

    private sealed class PersistedTaskbarState
    {
        public uint OriginalAppBarState { get; set; }
        public int WorkLeft { get; set; }
        public int WorkTop { get; set; }
        public int WorkRight { get; set; }
        public int WorkBottom { get; set; }
        public bool HasWorkArea { get; set; }
        public bool ModifiedByGlassDock { get; set; }
    }

    private readonly object _sync = new();
    private readonly string _recoveryFilePath;
    private readonly Win32Native.WinEventDelegate _winEventCallback;

    private IntPtr _showEventHook = IntPtr.Zero;
    private uint _hookedExplorerPid;
    private uint? _previousAppBarState;
    private Win32Native.RECT? _previousWorkArea;
    private bool _isCurrentlyHiding;
    private bool _disposed;

    public bool IsTaskbarHidden
    {
        get
        {
            lock (_sync)
                return _isCurrentlyHiding;
        }
    }

    public TaskbarAutoHideService(string configDirectory)
    {
        _recoveryFilePath = Path.Combine(configDirectory, "taskbar-state.json");
        _winEventCallback = OnWinEvent;
        RecoverUncleanShutdownIfNeeded();
    }

    /// <summary>
    /// Applies or restores complete Windows Taskbar hiding depending on whether the Dock and taskbar hiding are enabled.
    /// </summary>
    public void SetTaskbarHidden(bool shouldHide)
    {
        lock (_sync)
        {
            if (_disposed)
                return;

            if (!shouldHide)
            {
                UninstallWinEventHookLocked();
                RestorePreviousStateLocked();
                return;
            }

            IntPtr primaryTray = Win32Native.FindWindow(PrimaryTrayClass, null);
            if (primaryTray == IntPtr.Zero)
            {
                _isCurrentlyHiding = true;
                return;
            }

            if (!_previousAppBarState.HasValue)
            {
                uint currentState = GetAppBarState(primaryTray);
                _previousAppBarState = currentState;

                var currentWork = new Win32Native.RECT();
                if (Win32Native.SystemParametersInfo(Win32Native.SPI_GETWORKAREA, 0, ref currentWork, 0) &&
                    currentWork.Width > 0 && currentWork.Height > 0)
                {
                    _previousWorkArea = currentWork;
                }

                PersistRecoveryState(currentState, _previousWorkArea);
            }

            ApplyHiddenStateLocked(primaryTray);
            EnsureWinEventHookLocked(primaryTray);
            _isCurrentlyHiding = true;
        }
    }

    /// <summary>
    /// Lightweight background watchdog called periodically so that if explorer.exe restarts
    /// or display scaling changes, the WinEventHook, SW_HIDE state, and full-screen WorkArea stay applied.
    /// </summary>
    public void EnsureApplied()
    {
        lock (_sync)
        {
            if (_disposed || !_isCurrentlyHiding)
                return;

            IntPtr primaryTray = Win32Native.FindWindow(PrimaryTrayClass, null);
            if (primaryTray == IntPtr.Zero)
                return;

            EnsureWinEventHookLocked(primaryTray);

            bool primaryVisible = Win32Native.IsWindowVisible(primaryTray);
            bool secondaryVisible = IsAnySecondaryTrayVisible();
            uint state = GetAppBarState(primaryTray);
            bool hasAutoHide = (state & Win32Native.ABS_AUTOHIDE) != 0;

            bool workAreaNeedsExpand = IsWorkAreaSmallerThanMonitor(primaryTray);

            if (primaryVisible || secondaryVisible || !hasAutoHide || workAreaNeedsExpand)
            {
                ApplyHiddenStateLocked(primaryTray);
            }
        }
    }

    private void OnWinEvent(
        IntPtr hWinEventHook,
        uint eventType,
        IntPtr hwnd,
        int idObject,
        int idChild,
        uint dwEventThread,
        uint dwmsEventTime)
    {
        if (idObject != Win32Native.OBJID_WINDOW || hwnd == IntPtr.Zero || _disposed || !_isCurrentlyHiding)
            return;

        string cls = WindowEnumerator.GetClassName(hwnd);
        if (string.Equals(cls, PrimaryTrayClass, StringComparison.OrdinalIgnoreCase) ||
            string.Equals(cls, SecondaryTrayClass, StringComparison.OrdinalIgnoreCase))
        {
            if (Win32Native.IsWindowVisible(hwnd))
            {
                Win32Native.ShowWindow(hwnd, Win32Native.SW_HIDE);
            }
        }
    }

    private void EnsureWinEventHookLocked(IntPtr primaryTray)
    {
        Win32Native.GetWindowThreadProcessId(primaryTray, out uint explorerPid);
        if (explorerPid == 0)
            return;

        if (_showEventHook != IntPtr.Zero && _hookedExplorerPid == explorerPid)
            return;

        UninstallWinEventHookLocked();

        // Scope hook strictly to explorer.exe PID and EVENT_OBJECT_SHOW so CPU overhead is ~0%
        _showEventHook = Win32Native.SetWinEventHook(
            Win32Native.EVENT_OBJECT_SHOW,
            Win32Native.EVENT_OBJECT_SHOW,
            IntPtr.Zero,
            _winEventCallback,
            explorerPid,
            0,
            Win32Native.WINEVENT_OUTOFCONTEXT | Win32Native.WINEVENT_SKIPOWNPROCESS);

        _hookedExplorerPid = _showEventHook != IntPtr.Zero ? explorerPid : 0;
    }

    private void UninstallWinEventHookLocked()
    {
        if (_showEventHook != IntPtr.Zero)
        {
            try
            {
                Win32Native.UnhookWinEvent(_showEventHook);
            }
            catch
            {
                // Ignore unhook errors during shutdown
            }
            _showEventHook = IntPtr.Zero;
            _hookedExplorerPid = 0;
        }
    }

    private static void ApplyHiddenStateLocked(IntPtr primaryTray)
    {
        // 1. Enable ABS_AUTOHIDE so Explorer stops reserving an AppBar edge on Windows 10/11.
        uint current = GetAppBarState(primaryTray);
        uint hiddenAppBarState = current | Win32Native.ABS_AUTOHIDE;
        if (current != hiddenAppBarState)
        {
            SetAppBarState(primaryTray, hiddenAppBarState);
        }

        // 2. Completely hide Shell_TrayWnd (and all secondary monitor taskbars) via SW_HIDE so:
        //    - Windows 11's 2px greyish auto-hide peek line at the bottom edge disappears completely.
        //    - Moving the cursor to the bottom edge to reveal GlassDock NEVER pops the Windows Taskbar up.
        if (Win32Native.IsWindowVisible(primaryTray))
        {
            Win32Native.ShowWindow(primaryTray, Win32Native.SW_HIDE);
        }

        SetSecondaryTraysVisibility(show: false);

        // 3. Expand desktop WorkArea to 100% of the primary monitor bounds so maximized windows fill
        //    every pixel cleanly without leaving a 48px or 2px gap at the bottom.
        ExpandPrimaryWorkAreaToFullMonitor(primaryTray);
    }

    private static bool IsWorkAreaSmallerThanMonitor(IntPtr primaryTray)
    {
        if (!TryGetPrimaryMonitorRect(primaryTray, out var monRect))
            return false;

        var work = new Win32Native.RECT();
        if (!Win32Native.SystemParametersInfo(Win32Native.SPI_GETWORKAREA, 0, ref work, 0))
            return false;

        return work.Left != monRect.Left ||
               work.Top != monRect.Top ||
               work.Right != monRect.Right ||
               work.Bottom != monRect.Bottom;
    }

    private static void ExpandPrimaryWorkAreaToFullMonitor(IntPtr primaryTray)
    {
        if (!TryGetPrimaryMonitorRect(primaryTray, out var monRect))
            return;

        Win32Native.SystemParametersInfo(
            Win32Native.SPI_SETWORKAREA,
            0,
            ref monRect,
            Win32Native.SPIF_SENDCHANGE);
    }

    private static bool TryGetPrimaryMonitorRect(IntPtr referenceHwnd, out Win32Native.RECT monitorRect)
    {
        monitorRect = default;
        IntPtr hMon = referenceHwnd != IntPtr.Zero
            ? Win32Native.MonitorFromWindow(referenceHwnd, Win32Native.MONITOR_DEFAULTTOPRIMARY)
            : Win32Native.MonitorFromPoint(new Win32Native.POINT { X = 0, Y = 0 }, Win32Native.MONITOR_DEFAULTTOPRIMARY);

        if (hMon == IntPtr.Zero)
            return false;

        var info = new Win32Native.MONITORINFO
        {
            cbSize = (uint)Marshal.SizeOf<Win32Native.MONITORINFO>()
        };

        if (Win32Native.GetMonitorInfo(hMon, ref info) &&
            info.rcMonitor.Width > 0 && info.rcMonitor.Height > 0)
        {
            monitorRect = info.rcMonitor;
            return true;
        }

        return false;
    }

    private void RestorePreviousStateLocked()
    {
        if (!_isCurrentlyHiding && !_previousAppBarState.HasValue)
            return;

        IntPtr primaryTray = Win32Native.FindWindow(PrimaryTrayClass, null);
        if (primaryTray != IntPtr.Zero)
        {
            // Show taskbar handles first, then restore the user's exact pre-GlassDock AppBar state.
            Win32Native.ShowWindow(primaryTray, Win32Native.SW_SHOW);
            SetSecondaryTraysVisibility(show: true);

            if (_previousAppBarState.HasValue)
            {
                SetAppBarState(primaryTray, _previousAppBarState.Value);
            }

            if (_previousWorkArea.HasValue && _previousWorkArea.Value.Width > 0 && _previousWorkArea.Value.Height > 0)
            {
                var prevWork = _previousWorkArea.Value;
                Win32Native.SystemParametersInfo(
                    Win32Native.SPI_SETWORKAREA,
                    0,
                    ref prevWork,
                    Win32Native.SPIF_SENDCHANGE);
            }
        }
        else
        {
            SetSecondaryTraysVisibility(show: true);
        }

        _previousAppBarState = null;
        _previousWorkArea = null;
        _isCurrentlyHiding = false;
        DeleteRecoveryState();
    }

    private void RecoverUncleanShutdownIfNeeded()
    {
        try
        {
            if (!File.Exists(_recoveryFilePath))
                return;

            string json = File.ReadAllText(_recoveryFilePath);
            var saved = JsonSerializer.Deserialize<PersistedTaskbarState>(json);
            if (saved is { ModifiedByGlassDock: true })
            {
                // Preserve the user's true pre-crash taskbar state before we apply new settings.
                _previousAppBarState = saved.OriginalAppBarState;
                if (saved.HasWorkArea && saved.WorkRight > saved.WorkLeft && saved.WorkBottom > saved.WorkTop)
                {
                    _previousWorkArea = new Win32Native.RECT
                    {
                        Left = saved.WorkLeft,
                        Top = saved.WorkTop,
                        Right = saved.WorkRight,
                        Bottom = saved.WorkBottom
                    };
                }
            }
        }
        catch
        {
            // Ignore unreadable recovery marker
        }
    }

    private void PersistRecoveryState(uint originalState, Win32Native.RECT? workArea)
    {
        try
        {
            string? dir = Path.GetDirectoryName(_recoveryFilePath);
            if (!string.IsNullOrEmpty(dir))
                Directory.CreateDirectory(dir);

            var payload = new PersistedTaskbarState
            {
                OriginalAppBarState = originalState,
                ModifiedByGlassDock = true,
                HasWorkArea = workArea.HasValue,
                WorkLeft = workArea?.Left ?? 0,
                WorkTop = workArea?.Top ?? 0,
                WorkRight = workArea?.Right ?? 0,
                WorkBottom = workArea?.Bottom ?? 0
            };

            string json = JsonSerializer.Serialize(payload);
            File.WriteAllText(_recoveryFilePath, json);
        }
        catch
        {
            // Ignore disk write errors
        }
    }

    private void DeleteRecoveryState()
    {
        try
        {
            if (File.Exists(_recoveryFilePath))
                File.Delete(_recoveryFilePath);
        }
        catch
        {
            // Ignore disk delete errors
        }
    }

    private static bool IsAnySecondaryTrayVisible()
    {
        IntPtr secondary = IntPtr.Zero;
        while ((secondary = Win32Native.FindWindowEx(IntPtr.Zero, secondary, SecondaryTrayClass, null)) != IntPtr.Zero)
        {
            if (Win32Native.IsWindowVisible(secondary))
                return true;
        }
        return false;
    }

    private static void SetSecondaryTraysVisibility(bool show)
    {
        int cmd = show ? Win32Native.SW_SHOW : Win32Native.SW_HIDE;
        IntPtr secondary = IntPtr.Zero;
        while ((secondary = Win32Native.FindWindowEx(IntPtr.Zero, secondary, SecondaryTrayClass, null)) != IntPtr.Zero)
        {
            Win32Native.ShowWindow(secondary, cmd);
        }
    }

    private static uint GetAppBarState(IntPtr trayHwnd)
    {
        var data = new Win32Native.APPBARDATA
        {
            cbSize = (uint)Marshal.SizeOf<Win32Native.APPBARDATA>(),
            hWnd = trayHwnd
        };
        return unchecked((uint)Win32Native.SHAppBarMessage(Win32Native.ABM_GETSTATE, ref data).ToUInt64());
    }

    private static void SetAppBarState(IntPtr trayHwnd, uint state)
    {
        var data = new Win32Native.APPBARDATA
        {
            cbSize = (uint)Marshal.SizeOf<Win32Native.APPBARDATA>(),
            hWnd = trayHwnd,
            lParam = new IntPtr(unchecked((int)state))
        };
        Win32Native.SHAppBarMessage(Win32Native.ABM_SETSTATE, ref data);
    }

    public void Dispose()
    {
        lock (_sync)
        {
            if (_disposed)
                return;

            UninstallWinEventHookLocked();
            RestorePreviousStateLocked();
            _disposed = true;
        }
    }
}
