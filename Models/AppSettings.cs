namespace GlassDock.Models;

public sealed class AppSettings
{
    public int SettingsSchemaVersion { get; set; } = 2;

    // Dock Studio
    public bool DockEnabled { get; set; } = true;
    public double DockIconSize { get; set; } = 50.0;
    public double DockMagnificationScale { get; set; } = 1.65;
    public double DockMagnificationRadius { get; set; } = 2.8; // multiplier of icon size
    public double DockIconSpacing { get; set; } = 13.0;
    public double DockMinWidthPercent { get; set; } = 58.0; // 0 (auto-fit) .. 85 (% of screen width)
    public bool DockShowUtilityShelf { get; set; } = true;  // Downloads, Studio, live Recycle Bin
    public string DockPosition { get; set; } = "BottomCenter"; // BottomCenter, BottomLeft, BottomRight
    public bool DockAutoHide { get; set; } = true;
    public bool DockAlwaysAutoHide { get; set; } = true; // True macOS auto-hide (always hide when pointer leaves)
    public int DockAutoHideDelayMs { get; set; } = 340;
    public bool HideWindowsTaskbar { get; set; } = true;

    // Magic Lamp (Genie)
    public bool MagicLampEnabled { get; set; } = true;
    public int MagicLampDurationMs { get; set; } = 460;
    public double MagicLampCurveTension { get; set; } = 1.0; // 0.7 (Soft) .. 1.4 (Dramatic)

    // Dynamic Island
    public bool IslandEnabled { get; set; } = true;
    public bool IslandMediaEnabled { get; set; } = true;
    public bool IslandVolumeHudEnabled { get; set; } = true;
    public bool IslandBatteryAlertsEnabled { get; set; } = true;
    public bool IslandShowWhenIdle { get; set; } = false;
    public int IslandHoverExpandDelayMs { get; set; } = 180;
    public double IslandPillScale { get; set; } = 1.0; // 0.85 .. 1.25

    // Appearance
    public string GlassTheme { get; set; } = "Dark"; // Dark, Light, Auto
    public double GlassOpacity { get; set; } = 0.74;
    public double DockCornerRadius { get; set; } = 34.0;
    public string AccentTintHex { get; set; } = "#60A5FA";
    public double BorderGlowIntensity { get; set; } = 0.55; // 0.0 .. 1.0

    // System & Startup
    public bool HideInFullscreen { get; set; } = true;
    public bool LaunchOnStartup { get; set; } = false;
    public bool StartMinimizedToTray { get; set; } = false;

    public List<PinnedAppEntry> PinnedApps { get; set; } = new();

    public AppSettings Clone()
    {
        return new AppSettings
        {
            SettingsSchemaVersion = SettingsSchemaVersion,
            DockEnabled = DockEnabled,
            DockIconSize = DockIconSize,
            DockMagnificationScale = DockMagnificationScale,
            DockMagnificationRadius = DockMagnificationRadius,
            DockIconSpacing = DockIconSpacing,
            DockMinWidthPercent = DockMinWidthPercent,
            DockShowUtilityShelf = DockShowUtilityShelf,
            DockPosition = DockPosition,
            DockAutoHide = DockAutoHide,
            DockAlwaysAutoHide = DockAlwaysAutoHide,
            DockAutoHideDelayMs = DockAutoHideDelayMs,
            HideWindowsTaskbar = HideWindowsTaskbar,
            MagicLampEnabled = MagicLampEnabled,
            MagicLampDurationMs = MagicLampDurationMs,
            MagicLampCurveTension = MagicLampCurveTension,
            IslandEnabled = IslandEnabled,
            IslandMediaEnabled = IslandMediaEnabled,
            IslandVolumeHudEnabled = IslandVolumeHudEnabled,
            IslandBatteryAlertsEnabled = IslandBatteryAlertsEnabled,
            IslandShowWhenIdle = IslandShowWhenIdle,
            IslandHoverExpandDelayMs = IslandHoverExpandDelayMs,
            IslandPillScale = IslandPillScale,
            GlassTheme = GlassTheme,
            GlassOpacity = GlassOpacity,
            DockCornerRadius = DockCornerRadius,
            AccentTintHex = AccentTintHex,
            BorderGlowIntensity = BorderGlowIntensity,
            HideInFullscreen = HideInFullscreen,
            LaunchOnStartup = LaunchOnStartup,
            StartMinimizedToTray = StartMinimizedToTray,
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
