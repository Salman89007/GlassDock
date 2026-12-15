using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using GlassDock.Native;
using GlassDock.Views;

namespace GlassDock.Services;

public sealed class MagicLampService : IDisposable
{
    private readonly SettingsService _settings;
    private MagicLampOverlayWindow? _overlay;
    private bool _isDisposed;
    private bool _isPreviewRunning;

    public MagicLampService(SettingsService settings)
    {
        _settings = settings;
    }

    private MagicLampOverlayWindow EnsureOverlay()
    {
        _overlay ??= new MagicLampOverlayWindow();
        return _overlay;
    }

    public async Task MinimizeWithMagicLampAsync(IntPtr hwnd, Rect iconScreenPixels)
    {
        if (hwnd == IntPtr.Zero || !Win32Native.IsWindow(hwnd))
            return;

        if (!_settings.Current.MagicLampEnabled)
        {
            WindowEnumerator.MinimizeWindowImmediate(hwnd);
            return;
        }

        var snapshot = WindowSnapshotHelper.CaptureWindow(hwnd);
        if (snapshot == null)
        {
            WindowEnumerator.MinimizeWindowImmediate(hwnd);
            return;
        }

        var overlay = EnsureOverlay();
        var animTask = overlay.PlayAnimationAsync(
            snapshot.Image,
            snapshot.ScreenBoundsPixels,
            iconScreenPixels,
            isRestore: false,
            durationMs: _settings.Current.MagicLampDurationMs,
            curveTension: _settings.Current.MagicLampCurveTension);

        WindowEnumerator.MinimizeWindowImmediate(hwnd);
        await animTask;
    }

    public async Task RestoreWithMagicLampAsync(
        IntPtr hwnd,
        Rect iconScreenPixels,
        string appTitle,
        ImageSource? appIcon)
    {
        if (hwnd == IntPtr.Zero || !Win32Native.IsWindow(hwnd))
            return;

        if (!_settings.Current.MagicLampEnabled)
        {
            WindowEnumerator.ActivateWindow(hwnd);
            return;
        }

        var cached = WindowSnapshotHelper.GetCachedSnapshot(hwnd);
        Rect targetBounds;
        BitmapSource previewImage;

        if (cached != null)
        {
            targetBounds = cached.ScreenBoundsPixels;
            previewImage = cached.Image;
        }
        else
        {
            targetBounds = WindowSnapshotHelper.GetRestoredBoundsEstimate(hwnd);
            previewImage = WindowSnapshotHelper.CreateFallbackPreview(appTitle, appIcon);
        }

        var overlay = EnsureOverlay();
        await overlay.PlayAnimationAsync(
            previewImage,
            targetBounds,
            iconScreenPixels,
            isRestore: true,
            durationMs: _settings.Current.MagicLampDurationMs,
            curveTension: _settings.Current.MagicLampCurveTension);

        WindowEnumerator.ActivateWindow(hwnd);
    }

    /// <summary>
    /// Live interactive preview triggered by the "Test Magic Lamp" button in the Dashboard.
    /// Captures the Dashboard window itself, genies it into the Dock, pauses briefly, and genies it back.
    /// </summary>
    public async Task PlayLivePreviewAsync(Window sourceWindow, Rect dockTargetScreenPixels)
    {
        if (_isPreviewRunning || _isDisposed)
            return;

        _isPreviewRunning = true;
        try
        {
            IntPtr hwnd = new WindowInteropHelper(sourceWindow).Handle;
            WindowSnapshot? snapshot = hwnd != IntPtr.Zero ? WindowSnapshotHelper.CaptureWindow(hwnd) : null;

            BitmapSource image;
            Rect windowPixels;

            if (snapshot != null)
            {
                image = snapshot.Image;
                windowPixels = snapshot.ScreenBoundsPixels;
            }
            else
            {
                image = WindowSnapshotHelper.CreateFallbackPreview("GlassDock Preview", null, 880, 580);
                Point tl = sourceWindow.PointToScreen(new Point(0, 0));
                Point br = sourceWindow.PointToScreen(new Point(sourceWindow.ActualWidth, sourceWindow.ActualHeight));
                windowPixels = new Rect(tl.X, tl.Y, Math.Max(300, br.X - tl.X), Math.Max(220, br.Y - tl.Y));
            }

            var overlay = EnsureOverlay();

            // Temporarily fade the source window out while the GPU mesh overlay performs the exact genie warp
            double prevOpacity = sourceWindow.Opacity;
            sourceWindow.Opacity = 0.0;

            try
            {
                await overlay.PlayAnimationAsync(
                    image,
                    windowPixels,
                    dockTargetScreenPixels,
                    isRestore: false,
                    durationMs: _settings.Current.MagicLampDurationMs,
                    curveTension: _settings.Current.MagicLampCurveTension);

                await Task.Delay(340);

                await overlay.PlayAnimationAsync(
                    image,
                    windowPixels,
                    dockTargetScreenPixels,
                    isRestore: true,
                    durationMs: _settings.Current.MagicLampDurationMs,
                    curveTension: _settings.Current.MagicLampCurveTension);
            }
            finally
            {
                sourceWindow.Opacity = prevOpacity;
                sourceWindow.Activate();
            }
        }
        finally
        {
            _isPreviewRunning = false;
        }
    }

    public void Dispose()
    {
        if (_isDisposed) return;
        _isDisposed = true;
        _overlay?.CancelCurrentAnimation();
        _overlay?.Close();
        _overlay = null;
    }
}
