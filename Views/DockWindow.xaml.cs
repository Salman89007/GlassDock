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
    static DockWindow()
    {
        // Permanently lock Background/Border to null so WPF-UI's ApplicationThemeManager /
        // WindowBackgroundManager can NEVER paint an opaque #202020/#FAFAFA bar behind the Dock.
        BackgroundProperty.OverrideMetadata(
            typeof(DockWindow),
            new FrameworkPropertyMetadata(null, static (_, _) => null));
        BorderBrushProperty.OverrideMetadata(
            typeof(DockWindow),
            new FrameworkPropertyMetadata(null, static (_, _) => null));
        BorderThicknessProperty.OverrideMetadata(
            typeof(DockWindow),
            new FrameworkPropertyMetadata(new Thickness(0), static (_, _) => new Thickness(0)));
    }

    private readonly SettingsService _settings;
    private readonly DockAppService _dockApps;
    private readonly DockViewModel _viewModel;
    private readonly DispatcherTimer _autoHidePollTimer; // Background OS cursor/overlap check ONLY (not an animation timer)
    private readonly Stopwatch _renderClock = new();

    private readonly DampedSpring _autoHideSpring = new(0.0, stiffness: 290.0, dampingRatio: 0.88);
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
    private DateTime _revealGraceUntilUtc = DateTime.UtcNow.AddMilliseconds(1800);

    public event Action? OpenStudioRequested;
    public event Action? ExitAppRequested;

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
            WindowBlurHelper.ConfigureLayeredOverlay(
                this,
                noActivate: true,
                clickThrough: false,
                excludeFromScreenCapture: false,
                clientDipHitPredicate: IsPointInsideInteractiveDockArea);
        };

        Loaded += (_, _) =>
        {
            ApplySettingsToVisuals();
            PositionStageOnPrimaryMonitor();
            SyncRestingPillGeometry(immediate: true);
        };

        DockHitArea.SizeChanged += (_, _) =>
        {
            if (IsLoaded)
                SyncRestingPillGeometry(immediate: !_isPointerInside);
        };

        RootStage.SizeChanged += (_, _) =>
        {
            if (IsLoaded)
                SyncRestingPillGeometry(immediate: !_isPointerInside);
        };

        // Fast 20 Hz lightweight OS cursor edge check for instant macOS-grade auto-hide reveal (animation runs on CompositionTarget.Rendering)
        _autoHidePollTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(50)
        };
        _autoHidePollTimer.Tick += OnAutoHidePollTick;
        _autoHidePollTimer.Start();
    }

    public Rect GetCenterScreenPixels()
    {
        try
        {
            Rect pillDip = PillVisual.CurrentPillRect;
            if (IsVisible && pillDip.Width > 16)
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

        Rect monPx = WindowBlurHelper.GetPrimaryMonitorBoundsPixels();
        return new Rect(
            monPx.Left + monPx.Width * 0.5 - 28,
            monPx.Bottom - 56,
            56,
            56);
    }

    public void PositionStageOnPrimaryMonitor()
    {
        double screenW = SystemParameters.PrimaryScreenWidth;
        bool taskbarTucked = _settings.Current.HideWindowsTaskbar;
        double bottomAnchor = taskbarTucked
            ? SystemParameters.PrimaryScreenHeight
            : SystemParameters.WorkArea.Bottom;

        Width = screenW;
        Left = 0;
        Top = bottomAnchor - Height;

        if (IsLoaded)
            UpdateLayout();

        SyncRestingPillGeometry(immediate: true);
    }

    private bool IsPointInsideInteractiveDockArea(Point localDip)
    {
        if (Visibility != Visibility.Visible)
            return false;

        Rect pill = PillVisual.CurrentPillRect;
        if (pill.Width <= 4 || pill.Height <= 4)
            return false;

        double yShift = AutoHideTranslate.Y;
        double top = Math.Max(0.0, pill.Top + yShift - PillVisual.CurrentHoverHeadroom);
        double bottom = pill.Bottom + yShift + (PillVisual.CurrentHoverHeadroom > 0.0 ? 12.0 : 4.0);

        return localDip.X >= pill.Left - 4.0 &&
               localDip.X <= pill.Right + 4.0 &&
               localDip.Y >= top &&
               localDip.Y <= bottom;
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

        if (IsLoaded)
        {
            UpdateLayout();
            SyncRestingPillGeometry(immediate: !_isPointerInside);
        }
    }

    private (double Left, double Top, double Width, double Height) ComputeTargetPillBounds(double totalExtra)
    {
        var s = _settings.Current;
        Point hitOrigin = DockHitArea.TranslatePoint(new Point(0, 0), RootStage);
        double pillH = s.DockIconSize + 22.0;
        double pillTop = RootStage.ActualHeight - _viewModel.DockMargin.Bottom - pillH;
        double stageW = Math.Max(ActualWidth, SystemParameters.PrimaryScreenWidth);

        double naturalWidth = DockHitArea.ActualWidth + totalExtra;
        double minPercentWidth = s.DockMinWidthPercent > 1.0
            ? Math.Min(stageW - 36.0, stageW * (s.DockMinWidthPercent / 100.0))
            : 0.0;

        // Long macOS-style silhouette: honor configured minimum dock length while still breathing smoothly on hover
        double targetWidth = Math.Max(naturalWidth, minPercentWidth + totalExtra * 0.45);
        targetWidth = Math.Min(targetWidth, Math.Max(120.0, stageW - 24.0));

        double hitCenterX = hitOrigin.X + DockHitArea.ActualWidth * 0.5;
        double targetLeft = s.DockPosition switch
        {
            "BottomLeft" => hitOrigin.X - totalExtra * 0.25,
            "BottomRight" => (hitOrigin.X + DockHitArea.ActualWidth) - targetWidth + totalExtra * 0.25,
            _ => hitCenterX - targetWidth * 0.5
        };

        targetLeft = Math.Clamp(targetLeft, 12.0, Math.Max(12.0, stageW - targetWidth - 12.0));
        return (targetLeft, pillTop, targetWidth, pillH);
    }

    private void SyncRestingPillGeometry(bool immediate)
    {
        if (!IsLoaded || DockHitArea.ActualWidth < 8)
            return;

        var s = _settings.Current;
        var (pillLeft, pillTop, pillWidth, pillH) = ComputeTargetPillBounds(0.0);

        if (immediate || !_pillInitialized)
        {
            _currentPillLeft = pillLeft;
            _currentPillWidth = pillWidth;
            _pillInitialized = true;
            PillVisual.UpdateGeometry(_currentPillLeft, pillTop, _currentPillWidth, pillH, s.DockCornerRadius);
        }
        else
        {
            AttachRenderLoop();
        }
    }

    #region Vsync-Locked GPU Spring Animation Loop (Zero Layout Passes)

    private void OnDockMouseEnter(object sender, MouseEventArgs e)
    {
        _isPointerInside = true;
        _mousePosInRoot = e.GetPosition(RootStage);
        UpdateHoverHeadroom(true);
        AttachRenderLoop();
    }

    private void OnDockMouseMove(object sender, MouseEventArgs e)
    {
        _isPointerInside = true;
        _mousePosInRoot = e.GetPosition(RootStage);
        UpdateHoverHeadroom(true);
        AttachRenderLoop();
    }

    private void OnDockMouseLeave(object sender, MouseEventArgs e)
    {
        _isPointerInside = false;
        _tooltipTargetOpacity = 0.0;
        UpdateHoverHeadroom(false);
        AttachRenderLoop();
    }

    private void UpdateHoverHeadroom(bool hovered)
    {
        if (!hovered)
        {
            PillVisual.SetHoverHeadroom(0.0);
            return;
        }

        var s = _settings.Current;
        double extraTop = s.DockIconSize * Math.Max(0.0, s.DockMagnificationScale - 1.0) + s.DockIconSize * 0.24;
        PillVisual.SetHoverHeadroom(extraTop);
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
        double closestVisualDist = double.MaxValue;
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

            if (_isPointerInside && !_isContextMenuOpen)
            {
                if (maxScale > 1.01)
                {
                    double dist = Math.Abs(_mousePosInRoot.X - slotCenters[i]);
                    double bell = SpringPhysics.DockBellCurve(dist, radius);
                    targetScale = 1.0 + (maxScale - 1.0) * bell;
                    targetLift = bell * (baseSize * 0.20);
                }

                // Match tooltip against the icon's actual shifted visual center on screen
                double visualCenter = slotCenters[i] + item.RenderOffsetX;
                double visualDist = Math.Abs(_mousePosInRoot.X - visualCenter);
                double hitHalfWidth = Math.Max(baseSize * item.RenderScale * 0.56, (baseSize + spacing) * 0.55);
                if (visualDist <= hitHalfWidth && visualDist < closestVisualDist)
                {
                    closestVisualDist = visualDist;
                    hoveredItem = item;
                }
            }

            item.TargetScale = targetScale;
            item.TargetLift = targetLift;
            extraWidths[i] = (targetScale - 1.0) * (baseSize + spacing * 0.35);
        }

        // 3. Compute smooth horizontal neighbor-push offsets strictly via TranslateTransform.X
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
            var (targetPillLeft, pillTop, targetPillWidth, pillH) = ComputeTargetPillBounds(totalExtra);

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

            _tooltipTargetX = Math.Clamp(
                hoveredCenterX - TooltipPill.ActualWidth * 0.5,
                8.0,
                Math.Max(8.0, ActualWidth - TooltipPill.ActualWidth - 8.0));
            _tooltipTargetY = Math.Max(6.0, hoveredTopY - TooltipPill.ActualHeight - 12.0);
            _tooltipTargetOpacity = 1.0;

            if (_tooltipOpacity < 0.02)
            {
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
        }
    }

    #endregion

    #region Click, Launch Bounce & Context Menus

    private async void OnDockItemClick(object sender, MouseButtonEventArgs e)
    {
        if (sender is not FrameworkElement fe || fe.DataContext is not DockItem item || item.IsSeparator)
            return;

        e.Handled = true;
        _tooltipTargetOpacity = 0.0;

        Rect iconScreenPixels = GetIconVisualScreenPixels(fe);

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

        var menuStyle = (Style)FindResource("GlassContextMenuStyle");
        var itemStyle = (Style)FindResource("GlassMenuItemStyle");

        var menu = new ContextMenu
        {
            Style = menuStyle,
            PlacementTarget = fe
        };

        // Dedicated right-click menus for macOS utility shelf items (Recycle Bin, Downloads, Studio)
        if (item.Kind == DockItemKind.RecycleBin)
        {
            var openTrash = new MenuItem { Header = "Open Recycle Bin", Style = itemStyle };
            openTrash.Click += (_, _) => _dockApps.OpenRecycleBin();
            menu.Items.Add(openTrash);

            var emptyTrash = new MenuItem { Header = "Empty Recycle Bin", Style = itemStyle };
            emptyTrash.Click += (_, _) => _dockApps.EmptyRecycleBinNow();
            menu.Items.Add(emptyTrash);

            menu.Items.Add(CreateMenuDivider());
            var studioTrash = new MenuItem { Header = "Open GlassDock Studio...", Style = itemStyle };
            studioTrash.Click += (_, _) => OpenStudioRequested?.Invoke();
            menu.Items.Add(studioTrash);

            OpenTrackedContextMenu(menu);
            return;
        }

        if (item.Kind == DockItemKind.DownloadsFolder)
        {
            var openDl = new MenuItem { Header = "Open Downloads Folder", Style = itemStyle };
            openDl.Click += (_, _) => _dockApps.OpenDownloadsFolder();
            menu.Items.Add(openDl);

            menu.Items.Add(CreateMenuDivider());
            var studioDl = new MenuItem { Header = "Open GlassDock Studio...", Style = itemStyle };
            studioDl.Click += (_, _) => OpenStudioRequested?.Invoke();
            menu.Items.Add(studioDl);

            OpenTrackedContextMenu(menu);
            return;
        }

        if (item.Kind == DockItemKind.StudioShortcut)
        {
            var openStudio = new MenuItem { Header = "Open GlassDock Studio", Style = itemStyle };
            openStudio.Click += (_, _) => OpenStudioRequested?.Invoke();
            menu.Items.Add(openStudio);

            var exitFromStudio = new MenuItem { Header = "Exit GlassDock", Style = itemStyle };
            exitFromStudio.Click += (_, _) => ExitAppRequested?.Invoke();
            menu.Items.Add(exitFromStudio);

            OpenTrackedContextMenu(menu);
            return;
        }

        // If multiple windows are open for this app, let the user jump directly to any specific window
        if (item.WindowHandles.Count > 1)
        {
            foreach (IntPtr hwnd in item.WindowHandles.ToList())
            {
                if (!Win32Native.IsWindow(hwnd)) continue;
                string winTitle = WindowEnumerator.GetWindowTitle(hwnd);
                if (string.IsNullOrWhiteSpace(winTitle)) continue;

                string trimmed = winTitle.Length > 42 ? winTitle[..39] + "..." : winTitle;
                var winMenuItem = new MenuItem
                {
                    Header = $"•  {trimmed}",
                    Style = itemStyle
                };
                winMenuItem.Click += async (_, _) =>
                {
                    if (Win32Native.IsIconic(hwnd))
                    {
                        Rect rect = GetIconVisualScreenPixels(fe);
                        await _dockApps.RestoreSpecificWindowAsync(hwnd, rect, item.Title, item.Icon);
                    }
                    else
                    {
                        WindowEnumerator.ActivateWindow(hwnd);
                    }
                };
                menu.Items.Add(winMenuItem);
            }

            menu.Items.Add(CreateMenuDivider());
        }

        var openItem = new MenuItem
        {
            Header = item.IsRunning ? (item.IsMinimized ? "Restore Window" : "Bring to Front") : "Open",
            Style = itemStyle
        };
        openItem.Click += async (_, _) =>
        {
            Rect rect = GetIconVisualScreenPixels(fe);
            await _dockApps.HandleItemClickAsync(item, rect);
        };
        menu.Items.Add(openItem);

        var newInstanceItem = new MenuItem
        {
            Header = "Open New Instance",
            Style = itemStyle,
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
            Style = itemStyle,
            IsEnabled = !string.IsNullOrWhiteSpace(item.ExecutablePath)
        };
        pinItem.Click += (_, _) => _dockApps.TogglePin(item);
        menu.Items.Add(pinItem);

        var closeItem = new MenuItem
        {
            Header = item.WindowHandles.Count > 1 ? $"Close All Windows ({item.WindowHandles.Count})" : "Close Window",
            Style = itemStyle,
            IsEnabled = item.IsRunning
        };
        closeItem.Click += (_, _) => _dockApps.CloseItemWindows(item);
        menu.Items.Add(closeItem);

        menu.Items.Add(CreateMenuDivider());

        var studioItem = new MenuItem
        {
            Header = "Open GlassDock Studio...",
            Style = itemStyle
        };
        studioItem.Click += (_, _) => OpenStudioRequested?.Invoke();
        menu.Items.Add(studioItem);

        OpenTrackedContextMenu(menu);
    }

    private void OnDockPillRightClick(object sender, MouseButtonEventArgs e)
    {
        if (e.Handled)
            return;

        e.Handled = true;
        _tooltipTargetOpacity = 0.0;

        var menuStyle = (Style)FindResource("GlassContextMenuStyle");
        var itemStyle = (Style)FindResource("GlassMenuItemStyle");

        var menu = new ContextMenu
        {
            Style = menuStyle,
            PlacementTarget = PillVisual
        };

        var studioItem = new MenuItem
        {
            Header = "Open GlassDock Studio...",
            Style = itemStyle
        };
        studioItem.Click += (_, _) => OpenStudioRequested?.Invoke();
        menu.Items.Add(studioItem);

        menu.Items.Add(CreateMenuDivider());

        var autoHideItem = new MenuItem
        {
            Header = _settings.Current.DockAutoHide ? "✓  Auto-Hide Dock" : "Auto-Hide Dock",
            Style = itemStyle
        };
        autoHideItem.Click += (_, _) => _settings.Update(s => s.DockAutoHide = !s.DockAutoHide);
        menu.Items.Add(autoHideItem);

        var taskbarItem = new MenuItem
        {
            Header = _settings.Current.HideWindowsTaskbar ? "✓  Hide Windows Taskbar" : "Hide Windows Taskbar",
            Style = itemStyle
        };
        taskbarItem.Click += (_, _) => _settings.Update(s => s.HideWindowsTaskbar = !s.HideWindowsTaskbar);
        menu.Items.Add(taskbarItem);

        var islandItem = new MenuItem
        {
            Header = _settings.Current.IslandEnabled ? "✓  Dynamic Island" : "Dynamic Island",
            Style = itemStyle
        };
        islandItem.Click += (_, _) => _settings.Update(s => s.IslandEnabled = !s.IslandEnabled);
        menu.Items.Add(islandItem);

        var reloadItem = new MenuItem
        {
            Header = "Reload Dock Icons",
            Style = itemStyle
        };
        reloadItem.Click += (_, _) => _dockApps.Reload();
        menu.Items.Add(reloadItem);

        menu.Items.Add(CreateMenuDivider());

        var exitItem = new MenuItem
        {
            Header = "Exit GlassDock",
            Style = itemStyle
        };
        exitItem.Click += (_, _) => ExitAppRequested?.Invoke();
        menu.Items.Add(exitItem);

        OpenTrackedContextMenu(menu);
    }

    private void OpenTrackedContextMenu(ContextMenu menu)
    {
        _isContextMenuOpen = true;
        menu.Closed += (_, _) =>
        {
            _isContextMenuOpen = false;
            if (!RootStage.IsMouseOver)
            {
                _isPointerInside = false;
                UpdateHoverHeadroom(false);
            }
            AttachRenderLoop();
        };
        menu.IsOpen = true;
    }

    private static Border CreateMenuDivider() => new()
    {
        Height = 1,
        Margin = new Thickness(8, 4, 8, 4),
        Background = new SolidColorBrush(Color.FromArgb(36, 255, 255, 255)),
        IsHitTestVisible = false
    };

    private Rect GetIconVisualScreenPixels(FrameworkElement element)
    {
        try
        {
            // PointToScreen already incorporates ancestor RenderTransforms (including RenderOffsetX & AutoHideTranslate)
            Point tl = element.PointToScreen(new Point(0, 0));
            Point br = element.PointToScreen(new Point(element.ActualWidth, element.ActualHeight));
            return new Rect(tl.X, tl.Y, Math.Max(20, br.X - tl.X), Math.Max(20, br.Y - tl.Y));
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

        DateTime nowUtc = DateTime.UtcNow;

        if (Win32Native.GetCursorPos(out var pt))
        {
            var source = PresentationSource.FromVisual(this);
            Matrix fromDevice = source?.CompositionTarget?.TransformFromDevice ?? Matrix.Identity;
            Point cursorDip = fromDevice.Transform(new Point(pt.X, pt.Y));

            double bottomAnchor = _settings.Current.HideWindowsTaskbar
                ? SystemParameters.PrimaryScreenHeight
                : SystemParameters.WorkArea.Bottom;
            Rect pill = PillVisual.CurrentPillRect;

            // Generous macOS bottom-edge reveal zone across the full dock span (plus comfortable margins)
            double revealLeft = pill.Width > 8 ? Math.Max(0.0, pill.Left - 80.0) : 0.0;
            double revealRight = pill.Width > 8 ? Math.Min(SystemParameters.PrimaryScreenWidth, pill.Right + 80.0) : SystemParameters.PrimaryScreenWidth;
            bool atBottomEdge = cursorDip.Y >= bottomAnchor - 4.0 &&
                                cursorDip.X >= revealLeft &&
                                cursorDip.X <= revealRight;

            bool insidePill = pill.Width > 8 &&
                              cursorDip.X >= pill.Left - 8.0 && cursorDip.X <= pill.Right + 8.0 &&
                              cursorDip.Y >= Top + pill.Top - 16.0 && cursorDip.Y <= bottomAnchor;

            if (atBottomEdge)
            {
                _autoHideTriggerTime = DateTime.MinValue;
                if (_isAutoHidden)
                {
                    _revealGraceUntilUtc = nowUtc.AddMilliseconds(750);
                    SetAutoHidden(false);
                }
                return;
            }

            if (!_isAutoHidden && insidePill)
            {
                _autoHideTriggerTime = DateTime.MinValue;
                return;
            }
        }

        // Keep freshly-revealed dock open briefly while user glides pointer up into an icon
        if (!_isAutoHidden && nowUtc < _revealGraceUntilUtc)
        {
            _autoHideTriggerTime = DateTime.MinValue;
            return;
        }

        bool shouldHide;
        if (_settings.Current.DockAlwaysAutoHide)
        {
            // Authentic macOS Auto-Hide: always glides below the bottom edge whenever pointer leaves the Dock
            shouldHide = true;
        }
        else
        {
            // Smart Window Dodge mode: only hides when a foreground window is maximized or overlaps the Dock
            Rect pillDip = PillVisual.CurrentPillRect;
            var src = PresentationSource.FromVisual(this);
            Matrix toDevice = src?.CompositionTarget?.TransformToDevice ?? Matrix.Identity;
            Point pTl = toDevice.Transform(new Point(Left + pillDip.Left, Top + pillDip.Top));
            Point pBr = toDevice.Transform(new Point(Left + pillDip.Right, Top + pillDip.Bottom));
            var dockPixels = new Rect(pTl.X, pTl.Y, Math.Max(1, pBr.X - pTl.X), Math.Max(1, pBr.Y - pTl.Y));
            shouldHide = WindowEnumerator.IsForegroundMaximizedOrOverlapping(dockPixels);
        }

        if (shouldHide)
        {
            if (_autoHideTriggerTime == DateTime.MinValue)
                _autoHideTriggerTime = nowUtc;

            if ((nowUtc - _autoHideTriggerTime).TotalMilliseconds >= _settings.Current.DockAutoHideDelayMs)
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

        // Slide 100% below the bottom screen edge so zero pixels or drop shadow peek when hidden
        _autoHideSpring.Target = hidden ? (_settings.Current.DockIconSize + 96.0) : 0.0;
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
