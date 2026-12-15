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
    private readonly SettingsService _settings;
    private readonly DockAppService _dockApps;

    private Brush _dockSurfaceBrush = Brushes.Transparent;
    private Brush _dockBorderBrush = Brushes.Transparent;
    private Brush _dockTopSheenBrush = Brushes.Transparent;
    private Brush _separatorBrush = Brushes.Transparent;
    private Brush _tooltipBackgroundBrush = Brushes.Transparent;
    private Brush _tooltipForegroundBrush = Brushes.White;
    private Brush _indicatorBrush = Brushes.White;
    private string _hoverTooltipText = string.Empty;
    private bool _isTooltipVisible;
    private bool _isDragOver;

    public ObservableCollection<DockItem> Items => _dockApps.Items;

    public Brush DockSurfaceBrush
    {
        get => _dockSurfaceBrush;
        private set => SetField(ref _dockSurfaceBrush, value);
    }

    public Brush DockBorderBrush
    {
        get => _dockBorderBrush;
        private set => SetField(ref _dockBorderBrush, value);
    }

    public Brush DockTopSheenBrush
    {
        get => _dockTopSheenBrush;
        private set => SetField(ref _dockTopSheenBrush, value);
    }

    public Brush SeparatorBrush
    {
        get => _separatorBrush;
        private set => SetField(ref _separatorBrush, value);
    }

    public Brush TooltipBackgroundBrush
    {
        get => _tooltipBackgroundBrush;
        private set => SetField(ref _tooltipBackgroundBrush, value);
    }

    public Brush TooltipForegroundBrush
    {
        get => _tooltipForegroundBrush;
        private set => SetField(ref _tooltipForegroundBrush, value);
    }

    public Brush IndicatorBrush
    {
        get => _indicatorBrush;
        private set => SetField(ref _indicatorBrush, value);
    }

    public string HoverTooltipText
    {
        get => _hoverTooltipText;
        set => SetField(ref _hoverTooltipText, value);
    }

    public bool IsTooltipVisible
    {
        get => _isTooltipVisible;
        set => SetField(ref _isTooltipVisible, value);
    }

    public bool IsDragOver
    {
        get => _isDragOver;
        set => SetField(ref _isDragOver, value);
    }

    public DockViewModel(SettingsService settings, DockAppService dockApps)
    {
        _settings = settings;
        _dockApps = dockApps;
        ApplyTheme(_settings.Current);
    }

    public void ApplyTheme(AppSettings s)
    {
        bool isDark = !string.Equals(s.GlassTheme, "Light", StringComparison.OrdinalIgnoreCase);
        byte alpha = (byte)Math.Clamp((int)Math.Round(s.GlassOpacity * 255), 55, 245);

        if (isDark)
        {
            var surface = new LinearGradientBrush(
                Color.FromArgb(alpha, 26, 30, 42),
                Color.FromArgb((byte)Math.Min(255, alpha + 18), 14, 17, 24),
                90);
            surface.Freeze();
            DockSurfaceBrush = surface;

            var border = new SolidColorBrush(Color.FromArgb(64, 255, 255, 255));
            border.Freeze();
            DockBorderBrush = border;

            var sheen = new LinearGradientBrush(
                Color.FromArgb(40, 255, 255, 255),
                Color.FromArgb(0, 255, 255, 255),
                90);
            sheen.Freeze();
            DockTopSheenBrush = sheen;

            var sep = new SolidColorBrush(Color.FromArgb(62, 255, 255, 255));
            sep.Freeze();
            SeparatorBrush = sep;

            var tipBg = new SolidColorBrush(Color.FromArgb(228, 22, 25, 34));
            tipBg.Freeze();
            TooltipBackgroundBrush = tipBg;
            TooltipForegroundBrush = Brushes.White;

            var dot = new SolidColorBrush(Color.FromArgb(235, 130, 200, 255));
            dot.Freeze();
            IndicatorBrush = dot;
        }
        else
        {
            var surface = new LinearGradientBrush(
                Color.FromArgb(alpha, 248, 250, 255),
                Color.FromArgb((byte)Math.Min(255, alpha + 15), 226, 232, 244),
                90);
            surface.Freeze();
            DockSurfaceBrush = surface;

            var border = new SolidColorBrush(Color.FromArgb(145, 255, 255, 255));
            border.Freeze();
            DockBorderBrush = border;

            var sheen = new LinearGradientBrush(
                Color.FromArgb(95, 255, 255, 255),
                Color.FromArgb(0, 255, 255, 255),
                90);
            sheen.Freeze();
            DockTopSheenBrush = sheen;

            var sep = new SolidColorBrush(Color.FromArgb(72, 30, 41, 59));
            sep.Freeze();
            SeparatorBrush = sep;

            var tipBg = new SolidColorBrush(Color.FromArgb(238, 250, 252, 255));
            tipBg.Freeze();
            TooltipBackgroundBrush = tipBg;

            var tipFg = new SolidColorBrush(Color.FromRgb(20, 24, 34));
            tipFg.Freeze();
            TooltipForegroundBrush = tipFg;

            var dot = new SolidColorBrush(Color.FromRgb(37, 99, 235));
            dot.Freeze();
            IndicatorBrush = dot;
        }
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    private bool SetField<T>(ref T field, T value, [CallerMemberName] string? name = null)
    {
        if (EqualityComparer<T>.Default.Equals(field, value))
            return false;
        field = value;
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
        return true;
    }
}
