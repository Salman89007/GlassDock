namespace GlassDock.Models;

public sealed class AppSettings
{
    public bool DockEnabled { get; set; } = true;
    public double DockIconSize { get; set; } = 50.0;
    public double DockMagnificationScale { get; set; } = 1.55;
    public bool DockAutoHide { get; set; } = false;
    public int DockAutoHideDelayMs { get; set; } = 320;

    public bool MagicLampEnabled { get; set; } = true;
    public int MagicLampDurationMs { get; set; } = 420;

    public bool IslandEnabled { get; set; } = true;
    public int IslandHoverExpandDelayMs { get; set; } = 220;

    public string GlassTheme { get; set; } = "Dark"; // "Dark" or "Light"
    public double GlassOpacity { get; set; } = 0.74;

    public bool HideInFullscreen { get; set; } = true;
    public bool LaunchOnStartup { get; set; } = false;

    public List<PinnedAppEntry> PinnedApps { get; set; } = new();

    public AppSettings Clone()
    {
        return new AppSettings
        {
            DockEnabled = DockEnabled,
            DockIconSize = DockIconSize,
            DockMagnificationScale = DockMagnificationScale,
            DockAutoHide = DockAutoHide,
            DockAutoHideDelayMs = DockAutoHideDelayMs,
            MagicLampEnabled = MagicLampEnabled,
            MagicLampDurationMs = MagicLampDurationMs,
            IslandEnabled = IslandEnabled,
            IslandHoverExpandDelayMs = IslandHoverExpandDelayMs,
            GlassTheme = GlassTheme,
            GlassOpacity = GlassOpacity,
            HideInFullscreen = HideInFullscreen,
            LaunchOnStartup = LaunchOnStartup,
            PinnedApps = PinnedApps.Select(p => p.Clone()).ToList()
        };
    }
}

public sealed class PinnedAppEntry
{
    public string Name { get; set; } = string.Empty;
    public string ExecutablePath { get; set; } = string.Empty;
    public string Arguments { get; set; } = string.Empty;
    public string WorkingDirectory { get; set; } = string.Empty;
    public string IconPath { get; set; } = string.Empty;

    public PinnedAppEntry Clone() => new()
    {
        Name = Name,
        ExecutablePath = ExecutablePath,
        Arguments = Arguments,
        WorkingDirectory = WorkingDirectory,
        IconPath = IconPath
    };
}
