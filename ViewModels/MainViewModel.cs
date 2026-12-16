using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.CompilerServices;
using System.Windows;
using System.Windows.Media;
using GlassDock.Models;
using GlassDock.Native;
using GlassDock.Services;
using GlassDock.Views;

namespace GlassDock.ViewModels;

public sealed class PinnedAppItemVm
{
    public int Index { get; init; }
    public string Name { get; init; } = string.Empty;
    public string ExecutablePath { get; init; } = string.Empty;
    public ImageSource? Icon { get; init; }
}

public sealed class AccentSwatchVm : INotifyPropertyChanged
{
    private bool _isSelected;

    public string Name { get; init; } = string.Empty;
    public string Hex { get; init; } = "#60A5FA";
    public Brush SwatchBrush { get; init; } = Brushes.DodgerBlue;

    public bool IsSelected
    {
        get => _isSelected;
        set
        {
            if (_isSelected == value) return;
            _isSelected = value;
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(IsSelected)));
        }
    }

    public event PropertyChangedEventHandler? PropertyChanged;
}

public sealed class MainViewModel : INotifyPropertyChanged
{
    private readonly SettingsService _settings;
    private readonly DockAppService _dockApps;
    private readonly MagicLampService _magicLamp;
    private readonly Func<DockWindow?> _getDockWindow;
    private readonly Func<IslandWindow?> _getIslandWindow;
    private readonly Func<Window?> _getMainWindow;

    private string _memoryUsageLabel = "—";
    private string _renderFpsLabel = "Idle · 0 FPS";
    private string _displayDpiLabel = "100%";
    private string _dockStatusSubtitle = "Enabled";
    private string _islandStatusSubtitle = "Idle";
    private string _magicLampStatusSubtitle = "Enabled";

    public ObservableCollection<PinnedAppItemVm> PinnedApps { get; } = new();

    public IReadOnlyList<AccentSwatchVm> AccentSwatches { get; } = new[]
    {
        CreateSwatch("Ocean Blue", "#60A5FA"),
        CreateSwatch("Violet Glass", "#A78BFA"),
        CreateSwatch("Cyan Frost", "#38BDF8"),
        CreateSwatch("Emerald Mint", "#34D399"),
        CreateSwatch("Rose Quartz", "#FB7185"),
        CreateSwatch("Amber Gold", "#FBBF24"),
        CreateSwatch("Pure Silver", "#E2E8F0")
    };

    public MainViewModel(
        SettingsService settings,
        DockAppService dockApps,
        MagicLampService magicLamp,
        Func<DockWindow?> getDockWindow,
        Func<IslandWindow?> getIslandWindow,
        Func<Window?> getMainWindow)
    {
        _settings = settings;
        _dockApps = dockApps;
        _magicLamp = magicLamp;
        _getDockWindow = getDockWindow;
        _getIslandWindow = getIslandWindow;
        _getMainWindow = getMainWindow;

        _settings.SettingsChanged += _ =>
        {
            Application.Current?.Dispatcher.InvokeAsync(() =>
            {
                RebuildPinnedAppsList();
                SyncSelectedSwatch();
                RefreshTelemetry();
                OnPropertyChanged(string.Empty);
            });
        };

        RebuildPinnedAppsList();
        SyncSelectedSwatch();
        RefreshTelemetry();
    }

    private static AccentSwatchVm CreateSwatch(string name, string hex)
    {
        var brush = new SolidColorBrush((Color)ColorConverter.ConvertFromString(hex));
        brush.Freeze();
        return new AccentSwatchVm { Name = name, Hex = hex, SwatchBrush = brush };
    }

    private void SyncSelectedSwatch()
    {
        string currentHex = _settings.Current.AccentTintHex;
        foreach (var swatch in AccentSwatches)
        {
            swatch.IsSelected = string.Equals(swatch.Hex, currentHex, StringComparison.OrdinalIgnoreCase);
        }
    }

    public string ConfigDirectory => _settings.ConfigDirectory;
    public string ConfigPath => _settings.ConfigPath;

    // Telemetry
    public string MemoryUsageLabel { get => _memoryUsageLabel; private set => SetField(ref _memoryUsageLabel, value); }
    public string RenderFpsLabel { get => _renderFpsLabel; private set => SetField(ref _renderFpsLabel, value); }
    public string DisplayDpiLabel { get => _displayDpiLabel; private set => SetField(ref _displayDpiLabel, value); }
    public string DockStatusSubtitle { get => _dockStatusSubtitle; private set => SetField(ref _dockStatusSubtitle, value); }
    public string IslandStatusSubtitle { get => _islandStatusSubtitle; private set => SetField(ref _islandStatusSubtitle, value); }
    public string MagicLampStatusSubtitle { get => _magicLampStatusSubtitle; private set => SetField(ref _magicLampStatusSubtitle, value); }

