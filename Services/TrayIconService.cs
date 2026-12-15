using System.Drawing;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using Hardcodet.Wpf.TaskbarNotification;

namespace GlassDock.Services;

public sealed class TrayIconService : IDisposable
{
    private readonly SettingsService _settings;
    private readonly TaskbarIcon _trayIcon;
    private readonly MenuItem _toggleDockItem;
    private readonly MenuItem _toggleIslandItem;
    private Icon? _loadedIcon;
    private bool _disposed;

    public event Action? OpenDashboardRequested;
    public event Action? TestMagicLampRequested;
    public event Action? ReloadDockRequested;
    public event Action? ExitRequested;

    public TrayIconService(SettingsService settings)
    {
        _settings = settings;

        _trayIcon = new TaskbarIcon
        {
            ToolTipText = "GlassDock v2.0.0 — Click to open Dashboard",
            Icon = LoadAppIcon()
        };

        _trayIcon.ContextMenu = BuildContextMenu(out _toggleDockItem, out _toggleIslandItem);
        _trayIcon.TrayLeftMouseUp += (_, _) => OpenDashboardRequested?.Invoke();
        _trayIcon.TrayMouseDoubleClick += (_, _) => OpenDashboardRequested?.Invoke();

        _settings.SettingsChanged += _ => RefreshCheckmarks();
        RefreshCheckmarks();
    }

    private ContextMenu BuildContextMenu(out MenuItem toggleDock, out MenuItem toggleIsland)
    {
        var menu = new ContextMenu
        {
            Background = new SolidColorBrush(System.Windows.Media.Color.FromRgb(20, 24, 34)),
            Foreground = System.Windows.Media.Brushes.White,
            BorderBrush = new SolidColorBrush(System.Windows.Media.Color.FromArgb(72, 255, 255, 255)),
            BorderThickness = new Thickness(1)
        };

        var dashboardItem = new MenuItem { Header = "Open GlassDock Dashboard" };
        dashboardItem.Click += (_, _) => OpenDashboardRequested?.Invoke();

        var testLampItem = new MenuItem { Header = "Test Magic Lamp Preview" };
        testLampItem.Click += (_, _) => TestMagicLampRequested?.Invoke();

        var reloadItem = new MenuItem { Header = "Reload Dock" };
        reloadItem.Click += (_, _) => ReloadDockRequested?.Invoke();

        toggleDock = new MenuItem { Header = "Toggle Floating Dock", IsCheckable = true };
        toggleDock.Click += (_, _) => _settings.Update(s => s.DockEnabled = !s.DockEnabled);

        toggleIsland = new MenuItem { Header = "Toggle Dynamic Island", IsCheckable = true };
        toggleIsland.Click += (_, _) => _settings.Update(s => s.IslandEnabled = !s.IslandEnabled);

        var exitItem = new MenuItem { Header = "Exit GlassDock" };
        exitItem.Click += (_, _) => ExitRequested?.Invoke();

        menu.Items.Add(dashboardItem);
        menu.Items.Add(testLampItem);
        menu.Items.Add(reloadItem);
        menu.Items.Add(new Separator());
        menu.Items.Add(toggleDock);
        menu.Items.Add(toggleIsland);
        menu.Items.Add(new Separator());
        menu.Items.Add(exitItem);

        return menu;
    }

    private void RefreshCheckmarks()
    {
        Application.Current?.Dispatcher.InvokeAsync(() =>
        {
            _toggleDockItem.IsChecked = _settings.Current.DockEnabled;
            _toggleIslandItem.IsChecked = _settings.Current.IslandEnabled;
        });
    }

    private Icon LoadAppIcon()
    {
        try
        {
            var streamInfo = Application.GetResourceStream(new Uri("pack://application:,,,/Assets/GlassDock.ico"));
            if (streamInfo != null)
            {
                using var stream = streamInfo.Stream;
                _loadedIcon = new Icon(stream);
                return _loadedIcon;
            }
        }
        catch { }

        return SystemIcons.Application;
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _trayIcon.Dispose();
        _loadedIcon?.Dispose();
    }
}
