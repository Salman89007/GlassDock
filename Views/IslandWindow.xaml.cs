using System.Diagnostics;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using GlassDock.Models;
using GlassDock.Native;
using GlassDock.Services;
using GlassDock.ViewModels;

namespace GlassDock.Views;

public partial class IslandWindow : Window
{
    static IslandWindow()
    {
        // Permanently lock Background/Border to null so WPF-UI's ApplicationThemeManager /
        // WindowBackgroundManager can NEVER paint an opaque box behind the Dynamic Island.
        BackgroundProperty.OverrideMetadata(
            typeof(IslandWindow),
            new FrameworkPropertyMetadata(null, static (_, _) => null));
        BorderBrushProperty.OverrideMetadata(
            typeof(IslandWindow),
            new FrameworkPropertyMetadata(null, static (_, _) => null));
        BorderThicknessProperty.OverrideMetadata(
            typeof(IslandWindow),
            new FrameworkPropertyMetadata(new Thickness(0), static (_, _) => new Thickness(0)));
    }

    private readonly SettingsService _settings;
    private readonly MediaService _mediaService;
    private readonly AudioService _audioService;
    private readonly BatteryService _batteryService;
    private readonly IslandViewModel _vm;
    private readonly DispatcherTimer _topEdgePollTimer;
    private readonly Stopwatch _renderClock = new();

    // True second-order damped springs for Apple-style morphing with subtle overshoot
    private readonly DampedSpring _widthSpring = new(136.0, stiffness: 320.0, dampingRatio: 0.76);
    private readonly DampedSpring _heightSpring = new(34.0, stiffness: 320.0, dampingRatio: 0.78);
    private readonly DampedSpring _radiusSpring = new(17.0, stiffness: 320.0, dampingRatio: 0.85);
    private readonly DampedSpring _tuckYSpring = new(0.0, stiffness: 300.0, dampingRatio: 0.88);

    private double _pillVisibility = 1.0;
    private double _pillVisibilityTarget = 1.0;
    private double _contentOpacity = 1.0;
    private double _volumeBarCurrent = 0.5;
    private double _volumeBarTarget = 0.5;
    private double _eqPhase;
    private double _lastFrameSeconds;

    private CancellationTokenSource? _hoverCts;
    private CancellationTokenSource? _transientCts;

    private bool _isPointerInside;
    private bool _isContextMenuOpen;
    private bool _isPinnedExpanded;
    private bool _isFullscreenHidden;
    private bool _isRenderLoopAttached;

    public event Action? OpenStudioRequested;

    public string CurrentStatusSummary => _vm.StatusSummary;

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

        _vm = new IslandViewModel(settings.Current);
        DataContext = _vm;

        _vm.VolumePercent = _audioService.VolumePercent;
        _vm.IsMuted = _audioService.IsMuted;
        _volumeBarCurrent = _vm.VolumeBarFraction;
        _volumeBarTarget = _vm.VolumeBarFraction;
        VolumeHudScale.ScaleX = _volumeBarCurrent;
        ExpandedVolumeScale.ScaleX = _volumeBarCurrent;

        _vm.HasBattery = _batteryService.HasBattery;
        _vm.BatteryPercent = _batteryService.BatteryPercent;
        _vm.BatteryIsCharging = _batteryService.IsCharging;

        _settings.SettingsChanged += OnSettingsChanged;
        _mediaService.MediaChanged += OnMediaChanged;
        _audioService.VolumeChanged += OnVolumeChanged;
        _batteryService.BatteryAlert += OnBatteryAlert;

        SourceInitialized += (_, _) =>
        {
            WindowBlurHelper.ConfigureLayeredOverlay(
                this,
                noActivate: true,
                clickThrough: false,
                excludeFromScreenCapture: false,
                clientDipHitPredicate: IsPointInsideIslandPill);
        };

        Loaded += (_, _) =>
        {
            PositionTopCenter();
            ApplyScaleFromSettings();
            TransitionTo(GetRestingMode(), animate: false);
            UpdateWindowVisibility();
        };

