using System.IO;
using System.Runtime.InteropServices;
using System.Text.Json;
using GlassDock.Native;

namespace GlassDock.Services;

/// <summary>
/// Completely hides the Windows Taskbar (including Windows 11's auto-hide bottom grey peek line)
/// while GlassDock's Dock is active, reclaims the reserved taskbar WorkArea via ABM_SETSTATE,
/// and guarantees crash-safe restoration of the user's previous taskbar configuration on disable or exit.
/// </summary>
public sealed class TaskbarAutoHideService : IDisposable
{
    private const string PrimaryTrayClass = "Shell_TrayWnd";
    private const string SecondaryTrayClass = "Shell_SecondaryTrayWnd";

    private sealed class PersistedTaskbarState
    {
        public uint OriginalAppBarState { get; set; }
        public bool ModifiedByGlassDock { get; set; }
    }

    private readonly object _sync = new();
    private readonly string _recoveryFilePath;
    private uint? _previousAppBarState;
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
        RecoverUncleanShutdownIfNeeded();
    }

    /// <summary>
    /// Applies or restores Windows Taskbar hiding depending on whether the Dock and taskbar hiding are enabled.
    /// </summary>
    public void SetTaskbarHidden(bool shouldHide)
    {
        lock (_sync)
        {
            if (_disposed)
                return;

            if (!shouldHide)
            {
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
                PersistRecoveryState(currentState);
            }

            ApplyHiddenStateLocked(primaryTray);
            _isCurrentlyHiding = true;
        }
    }

    /// <summary>
    /// Lightweight background watchdog called periodically so that if explorer.exe restarts
    /// or Windows re-shows Shell_TrayWnd, the taskbar and its bottom peek line remain tucked away.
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

            bool primaryVisible = Win32Native.IsWindowVisible(primaryTray);
            bool secondaryVisible = IsAnySecondaryTrayVisible();
            uint state = GetAppBarState(primaryTray);
            bool hasAutoHide = (state & Win32Native.ABS_AUTOHIDE) != 0;

            if (primaryVisible || secondaryVisible || !hasAutoHide)
            {
                ApplyHiddenStateLocked(primaryTray);
            }
        }
    }

    private static void ApplyHiddenStateLocked(IntPtr primaryTray)
    {
        // 1. Enable ABS_AUTOHIDE first so Explorer releases the 48px WorkArea reservation at the bottom of the screen.
        uint current = GetAppBarState(primaryTray);
        uint hiddenAppBarState = current | Win32Native.ABS_AUTOHIDE;
        if (current != hiddenAppBarState)
        {
            SetAppBarState(primaryTray, hiddenAppBarState);
        }

        // 2. Hide Shell_TrayWnd (and secondary monitor taskbars) via SW_HIDE so:
        //    - Windows 11's 2px greyish auto-hide peek line at the bottom edge disappears completely.
        //    - Moving the cursor to the bottom of the screen to use GlassDock never pops the Windows Taskbar over the Dock.
        if (Win32Native.IsWindowVisible(primaryTray))
        {
            Win32Native.ShowWindow(primaryTray, Win32Native.SW_HIDE);
        }

        SetSecondaryTraysVisibility(show: false);
    }

    private void RestorePreviousStateLocked()
    {
        if (!_isCurrentlyHiding && !_previousAppBarState.HasValue)
            return;

        IntPtr primaryTray = Win32Native.FindWindow(PrimaryTrayClass, null);
        if (primaryTray != IntPtr.Zero)
        {
            // Show window handles first, then restore the user's exact pre-GlassDock AppBar state.
            Win32Native.ShowWindow(primaryTray, Win32Native.SW_SHOW);
            SetSecondaryTraysVisibility(show: true);

            if (_previousAppBarState.HasValue)
            {
                SetAppBarState(primaryTray, _previousAppBarState.Value);
            }
        }
        else
        {
            SetSecondaryTraysVisibility(show: true);
        }

        _previousAppBarState = null;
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
            }
        }
        catch
        {
            // Ignore unreadable recovery marker
        }
    }

    private void PersistRecoveryState(uint originalState)
    {
        try
        {
            string? dir = Path.GetDirectoryName(_recoveryFilePath);
            if (!string.IsNullOrEmpty(dir))
                Directory.CreateDirectory(dir);

            string json = JsonSerializer.Serialize(new PersistedTaskbarState
            {
                OriginalAppBarState = originalState,
                ModifiedByGlassDock = true
            });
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

            RestorePreviousStateLocked();
            _disposed = true;
        }
    }
}
