using System.Windows;
using System.Windows.Threading;
using GlassDock.Native;
using GlassDock.Services;
using GlassDock.Views;
using Microsoft.Win32;

namespace GlassDock;

public partial class App : Application
{
    private const string SingleInstanceMutexName = @"Global\GlassDock_SingleInstance_v1";

    private Mutex? _singleInstanceMutex;
    private SettingsService? _settingsService;
    private MagicLampService? _magicLampService;
    private DockAppService? _dockAppService;
    private MediaService? _mediaService;
    private AudioService? _audioService;
    private BatteryService? _batteryService;
    private TrayIconService? _trayIconService;

    private DockWindow? _dockWindow;
    private IslandWindow? _islandWindow;
    private SettingsWindow? _settingsWindow;
    private DispatcherTimer? _fullscreenTimer;

    protected override async void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);

        _singleInstanceMutex = new Mutex(initiallyOwned: true, SingleInstanceMutexName, out bool createdNew);
        if (!createdNew)
        {
            MessageBox.Show(
                "GlassDock is already running in the system tray.",
                "GlassDock",
                MessageBoxButton.OK,
                MessageBoxImage.Information);
            Shutdown();
            return;
        }

        _settingsService = new SettingsService();
        _magicLampService = new MagicLampService(_settingsService);
        _dockAppService = new DockAppService(_settingsService, _magicLampService);
        _mediaService = new MediaService();
        _audioService = new AudioService();
        _batteryService = new BatteryService();

        _dockWindow = new DockWindow(_settingsService, _dockAppService);
        _islandWindow = new IslandWindow(_settingsService, _mediaService, _audioService, _batteryService);

        if (_settingsService.Current.DockEnabled)
            _dockWindow.Show();

        if (_settingsService.Current.IslandEnabled)
            _islandWindow.Show();

        _trayIconService = new TrayIconService(_settingsService);
        _trayIconService.OpenSettingsRequested += OpenSettings;
        _trayIconService.ReloadDockRequested += () => _dockAppService?.Reload();
        _trayIconService.ExitRequested += () => Shutdown();

        _fullscreenTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(550)
        };
        _fullscreenTimer.Tick += OnFullscreenCheckTick;
        _fullscreenTimer.Start();

        SystemEvents.DisplaySettingsChanged += OnDisplaySettingsChanged;

        await _mediaService.InitializeAsync();
    }

    private void OnFullscreenCheckTick(object? sender, EventArgs e)
    {
        if (_settingsService == null) return;

        bool hide = _settingsService.Current.HideInFullscreen && FullscreenDetector.IsFullscreenAppActive();
        _dockWindow?.SetFullscreenHidden(hide);
        _islandWindow?.SetFullscreenHidden(hide);
    }

    private void OnDisplaySettingsChanged(object? sender, EventArgs e)
    {
        Dispatcher.InvokeAsync(() =>
        {
            if (_dockWindow != null && _settingsService?.Current.DockEnabled == true)
            {
                _dockWindow.UpdateWindowVisibility();
            }
            if (_islandWindow != null && _settingsService?.Current.IslandEnabled == true)
            {
                _islandWindow.Left = (SystemParameters.PrimaryScreenWidth - _islandWindow.Width) / 2.0;
                _islandWindow.Top = 0;
            }
        });
    }

    private void OpenSettings()
    {
        if (_settingsService == null) return;

        if (_settingsWindow == null || !_settingsWindow.IsLoaded)
        {
            _settingsWindow = new SettingsWindow(_settingsService);
            _settingsWindow.Closed += (_, _) => _settingsWindow = null;
            _settingsWindow.Show();
        }
        else
        {
            _settingsWindow.RefreshState();
            if (_settingsWindow.WindowState == WindowState.Minimized)
                _settingsWindow.WindowState = WindowState.Normal;
            _settingsWindow.Activate();
        }
    }

    protected override void OnExit(ExitEventArgs e)
    {
        SystemEvents.DisplaySettingsChanged -= OnDisplaySettingsChanged;
        _fullscreenTimer?.Stop();

        _settingsWindow?.Close();
        _dockWindow?.Close();
        _islandWindow?.Close();

        _trayIconService?.Dispose();
        _dockAppService?.Dispose();
        _magicLampService?.Dispose();
        _mediaService?.Dispose();
        _audioService?.Dispose();
        _batteryService?.Dispose();

        try
        {
            _singleInstanceMutex?.ReleaseMutex();
        }
        catch
        {
            // Ignore mutex release errors
        }
        _singleInstanceMutex?.Dispose();

        base.OnExit(e);
    }
}
