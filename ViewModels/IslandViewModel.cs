using System.ComponentModel;
using System.Runtime.CompilerServices;
using System.Windows.Media;
using GlassDock.Models;
using GlassDock.Services;

namespace GlassDock.ViewModels;

public sealed class IslandViewModel : INotifyPropertyChanged
{
    private IslandMode _mode = IslandMode.Idle;
    private MediaInfo _media = MediaInfo.Empty;
    private int _volumePercent;
    private bool _isMuted;
    private string _batteryTitle = string.Empty;
    private string _batterySubtitle = string.Empty;
    private int _batteryPercent;
    private bool _batteryIsCharging;
    private bool _batteryIsLow;
    private bool _hasBattery;
    private string _currentTimeText = DateTime.Now.ToString("h:mm tt");
    private string _currentDateText = DateTime.Now.ToString("ddd, MMM d");
    private GlassPalette _palette;
    private Brush _batteryAccentBrush = new SolidColorBrush(Color.FromRgb(52, 211, 153));

    public IslandViewModel(AppSettings initialSettings)
    {
        _palette = ThemeHelper.BuildPalette(initialSettings, isIsland: true);
    }

    public GlassPalette Palette
    {
        get => _palette;
        private set
        {
            _palette = value;
            OnPropertyChanged();
            OnPropertyChanged(nameof(PillSurfaceBrush));
            OnPropertyChanged(nameof(PillBorderBrush));
            OnPropertyChanged(nameof(PillSheenBrush));
            OnPropertyChanged(nameof(GlowBorderBrush));
            OnPropertyChanged(nameof(PrimaryTextBrush));
            OnPropertyChanged(nameof(SecondaryTextBrush));
            OnPropertyChanged(nameof(AccentBrush));
        }
    }

    public Brush PillSurfaceBrush => _palette.SurfaceBrush;
    public Brush PillBorderBrush => _palette.BorderBrush;
    public Brush PillSheenBrush => _palette.TopSheenBrush;
    public Brush GlowBorderBrush => _palette.GlowBorderBrush;
    public Brush PrimaryTextBrush => _palette.PrimaryTextBrush;
    public Brush SecondaryTextBrush => _palette.SecondaryTextBrush;
    public Brush AccentBrush => _palette.IndicatorBrush;

    public IslandMode Mode
    {
        get => _mode;
        set
        {
            if (SetField(ref _mode, value))
            {
                OnPropertyChanged(nameof(IsIdle));
                OnPropertyChanged(nameof(IsCompactMedia));
                OnPropertyChanged(nameof(IsExpanded));
                OnPropertyChanged(nameof(IsVolumeHud));
                OnPropertyChanged(nameof(IsBatteryAlert));
                OnPropertyChanged(nameof(ShowExpandedMedia));
                OnPropertyChanged(nameof(ShowExpandedIdleStatus));
                OnPropertyChanged(nameof(StatusSummary));
            }
        }
    }

    public string StatusSummary => _mode switch
    {
        IslandMode.CompactMedia => $"Playing · {TrackTitle}",
        IslandMode.ExpandedMedia => HasMedia ? $"Expanded · {TrackTitle}" : "Expanded · Status",
        IslandMode.VolumeHud => $"Volume · {VolumeText}",
        IslandMode.BatteryAlert => BatteryTitle,
        _ => "Idle"
    };

    public bool IsIdle => _mode == IslandMode.Idle;
    public bool IsCompactMedia => _mode == IslandMode.CompactMedia;
    public bool IsExpanded => _mode == IslandMode.ExpandedMedia;
    public bool IsVolumeHud => _mode == IslandMode.VolumeHud;
    public bool IsBatteryAlert => _mode == IslandMode.BatteryAlert;
    public bool ShowExpandedMedia => _mode == IslandMode.ExpandedMedia && Media.HasMedia;
    public bool ShowExpandedIdleStatus => _mode == IslandMode.ExpandedMedia && !Media.HasMedia;

