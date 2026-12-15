using System.Windows;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;
using GlassDock.Models;
using GlassDock.Native;
using GlassDock.Services;
using GlassDock.ViewModels;

namespace GlassDock.Views;

public partial class IslandWindow : Window
{
    private readonly SettingsService _settings;
    private readonly MediaService _mediaService;
    private readonly AudioService _audioService;
    private readonly BatteryService _batteryService;
    private readonly IslandViewModel _vm = new();

    private readonly DispatcherTimer _hoverExpandTimer;
    private readonly DispatcherTimer _transientResetTimer;
    private readonly DispatcherTimer _eqTimer;
    private readonly Random _rng = new();

    private bool _isPointerInside;
    private bool _isPinnedExpanded;
    private bool _isFullscreenHidden;
    private double _eqPhase;

    public IslandWindow(
        SettingsService settings,
        MediaService mediaService,
        AudioService audioService,
        BatteryService batteryService)
    {
        InitializeComponent();

        _settings = settings;
        _mediaService = mediaService;
        _audioService = audioService;
        _batteryService = batteryService;

        DataContext = _vm;

        _vm.ApplyTheme(_settings.Current);
        _vm.VolumePercent = _audioService.VolumePercent;
        _vm.IsMuted = _audioService.IsMuted;
        _vm.HasBattery = _batteryService.HasBattery;
        _vm.BatteryPercent = _batteryService.BatteryPercent;
        _vm.BatteryIsCharging = _batteryService.IsCharging;

        _hoverExpandTimer = new DispatcherTimer();
        _hoverExpandTimer.Tick += (_, _) =>
        {
            _hoverExpandTimer.Stop();
            if (_isPointerInside && _vm.Mode != IslandMode.ExpandedMedia)
            {
                TransitionTo(IslandMode.ExpandedMedia);
            }
        };

        _transientResetTimer = new DispatcherTimer();
        _transientResetTimer.Tick += (_, _) =>
        {
            _transientResetTimer.Stop();
            ReturnToRestingMode();
        };

        _eqTimer = new DispatcherTimer(DispatcherPriority.Render)
        {
            Interval = TimeSpan.FromMilliseconds(95)
        };
        _eqTimer.Tick += OnEqualizerTick;

        _settings.SettingsChanged += OnSettingsChanged;
        _mediaService.MediaChanged += OnMediaChanged;
        _audioService.VolumeChanged += OnVolumeChanged;
        _batteryService.BatteryAlert += OnBatteryAlert;

        SourceInitialized += (_, _) =>
        {
            WindowBlurHelper.HideFromAltTab(this, noActivate: true, clickThrough: false);
        };

        Loaded += (_, _) =>
        {
            PositionTopCenter();
            TransitionTo(GetRestingMode(), animate: false);
            UpdateWindowVisibility();
        };
    }

    private void PositionTopCenter()
    {
        Left = (SystemParameters.PrimaryScreenWidth - Width) / 2.0;
        Top = 0;
    }

    private void OnSettingsChanged(AppSettings s)
    {
        Dispatcher.InvokeAsync(() =>
        {
            _vm.ApplyTheme(s);
            UpdateWindowVisibility();
        });
    }

    public void SetFullscreenHidden(bool hidden)
    {
        if (_isFullscreenHidden == hidden) return;
        _isFullscreenHidden = hidden;
        UpdateWindowVisibility();
    }

    public void UpdateWindowVisibility()
    {
        bool shouldShow = _settings.Current.IslandEnabled && !_isFullscreenHidden;
        if (shouldShow)
        {
            if (Visibility != Visibility.Visible)
            {
                Show();
                PositionTopCenter();
                WindowBlurHelper.EnsureTopmostNoActivate(this);
            }
            UpdateEqualizerState();
        }
        else
        {
            _eqTimer.Stop();
            if (Visibility == Visibility.Visible)
                Hide();
        }
    }

    private void OnMediaChanged(MediaInfo info)
    {
        Dispatcher.InvokeAsync(() =>
        {
            _vm.Media = info;
            UpdateEqualizerState();

            if (_vm.Mode is IslandMode.VolumeHud or IslandMode.BatteryAlert)
                return;

            if (_vm.Mode == IslandMode.ExpandedMedia)
                return;

            TransitionTo(GetRestingMode());
        });
    }

