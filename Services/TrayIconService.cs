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

    public event Action? OpenSettingsRequested;
    public event Action? ReloadDockRequested;
    public event Action? ExitRequested;

    public TrayIconService(SettingsService settings)
    {
        _settings = settings;

        _trayIcon = new TaskbarIcon
        {
            ToolTipText = "GlassDock — Floating Dock & Dynamic Island",
            Icon = LoadAppIcon()
        };

        var menu = BuildDarkContextMenu(out _toggleDockItem, out _toggleIslandItem);
        _trayIcon.ContextMenu = menu;
        _trayIcon.TrayMouseDoubleClick += (_, _) => OpenSettingsRequested?.Invoke();

        _settings.SettingsChanged += _ => RefreshCheckmarks();
        RefreshCheckmarks();
    }

    private ContextMenu BuildDarkContextMenu(out MenuItem toggleDock, out MenuItem toggleIsland)
    {
        var menu = new ContextMenu
        {
            Background = new SolidColorBrush(System.Windows.Media.Color.FromRgb(22, 26, 36)),
            Foreground = System.Windows.Media.Brushes.White,
            BorderBrush = new SolidColorBrush(System.Windows.Media.Color.FromArgb(72, 255, 255, 255)),
            BorderThickness = new Thickness(1)
        };

        var settingsItem = new MenuItem { Header = "Settings..." };
        settingsItem.Click += (_, _) => OpenSettingsRequested?.Invoke();

        var reloadItem = new MenuItem { Header = "Reload Dock" };
        reloadItem.Click += (_, _) => ReloadDockRequested?.Invoke();

        toggleDock = new MenuItem { Header = "Toggle Dock", IsCheckable = true };
        toggleDock.Click += (_, _) => _settings.Update(s => s.DockEnabled = !s.DockEnabled);

        toggleIsland = new MenuItem { Header = "Toggle Island", IsCheckable = true };
        toggleIsland.Click += (_, _) => _settings.Update(s => s.IslandEnabled = !s.IslandEnabled);

        var exitItem = new MenuItem { Header = "Exit GlassDock" };
        exitItem.Click += (_, _) => ExitRequested?.Invoke();

        menu.Items.Add(settingsItem);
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
        catch
        {
            // Fallback to system application icon
        }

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