    public MediaInfo Media
    {
        get => _media;
        set
        {
            if (SetField(ref _media, value))
            {
                OnPropertyChanged(nameof(HasMedia));
                OnPropertyChanged(nameof(IsPlaying));
                OnPropertyChanged(nameof(TrackTitle));
                OnPropertyChanged(nameof(TrackArtist));
                OnPropertyChanged(nameof(SourceApp));
                OnPropertyChanged(nameof(AlbumArt));
                OnPropertyChanged(nameof(ShowExpandedMedia));
                OnPropertyChanged(nameof(ShowExpandedIdleStatus));
                OnPropertyChanged(nameof(StatusSummary));
            }
        }
    }

    public bool HasMedia => _media.HasMedia;
    public bool IsPlaying => _media.IsPlaying;
    public string TrackTitle => string.IsNullOrWhiteSpace(_media.Title) ? "Nothing Playing" : _media.Title;
    public string TrackArtist => string.IsNullOrWhiteSpace(_media.Artist) ? _media.SourceApp : _media.Artist;
    public string SourceApp => _media.SourceApp;
    public ImageSource? AlbumArt => _media.Thumbnail;

    public int VolumePercent
    {
        get => _volumePercent;
        set
        {
            if (SetField(ref _volumePercent, value))
            {
                OnPropertyChanged(nameof(VolumeText));
                OnPropertyChanged(nameof(VolumeBarFraction));
            }
        }
    }

    public bool IsMuted
    {
        get => _isMuted;
        set
        {
            if (SetField(ref _isMuted, value))
            {
                OnPropertyChanged(nameof(VolumeText));
                OnPropertyChanged(nameof(VolumeBarFraction));
            }
        }
    }

    public string VolumeText => IsMuted ? "Muted" : $"{VolumePercent}%";
    public double VolumeBarFraction => IsMuted ? 0.0 : Math.Clamp(VolumePercent / 100.0, 0.0, 1.0);

    public string BatteryTitle
    {
        get => _batteryTitle;
        set => SetField(ref _batteryTitle, value);
    }

    public string BatterySubtitle
    {
        get => _batterySubtitle;
        set => SetField(ref _batterySubtitle, value);
    }

    public int BatteryPercent
    {
        get => _batteryPercent;
        set
        {
            if (SetField(ref _batteryPercent, value))
                OnPropertyChanged(nameof(BatterySummaryText));
        }
    }

    public bool BatteryIsCharging
    {
        get => _batteryIsCharging;
        set
        {
            if (SetField(ref _batteryIsCharging, value))
                OnPropertyChanged(nameof(BatterySummaryText));
        }
    }

    public bool BatteryIsLow
    {
        get => _batteryIsLow;
        set => SetField(ref _batteryIsLow, value);
    }

    public bool HasBattery
    {
        get => _hasBattery;
        set
        {
            if (SetField(ref _hasBattery, value))
                OnPropertyChanged(nameof(BatterySummaryText));
        }
    }

    public string BatterySummaryText => !HasBattery
        ? "AC Power"
        : (BatteryIsCharging ? $"Charging · {BatteryPercent}%" : $"Battery · {BatteryPercent}%");

    public string CurrentTimeText
    {
        get => _currentTimeText;
        set => SetField(ref _currentTimeText, value);
    }

    public string CurrentDateText
    {
        get => _currentDateText;
        set => SetField(ref _currentDateText, value);
    }

    public Brush BatteryAccentBrush
    {
        get => _batteryAccentBrush;
        private set => SetField(ref _batteryAccentBrush, value);
    }

    public void UpdateBatteryAccent(bool isCharging, bool isLow)
    {
        Color color = isCharging
            ? Color.FromRgb(52, 211, 153)
            : (isLow ? Color.FromRgb(248, 113, 113) : Color.FromRgb(251, 191, 36));
        var brush = new SolidColorBrush(color);
        brush.Freeze();
        BatteryAccentBrush = brush;
    }

    public void RefreshClock()
    {
        var now = DateTime.Now;
        CurrentTimeText = now.ToString("h:mm tt");
        CurrentDateText = now.ToString("ddd, MMM d");
    }

    public void ApplySettings(AppSettings s)
    {
        Palette = ThemeHelper.BuildPalette(s, isIsland: true);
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
