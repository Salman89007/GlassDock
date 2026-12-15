using System.ComponentModel;
using System.Runtime.CompilerServices;
using GlassDock.Services;

namespace GlassDock.ViewModels;

public sealed class SettingsViewModel : INotifyPropertyChanged
{
    private readonly SettingsService _settings;

    public SettingsViewModel(SettingsService settings)
    {
        _settings = settings;
    }

    public string ConfigPath => _settings.ConfigPath;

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

    public bool DockAutoHide
    {
        get => _settings.Current.DockAutoHide;
        set { _settings.Update(s => s.DockAutoHide = value); OnPropertyChanged(); }
    }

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

    public bool IslandEnabled
    {
        get => _settings.Current.IslandEnabled;
        set { _settings.Update(s => s.IslandEnabled = value); OnPropertyChanged(); }
    }

    public int IslandHoverExpandDelayMs
    {
        get => _settings.Current.IslandHoverExpandDelayMs;
        set { _settings.Update(s => s.IslandHoverExpandDelayMs = value); OnPropertyChanged(); OnPropertyChanged(nameof(IslandHoverDelayLabel)); }
    }

    public string IslandHoverDelayLabel => $"{IslandHoverExpandDelayMs} ms";

    public bool IsDarkTheme
    {
        get => !string.Equals(_settings.Current.GlassTheme, "Light", StringComparison.OrdinalIgnoreCase);
        set
        {
            if (value)
            {
                _settings.Update(s => s.GlassTheme = "Dark");
                OnPropertyChanged();
                OnPropertyChanged(nameof(IsLightTheme));
            }
        }
    }

    public bool IsLightTheme
    {
        get => string.Equals(_settings.Current.GlassTheme, "Light", StringComparison.OrdinalIgnoreCase);
        set
        {
            if (value)
            {
                _settings.Update(s => s.GlassTheme = "Light");
                OnPropertyChanged();
                OnPropertyChanged(nameof(IsDarkTheme));
            }
        }
    }

    public double GlassOpacity
    {
        get => _settings.Current.GlassOpacity;
        set { _settings.Update(s => s.GlassOpacity = Math.Round(value, 2)); OnPropertyChanged(); OnPropertyChanged(nameof(GlassOpacityLabel)); }
    }

    public string GlassOpacityLabel => $"{Math.Round(GlassOpacity * 100)}%";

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

    public void ResetDefaults()
    {
        _settings.ResetToDefaults();
        RefreshAll();
    }

    public void RefreshAll()
    {
        OnPropertyChanged(string.Empty);
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    private void OnPropertyChanged([CallerMemberName] string? name = null) =>
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}
