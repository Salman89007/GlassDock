using System.Windows.Media;

namespace GlassDock.Models;

public sealed class MediaInfo
{
    public bool HasMedia { get; init; }
    public bool IsPlaying { get; init; }
    public string Title { get; init; } = string.Empty;
    public string Artist { get; init; } = string.Empty;
    public string AlbumTitle { get; init; } = string.Empty;
    public string SourceApp { get; init; } = string.Empty;
    public ImageSource? Thumbnail { get; init; }

    public static MediaInfo Empty { get; } = new();
}

public enum IslandMode
{
    Idle,
    CompactMedia,
    ExpandedMedia,
    VolumeHud,
    BatteryAlert
}

public sealed record BatteryAlertEventArgs(
    string Title,
    string Subtitle,
    int Percent,
    bool IsCharging,
    bool IsLowBattery);

public sealed record RunningWindowInfo(
    IntPtr Hwnd,
    uint ProcessId,
    string Title,
    string ExecutablePath,
    bool IsMinimized,
    bool IsForeground);
