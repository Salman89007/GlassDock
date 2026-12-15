using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Runtime.CompilerServices;
using System.Windows;
using System.Windows.Media;
using GlassDock.Models;
using GlassDock.Services;

namespace GlassDock.ViewModels;

public sealed class DockViewModel : INotifyPropertyChanged
{
    private readonly DockAppService _dockApps;

    private GlassPalette _palette;
    private string _hoverTooltipText = string.Empty;
    private HorizontalAlignment _dockHorizontalAlignment = HorizontalAlignment.Center;
    private Thickness _dockMargin = new(0, 0, 0, 10);

    public ObservableCollection<DockItem> Items => _dockApps.Items;

    public GlassPalette Palette
    {
        get => _palette;
        private set
        {
            _palette = value;
            OnPropertyChanged();
            OnPropertyChanged(nameof(SeparatorBrush));
            OnPropertyChanged(nameof(IndicatorBrush));
            OnPropertyChanged(nameof(TooltipBackgroundBrush));
            OnPropertyChanged(nameof(TooltipForegroundBrush));
            OnPropertyChanged(nameof(BorderBrush));
            OnPropertyChanged(nameof(AccentColor));
        }
    }

    public Brush SeparatorBrush => _palette.SeparatorBrush;
    public Brush IndicatorBrush => _palette.IndicatorBrush;
    public Brush TooltipBackgroundBrush => _palette.TooltipBackgroundBrush;
    public Brush TooltipForegroundBrush => _palette.TooltipForegroundBrush;
    public Brush BorderBrush => _palette.BorderBrush;
    public Color AccentColor => _palette.AccentColor;

    public string HoverTooltipText
    {
        get => _hoverTooltipText;
        set => SetField(ref _hoverTooltipText, value);
    }

    public HorizontalAlignment DockHorizontalAlignment
    {
        get => _dockHorizontalAlignment;
        private set => SetField(ref _dockHorizontalAlignment, value);
    }

    public Thickness DockMargin
    {
        get => _dockMargin;
        private set => SetField(ref _dockMargin, value);
    }

    public DockViewModel(SettingsService settings, DockAppService dockApps)
    {
        _dockApps = dockApps;
        _palette = ThemeHelper.BuildPalette(settings.Current, isIsland: false);
        ApplySettings(settings.Current);
    }

    public void ApplySettings(AppSettings s)
    {
        Palette = ThemeHelper.BuildPalette(s, isIsland: false);

        switch (s.DockPosition)
        {
            case "BottomLeft":
                DockHorizontalAlignment = HorizontalAlignment.Left;
                DockMargin = new Thickness(26, 0, 0, 10);
                break;
            case "BottomRight":
                DockHorizontalAlignment = HorizontalAlignment.Right;
                DockMargin = new Thickness(0, 0, 26, 10);
                break;
            default:
                DockHorizontalAlignment = HorizontalAlignment.Center;
                DockMargin = new Thickness(0, 0, 0, 10);
                break;
        }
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
