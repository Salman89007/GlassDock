using System.Windows;
using System.Windows.Threading;
using GlassDock.Native;
using GlassDock.Services;
using GlassDock.ViewModels;
using GlassDock.Views;
using Microsoft.Win32;

namespace GlassDock;

public partial class App : Application
{
    private const string SingleInstanceMutexName = @"Local\GlassDock_SingleInstance_v2";
    private const string ShowDashboardEventName = @"Local\GlassDock_ShowDashboard_v2";

    private Mutex? _singleInstanceMutex;
    private EventWaitHandle? _showDashboardEvent;
    private CancellationTokenSource? _ipcCts;

    private SettingsService? _settingsService;
    private MagicLampService? _magicLampService;
    private DockAppService? _dockAppService;
    private MediaService? _mediaService;
    private AudioService? _audioService;
    private BatteryService? _batteryService;
    private TaskbarAutoHideService? _taskbarAutoHideService;
    private TrayIconService? _trayIconService;

    private MainViewModel? _mainViewModel;
    private MainWindow? _mainWindow;
    private DockWindow? _dockWindow;
    private IslandWindow? _islandWindow;
    private DispatcherTimer? _fullscreenPollTimer;

    protected override async void OnStartup(StartupEventArgs e)
    {
        AppDomain.CurrentDomain.UnhandledException += (_, args) =>
        {
            SafeRestoreTaskbar();
            WriteCrashLog(args.ExceptionObject?.ToString() ?? "Unknown AppDomain exception");
        };
        AppDomain.CurrentDomain.ProcessExit += (_, _) => SafeRestoreTaskbar();
        DispatcherUnhandledException += (_, args) =>
        {
            SafeRestoreTaskbar();
            WriteCrashLog(args.Exception.ToString());
        };
        SessionEnding += (_, _) => SafeRestoreTaskbar();

        base.OnStartup(e);

        _singleInstanceMutex = new Mutex(initiallyOwned: true, SingleInstanceMutexName, out bool createdNew);
        if (!createdNew)
        {
            // Signal the already-running instance to open its Dashboard window
            try
            {
                if (EventWaitHandle.TryOpenExisting(ShowDashboardEventName, out var existingEvent))
                {
                    existingEvent.Set();
                    existingEvent.Dispose();
                }
            }
            catch { }

            Shutdown();
            return;
        }

        StartSecondInstanceListener();

        _settingsService = new SettingsService();
        _taskbarAutoHideService = new TaskbarAutoHideService(_settingsService.ConfigDirectory);
        _taskbarAutoHideService.SetTaskbarHidden(
            _settingsService.Current.DockEnabled && _settingsService.Current.HideWindowsTaskbar);
        _settingsService.SettingsChanged += OnSettingsChanged;

        _magicLampService = new MagicLampService(_settingsService);
        _dockAppService = new DockAppService(_settingsService, _magicLampService);
        _dockAppService.OpenStudioRequested += OpenDashboard;
        _mediaService = new MediaService();
        _audioService = new AudioService();
        _batteryService = new BatteryService();

        _dockWindow = new DockWindow(_settingsService, _dockAppService);
        _dockWindow.OpenStudioRequested += OpenDashboard;
        _dockWindow.ExitAppRequested += () => Shutdown();

        _islandWindow = new IslandWindow(_settingsService, _mediaService, _audioService, _batteryService);
        _islandWindow.OpenStudioRequested += OpenDashboard;

        _mainViewModel = new MainViewModel(
            _settingsService,
            _dockAppService,
            _magicLampService,
            () => _dockWindow,
            () => _islandWindow,
            () => _mainWindow);

        _mainWindow = new MainWindow(_mainViewModel, _settingsService);

        if (_settingsService.Current.DockEnabled)
            _dockWindow.Show();

        if (_settingsService.Current.IslandEnabled)
            _islandWindow.Show();

        if (!_settingsService.Current.StartMinimizedToTray)
            _mainWindow.Show();

        _trayIconService = new TrayIconService(_settingsService);
        _trayIconService.OpenDashboardRequested += OpenDashboard;
        _trayIconService.TestMagicLampRequested += () =>
        {
            OpenDashboard();
            _ = _mainViewModel?.TestMagicLampAsync();
        };
        _trayIconService.ReloadDockRequested += () => _dockAppService?.Reload();
        _trayIconService.ExitRequested += () => Shutdown();

        // Background fullscreen & taskbar-hide watchdog poll (not a UI animation timer)
        _fullscreenPollTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(550)
        };
        _fullscreenPollTimer.Tick += OnFullscreenCheckTick;
        _fullscreenPollTimer.Start();