        // Light background OS cursor check ONLY so touching the top-center bezel edge reveals the Island when tucked idle
        _topEdgePollTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(180)
        };
        _topEdgePollTimer.Tick += OnTopEdgePollTick;
        _topEdgePollTimer.Start();
    }

    public void PositionTopCenter()
    {
        Left = (SystemParameters.PrimaryScreenWidth - Width) / 2.0;
        Top = 0;
    }

    private bool IsPointInsideIslandPill(Point localDip)
    {
        if (Visibility != Visibility.Visible || _pillVisibility <= 0.05)
            return false;

        double scale = Math.Clamp(_settings.Current.IslandPillScale, 0.85, 1.25);
        double w = Math.Max(60.0, _widthSpring.Value) * scale;
        double h = Math.Max(22.0, _heightSpring.Value) * scale;
        double left = (Width - w) * 0.5;
        double top = 10.0 + _tuckYSpring.Value;

        return localDip.X >= left - 2.0 &&
               localDip.X <= left + w + 2.0 &&
               localDip.Y >= top - 2.0 &&
               localDip.Y <= top + h + 2.0;
    }

    public void PreviewVolumeHud()
    {
        OnVolumeChanged(_audioService.VolumePercent > 0 ? _audioService.VolumePercent : 68, false, forceShow: true);
    }

    public void PreviewBatteryAlert()
    {
        int pct = _batteryService.HasBattery ? _batteryService.BatteryPercent : 88;
        OnBatteryAlert(new BatteryAlertEventArgs(
            "Charging",
            $"{pct}% · Power Connected",
            pct,
            IsCharging: true,
            IsLowBattery: false), forceShow: true);
    }

    private void ApplyScaleFromSettings()
    {
        double scale = Math.Clamp(_settings.Current.IslandPillScale, 0.85, 1.25);
        PillScaleTransform.ScaleX = scale;
        PillScaleTransform.ScaleY = scale;
    }

    private void OnSettingsChanged(AppSettings s)
    {
        Dispatcher.InvokeAsync(() =>
        {
            _vm.ApplySettings(s);
            ApplyScaleFromSettings();

            if (!s.IslandEnabled)
            {
                _isPinnedExpanded = false;
                _hoverCts?.Cancel();
                _transientCts?.Cancel();
                TransitionTo(GetRestingMode(), animate: false);
                UpdateWindowVisibility();
                return;
            }

            UpdateWindowVisibility();

            bool showingDisabledMedia = !s.IslandMediaEnabled &&
                (_vm.Mode == IslandMode.CompactMedia ||
                 (_vm.Mode == IslandMode.ExpandedMedia && _vm.HasMedia));
            bool showingDisabledVolume = !s.IslandVolumeHudEnabled && _vm.Mode == IslandMode.VolumeHud;
            bool showingDisabledBattery = !s.IslandBatteryAlertsEnabled && _vm.Mode == IslandMode.BatteryAlert;

            if (showingDisabledMedia || showingDisabledVolume || showingDisabledBattery)
            {
                _isPinnedExpanded = false;
                _transientCts?.Cancel();
                TransitionTo(GetRestingMode());
            }
            else if (_vm.Mode == IslandMode.Idle)
            {
                SyncIdleTuckTarget(animate: true);
            }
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
            if (NeedsContinuousEqualizer())
                AttachRenderLoop();
        }
        else
        {
            DetachRenderLoop();
            if (Visibility == Visibility.Visible)
                Hide();
        }
    }

    private void OnTopEdgePollTick(object? sender, EventArgs e)
    {
        if (Visibility != Visibility.Visible || !_settings.Current.IslandEnabled || _isFullscreenHidden)
            return;

        if (_settings.Current.IslandShowWhenIdle || _vm.Mode != IslandMode.Idle || _isPointerInside || _isContextMenuOpen)
            return;

        if (!Win32Native.GetCursorPos(out var pt))
            return;

        var source = PresentationSource.FromVisual(this);
        Matrix fromDevice = source?.CompositionTarget?.TransformFromDevice ?? Matrix.Identity;
        Point cursorDip = fromDevice.Transform(new Point(pt.X, pt.Y));

        double centerX = SystemParameters.PrimaryScreenWidth * 0.5;
        bool atTopCenterBezel = cursorDip.Y <= 4.0 && Math.Abs(cursorDip.X - centerX) <= 110.0;
        if (atTopCenterBezel)
        {
            TransitionTo(IslandMode.ExpandedMedia);
            ScheduleTransientDismiss(2600);
        }
    }

    private void OnMediaChanged(MediaInfo info)
    {
        Dispatcher.InvokeAsync(() =>
        {
            _vm.Media = info;

            if (!_settings.Current.IslandMediaEnabled)
                return;

            if (NeedsContinuousEqualizer())
                AttachRenderLoop();

            if (_vm.Mode is IslandMode.VolumeHud or IslandMode.BatteryAlert or IslandMode.ExpandedMedia)
                return;

            TransitionTo(GetRestingMode());
        });
    }

    private void OnVolumeChanged(int volumePercent, bool isMuted) =>
        OnVolumeChanged(volumePercent, isMuted, forceShow: false);

    private void OnVolumeChanged(int volumePercent, bool isMuted, bool forceShow)
    {
        Dispatcher.InvokeAsync(() =>
        {
            _vm.VolumePercent = volumePercent;
            _vm.IsMuted = isMuted;
            _volumeBarTarget = _vm.VolumeBarFraction;

            if (!forceShow && (!_settings.Current.IslandEnabled || !_settings.Current.IslandVolumeHudEnabled || _isFullscreenHidden))
                return;

            if (forceShow && Visibility != Visibility.Visible && !_isFullscreenHidden)
            {
                Show();
                PositionTopCenter();
                WindowBlurHelper.EnsureTopmostNoActivate(this);
            }

            TransitionTo(IslandMode.VolumeHud);
            AttachRenderLoop();
            ScheduleTransientDismiss(2100);
        });
    }

    private void OnBatteryAlert(BatteryAlertEventArgs alert) =>
        OnBatteryAlert(alert, forceShow: false);

    private void OnBatteryAlert(BatteryAlertEventArgs alert, bool forceShow)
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

            if (!forceShow && (!_settings.Current.IslandEnabled || !_settings.Current.IslandBatteryAlertsEnabled || _isFullscreenHidden))
                return;

            if (forceShow && Visibility != Visibility.Visible && !_isFullscreenHidden)
            {
                Show();
                PositionTopCenter();
                WindowBlurHelper.EnsureTopmostNoActivate(this);
            }

            TransitionTo(IslandMode.BatteryAlert);
            ScheduleTransientDismiss(3200);
        });
    }

    private async void ScheduleTransientDismiss(int delayMs)
    {
        _transientCts?.Cancel();
        _transientCts?.Dispose();
        var cts = new CancellationTokenSource();
        _transientCts = cts;

        try
        {
            await Task.Delay(delayMs, cts.Token);
            if (!cts.IsCancellationRequested)
                ReturnToRestingMode();
        }
        catch (TaskCanceledException)
        {
            // Replaced by newer transient alert
        }
    }

    private IslandMode GetRestingMode()
    {
        if (_isPinnedExpanded)
            return IslandMode.ExpandedMedia;
        if (_settings.Current.IslandMediaEnabled && _vm.HasMedia && _vm.IsPlaying)
            return IslandMode.CompactMedia;
        return IslandMode.Idle;
    }

    private void ReturnToRestingMode()
    {
        if ((_isPointerInside || _isContextMenuOpen) && _vm.Mode == IslandMode.ExpandedMedia)
            return;

        TransitionTo(GetRestingMode());
        if (!_settings.Current.IslandEnabled)
            UpdateWindowVisibility();
    }

    private bool ShouldTuckWhileIdle(IslandMode mode) =>
        mode == IslandMode.Idle &&
        !_settings.Current.IslandShowWhenIdle &&
        !_isPointerInside &&
        !_isContextMenuOpen;

    private void SyncIdleTuckTarget(bool animate)
    {
        bool tuck = ShouldTuckWhileIdle(_vm.Mode);
        double targetY = tuck ? -54.0 : 0.0;
        double targetVis = tuck ? 0.0 : 1.0;

        if (!animate || Visibility != Visibility.Visible)
        {
            _tuckYSpring.Snap(targetY);
            _pillVisibility = targetVis;
            _pillVisibilityTarget = targetVis;
            ApplyPillVisuals();
            return;
        }

        _tuckYSpring.Target = targetY;
        _pillVisibilityTarget = targetVis;
        if (!tuck)
            IslandPill.IsHitTestVisible = true;

        AttachRenderLoop();
    }

    private void TransitionTo(IslandMode mode, bool animate = true)
    {
        bool modeChanged = _vm.Mode != mode;
        _vm.Mode = mode;

        if (mode == IslandMode.ExpandedMedia)
        {
            _vm.RefreshClock();
            _vm.HasBattery = _batteryService.HasBattery;
            _vm.BatteryPercent = _batteryService.BatteryPercent;
            _vm.BatteryIsCharging = _batteryService.IsCharging;
            _volumeBarTarget = _vm.VolumeBarFraction;
        }

        bool tuck = ShouldTuckWhileIdle(mode);
        var (targetW, targetH, targetR, isExpanding) = mode switch
        {
            IslandMode.Idle => (tuck ? 96.0 : 136.0, tuck ? 24.0 : 34.0, tuck ? 12.0 : 17.0, false),
            IslandMode.CompactMedia => (252.0, 40.0, 20.0, true),
            IslandMode.ExpandedMedia => (386.0, 148.0, 30.0, true),
            IslandMode.VolumeHud => (262.0, 42.0, 21.0, true),
            IslandMode.BatteryAlert => (268.0, 44.0, 22.0, true),
            _ => (136.0, 34.0, 17.0, false)
        };

        double targetTuckY = tuck ? -54.0 : 0.0;
        double targetVis = tuck ? 0.0 : 1.0;

        double stiffness = isExpanding ? 320.0 : 360.0;
        double damping = isExpanding ? 0.74 : 0.94;
        _widthSpring.Configure(stiffness, damping);
        _heightSpring.Configure(stiffness, damping);
        _radiusSpring.Configure(340.0, 0.90);

        if (!animate || Visibility != Visibility.Visible)
        {
            _widthSpring.Snap(targetW);
            _heightSpring.Snap(targetH);
            _radiusSpring.Snap(targetR);
            _tuckYSpring.Snap(targetTuckY);
            _pillVisibility = targetVis;
            _pillVisibilityTarget = targetVis;
            _contentOpacity = 1.0;
            ApplyPillVisuals();
            if (NeedsContinuousEqualizer())
                AttachRenderLoop();
            return;
        }

        if (!tuck)
            IslandPill.IsHitTestVisible = true;

        _widthSpring.Target = targetW;
        _heightSpring.Target = targetH;
        _radiusSpring.Target = targetR;
        _tuckYSpring.Target = targetTuckY;
        _pillVisibilityTarget = targetVis;

        if (modeChanged && !tuck)
        {
            _contentOpacity = 0.0;
            ContentHost.Opacity = 0.0;
        }

        AttachRenderLoop();
    }

    private bool NeedsContinuousEqualizer() =>
        Visibility == Visibility.Visible &&
        _settings.Current.IslandMediaEnabled &&
        _vm.IsPlaying &&
        (_vm.Mode == IslandMode.CompactMedia || _vm.Mode == IslandMode.ExpandedMedia);

    private void AttachRenderLoop()
    {
        if (_isRenderLoopAttached || Visibility != Visibility.Visible)
            return;

        _isRenderLoopAttached = true;
        _renderClock.Restart();
        _lastFrameSeconds = 0.0;
        CompositionTarget.Rendering += OnRenderFrame;
    }

    private void DetachRenderLoop()
    {
        if (!_isRenderLoopAttached) return;
        CompositionTarget.Rendering -= OnRenderFrame;
        _isRenderLoopAttached = false;
        _renderClock.Stop();
    }

    private void OnRenderFrame(object? sender, EventArgs e)
    {
        double now = _renderClock.Elapsed.TotalSeconds;
        double dt = Math.Clamp(now - _lastFrameSeconds, 0.001, 0.05);
        _lastFrameSeconds = now;
        RenderTelemetry.RecordFrame("Island", dt);

        bool anyMoving = false;

        if (_widthSpring.Step(dt, 0.15, 0.6)) anyMoving = true;
        if (_heightSpring.Step(dt, 0.15, 0.6)) anyMoving = true;
        if (_radiusSpring.Step(dt, 0.1, 0.5)) anyMoving = true;
        if (_tuckYSpring.Step(dt, 0.2, 0.6)) anyMoving = true;

        if (SpringPhysics.StepExponential(ref _pillVisibility, _pillVisibilityTarget, 18.0, dt, 0.008))
            anyMoving = true;

        if (SpringPhysics.StepExponential(ref _contentOpacity, 1.0, 14.0, dt, 0.008))
            anyMoving = true;

        if (SpringPhysics.StepExponential(ref _volumeBarCurrent, _volumeBarTarget, 20.0, dt, 0.002))
            anyMoving = true;

        ApplyPillVisuals();

        // Smooth GPU ScaleTransform equalizer bars (runs only when playing media)
        if (NeedsContinuousEqualizer())
        {
            _eqPhase += dt * 7.2;
            double s1 = 0.28 + 0.72 * Math.Abs(Math.Sin(_eqPhase * 1.00 + 0.2));
            double s2 = 0.28 + 0.72 * Math.Abs(Math.Sin(_eqPhase * 1.37 + 1.1));
            double s3 = 0.28 + 0.72 * Math.Abs(Math.Sin(_eqPhase * 0.89 + 2.4));
            double s4 = 0.28 + 0.72 * Math.Abs(Math.Sin(_eqPhase * 1.21 + 3.6));

            EqScale1.ScaleY = s1;
            EqScale2.ScaleY = s2;
            EqScale3.ScaleY = s3;
            EqScale4.ScaleY = s4;

            ExpEqScale1.ScaleY = s1;
            ExpEqScale2.ScaleY = s2;
            ExpEqScale3.ScaleY = s3;
            ExpEqScale4.ScaleY = s4;

            anyMoving = true;
        }

        if (!anyMoving)
        {
            DetachRenderLoop();
        }
    }

    private void ApplyPillVisuals()
    {
        double w = Math.Max(60.0, _widthSpring.Value);
        double h = Math.Max(22.0, _heightSpring.Value);
        double r = Math.Clamp(_radiusSpring.Value, 11.0, Math.Min(w, h) * 0.5);

        IslandPill.Width = w;
        IslandPill.Height = h;
        var cr = new CornerRadius(r);
        IslandPill.CornerRadius = cr;
        GlowRim.CornerRadius = cr;
        PillTranslateTransform.Y = _tuckYSpring.Value;
        IslandPill.Opacity = Math.Clamp(_pillVisibility, 0.0, 1.0);
        IslandPill.IsHitTestVisible = _pillVisibility > 0.05;
        ContentHost.Opacity = _contentOpacity;
        VolumeHudScale.ScaleX = Math.Clamp(_volumeBarCurrent, 0.0, 1.0);
        ExpandedVolumeScale.ScaleX = Math.Clamp(_volumeBarCurrent, 0.0, 1.0);
    }

    private async void OnPillMouseEnter(object sender, MouseEventArgs e)
    {
        _isPointerInside = true;
        _transientCts?.Cancel();

        _hoverCts?.Cancel();
        _hoverCts?.Dispose();
        var cts = new CancellationTokenSource();
        _hoverCts = cts;

        int delay = _settings.Current.IslandHoverExpandDelayMs;
        if (delay <= 0)
        {
            TransitionTo(IslandMode.ExpandedMedia);
            return;
        }

        try
        {
            await Task.Delay(delay, cts.Token);
            if (!cts.IsCancellationRequested && _isPointerInside && _vm.Mode != IslandMode.ExpandedMedia)
                TransitionTo(IslandMode.ExpandedMedia);
        }
        catch (TaskCanceledException)
        {
            // Pointer left before delay elapsed
        }
    }

    private void OnPillMouseLeave(object sender, MouseEventArgs e)
    {
        _isPointerInside = false;
        _hoverCts?.Cancel();

        if (!_isPinnedExpanded && !_isContextMenuOpen)
            ReturnToRestingMode();
    }

    private void OnPillClick(object sender, MouseButtonEventArgs e)
    {
        if (e.OriginalSource is DependencyObject dep && IsInsideButton(dep))
            return;

        _hoverCts?.Cancel();
        _transientCts?.Cancel();

        if (_vm.Mode == IslandMode.ExpandedMedia)
        {
            _isPinnedExpanded = false;
            TransitionTo(GetRestingMode());
        }
        else
        {
            _isPinnedExpanded = true;
            TransitionTo(IslandMode.ExpandedMedia);
        }
    }

    private void OnPillRightClick(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        _hoverCts?.Cancel();
        _transientCts?.Cancel();

        var menuStyle = (Style)FindResource("IslandContextMenuStyle");
        var itemStyle = (Style)FindResource("IslandMenuItemStyle");

        var menu = new ContextMenu
        {
            Style = menuStyle,
            PlacementTarget = IslandPill
        };

        var studioItem = new MenuItem
        {
            Header = "Open GlassDock Studio...",
            Style = itemStyle
        };
        studioItem.Click += (_, _) => OpenStudioRequested?.Invoke();
        menu.Items.Add(studioItem);

        var expandItem = new MenuItem
        {
            Header = _vm.Mode == IslandMode.ExpandedMedia ? "Collapse Dynamic Island" : "Expand Dynamic Island",
            Style = itemStyle
        };
        expandItem.Click += (_, _) =>
        {
            if (_vm.Mode == IslandMode.ExpandedMedia)
            {
                _isPinnedExpanded = false;
                TransitionTo(GetRestingMode());
            }
            else
            {
                _isPinnedExpanded = true;
                TransitionTo(IslandMode.ExpandedMedia);
            }
        };
        menu.Items.Add(expandItem);

        var idleToggleItem = new MenuItem
        {
            Header = _settings.Current.IslandShowWhenIdle ? "✓  Show Capsule When Idle" : "Show Capsule When Idle",
            Style = itemStyle
        };
        idleToggleItem.Click += (_, _) => _settings.Update(s => s.IslandShowWhenIdle = !s.IslandShowWhenIdle);
        menu.Items.Add(idleToggleItem);

        var disableItem = new MenuItem
        {
            Header = "Hide Dynamic Island",
            Style = itemStyle
        };
        disableItem.Click += (_, _) => _settings.Update(s => s.IslandEnabled = false);
        menu.Items.Add(disableItem);

        _isContextMenuOpen = true;
        menu.Closed += (_, _) =>
        {
            _isContextMenuOpen = false;
            if (!IslandPill.IsMouseOver && !_isPinnedExpanded)
            {
                _isPointerInside = false;
                ReturnToRestingMode();
            }
        };
        menu.IsOpen = true;
    }

    private static bool IsInsideButton(DependencyObject source)
    {
        DependencyObject? current = source;
        while (current != null)
        {
            if (current is System.Windows.Controls.Primitives.ButtonBase)
                return true;

            current = current is Visual or System.Windows.Media.Media3D.Visual3D
                ? VisualTreeHelper.GetParent(current)
                : LogicalTreeHelper.GetParent(current);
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
        DetachRenderLoop();
        _topEdgePollTimer.Stop();
        _hoverCts?.Cancel();
        _hoverCts?.Dispose();
        _transientCts?.Cancel();
        _transientCts?.Dispose();
        _settings.SettingsChanged -= OnSettingsChanged;
        _mediaService.MediaChanged -= OnMediaChanged;
        _audioService.VolumeChanged -= OnVolumeChanged;
        _batteryService.BatteryAlert -= OnBatteryAlert;
        base.OnClosed(e);
    }
}