    private void OnVolumeChanged(int volumePercent, bool isMuted)
    {
        Dispatcher.InvokeAsync(() =>
        {
            _vm.VolumePercent = volumePercent;
            _vm.IsMuted = isMuted;
            UpdateExpandedVolumeFill();

            if (!_settings.Current.IslandEnabled || _isFullscreenHidden)
                return;

            _transientResetTimer.Stop();
            TransitionTo(IslandMode.VolumeHud);
            AnimateVolumeHudBar();

            _transientResetTimer.Interval = TimeSpan.FromMilliseconds(2100);
            _transientResetTimer.Start();
        });
    }

    private void OnBatteryAlert(BatteryAlertEventArgs alert)
    {
        Dispatcher.InvokeAsync(() =>
        {
            _vm.HasBattery = true;
            _vm.BatteryTitle = alert.Title;
            _vm.BatterySubtitle = alert.Subtitle;
            _vm.BatteryPercent = alert.Percent;
            _vm.BatteryIsCharging = alert.IsCharging;
            _vm.BatteryIsLow = alert.IsLowBattery;
            _vm.UpdateBatteryAccent(alert.IsCharging, alert.IsLowBattery);

            if (!_settings.Current.IslandEnabled || _isFullscreenHidden)
                return;

            _transientResetTimer.Stop();
            TransitionTo(IslandMode.BatteryAlert);

            _transientResetTimer.Interval = TimeSpan.FromMilliseconds(3200);
            _transientResetTimer.Start();
        });
    }

    private IslandMode GetRestingMode()
    {
        if (_isPinnedExpanded)
            return IslandMode.ExpandedMedia;
        if (_vm.HasMedia && _vm.IsPlaying)
            return IslandMode.CompactMedia;
        return IslandMode.Idle;
    }

    private void ReturnToRestingMode()
    {
        if (_isPointerInside && _vm.Mode == IslandMode.ExpandedMedia)
            return;

        TransitionTo(GetRestingMode());
    }

    private void TransitionTo(IslandMode mode, bool animate = true)
    {
        _vm.Mode = mode;

        if (mode == IslandMode.ExpandedMedia)
        {
            _vm.RefreshClock();
            _vm.HasBattery = _batteryService.HasBattery;
            _vm.BatteryPercent = _batteryService.BatteryPercent;
            _vm.BatteryIsCharging = _batteryService.IsCharging;
            UpdateExpandedVolumeFill();
        }

        var (targetW, targetH, targetRadius, useSpring) = mode switch
        {
            IslandMode.Idle => (132.0, 34.0, 17.0, false),
            IslandMode.CompactMedia => (238.0, 38.0, 19.0, true),
            IslandMode.ExpandedMedia => (366.0, 134.0, 28.0, true),
            IslandMode.VolumeHud => (248.0, 42.0, 21.0, true),
            IslandMode.BatteryAlert => (266.0, 46.0, 23.0, true),
            _ => (132.0, 34.0, 17.0, false)
        };

        if (!animate)
        {
            IslandPill.BeginAnimation(WidthProperty, null);
            IslandPill.BeginAnimation(HeightProperty, null);
            IslandPill.Width = targetW;
            IslandPill.Height = targetH;
            IslandPill.CornerRadius = new CornerRadius(targetRadius);
            UpdateBlurRegion(targetW, targetH, targetRadius);
            UpdateEqualizerState();
            return;
        }

        var duration = TimeSpan.FromMilliseconds(useSpring ? 340 : 260);
        IEasingFunction easing = useSpring
            ? new BackEase { EasingMode = EasingMode.EaseOut, Amplitude = 0.22 }
            : new CubicEase { EasingMode = EasingMode.EaseOut };

        var widthAnim = new DoubleAnimation(targetW, duration) { EasingFunction = easing };
        var heightAnim = new DoubleAnimation(targetH, duration) { EasingFunction = easing };

        IslandPill.CornerRadius = new CornerRadius(targetRadius);
        IslandPill.BeginAnimation(WidthProperty, widthAnim);
        IslandPill.BeginAnimation(HeightProperty, heightAnim);

        UpdateBlurRegion(targetW, targetH, targetRadius);
        UpdateEqualizerState();
    }

    private void UpdateBlurRegion(double pillW, double pillH, double cornerRadius)
    {
        if (!IsLoaded || Visibility != Visibility.Visible) return;
        double pillLeft = (Width - pillW) / 2.0;
        double pillTop = IslandPill.Margin.Top;
        WindowBlurHelper.ApplyRoundedBlurRegion(this, new Rect(pillLeft, pillTop, pillW, pillH), cornerRadius);
    }