    // Dock Studio
    public bool DockEnabled
    {
        get => _settings.Current.DockEnabled;
        set { _settings.Update(s => s.DockEnabled = value); OnPropertyChanged(); }
    }

    public double DockIconSize
    {
        get => _settings.Current.DockIconSize;
        set { _settings.Update(s => s.DockIconSize = Math.Round(value)); OnPropertyChanged(); OnPropertyChanged(nameof(DockIconSizeLabel)); }
    }
    public string DockIconSizeLabel => $"{Math.Round(DockIconSize)} px";

    public double DockMagnificationScale
    {
        get => _settings.Current.DockMagnificationScale;
        set { _settings.Update(s => s.DockMagnificationScale = Math.Round(value, 2)); OnPropertyChanged(); OnPropertyChanged(nameof(DockMagnificationLabel)); }
    }
    public string DockMagnificationLabel => $"{DockMagnificationScale:0.00}×";

    public double DockMagnificationRadius
    {
        get => _settings.Current.DockMagnificationRadius;
        set { _settings.Update(s => s.DockMagnificationRadius = Math.Round(value, 1)); OnPropertyChanged(); OnPropertyChanged(nameof(DockMagnificationRadiusLabel)); }
    }
    public string DockMagnificationRadiusLabel => $"{DockMagnificationRadius:0.0}× icons";

    public double DockIconSpacing
    {
        get => _settings.Current.DockIconSpacing;
        set { _settings.Update(s => s.DockIconSpacing = Math.Round(value)); OnPropertyChanged(); OnPropertyChanged(nameof(DockIconSpacingLabel)); }
    }
    public string DockIconSpacingLabel => $"{Math.Round(DockIconSpacing)} px";

    public double DockMinWidthPercent
    {
        get => _settings.Current.DockMinWidthPercent;
        set { _settings.Update(s => s.DockMinWidthPercent = Math.Round(value)); OnPropertyChanged(); OnPropertyChanged(nameof(DockMinWidthLabel)); }
    }
    public string DockMinWidthLabel => DockMinWidthPercent <= 1 ? "Auto" : $"{Math.Round(DockMinWidthPercent)}%";

    public bool DockShowUtilityShelf
    {
        get => _settings.Current.DockShowUtilityShelf;
        set { _settings.Update(s => s.DockShowUtilityShelf = value); OnPropertyChanged(); }
    }

    public int DockPositionIndex
    {
        get => _settings.Current.DockPosition switch
        {
            "BottomLeft" => 1,
            "BottomRight" => 2,
            _ => 0
        };
        set
        {
            string pos = value switch { 1 => "BottomLeft", 2 => "BottomRight", _ => "BottomCenter" };
            _settings.Update(s => s.DockPosition = pos);
            OnPropertyChanged();
        }
    }

    public bool DockAutoHide
    {
        get => _settings.Current.DockAutoHide;
        set { _settings.Update(s => s.DockAutoHide = value); OnPropertyChanged(); }
    }

    public bool DockAlwaysAutoHide
    {
        get => _settings.Current.DockAlwaysAutoHide;
        set { _settings.Update(s => s.DockAlwaysAutoHide = value); OnPropertyChanged(); }
    }

    public bool HideWindowsTaskbar
    {
        get => _settings.Current.HideWindowsTaskbar;
        set { _settings.Update(s => s.HideWindowsTaskbar = value); OnPropertyChanged(); }
    }

    // Magic Lamp
    public bool MagicLampEnabled
    {
        get => _settings.Current.MagicLampEnabled;
        set { _settings.Update(s => s.MagicLampEnabled = value); OnPropertyChanged(); }
    }

    public int MagicLampDurationMs
    {
        get => _settings.Current.MagicLampDurationMs;
        set { _settings.Update(s => s.MagicLampDurationMs = value); OnPropertyChanged(); OnPropertyChanged(nameof(MagicLampDurationLabel)); }
    }
    public string MagicLampDurationLabel => $"{MagicLampDurationMs} ms";

    public double MagicLampCurveTension
    {
        get => _settings.Current.MagicLampCurveTension;
        set { _settings.Update(s => s.MagicLampCurveTension = Math.Round(value, 2)); OnPropertyChanged(); OnPropertyChanged(nameof(MagicLampCurveLabel)); }
    }
    public string MagicLampCurveLabel => MagicLampCurveTension switch
    {
        < 0.9 => $"Soft ({MagicLampCurveTension:0.00})",
        > 1.15 => $"Dramatic ({MagicLampCurveTension:0.00})",
        _ => $"Classic ({MagicLampCurveTension:0.00})"
    };