        SystemEvents.DisplaySettingsChanged += OnDisplaySettingsChanged;
        SystemEvents.UserPreferenceChanged += OnUserPreferenceChanged;

        await _mediaService.InitializeAsync();
    }

    private void SafeRestoreTaskbar()
    {
        try
        {
            _taskbarAutoHideService?.Dispose();
        }
        catch
        {
            // Never throw during shutdown/crash handler
        }
    }

    private void StartSecondInstanceListener()
    {
        _showDashboardEvent = new EventWaitHandle(false, EventResetMode.AutoReset, ShowDashboardEventName);
        _ipcCts = new CancellationTokenSource();
        var token = _ipcCts.Token;

        Task.Run(() =>
        {
            var handles = new[] { _showDashboardEvent, token.WaitHandle };
            while (!token.IsCancellationRequested)
            {
                int idx = WaitHandle.WaitAny(handles);
                if (idx == 0)
                {
                    Dispatcher.InvokeAsync(OpenDashboard);
                }
                else
                {
                    break;
                }
            }
        }, token);
    }

    private void OnFullscreenCheckTick(object? sender, EventArgs e)
    {
        if (_settingsService == null) return;

        _taskbarAutoHideService?.EnsureApplied();

        bool hide = _settingsService.Current.HideInFullscreen && FullscreenDetector.IsFullscreenAppActive();
        _dockWindow?.SetFullscreenHidden(hide);
        _islandWindow?.SetFullscreenHidden(hide);
    }

    private void OnDisplaySettingsChanged(object? sender, EventArgs e)
    {
        Dispatcher.InvokeAsync(() =>
        {
            _taskbarAutoHideService?.EnsureApplied();
            _dockWindow?.PositionStageOnPrimaryMonitor();
            _islandWindow?.PositionTopCenter();
        });
    }

    private void OnUserPreferenceChanged(object? sender, UserPreferenceChangedEventArgs e)
    {
        if (e.Category == UserPreferenceCategory.General &&
            _settingsService?.Current.GlassTheme == "Auto")
        {
            Dispatcher.InvokeAsync(() => _settingsService.Save(raiseEvent: true));
        }
    }

    private void OnSettingsChanged(Models.AppSettings settings)
    {
        _taskbarAutoHideService?.SetTaskbarHidden(settings.DockEnabled && settings.HideWindowsTaskbar);
        _dockWindow?.PositionStageOnPrimaryMonitor();
    }

    private void OpenDashboard()
    {
        _mainWindow?.ShowAndActivate();
    }

    private static void WriteCrashLog(string text)
    {
        try
        {
            string dir = System.IO.Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
                "GlassDock");
            System.IO.Directory.CreateDirectory(dir);
            System.IO.File.WriteAllText(System.IO.Path.Combine(dir, "crash.log"), text);
        }
        catch
        {
            try
            {
                System.IO.File.WriteAllText(
                    System.IO.Path.Combine(System.IO.Path.GetTempPath(), "GlassDock_crash.log"), text);
            }
            catch { }
        }
    }

    protected override void OnExit(ExitEventArgs e)
    {
        SystemEvents.DisplaySettingsChanged -= OnDisplaySettingsChanged;
        SystemEvents.UserPreferenceChanged -= OnUserPreferenceChanged;
        if (_settingsService != null)
            _settingsService.SettingsChanged -= OnSettingsChanged;
        _fullscreenPollTimer?.Stop();

        _ipcCts?.Cancel();
        _showDashboardEvent?.Dispose();
        _ipcCts?.Dispose();

        _mainWindow?.ForceClose();
        _dockWindow?.Close();
        _islandWindow?.Close();

        _trayIconService?.Dispose();
        _dockAppService?.Dispose();
        _magicLampService?.Dispose();
        _mediaService?.Dispose();
        _audioService?.Dispose();
        _batteryService?.Dispose();
        SafeRestoreTaskbar();

        try
        {
            _singleInstanceMutex?.ReleaseMutex();
        }
        catch { }
        _singleInstanceMutex?.Dispose();

        base.OnExit(e);
    }
}
