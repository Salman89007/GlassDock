using System.IO;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using GlassDock.Models;
using Windows.Media.Control;

namespace GlassDock.Services;

public sealed class MediaService : IDisposable
{
    private GlobalSystemMediaTransportControlsSessionManager? _manager;
    private GlobalSystemMediaTransportControlsSession? _currentSession;
    private readonly SemaphoreSlim _updateLock = new(1, 1);
    private bool _disposed;

    public MediaInfo Current { get; private set; } = MediaInfo.Empty;

    public event Action<MediaInfo>? MediaChanged;

    public async Task InitializeAsync()
    {
        try
        {
            _manager = await GlobalSystemMediaTransportControlsSessionManager.RequestAsync();
            if (_manager == null) return;

            _manager.CurrentSessionChanged += OnSessionsChanged;
            _manager.SessionsChanged += OnSessionsChanged;

            AttachBestSession();
            await RefreshMediaInfoAsync();
        }
        catch
        {
            // WinRT SMTC unavailable on some stripped Windows editions
        }
    }

    private void OnSessionsChanged(GlobalSystemMediaTransportControlsSessionManager sender, object args)
    {
        if (_disposed) return;
        AttachBestSession();
        _ = RefreshMediaInfoAsync();
    }

    private void AttachBestSession()
    {
        if (_manager == null) return;

        GlobalSystemMediaTransportControlsSession? best = null;
        try
        {
            var sessions = _manager.GetSessions();
            // Prefer a currently playing session over paused sessions
            best = sessions.FirstOrDefault(s =>
                s.GetPlaybackInfo()?.PlaybackStatus == GlobalSystemMediaTransportControlsSessionPlaybackStatus.Playing);

            best ??= _manager.GetCurrentSession();
            best ??= sessions.FirstOrDefault();
        }
        catch
        {
            best = null;
        }

        if (ReferenceEquals(_currentSession, best))
            return;

        DetachCurrentSession();
        _currentSession = best;

        if (_currentSession != null)
        {
            _currentSession.MediaPropertiesChanged += OnSessionDataChanged;
            _currentSession.PlaybackInfoChanged += OnSessionDataChanged;
        }
    }

    private void DetachCurrentSession()
    {
        if (_currentSession == null) return;
        try
        {
            _currentSession.MediaPropertiesChanged -= OnSessionDataChanged;
            _currentSession.PlaybackInfoChanged -= OnSessionDataChanged;
        }
        catch
        {
            // Ignore detach errors on terminated sessions
        }
        _currentSession = null;
    }

    private void OnSessionDataChanged(GlobalSystemMediaTransportControlsSession sender, object args)
    {
        if (_disposed) return;
        _ = RefreshMediaInfoAsync();
    }

    private async Task RefreshMediaInfoAsync()
    {
        if (_disposed) return;

        await _updateLock.WaitAsync();
        try
        {
            var session = _currentSession;
            if (session == null)
            {
                Publish(MediaInfo.Empty);
                return;
            }

            var playbackInfo = session.GetPlaybackInfo();
            bool isPlaying = playbackInfo?.PlaybackStatus ==
                             GlobalSystemMediaTransportControlsSessionPlaybackStatus.Playing;

            var props = await session.TryGetMediaPropertiesAsync();
            if (props == null || (string.IsNullOrWhiteSpace(props.Title) && string.IsNullOrWhiteSpace(props.Artist)))
            {
                Publish(MediaInfo.Empty);
                return;
            }

            ImageSource? thumb = null;
            if (props.Thumbnail != null)
            {
                thumb = await LoadThumbnailAsync(props.Thumbnail);
            }

            string sourceApp = FormatSourceAppName(session.SourceAppUserModelId);

            Publish(new MediaInfo
            {
                HasMedia = true,
                IsPlaying = isPlaying,
                Title = props.Title?.Trim() ?? "Unknown Title",
                Artist = string.IsNullOrWhiteSpace(props.Artist) ? sourceApp : props.Artist.Trim(),
                AlbumTitle = props.AlbumTitle?.Trim() ?? string.Empty,
                SourceApp = sourceApp,
                Thumbnail = thumb
            });
        }
        catch
        {
            Publish(MediaInfo.Empty);
        }
        finally
        {
            _updateLock.Release();
        }
    }

    private void Publish(MediaInfo info)
    {
        Current = info;
        MediaChanged?.Invoke(info);
    }

    private static async Task<ImageSource?> LoadThumbnailAsync(Windows.Storage.Streams.IRandomAccessStreamReference thumbRef)
    {
        try
        {
            using var winrtStream = await thumbRef.OpenReadAsync();
            using var netStream = winrtStream.AsStreamForRead();
            using var ms = new MemoryStream();
            await netStream.CopyToAsync(ms);
            ms.Position = 0;

            var bmp = new BitmapImage();
            bmp.BeginInit();
            bmp.CacheOption = BitmapCacheOption.OnLoad;
            bmp.DecodePixelWidth = 128;
            bmp.StreamSource = ms;
            bmp.EndInit();
            bmp.Freeze();
            return bmp;
        }
        catch
        {
            return null;
        }
    }

    private static string FormatSourceAppName(string? aumid)
    {
        if (string.IsNullOrWhiteSpace(aumid)) return "Media";

        string raw = aumid;
        if (raw.Contains('!'))
            raw = raw.Split('!')[0];
        if (raw.Contains('_'))
            raw = raw.Split('_')[0];
        if (raw.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
            raw = raw[..^4];

        string lower = raw.ToLowerInvariant();
        if (lower.Contains("spotify")) return "Spotify";
        if (lower.Contains("chrome")) return "Chrome";
        if (lower.Contains("msedge") || lower.Contains("edge")) return "Edge";
        if (lower.Contains("brave")) return "Brave";
        if (lower.Contains("firefox")) return "Firefox";
        if (lower.Contains("vlc")) return "VLC";
        if (lower.Contains("music") || lower.Contains("zunemusic")) return "Media Player";

        int lastDot = raw.LastIndexOf('.');
        if (lastDot >= 0 && lastDot < raw.Length - 1)
            raw = raw[(lastDot + 1)..];

        return string.IsNullOrWhiteSpace(raw) ? "Media" : raw;
    }

    public async Task TogglePlayPauseAsync()
    {
        try
        {
            if (_currentSession != null)
                await _currentSession.TryTogglePlayPauseAsync();
        }
        catch
        {
            // Ignore command errors
        }
    }

    public async Task NextTrackAsync()
    {
        try
        {
            if (_currentSession != null)
                await _currentSession.TrySkipNextAsync();
        }
        catch
        {
            // Ignore command errors
        }
    }

    public async Task PreviousTrackAsync()
    {
        try
        {
            if (_currentSession != null)
                await _currentSession.TrySkipPreviousAsync();
        }
        catch
        {
            // Ignore command errors
        }
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        DetachCurrentSession();
        if (_manager != null)
        {
            _manager.CurrentSessionChanged -= OnSessionsChanged;
            _manager.SessionsChanged -= OnSessionsChanged;
            _manager = null;
        }
        _updateLock.Dispose();
    }
}