    // Dynamic Island
    public bool IslandEnabled
    {
        get => _settings.Current.IslandEnabled;
        set { _settings.Update(s => s.IslandEnabled = value); OnPropertyChanged(); }
    }

    public bool IslandMediaEnabled
    {
        get => _settings.Current.IslandMediaEnabled;
        set { _settings.Update(s => s.IslandMediaEnabled = value); OnPropertyChanged(); }
    }

    public bool IslandVolumeHudEnabled
    {
        get => _settings.Current.IslandVolumeHudEnabled;
        set { _settings.Update(s => s.IslandVolumeHudEnabled = value); OnPropertyChanged(); }
    }

    public bool IslandBatteryAlertsEnabled
    {
        get => _settings.Current.IslandBatteryAlertsEnabled;
        set { _settings.Update(s => s.IslandBatteryAlertsEnabled = value); OnPropertyChanged(); }
    }

    public bool IslandShowWhenIdle
    {
        get => _settings.Current.IslandShowWhenIdle;
        set { _settings.Update(s => s.IslandShowWhenIdle = value); OnPropertyChanged(); }
    }

    public int IslandHoverExpandDelayMs
    {
        get => _settings.Current.IslandHoverExpandDelayMs;
        set { _settings.Update(s => s.IslandHoverExpandDelayMs = value); OnPropertyChanged(); OnPropertyChanged(nameof(IslandHoverDelayLabel)); }
    }
    public string IslandHoverDelayLabel => $"{IslandHoverExpandDelayMs} ms";

    public double IslandPillScale
    {
        get => _settings.Current.IslandPillScale;
        set { _settings.Update(s => s.IslandPillScale = Math.Round(value, 2)); OnPropertyChanged(); OnPropertyChanged(nameof(IslandPillScaleLabel)); }
    }
    public string IslandPillScaleLabel => $"{Math.Round(IslandPillScale * 100)}%";

    // Appearance
    public int GlassThemeIndex
    {
        get => _settings.Current.GlassTheme switch
        {
            "Light" => 1,
            "Auto" => 2,
            _ => 0
        };
        set
        {
            string theme = value switch { 1 => "Light", 2 => "Auto", _ => "Dark" };
            _settings.Update(s => s.GlassTheme = theme);
            OnPropertyChanged();
        }
    }

    public double GlassOpacity
    {
        get => _settings.Current.GlassOpacity;
        set { _settings.Update(s => s.GlassOpacity = Math.Round(value, 2)); OnPropertyChanged(); OnPropertyChanged(nameof(GlassOpacityLabel)); }
    }
    public string GlassOpacityLabel => $"{Math.Round(GlassOpacity * 100)}%";

    public double DockCornerRadius
    {
        get => _settings.Current.DockCornerRadius;
        set { _settings.Update(s => s.DockCornerRadius = Math.Round(value)); OnPropertyChanged(); OnPropertyChanged(nameof(DockCornerRadiusLabel)); }
    }
    public string DockCornerRadiusLabel => $"{Math.Round(DockCornerRadius)} px";

    public double BorderGlowIntensity
    {
        get => _settings.Current.BorderGlowIntensity;
        set { _settings.Update(s => s.BorderGlowIntensity = Math.Round(value, 2)); OnPropertyChanged(); OnPropertyChanged(nameof(BorderGlowLabel)); }
    }
    public string BorderGlowLabel => $"{Math.Round(BorderGlowIntensity * 100)}%";

    public string AccentTintHex
    {
        get => _settings.Current.AccentTintHex;
        set
        {
            _settings.Update(s => s.AccentTintHex = value);
            SyncSelectedSwatch();
            OnPropertyChanged();
        }
    }

    // System
    public bool HideInFullscreen
    {
        get => _settings.Current.HideInFullscreen;
        set { _settings.Update(s => s.HideInFullscreen = value); OnPropertyChanged(); }
    }

    public bool LaunchOnStartup
    {
        get => _settings.Current.LaunchOnStartup;
        set { _settings.Update(s => s.LaunchOnStartup = value); OnPropertyChanged(); }
    }

    public bool StartMinimizedToTray
    {
        get => _settings.Current.StartMinimizedToTray;
        set { _settings.Update(s => s.StartMinimizedToTray = value); OnPropertyChanged(); }
    }