    private void AnimateVolumeHudBar()
    {
        double trackW = VolumeBarTrack.ActualWidth > 10 ? VolumeBarTrack.ActualWidth : 136.0;
        double targetFill = trackW * _vm.VolumeBarFraction;

        var anim = new DoubleAnimation(targetFill, TimeSpan.FromMilliseconds(150))
        {
            EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut }
        };
        VolumeBarFill.BeginAnimation(WidthProperty, anim);
    }

    private void UpdateExpandedVolumeFill()
    {
        // Expanded card volume bar width (~210px track)
        ExpandedVolumeFill.Width = Math.Round(210.0 * _vm.VolumeBarFraction);
    }

    private void UpdateEqualizerState()
    {
        bool shouldAnimate = Visibility == Visibility.Visible &&
                             _vm.IsPlaying &&
                             (_vm.Mode == IslandMode.CompactMedia || _vm.Mode == IslandMode.ExpandedMedia);

        if (shouldAnimate && !_eqTimer.IsEnabled)
            _eqTimer.Start();
        else if (!shouldAnimate && _eqTimer.IsEnabled)
            _eqTimer.Stop();
    }

    private void OnEqualizerTick(object? sender, EventArgs e)
    {
        _eqPhase += 0.55;
        double h1 = 5 + 9 * Math.Abs(Math.Sin(_eqPhase + 0.0)) * (0.75 + _rng.NextDouble() * 0.25);
        double h2 = 5 + 10 * Math.Abs(Math.Sin(_eqPhase + 1.1)) * (0.75 + _rng.NextDouble() * 0.25);
        double h3 = 5 + 9 * Math.Abs(Math.Sin(_eqPhase + 2.3)) * (0.75 + _rng.NextDouble() * 0.25);
        double h4 = 5 + 10 * Math.Abs(Math.Sin(_eqPhase + 3.4)) * (0.75 + _rng.NextDouble() * 0.25);

        EqBar1.Height = h1;
        EqBar2.Height = h2;
        EqBar3.Height = h3;
        EqBar4.Height = h4;

        ExpEqBar1.Height = h1 + 2;
        ExpEqBar2.Height = h2 + 2;
        ExpEqBar3.Height = h3 + 2;
        ExpEqBar4.Height = h4 + 2;
    }

    private void OnPillMouseEnter(object sender, MouseEventArgs e)
    {
        _isPointerInside = true;
        _transientResetTimer.Stop();

        int delay = _settings.Current.IslandHoverExpandDelayMs;
        if (delay <= 0)
        {
            TransitionTo(IslandMode.ExpandedMedia);
        }
        else
        {
            _hoverExpandTimer.Interval = TimeSpan.FromMilliseconds(delay);
            _hoverExpandTimer.Start();
        }
    }

    private void OnPillMouseLeave(object sender, MouseEventArgs e)
    {
        _isPointerInside = false;
        _hoverExpandTimer.Stop();

        if (!_isPinnedExpanded)
        {
            ReturnToRestingMode();
        }
    }

    private void OnPillClick(object sender, MouseButtonEventArgs e)
    {
        // Avoid toggling collapse when clicking media buttons inside the card
        if (e.OriginalSource is DependencyObject dep && IsInsideButton(dep))
            return;

        _hoverExpandTimer.Stop();
        _transientResetTimer.Stop();

        if (_vm.Mode == IslandMode.ExpandedMedia)
        {
            _isPinnedExpanded = false;
            TransitionTo(_vm.HasMedia && _vm.IsPlaying ? IslandMode.CompactMedia : IslandMode.Idle);
        }
        else
        {
            _isPinnedExpanded = true;
            TransitionTo(IslandMode.ExpandedMedia);
        }
    }

    private static bool IsInsideButton(DependencyObject source)
    {
        DependencyObject? current = source;
        while (current != null)
        {
            if (current is System.Windows.Controls.Primitives.ButtonBase)
                return true;
            current = VisualTreeHelper.GetParent(current);
        }
        return false;
    }

    private async void OnPlayPauseClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        await _mediaService.TogglePlayPauseAsync();
    }

    private async void OnNextTrackClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        await _mediaService.NextTrackAsync();
    }

    private async void OnPrevTrackClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        await _mediaService.PreviousTrackAsync();
    }

    protected override void OnClosed(EventArgs e)
    {
        _hoverExpandTimer.Stop();
        _transientResetTimer.Stop();
        _eqTimer.Stop();
        _settings.SettingsChanged -= OnSettingsChanged;
        _mediaService.MediaChanged -= OnMediaChanged;
        _audioService.VolumeChanged -= OnVolumeChanged;
        _batteryService.BatteryAlert -= OnBatteryAlert;
        base.OnClosed(e);
    }
}
