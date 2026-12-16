using System.IO;
using System.Text.Json;
using GlassDock.Models;
using Microsoft.Win32;

namespace GlassDock.Services;

public sealed class SettingsService
{
    private const string RegistryRunPath = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string StartupValueName = "GlassDock";

    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = true,
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase
    };

    private readonly string _configDir;
    private readonly string _configPath;

    public AppSettings Current { get; private set; } = new();

    public event Action<AppSettings>? SettingsChanged;

    public SettingsService()
    {
        _configDir = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
            "GlassDock");
        _configPath = Path.Combine(_configDir, "config.json");
        Load();
    }

    public string ConfigDirectory => _configDir;
    public string ConfigPath => _configPath;

    public void Load()
    {
        try
        {
            if (File.Exists(_configPath))
            {
                string json = File.ReadAllText(_configPath);
                var loaded = JsonSerializer.Deserialize<AppSettings>(json, JsonOptions);
                if (loaded != null)
                {
                    bool migrated = false;
                    if (loaded.SettingsSchemaVersion < 2)
                    {
                        // Upgrade v2.1 configs to v2.2 macOS long-dock, auto-hide & complete taskbar hiding defaults
                        loaded.SettingsSchemaVersion = 2;
                        loaded.DockAutoHide = true;
                        loaded.DockAlwaysAutoHide = true;
                        loaded.HideWindowsTaskbar = true;
                        loaded.DockShowUtilityShelf = true;
                        if (loaded.DockMinWidthPercent < 40.0)
                            loaded.DockMinWidthPercent = 58.0;
                        if (loaded.DockIconSpacing < 11.0)
                            loaded.DockIconSpacing = 13.0;
                        migrated = true;
                    }

                    Current = Sanitize(loaded);
                    SyncStartupRegistryRead();
                    if (migrated)
                        Save(raiseEvent: false);
                    return;
                }
            }
        }
        catch
        {
            // Fall back to defaults if config is unreadable
        }

        Current = CreateDefaultSettings();
        Save(raiseEvent: false);
    }

    public void Save(bool raiseEvent = true)
    {
        try
        {
            Directory.CreateDirectory(_configDir);
            string json = JsonSerializer.Serialize(Current, JsonOptions);
            File.WriteAllText(_configPath, json);
        }
        catch
        {
            // Ignore transient disk write failures
        }

        ApplyStartupRegistry(Current.LaunchOnStartup);

        if (raiseEvent)
            SettingsChanged?.Invoke(Current);
    }

    public void Update(Action<AppSettings> mutate)
    {
        mutate(Current);
        Current = Sanitize(Current);
        Save(raiseEvent: true);
    }

    public void ResetToDefaults()
    {
        var pinnedBackup = Current.PinnedApps.Select(p => p.Clone()).ToList();
        Current = CreateDefaultSettings();
        if (pinnedBackup.Count > 0)
            Current.PinnedApps = pinnedBackup;
        Save(raiseEvent: true);
    }

    private static AppSettings Sanitize(AppSettings s)
    {
        s.DockIconSize = Math.Clamp(s.DockIconSize, 32, 80);
        s.DockMagnificationScale = Math.Clamp(s.DockMagnificationScale, 1.0, 2.2);
        s.DockMagnificationRadius = Math.Clamp(s.DockMagnificationRadius, 1.5, 4.2);
        s.DockIconSpacing = Math.Clamp(s.DockIconSpacing, 4, 28);
        s.DockMinWidthPercent = Math.Clamp(s.DockMinWidthPercent, 0, 85);
        s.DockPosition = s.DockPosition is "BottomLeft" or "BottomRight" ? s.DockPosition : "BottomCenter";
        s.DockAutoHideDelayMs = Math.Clamp(s.DockAutoHideDelayMs, 50, 1500);

        s.MagicLampDurationMs = Math.Clamp(s.MagicLampDurationMs, 180, 900);
        s.MagicLampCurveTension = Math.Clamp(s.MagicLampCurveTension, 0.7, 1.5);

        s.IslandHoverExpandDelayMs = Math.Clamp(s.IslandHoverExpandDelayMs, 0, 1000);
        s.IslandPillScale = Math.Clamp(s.IslandPillScale, 0.85, 1.25);

        s.GlassOpacity = Math.Clamp(s.GlassOpacity, 0.25, 0.95);
        s.DockCornerRadius = Math.Clamp(s.DockCornerRadius, 12, 34);
        s.BorderGlowIntensity = Math.Clamp(s.BorderGlowIntensity, 0.0, 1.0);

        s.GlassTheme = s.GlassTheme switch
        {
            "Light" => "Light",
            "Auto" => "Auto",
            _ => "Dark"
        };

        if (string.IsNullOrWhiteSpace(s.AccentTintHex))
            s.AccentTintHex = "#60A5FA";

        s.PinnedApps ??= new List<PinnedAppEntry>();
        return s;
    }

    private static AppSettings CreateDefaultSettings()
    {
        var settings = new AppSettings();
        string winDir = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        string sys32 = Environment.GetFolderPath(Environment.SpecialFolder.System);
        string progFiles = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
        string progFiles86 = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86);
        string localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);

        var candidates = new (string Name, string[] Paths)[]
        {
            ("File Explorer", new[] { Path.Combine(winDir, "explorer.exe") }),
            ("Microsoft Edge", new[]
            {
                Path.Combine(progFiles86, @"Microsoft\Edge\Application\msedge.exe"),
                Path.Combine(progFiles, @"Microsoft\Edge\Application\msedge.exe")
            }),
            ("Google Chrome", new[]
            {
                Path.Combine(progFiles, @"Google\Chrome\Application\chrome.exe"),
                Path.Combine(progFiles86, @"Google\Chrome\Application\chrome.exe")
            }),
            ("Visual Studio Code", new[]
            {
                Path.Combine(localAppData, @"Programs\Microsoft VS Code\Code.exe"),
                Path.Combine(progFiles, @"Microsoft VS Code\Code.exe")
            }),
            ("Windows Terminal", new[]
            {
                Path.Combine(localAppData, @"Microsoft\WindowsApps\wt.exe")
            }),
            ("Calculator", new[] { Path.Combine(sys32, "calc.exe") }),
            ("Paint", new[] { Path.Combine(sys32, "mspaint.exe") }),
            ("Notepad", new[] { Path.Combine(sys32, "notepad.exe") }),
            ("Snipping Tool", new[] { Path.Combine(sys32, "SnippingTool.exe") }),
            ("Task Manager", new[] { Path.Combine(sys32, "Taskmgr.exe") }),
            ("Control Panel", new[] { Path.Combine(sys32, "control.exe") })
        };

        foreach (var (name, paths) in candidates)
        {
            string? found = paths.FirstOrDefault(File.Exists);
            if (!string.IsNullOrEmpty(found))
            {
                settings.PinnedApps.Add(new PinnedAppEntry
                {
                    Name = name,
                    ExecutablePath = found
                });
            }
        }

        return settings;
    }

    private void SyncStartupRegistryRead()
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(RegistryRunPath, writable: false);
            Current.LaunchOnStartup = key?.GetValue(StartupValueName) != null;
        }
        catch
        {
            // Ignore registry read failures
        }
    }

    private static void ApplyStartupRegistry(bool enable)
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(RegistryRunPath, writable: true);
            if (key == null) return;

            if (enable)
            {
                string? exePath = Environment.ProcessPath;
                if (!string.IsNullOrWhiteSpace(exePath))
                {
                    key.SetValue(StartupValueName, $"\"{exePath}\"");
                }
            }
            else
            {
                if (key.GetValue(StartupValueName) != null)
                    key.DeleteValue(StartupValueName, throwOnMissingValue: false);
            }
        }
        catch
        {
            // Ignore registry write failures
        }
    }
}