    // Actions
    public void RefreshTelemetry()
    {
        try
        {
            using var proc = Process.GetCurrentProcess();
            double ramMb = proc.WorkingSet64 / (1024.0 * 1024.0);
            MemoryUsageLabel = $"{ramMb:0.0} MB";
        }
        catch
        {
            MemoryUsageLabel = "N/A";
        }

        double fps = RenderTelemetry.CurrentFps;
        RenderFpsLabel = fps > 1.0 ? $"{Math.Round(fps)} FPS (Active)" : "Idle · 0 FPS";

        var mainWin = _getMainWindow();
        if (mainWin != null)
        {
            var dpi = VisualTreeHelper.GetDpi(mainWin);
            DisplayDpiLabel = $"{Math.Round(dpi.DpiScaleX * 100)}% ({Math.Round(dpi.PixelsPerInchX)} DPI)";
        }

        DockStatusSubtitle = _settings.Current.DockEnabled
            ? $"{_dockApps.PinnedAppsCount} pinned · {_dockApps.RunningAppsCount} running"
            : "Disabled";

        var island = _getIslandWindow();
        IslandStatusSubtitle = _settings.Current.IslandEnabled
            ? (island?.CurrentStatusSummary ?? "Active")
            : "Disabled";

        MagicLampStatusSubtitle = _settings.Current.MagicLampEnabled
            ? $"Active · {_settings.Current.MagicLampDurationMs} ms Genie"
            : "Disabled";
    }

    public void RebuildPinnedAppsList()
    {
        PinnedApps.Clear();
        for (int i = 0; i < _settings.Current.PinnedApps.Count; i++)
        {
            var entry = _settings.Current.PinnedApps[i];
            PinnedApps.Add(new PinnedAppItemVm
            {
                Index = i,
                Name = entry.Name,
                ExecutablePath = entry.ExecutablePath,
                Icon = _dockApps.GetIconForEntry(entry)
            });
        }
    }

    public void AddPinnedAppViaDialog()
    {
        var dlg = new Microsoft.Win32.OpenFileDialog
        {
            Title = "Pin Application to GlassDock",
            Filter = "Applications & Shortcuts (*.exe;*.lnk)|*.exe;*.lnk|All files (*.*)|*.*",
            CheckFileExists = true
        };

        if (dlg.ShowDialog() == true)
        {
            _dockApps.TryPinDroppedFile(dlg.FileName);
            RebuildPinnedAppsList();
        }
    }

    public void RemovePinnedApp(int index)
    {
        _dockApps.RemovePinnedAppAt(index);
        RebuildPinnedAppsList();
    }

    public void MovePinnedAppUp(int index)
    {
        if (index > 0)
        {
            _dockApps.MovePinnedApp(index, index - 1);
            RebuildPinnedAppsList();
        }
    }

    public void MovePinnedAppDown(int index)
    {
        if (index < _settings.Current.PinnedApps.Count - 1)
        {
            _dockApps.MovePinnedApp(index, index + 1);
            RebuildPinnedAppsList();
        }
    }

    public async Task TestMagicLampAsync()
    {
        var mainWin = _getMainWindow();
        var dockWin = _getDockWindow();
        if (mainWin == null) return;

        Rect monPx = WindowBlurHelper.GetPrimaryMonitorBoundsPixels();
        Rect targetPixels = dockWin != null
            ? dockWin.GetCenterScreenPixels()
            : new Rect(monPx.Left + monPx.Width * 0.5 - 28, monPx.Bottom - 56, 56, 56);

        await _magicLamp.PlayLivePreviewAsync(mainWin, targetPixels);
    }

    public void ReloadDock() => _dockApps.Reload();

    public void PreviewIslandVolume() => _getIslandWindow()?.PreviewVolumeHud();

    public void PreviewIslandBattery() => _getIslandWindow()?.PreviewBatteryAlert();

    public void ResetDefaults()
    {
        _settings.ResetToDefaults();
        RebuildPinnedAppsList();
        OnPropertyChanged(string.Empty);
    }

    public void OpenConfigFolder()
    {
        try
        {
            Directory.CreateDirectory(_settings.ConfigDirectory);
            Process.Start(new ProcessStartInfo(_settings.ConfigDirectory) { UseShellExecute = true });
        }
        catch { }
    }

    public void OpenUrl(string url)
    {
        try
        {
            Process.Start(new ProcessStartInfo(url) { UseShellExecute = true });
        }
        catch { }
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    private bool SetField<T>(ref T field, T value, [CallerMemberName] string? name = null)
    {
        if (EqualityComparer<T>.Default.Equals(field, value))
            return false;
        field = value;
        OnPropertyChanged(name);
        return true;
    }

    private void OnPropertyChanged([CallerMemberName] string? name = null) =>
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}
