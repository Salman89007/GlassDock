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

public partial class DockWindow : Window
{
    private readonly SettingsService _settings;
    private readonly DockAppService _dockApps;
    private readonly DockViewModel _viewModel;
    private readonly DispatcherTimer _autoHidePollTimer; // Background OS cursor/overlap check ONLY (not an animation timer)
    private readonly Stopwatch _renderClock = new();

    private readonly DampedSpring _autoHideSpring = new(0.0, stiffness: 220.0, dampingRatio: 0.92);
    private double _tooltipOpacity;
    private double _tooltipTargetOpacity;
    private double _tooltipX;
    private double _tooltipTargetX;
    private double _tooltipY;
    private double _tooltipTargetY;

    private double _currentPillLeft;
    private double _currentPillWidth;
    private bool _pillInitialized;

    private bool _isPointerInside;
    private bool _isRenderLoopAttached;
    private bool _isContextMenuOpen;
    private bool _isAutoHidden;
    private bool _isFullscreenHidden;
    private Point _mousePosInRoot;
    private double _lastFrameSeconds;
    private DateTime _autoHideTriggerTime = DateTime.MinValue;

    public DockWindow(SettingsService settings, DockAppService dockApps)
    {
        InitializeComponent();

        _settings = settings;
        _dockApps = dockApps;
        _viewModel = new DockViewModel(settings, dockApps);
        DataContext = _viewModel;

        _dockApps.ItemsLayoutChanged += OnItemsLayoutChanged;
        _settings.SettingsChanged += OnSettingsChanged;

        SourceInitialized += (_, _) =>
        {
            WindowBlurHelper.HideFromAltTab(this, noActivate: true, clickThrough: false);
        };

        Loaded += (_, _) =>
        {
            ApplySettingsToVisuals();
            PositionStageOnPrimaryMonitor();
            SyncRestingPillGeometry(immediate: true);
        };

        // Light background OS polling ONLY for auto-hide overlap/edge check (animation itself runs on CompositionTarget.Rendering)
        _autoHidePollTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(180)
        };
        _autoHidePollTimer.Tick += OnAutoHidePollTick;
        _autoHidePollTimer.Start();
    }

    public Rect GetCenterScreenPixels()
    {
        try
        {
            Rect pillDip = PillVisual.CurrentPillRect;
            if (pillDip.Width > 16)
            {
                double cx = pillDip.Left + pillDip.Width * 0.5;
                double cy = pillDip.Top + pillDip.Height * 0.5;
                Point tl = PointToScreen(new Point(cx - 26, cy - 26));
                Point br = PointToScreen(new Point(cx + 26, cy + 26));
                return new Rect(tl.X, tl.Y, Math.Max(40, br.X - tl.X), Math.Max(40, br.Y - tl.Y));
            }
        }
        catch
        {
            // Fallback below
        }

        var source = PresentationSource.FromVisual(this);
        Matrix toDevice = source?.CompositionTarget?.TransformToDevice ?? Matrix.Identity;
        Point centerPx = toDevice.Transform(new Point(
            SystemParameters.PrimaryScreenWidth * 0.5,
            SystemParameters.WorkArea.Bottom - 36));
        return new Rect(centerPx.X - 28, centerPx.Y - 28, 56, 56);
    }

    public void PositionStageOnPrimaryMonitor()
    {
        double screenW = SystemParameters.PrimaryScreenWidth;
        double bottomAnchor = _settings.Current.DockAutoHide
            ? SystemParameters.PrimaryScreenHeight
            : SystemParameters.WorkArea.Bottom;

        Width = screenW;
        Left = 0;
        Top = bottomAnchor - Height;

        SyncRestingPillGeometry(immediate: true);
    }

    private void OnSettingsChanged(AppSettings s)
    {
        Dispatcher.InvokeAsync(() =>
        {
            _viewModel.ApplySettings(s);
            ApplySettingsToVisuals();
            PositionStageOnPrimaryMonitor();

            if (!s.DockAutoHide && _isAutoHidden)
                SetAutoHidden(false);

            UpdateWindowVisibility();
        });
    }

    private void OnItemsLayoutChanged()
    {
        Dispatcher.InvokeAsync(() =>
        {
            ApplySettingsToVisuals();
            UpdateLayout();
            SyncRestingPillGeometry(immediate: !_isPointerInside);
        }, DispatcherPriority.Loaded);
    }

    public void SetFullscreenHidden(bool hidden)
    {
        if (_isFullscreenHidden == hidden) return;
        _isFullscreenHidden = hidden;
        UpdateWindowVisibility();
    }

    public void UpdateWindowVisibility()
    {
        bool shouldShow = _settings.Current.DockEnabled && !_isFullscreenHidden;
        if (shouldShow)
        {
            if (Visibility != Visibility.Visible)
            {
                Show();
                PositionStageOnPrimaryMonitor();
                WindowBlurHelper.EnsureTopmostNoActivate(this);
            }
        }
        else
        {
            DetachRenderLoop();
            if (Visibility == Visibility.Visible)
                Hide();
        }
    }

    private void ApplySettingsToVisuals()
    {
        var s = _settings.Current;
        _dockApps.ApplyItemBaseMetrics(s.DockIconSize, s.DockIconSpacing);
        PillVisual.UpdatePalette(_viewModel.Palette);

        // Apply custom horizontal spacing on the ItemsControl container margin cleanly when settings change
        if (IsLoaded)
        {
            UpdateLayout();
            SyncRestingPillGeometry(immediate: !_isPointerInside);
        }
    }

    private void SyncRestingPillGeometry(bool immediate)
    {
        if (!IsLoaded || DockHitArea.ActualWidth < 8)
            return;

        var s = _settings.Current;
        Point hitOrigin = DockHitArea.TranslatePoint(new Point(0, 0), RootStage);
        double pillH = s.DockIconSize + 20.0;
        double pillTop = RootStage.ActualHeight - _viewModel.DockMargin.Bottom - pillH;
        double pillLeft = hitOrigin.X;
        double pillWidth = DockHitArea.ActualWidth;

        if (immediate || !_pillInitialized)
        {
            _currentPillLeft = pillLeft;
            _currentPillWidth = pillWidth;
            _pillInitialized = true;
            PillVisual.UpdateGeometry(_currentPillLeft, pillTop, _currentPillWidth, pillH, s.DockCornerRadius);
            ApplyBlurRegion();
        }
        else
        {
            AttachRenderLoop();
        }
    }

    private void ApplyBlurRegion()
    {
        if (!IsLoaded || Visibility != Visibility.Visible) return;
        Rect r = PillVisual.CurrentPillRect;
        if (r.Width > 8 && r.Height > 8)
        {
            WindowBlurHelper.ApplyRoundedBlurRegion(this, r, PillVisual.CurrentCornerRadius);
        }
    }

    #region Vsync-Locked GPU Spring Animation Loop (Zero Layout Passes)

    private void OnDockMouseEnter(object sender, MouseEventArgs e)
    {
        _isPointerInside = true;
        _mousePosInRoot = e.GetPosition(RootStage);
        AttachRenderLoop();
    }

    private void OnDockMouseMove(object sender, MouseEventArgs e)
    {
        _isPointerInside = true;
        _mousePosInRoot = e.GetPosition(RootStage);
        AttachRenderLoop();
    }

    private void OnDockMouseLeave(object sender, MouseEventArgs e)
    {
        _isPointerInside = false;
        _tooltipTargetOpacity = 0.0;
        AttachRenderLoop();
    }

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
        RenderTelemetry.RecordFrame("Dock", dt);

        var s = _settings.Current;
        double baseSize = s.DockIconSize;
        double maxScale = s.DockMagnificationScale;
        double radius = baseSize * s.DockMagnificationRadius;
        double spacing = s.DockIconSpacing;

        bool anyMoving = false;

        // 1. Auto-hide vertical slide spring
        if (_autoHideSpring.Step(dt, posEpsilon: 0.25, velEpsilon: 0.5))
        {
            anyMoving = true;
        }
        AutoHideTranslate.Y = _autoHideSpring.Value;

        // 2. Compute target Gaussian/cosine scale & lift for every icon without touching layout
        int count = _dockApps.Items.Count;
        double[] slotCenters = new double[count];
        double[] extraWidths = new double[count];

        DockItem? hoveredItem = null;
        double closestDist = double.MaxValue;
        double hoveredCenterX = 0;
        double hoveredTopY = 0;

        for (int i = 0; i < count; i++)
        {
            var item = _dockApps.Items[i];
            var container = DockItemsControl.ItemContainerGenerator.ContainerFromIndex(i) as FrameworkElement;
            if (container != null && container.ActualWidth > 0)
            {
                Point p = container.TranslatePoint(new Point(container.ActualWidth * 0.5, 0), RootStage);
                slotCenters[i] = p.X;
            }

            if (item.IsSeparator)
            {
                item.TargetScale = 1.0;
                item.TargetLift = 0.0;
                continue;
            }

            double targetScale = 1.0;
            double targetLift = 0.0;

            if (_isPointerInside && !_isContextMenuOpen && maxScale > 1.01)
            {
                double dist = Math.Abs(_mousePosInRoot.X - slotCenters[i]);
                double bell = SpringPhysics.DockBellCurve(dist, radius);
                targetScale = 1.0 + (maxScale - 1.0) * bell;
                targetLift = bell * (baseSize * 0.20);

                if (dist < Math.Max(baseSize * 0.68, (baseSize + spacing) * 0.6) && dist < closestDist)
                {
                    closestDist = dist;
                    hoveredItem = item;
                }
            }

            item.TargetScale = targetScale;
            item.TargetLift = targetLift;
            extraWidths[i] = (targetScale - 1.0) * (baseSize + spacing * 0.35);
        }

        // 3. Compute smooth horizontal neighbor-push offsets strictly via TranslateTransform.X
        // Keeps the cursor anchor balanced while spreading neighbors gracefully left and right
        double totalExtra = 0.0;
        for (int i = 0; i < count; i++)
            totalExtra += extraWidths[i];

        double runningExtra = 0.0;
        for (int i = 0; i < count; i++)
        {
            var item = _dockApps.Items[i];
            double halfCurrent = extraWidths[i] * 0.5;
            item.TargetOffsetX = (runningExtra + halfCurrent) - (totalExtra * 0.5);
            runningExtra += extraWidths[i];

            // Exponential spring interpolation (ultra-crisp ~22 rad/s tracking)
            double scale = item.RenderScale;
            double offX = item.RenderOffsetX;
            double lift = item.CurrentLift;

            if (SpringPhysics.StepExponential(ref scale, item.TargetScale, 21.0, dt, 0.0015))
                anyMoving = true;
            if (SpringPhysics.StepExponential(ref offX, item.TargetOffsetX, 21.0, dt, 0.12))
                anyMoving = true;
            if (SpringPhysics.StepExponential(ref lift, item.TargetLift, 21.0, dt, 0.12))
                anyMoving = true;

            // Launch bounce (runs inside vsync loop, zero DispatcherTimer!)
            double bounceY = 0.0;
            if (item.BouncePhase >= 0.0)
            {
                item.BouncePhase += dt / 0.56;
                if (item.BouncePhase >= 1.0)
                {
                    item.BouncePhase = -1.0;
                }
                else
                {
                    double wave = Math.Abs(Math.Sin(item.BouncePhase * Math.PI * 2.0));
                    double decay = 1.0 - item.BouncePhase * 0.52;
                    bounceY = wave * decay * 20.0;
                    anyMoving = true;
                }
            }

            item.RenderScale = scale;
            item.RenderOffsetX = offX;
            item.CurrentLift = lift;
            item.RenderOffsetY = -(lift + bounceY);

            if (ReferenceEquals(item, hoveredItem))
            {
                hoveredCenterX = slotCenters[i] + offX;
                double scaledHeight = baseSize * scale;
                double baseBottomY = RootStage.ActualHeight - _viewModel.DockMargin.Bottom - 16.5;
                hoveredTopY = baseBottomY - scaledHeight - lift;
            }
        }

        // 4. Smoothly expand the GPU-drawn frosted glass pill to track the spread icons (zero layout passes!)
        if (DockHitArea.ActualWidth > 8)
        {
            Point hitOrigin = DockHitArea.TranslatePoint(new Point(0, 0), RootStage);
            double pillH = baseSize + 20.0;
            double pillTop = RootStage.ActualHeight - _viewModel.DockMargin.Bottom - pillH;
            double targetPillWidth = DockHitArea.ActualWidth + totalExtra;
            double targetPillLeft = hitOrigin.X - totalExtra * 0.5;

            if (SpringPhysics.StepExponential(ref _currentPillLeft, targetPillLeft, 21.0, dt, 0.15))
                anyMoving = true;
            if (SpringPhysics.StepExponential(ref _currentPillWidth, targetPillWidth, 21.0, dt, 0.15))
                anyMoving = true;

            PillVisual.UpdateGeometry(_currentPillLeft, pillTop, _currentPillWidth, pillH, s.DockCornerRadius);
        }

        // 5. Smooth floating hover tooltip via GPU TranslateTransform + Opacity
        if (_isPointerInside && !_isContextMenuOpen && hoveredItem != null && !string.IsNullOrWhiteSpace(hoveredItem.Title))
        {
            if (_viewModel.HoverTooltipText != hoveredItem.Title)
            {
                _viewModel.HoverTooltipText = hoveredItem.Title;
                TooltipPill.UpdateLayout();
            }

            _tooltipTargetX = hoveredCenterX - TooltipPill.ActualWidth * 0.5;
            _tooltipTargetY = Math.Max(6.0, hoveredTopY - TooltipPill.ActualHeight - 12.0);
            _tooltipTargetOpacity = 1.0;

            if (_tooltipOpacity < 0.02)
            {
                // Snap position immediately on first appearance so it doesn't fly across the screen
                _tooltipX = _tooltipTargetX;
                _tooltipY = _tooltipTargetY;
            }
        }
        else
        {
            _tooltipTargetOpacity = 0.0;
        }

        if (SpringPhysics.StepExponential(ref _tooltipX, _tooltipTargetX, 26.0, dt, 0.2))
            anyMoving = true;
        if (SpringPhysics.StepExponential(ref _tooltipY, _tooltipTargetY, 26.0, dt, 0.2))
            anyMoving = true;
        if (SpringPhysics.StepExponential(ref _tooltipOpacity, _tooltipTargetOpacity, 20.0, dt, 0.01))
            anyMoving = true;

        TooltipTranslate.X = _tooltipX;
        TooltipTranslate.Y = _tooltipY;
        TooltipPill.Opacity = _tooltipOpacity;

        // Detach cleanly when idle so CPU/GPU drops to 0%
        if (!_isPointerInside && !anyMoving)
        {
            DetachRenderLoop();
            ApplyBlurRegion();
        }
    }

    #endregion

    #region Click, Launch Bounce & Context Menu

    private async void OnDockItemClick(object sender, MouseButtonEventArgs e)
    {
        if (sender is not FrameworkElement fe || fe.DataContext is not DockItem item || item.IsSeparator)
            return;

        e.Handled = true;
        _tooltipTargetOpacity = 0.0;

        Rect iconScreenPixels = GetIconVisualScreenPixels(fe, item);

        if (!item.IsRunning)
        {
            item.BouncePhase = 0.0;
            AttachRenderLoop();
        }

        await _dockApps.HandleItemClickAsync(item, iconScreenPixels);
    }

    private void OnDockItemRightClick(object sender, MouseButtonEventArgs e)
    {
        if (sender is not FrameworkElement fe || fe.DataContext is not DockItem item || item.IsSeparator)
            return;

        e.Handled = true;
        _tooltipTargetOpacity = 0.0;

        var menu = new ContextMenu
        {
            Style = (Style)FindResource("GlassContextMenuStyle"),
            PlacementTarget = fe
        };

        var openItem = new MenuItem
        {
            Header = item.IsRunning ? (item.IsMinimized ? "Restore Window" : "Bring to Front") : "Open",
            Style = (Style)FindResource("GlassMenuItemStyle")
        };
        openItem.Click += async (_, _) =>
        {
            Rect rect = GetIconVisualScreenPixels(fe, item);
            await _dockApps.HandleItemClickAsync(item, rect);
        };
        menu.Items.Add(openItem);

        var newInstanceItem = new MenuItem
        {
            Header = "Open New Instance",
            Style = (Style)FindResource("GlassMenuItemStyle"),
            IsEnabled = !string.IsNullOrWhiteSpace(item.ExecutablePath)
        };
        newInstanceItem.Click += (_, _) =>
        {
            item.BouncePhase = 0.0;
            AttachRenderLoop();
            _dockApps.LaunchItem(item);
        };
        menu.Items.Add(newInstanceItem);

        var pinItem = new MenuItem
        {
            Header = item.IsPinned ? "Unpin from Dock" : "Pin to Dock",
            Style = (Style)FindResource("GlassMenuItemStyle"),
            IsEnabled = !string.IsNullOrWhiteSpace(item.ExecutablePath)
        };
        pinItem.Click += (_, _) => _dockApps.TogglePin(item);
        menu.Items.Add(pinItem);

        var closeItem = new MenuItem
        {
            Header = "Close Window",
            Style = (Style)FindResource("GlassMenuItemStyle"),
            IsEnabled = item.IsRunning
        };
        closeItem.Click += (_, _) => _dockApps.CloseItemWindows(item);
        menu.Items.Add(closeItem);

        _isContextMenuOpen = true;
        menu.Closed += (_, _) =>
        {
            _isContextMenuOpen = false;
            AttachRenderLoop();
        };
        menu.IsOpen = true;
    }

    private Rect GetIconVisualScreenPixels(FrameworkElement element, DockItem item)
    {
        try
        {
            Point tl = element.PointToScreen(new Point(0, 0));
            Point br = element.PointToScreen(new Point(element.ActualWidth, element.ActualHeight));
            var source = PresentationSource.FromVisual(this);
            Matrix toDevice = source?.CompositionTarget?.TransformToDevice ?? Matrix.Identity;
            double offsetPx = item.RenderOffsetX * toDevice.M11;
            return new Rect(tl.X + offsetPx, tl.Y, Math.Max(20, br.X - tl.X), Math.Max(20, br.Y - tl.Y));
        }
        catch
        {
            return GetCenterScreenPixels();
        }
    }

    #endregion

    #region Drag & Drop Pinning

    private void OnDockDragOver(object sender, DragEventArgs e)
    {
        if (e.Data.GetDataPresent(DataFormats.FileDrop))
        {
            var files = e.Data.GetData(DataFormats.FileDrop) as string[];
            bool valid = files != null && files.Any(f =>
                f.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) ||
                f.EndsWith(".lnk", StringComparison.OrdinalIgnoreCase));

            e.Effects = valid ? DragDropEffects.Copy : DragDropEffects.None;
            PillVisual.SetDragOver(valid);
        }
        else
        {
            e.Effects = DragDropEffects.None;
            PillVisual.SetDragOver(false);
        }
        e.Handled = true;
    }

    private void OnDockDragLeave(object sender, DragEventArgs e)
    {
        PillVisual.SetDragOver(false);
    }

    private void OnDockDrop(object sender, DragEventArgs e)
    {
        PillVisual.SetDragOver(false);
        if (!e.Data.GetDataPresent(DataFormats.FileDrop)) return;

        if (e.Data.GetData(DataFormats.FileDrop) is string[] files)
        {
            foreach (string file in files)
                _dockApps.TryPinDroppedFile(file);
        }
        e.Handled = true;
    }

    #endregion

    #region Auto-Hide State Check (Animated via Vsync Spring)

    private void OnAutoHidePollTick(object? sender, EventArgs e)
    {
        if (Visibility != Visibility.Visible || !_settings.Current.DockAutoHide)
            return;

        if (_isPointerInside || _isContextMenuOpen)
        {
            _autoHideTriggerTime = DateTime.MinValue;
            if (_isAutoHidden) SetAutoHidden(false);
            return;
        }

        if (Win32Native.GetCursorPos(out var pt))
        {
            var source = PresentationSource.FromVisual(this);
            Matrix fromDevice = source?.CompositionTarget?.TransformFromDevice ?? Matrix.Identity;
            Point cursorDip = fromDevice.Transform(new Point(pt.X, pt.Y));

            bool atBottomEdge = cursorDip.Y >= SystemParameters.PrimaryScreenHeight - 5.0;
            Rect pill = PillVisual.CurrentPillRect;
            bool insidePill = cursorDip.X >= pill.Left && cursorDip.X <= pill.Right &&
                              cursorDip.Y >= Top + pill.Top;

            if (atBottomEdge || (!_isAutoHidden && insidePill))
            {
                _autoHideTriggerTime = DateTime.MinValue;
                if (_isAutoHidden) SetAutoHidden(false);
                return;
            }
        }

        Rect pillDip = PillVisual.CurrentPillRect;
        var src = PresentationSource.FromVisual(this);
        Matrix toDevice = src?.CompositionTarget?.TransformToDevice ?? Matrix.Identity;
        Point pTl = toDevice.Transform(new Point(Left + pillDip.Left, Top + pillDip.Top));
        Point pBr = toDevice.Transform(new Point(Left + pillDip.Right, Top + pillDip.Bottom));
        var dockPixels = new Rect(pTl.X, pTl.Y, Math.Max(1, pBr.X - pTl.X), Math.Max(1, pBr.Y - pTl.Y));

        bool shouldHide = WindowEnumerator.IsForegroundMaximizedOrOverlapping(dockPixels);

        if (shouldHide)
        {
            if (_autoHideTriggerTime == DateTime.MinValue)
                _autoHideTriggerTime = DateTime.UtcNow;

            if ((DateTime.UtcNow - _autoHideTriggerTime).TotalMilliseconds >= _settings.Current.DockAutoHideDelayMs)
                SetAutoHidden(true);
        }
        else
        {
            _autoHideTriggerTime = DateTime.MinValue;
            SetAutoHidden(false);
        }
    }

    private void SetAutoHidden(bool hidden)
    {
        if (_isAutoHidden == hidden) return;
        _isAutoHidden = hidden;

        _autoHideSpring.Target = hidden ? (_settings.Current.DockIconSize + 44.0) : 0.0;
        AttachRenderLoop();
    }

    #endregion

    protected override void OnClosed(EventArgs e)
    {
        DetachRenderLoop();
        _autoHidePollTimer.Stop();
        _dockApps.ItemsLayoutChanged -= OnItemsLayoutChanged;
        _settings.SettingsChanged -= OnSettingsChanged;
        base.OnClosed(e);
    }
}
