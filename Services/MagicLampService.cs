using System.Windows;
using System.Windows.Media;
using GlassDock.Native;
using GlassDock.Views;

namespace GlassDock.Services;

public sealed class MagicLampService : IDisposable
{
    private readonly SettingsService _settings;
    private MagicLampOverlayWindow? _overlay;
    private bool _isDisposed;

    public MagicLampService(SettingsService settings)
    {
        _settings = settings;
    }

    private MagicLampOverlayWindow EnsureOverlay()
    {
        if (_overlay == null)
        {
            _overlay = new MagicLampOverlayWindow();
        }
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

        // Immediately hide/minimize the real window right as the GPU mesh overlay takes over on the exact same pixel bounds
        var overlay = EnsureOverlay();
        var animTask = overlay.PlayAnimationAsync(
            snapshot.Image,
            snapshot.ScreenBoundsPixels,
            iconScreenPixels,
            isRestore: false,
            durationMs: _settings.Current.MagicLampDurationMs);

        // Minimize using SW_MINIMIZE immediately after overlay draws frame 0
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
        System.Windows.Media.Imaging.BitmapSource previewImage;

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
            durationMs: _settings.Current.MagicLampDurationMs);

        // Reveal and focus the actual window seamlessly at the end of the reverse genie animation
        WindowEnumerator.ActivateWindow(hwnd);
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
