using System.Diagnostics;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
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
    private readonly DispatcherTimer _autoHideTimer;
    private readonly Stopwatch _frameClock = new();

    private bool _isPointerInside;
    private bool _isMagnifyLoopActive;
    private bool _isContextMenuOpen;
    private bool _isAutoHidden;
    private bool _isFullscreenHidden;
    private Point _mousePosInItems;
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

        SourceInitialized += OnSourceInitialized;
        Loaded += (_, _) =>
        {
            ApplySettingsToVisuals();
            RepositionDock();
        };
        SizeChanged += (_, _) => RepositionDock();

        _autoHideTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(140)
        };
        _autoHideTimer.Tick += OnAutoHideTick;
        _autoHideTimer.Start();
    }

    private void OnSourceInitialized(object? sender, EventArgs e)
    {
        // WS_EX_TOOLWINDOW hides from Alt+Tab; WS_EX_NOACTIVATE ensures clicking an icon
        // does not steal focus from the active foreground app (so click-to-minimize works accurately).
        WindowBlurHelper.HideFromAltTab(this, noActivate: true, clickThrough: false);
    }

    private void OnSettingsChanged(AppSettings s)
    {
        Dispatcher.InvokeAsync(() =>
        {
            _viewModel.ApplyTheme(s);
            ApplySettingsToVisuals();
            RepositionDock();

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
            RepositionDock();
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
                RepositionDock();
                WindowBlurHelper.EnsureTopmostNoActivate(this);
            }
        }
        else
        {
            if (Visibility == Visibility.Visible)
                Hide();
        }
    }

    private void ApplySettingsToVisuals()
    {
        double baseSize = _settings.Current.DockIconSize;
        DockGlassPill.Height = baseSize + 20.0;
        DockGlassPill.CornerRadius = new CornerRadius(Math.Clamp(DockGlassPill.Height * 0.32, 16, 28));

        if (!_isPointerInside)
        {
            foreach (var item in _dockApps.Items)
            {
                if (!item.IsSeparator)
                {
                    item.CurrentSize = baseSize;
                    item.LiftOffset = 0;
                }
            }
        }
    }

    private void RepositionDock()
    {
        if (!IsLoaded) return;

        double screenWidth = SystemParameters.PrimaryScreenWidth;
        double bottomAnchor = _settings.Current.DockAutoHide
            ? SystemParameters.PrimaryScreenHeight
            : SystemParameters.WorkArea.Bottom;

        double targetLeft = (screenWidth - ActualWidth) / 2.0;
        double targetTop = bottomAnchor - ActualHeight + 4.0;

        if (Math.Abs(Left - targetLeft) > 0.5) Left = targetLeft;
        if (Math.Abs(Top - targetTop) > 0.5) Top = targetTop;

        UpdateGlassBlurRegion();
    }

    private void UpdateGlassBlurRegion()
    {
        if (!IsLoaded || Visibility != Visibility.Visible || DockGlassPill.ActualWidth < 8)
            return;

        try
        {
            Point origin = DockGlassPill.TranslatePoint(new Point(0, 0), this);
            var pillRect = new Rect(origin.X, origin.Y, DockGlassPill.ActualWidth, DockGlassPill.ActualHeight);
            WindowBlurHelper.ApplyRoundedBlurRegion(this, pillRect, DockGlassPill.CornerRadius.TopLeft);
        }
        catch
        {
            // Ignore layout transition timing errors
        }
    }

    #region Cosine / Spring Hover Magnification

    private void OnDockMouseEnter(object sender, MouseEventArgs e)
    {
        _isPointerInside = true;
        _mousePosInItems = e.GetPosition(DockItemsControl);
        StartMagnifyLoop();
    }

    private void OnDockMouseMove(object sender, MouseEventArgs e)
    {
        _isPointerInside = true;
        _mousePosInItems = e.GetPosition(DockItemsControl);
        StartMagnifyLoop();
    }

    private void OnDockMouseLeave(object sender, MouseEventArgs e)
    {
        _isPointerInside = false;
        HideTooltip();
        StartMagnifyLoop(); // Let icons ease smoothly back to resting size before stopping loop
    }

    private void StartMagnifyLoop()
    {
        if (_isMagnifyLoopActive) return;
        _isMagnifyLoopActive = true;
        _frameClock.Restart();
        _lastFrameSeconds = 0;
        CompositionTarget.Rendering += OnMagnifyRenderFrame;
    }

    private void StopMagnifyLoop()
    {
        if (!_isMagnifyLoopActive) return;
        CompositionTarget.Rendering -= OnMagnifyRenderFrame;
        _isMagnifyLoopActive = false;
        _frameClock.Stop();
    }

    private void OnMagnifyRenderFrame(object? sender, EventArgs e)
    {
        double now = _frameClock.Elapsed.TotalSeconds;
        double dt = Math.Clamp(now - _lastFrameSeconds, 0.001, 0.05);
        _lastFrameSeconds = now;

        double baseSize = _settings.Current.DockIconSize;
        double maxScale = _settings.Current.DockMagnificationScale;
        double influenceRadius = baseSize * 2.55;

        // Frame-rate independent exponential spring damping (silky at 60Hz, 120Hz, 144Hz)
        double lerpFactor = 1.0 - Math.Exp(-18.0 * dt);

        bool anyMoving = false;
        DockItem? closestHovered = null;
        double closestDist = double.MaxValue;
        double closestCenterXInOuter = 0;
        double closestTopInOuter = 0;

        for (int i = 0; i < _dockApps.Items.Count; i++)
        {
            var item = _dockApps.Items[i];
            if (item.IsSeparator) continue;

            double targetSize = baseSize;
            double targetLift = 0.0;

            if (_isPointerInside && !_isContextMenuOpen && maxScale > 1.01)
            {
                var container = DockItemsControl.ItemContainerGenerator.ContainerFromIndex(i) as FrameworkElement;
                if (container != null && container.ActualWidth > 0)
                {
                    Point topLeft = container.TranslatePoint(new Point(0, 0), DockItemsControl);
                    double centerX = topLeft.X + container.ActualWidth * 0.5;
                    double dist = Math.Abs(_mousePosInItems.X - centerX);

                    if (dist < influenceRadius)
                    {
                        double cosineBell = 0.5 * (1.0 + Math.Cos(Math.PI * dist / influenceRadius));
                        targetSize = baseSize * (1.0 + (maxScale - 1.0) * cosineBell);
                        targetLift = cosineBell * (baseSize * 0.22);
                    }

                    if (dist < Math.Max(baseSize * 0.62, container.ActualWidth * 0.55) && dist < closestDist)
                    {
                        closestDist = dist;
                        closestHovered = item;
                        Point pOuter = container.TranslatePoint(new Point(container.ActualWidth * 0.5, 0), OuterCanvas);
                        closestCenterXInOuter = pOuter.X;
                        closestTopInOuter = pOuter.Y - targetLift;
                    }
                }
            }

            double nextSize = item.CurrentSize + (targetSize - item.CurrentSize) * lerpFactor;
            double nextLift = item.LiftOffset + (targetLift - item.LiftOffset) * lerpFactor;

            if (Math.Abs(nextSize - targetSize) > 0.15 || Math.Abs(nextLift - targetLift) > 0.15)
            {
                anyMoving = true;
            }
            else
            {
                nextSize = targetSize;
                nextLift = targetLift;
            }

            item.CurrentSize = nextSize;
            item.LiftOffset = nextLift;
        }

        if (_isPointerInside && !_isContextMenuOpen && closestHovered != null)
        {
            ShowTooltip(closestHovered.Title, closestCenterXInOuter, closestTopInOuter);
        }
        else
        {
            HideTooltip();
        }

        // Stop subscribing to CompositionTarget.Rendering once settled -> 0% idle GPU/CPU!
        if (!_isPointerInside && !anyMoving)
        {
            StopMagnifyLoop();
            RepositionDock();
        }
    }

    private void ShowTooltip(string title, double centerXInOuter, double iconTopInOuter)
    {
        if (string.IsNullOrWhiteSpace(title))
        {
            HideTooltip();
            return;
        }

        _viewModel.HoverTooltipText = title;
        TooltipPill.UpdateLayout();

        double x = centerXInOuter - TooltipPill.ActualWidth * 0.5 - OuterCanvas.Padding.Left;
        double y = Math.Max(4, iconTopInOuter - TooltipPill.ActualHeight - 14) - OuterCanvas.Padding.Top;

        TooltipTranslate.X = x;
        TooltipTranslate.Y = y;

        if (TooltipPill.Opacity < 0.99)
            TooltipPill.Opacity = 1.0;
    }

    private void HideTooltip()
    {
        if (TooltipPill.Opacity > 0.01)
            TooltipPill.Opacity = 0.0;
    }

    #endregion

    #region Click, Launch Bounce & Context Menu

    private async void OnDockItemClick(object sender, MouseButtonEventArgs e)
    {
        if (sender is not FrameworkElement fe || fe.DataContext is not DockItem item || item.IsSeparator)
            return;

        e.Handled = true;
        HideTooltip();

        Rect iconScreenPixels = GetElementScreenPixels(fe);

        if (!item.IsRunning)
            PlayLaunchBounce(item);

        await _dockApps.HandleItemClickAsync(item, iconScreenPixels);
    }

    private void OnDockItemRightClick(object sender, MouseButtonEventArgs e)
    {
        if (sender is not FrameworkElement fe || fe.DataContext is not DockItem item || item.IsSeparator)
            return;

        e.Handled = true;
        HideTooltip();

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
            Rect rect = GetElementScreenPixels(fe);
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
            PlayLaunchBounce(item);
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
        menu.Closed += (_, _) => _isContextMenuOpen = false;
        menu.IsOpen = true;
    }

    private Rect GetElementScreenPixels(FrameworkElement element)
    {
        try
        {
            Point tl = element.PointToScreen(new Point(0, 0));
            Point br = element.PointToScreen(new Point(element.ActualWidth, element.ActualHeight));
            return new Rect(tl.X, tl.Y, Math.Max(16, br.X - tl.X), Math.Max(16, br.Y - tl.Y));
        }
        catch
        {
            return new Rect(Left + Width / 2 - 25, Top + Height - 60, 50, 50);
        }
    }

    private static void PlayLaunchBounce(DockItem item)
    {
        var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(16) };
        var sw = Stopwatch.StartNew();
        const double totalMs = 520.0;

        timer.Tick += (_, _) =>
        {
            double t = sw.Elapsed.TotalMilliseconds / totalMs;
            if (t >= 1.0)
            {
                item.BounceOffset = 0;
                timer.Stop();
                return;
            }
            // Two diminishing macOS-style launch hops
            double wave = Math.Abs(Math.Sin(t * Math.PI * 2.0));
            double decay = 1.0 - t * 0.55;
            item.BounceOffset = wave * decay * 18.0;
        };
        timer.Start();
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
            _viewModel.IsDragOver = valid;
        }
        else
        {
            e.Effects = DragDropEffects.None;
            _viewModel.IsDragOver = false;
        }
        e.Handled = true;
    }

    private void OnDockDragLeave(object sender, DragEventArgs e)
    {
        _viewModel.IsDragOver = false;
    }

    private void OnDockDrop(object sender, DragEventArgs e)
    {
        _viewModel.IsDragOver = false;
        if (!e.Data.GetDataPresent(DataFormats.FileDrop)) return;

        if (e.Data.GetData(DataFormats.FileDrop) is string[] files)
        {
            foreach (string file in files)
            {
                _dockApps.TryPinDroppedFile(file);
            }
        }
        e.Handled = true;
    }

    #endregion

    #region Auto-Hide

    private void OnAutoHideTick(object? sender, EventArgs e)
    {
        if (Visibility != Visibility.Visible || !_settings.Current.DockAutoHide)
            return;

        if (_isPointerInside || _isContextMenuOpen)
        {
            _autoHideTriggerTime = DateTime.MinValue;
            if (_isAutoHidden) SetAutoHidden(false);
            return;
        }

        // Check cursor distance to bottom edge of primary monitor
        if (Win32Native.GetCursorPos(out var pt))
        {
            var source = PresentationSource.FromVisual(this);
            Matrix fromDevice = source?.CompositionTarget?.TransformFromDevice ?? Matrix.Identity;
            Point cursorDip = fromDevice.Transform(new Point(pt.X, pt.Y));

            bool atBottomEdge = cursorDip.Y >= SystemParameters.PrimaryScreenHeight - 5.0;
            bool insideDockBand = cursorDip.X >= Left && cursorDip.X <= Left + ActualWidth &&
                                  cursorDip.Y >= Top + OuterCanvas.Padding.Top;

            if (atBottomEdge || (!_isAutoHidden && insideDockBand))
            {
                _autoHideTriggerTime = DateTime.MinValue;
                if (_isAutoHidden) SetAutoHidden(false);
                return;
            }
        }

        // Hide when a foreground window is maximized or overlaps the dock pill
        Rect dockPixels = GetElementScreenPixels(DockGlassPill);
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

        double targetY = hidden ? (DockGlassPill.ActualHeight + 28.0) : 0.0;
        var anim = new DoubleAnimation(targetY, TimeSpan.FromMilliseconds(260))
        {
            EasingFunction = new CubicEase { EasingMode = hidden ? EasingMode.EaseIn : EasingMode.EaseOut }
        };
        AutoHideTranslate.BeginAnimation(TranslateTransform.YProperty, anim);
    }

    #endregion

    protected override void OnClosed(EventArgs e)
    {
        StopMagnifyLoop();
        _autoHideTimer.Stop();
        _dockApps.ItemsLayoutChanged -= OnItemsLayoutChanged;
        _settings.SettingsChanged -= OnSettingsChanged;
        base.OnClosed(e);
    }
}
