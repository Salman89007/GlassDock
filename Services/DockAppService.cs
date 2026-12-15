using System.Collections.ObjectModel;
using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using GlassDock.Models;
using GlassDock.Native;

namespace GlassDock.Services;

public sealed class DockAppService : IDisposable
{
    private readonly SettingsService _settings;
    private readonly MagicLampService _magicLamp;
    private readonly DispatcherTimer _refreshTimer;
    private readonly ImageSource _fallbackIcon;

    private IntPtr _lastExternalForegroundHwnd = IntPtr.Zero;
    private bool _disposed;

    public ObservableCollection<DockItem> Items { get; } = new();

    public event Action? ItemsLayoutChanged;

    public DockAppService(SettingsService settings, MagicLampService magicLamp)
    {
        _settings = settings;
        _magicLamp = magicLamp;
        _fallbackIcon = CreateFallbackAppIcon();

        _refreshTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(550)
        };
        _refreshTimer.Tick += (_, _) => RefreshRunningWindows();

        RebuildFromSettings();
        _refreshTimer.Start();
    }

    public void Reload()
    {
        IconExtractor.ClearCache();
        RebuildFromSettings();
        RefreshRunningWindows();
    }

    public void RebuildFromSettings()
    {
        double baseSize = _settings.Current.DockIconSize;
        var existingById = Items
            .Where(i => !i.IsSeparator)
            .ToDictionary(i => i.Id, StringComparer.OrdinalIgnoreCase);

        var newOrder = new List<DockItem>();

        foreach (var pinned in _settings.Current.PinnedApps)
        {
            string id = NormalizeAppId(pinned.ExecutablePath, pinned.Name);
            if (existingById.TryGetValue(id, out var existing))
            {
                existing.IsPinned = true;
                existing.Title = string.IsNullOrWhiteSpace(pinned.Name) ? existing.Title : pinned.Name;
                existing.ExecutablePath = pinned.ExecutablePath;
                existing.Arguments = pinned.Arguments;
                existing.WorkingDirectory = pinned.WorkingDirectory;
                existing.IconPath = pinned.IconPath;
                existing.CurrentSize = baseSize;
                if (existing.Icon == null)
                    existing.Icon = ResolveIcon(pinned.IconPath, pinned.ExecutablePath, IntPtr.Zero);
                newOrder.Add(existing);
            }
            else
            {
                var item = new DockItem
                {
                    Id = id,
                    Title = string.IsNullOrWhiteSpace(pinned.Name)
                        ? WindowEnumerator.GetFriendlyAppName(pinned.ExecutablePath, "App")
                        : pinned.Name,
                    ExecutablePath = pinned.ExecutablePath,
                    Arguments = pinned.Arguments,
                    WorkingDirectory = pinned.WorkingDirectory,
                    IconPath = pinned.IconPath,
                    Icon = ResolveIcon(pinned.IconPath, pinned.ExecutablePath, IntPtr.Zero),
                    IsPinned = true,
                    CurrentSize = baseSize
                };
                newOrder.Add(item);
            }
        }

        Items.Clear();
        foreach (var item in newOrder)
            Items.Add(item);

        RefreshRunningWindows();
        ItemsLayoutChanged?.Invoke();
    }

    public void RefreshRunningWindows()
    {
        if (_disposed) return;

        var running = WindowEnumerator.GetRunningTaskbarWindows();
        var fg = running.FirstOrDefault(w => w.IsForeground);
        if (fg != null)
            _lastExternalForegroundHwnd = fg.Hwnd;

        // Group running windows by normalized exe path (or HWND if exe path unavailable)
        var grouped = new Dictionary<string, List<RunningWindowInfo>>(StringComparer.OrdinalIgnoreCase);
        foreach (var win in running)
        {
            string key = !string.IsNullOrWhiteSpace(win.ExecutablePath)
                ? NormalizePath(win.ExecutablePath)
                : $"hwnd:{win.Hwnd.ToInt64()}";

            if (!grouped.TryGetValue(key, out var list))
            {
                list = new List<RunningWindowInfo>();
                grouped[key] = list;
            }
            list.Add(win);
        }

        bool structureChanged = false;
        double baseSize = _settings.Current.DockIconSize;

        // 1. Update pinned items with running state
        var matchedKeys = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var item in Items.Where(i => i.IsPinned))
        {
            string key = NormalizePath(item.ExecutablePath);
            if (!string.IsNullOrEmpty(key) && grouped.TryGetValue(key, out var wins))
            {
                matchedKeys.Add(key);
                UpdateItemFromWindows(item, wins);
            }
            else
            {
                item.WindowHandles.Clear();
                item.IsRunning = false;
                item.IsActive = false;
                item.IsMinimized = false;
            }
        }

        // 2. Sync unpinned running items
        var existingUnpinned = Items
            .Where(i => !i.IsPinned && !i.IsSeparator)
            .ToDictionary(i => i.Id, StringComparer.OrdinalIgnoreCase);

        // Remove closed unpinned items
        for (int i = Items.Count - 1; i >= 0; i--)
        {
            var item = Items[i];
            if (!item.IsPinned && !item.IsSeparator && !grouped.ContainsKey(item.Id))
            {
                Items.RemoveAt(i);
                structureChanged = true;
            }
        }

        // Add or update active unpinned items
        foreach (var (key, wins) in grouped)
        {
            if (matchedKeys.Contains(key))
                continue;

            if (existingUnpinned.TryGetValue(key, out var existing))
            {
                UpdateItemFromWindows(existing, wins);
            }
            else
            {
                var first = wins[0];
                var item = new DockItem
                {
                    Id = key,
                    Title = WindowEnumerator.GetFriendlyAppName(first.ExecutablePath, first.Title),
                    ExecutablePath = first.ExecutablePath,
                    Icon = ResolveIcon(null, first.ExecutablePath, first.Hwnd),
                    IsPinned = false,
                    CurrentSize = baseSize
                };
                UpdateItemFromWindows(item, wins);
                Items.Add(item);
                structureChanged = true;
            }
        }

        // 3. Ensure separator exists between pinned and unpinned sections only when both exist
        bool hasPinned = Items.Any(i => i.IsPinned);
        bool hasUnpinned = Items.Any(i => !i.IsPinned && !i.IsSeparator);
        var separator = Items.FirstOrDefault(i => i.IsSeparator);

        if (hasPinned && hasUnpinned)
        {
            int targetIndex = Items.TakeWhile(i => i.IsPinned).Count();
            if (separator == null)
            {
                Items.Insert(targetIndex, new DockItem { Id = "__separator__", IsSeparator = true });
                structureChanged = true;
            }
            else
            {
                int currentIdx = Items.IndexOf(separator);
                if (currentIdx != targetIndex)
                {
                    Items.Move(currentIdx, targetIndex);
                    structureChanged = true;
                }
            }
        }
        else if (separator != null)
        {
            Items.Remove(separator);
            structureChanged = true;
        }

        if (structureChanged)
            ItemsLayoutChanged?.Invoke();
    }

    private void UpdateItemFromWindows(DockItem item, List<RunningWindowInfo> wins)
    {
        item.WindowHandles.Clear();
        foreach (var w in wins)
            item.WindowHandles.Add(w.Hwnd);

        item.IsRunning = wins.Count > 0;
        item.IsActive = wins.Any(w => w.IsForeground);
        item.IsMinimized = wins.Count > 0 && wins.All(w => w.IsMinimized);

        if (item.Icon == null && wins.Count > 0)
            item.Icon = ResolveIcon(item.IconPath, item.ExecutablePath, wins[0].Hwnd);
    }

    public async Task HandleItemClickAsync(DockItem item, Rect iconScreenPixels)
    {
        if (item.IsSeparator) return;

        if (!item.IsRunning || item.PrimaryHwnd == IntPtr.Zero)
        {
            LaunchItem(item);
            return;
        }

        // Pick foreground window if one belongs to this app, otherwise first window
        IntPtr currentFg = Win32Native.GetForegroundWindow();
        IntPtr activeMatch = item.WindowHandles.FirstOrDefault(h => h == currentFg || h == _lastExternalForegroundHwnd);
        IntPtr targetHwnd = activeMatch != IntPtr.Zero ? activeMatch : item.PrimaryHwnd;

        if (!Win32Native.IsWindow(targetHwnd))
        {
            RefreshRunningWindows();
            return;
        }

        bool isMinimized = Win32Native.IsIconic(targetHwnd);
        bool isCurrentlyForeground = targetHwnd == currentFg;

        if (isMinimized)
        {
            await _magicLamp.RestoreWithMagicLampAsync(targetHwnd, iconScreenPixels, item.Title, item.Icon);
            _lastExternalForegroundHwnd = targetHwnd;
        }
        else if (isCurrentlyForeground)
        {
            await _magicLamp.MinimizeWithMagicLampAsync(targetHwnd, iconScreenPixels);
            if (_lastExternalForegroundHwnd == targetHwnd)
                _lastExternalForegroundHwnd = IntPtr.Zero;
        }
        else
        {
            WindowEnumerator.ActivateWindow(targetHwnd);
            _lastExternalForegroundHwnd = targetHwnd;
        }

        RefreshRunningWindows();
    }

    public void LaunchItem(DockItem item)
    {
        if (string.IsNullOrWhiteSpace(item.ExecutablePath))
            return;

        try
        {
            var psi = new ProcessStartInfo
            {
                FileName = item.ExecutablePath,
                Arguments = item.Arguments ?? string.Empty,
                UseShellExecute = true
            };

            if (!string.IsNullOrWhiteSpace(item.WorkingDirectory) && Directory.Exists(item.WorkingDirectory))
                psi.WorkingDirectory = item.WorkingDirectory;

            Process.Start(psi);
        }
        catch
        {
            // Ignore failed launches (e.g., deleted exe or cancelled UAC)
        }
    }

    public void CloseItemWindows(DockItem item)
    {
        foreach (var hwnd in item.WindowHandles.ToList())
        {
            WindowEnumerator.CloseWindow(hwnd);
        }
    }

    public void TogglePin(DockItem item)
    {
        if (item.IsSeparator || string.IsNullOrWhiteSpace(item.ExecutablePath))
            return;

        if (item.IsPinned)
        {
            string norm = NormalizePath(item.ExecutablePath);
            _settings.Update(s =>
            {
                s.PinnedApps.RemoveAll(p => string.Equals(NormalizePath(p.ExecutablePath), norm, StringComparison.OrdinalIgnoreCase));
            });
            item.IsPinned = false;
            RebuildFromSettings();
        }
        else
        {
            PinExecutable(item.ExecutablePath, item.Title, item.Arguments, item.WorkingDirectory, item.IconPath);
        }
    }

    public bool TryPinDroppedFile(string filePath)
    {
        if (string.IsNullOrWhiteSpace(filePath) || !File.Exists(filePath))
            return false;

        string ext = Path.GetExtension(filePath).ToLowerInvariant();
        if (ext == ".lnk")
        {
            var resolved = IconExtractor.ResolveShortcut(filePath);
            if (resolved == null || string.IsNullOrWhiteSpace(resolved.TargetPath))
                return false;

            PinExecutable(
                resolved.TargetPath,
                resolved.DisplayName,
                resolved.Arguments,
                resolved.WorkingDirectory,
                resolved.IconPath);
            return true;
        }

        if (ext == ".exe")
        {
            string name = WindowEnumerator.GetFriendlyAppName(filePath, Path.GetFileNameWithoutExtension(filePath));
            PinExecutable(filePath, name, string.Empty, Path.GetDirectoryName(filePath) ?? string.Empty, filePath);
            return true;
        }

        return false;
    }

    private void PinExecutable(string exePath, string name, string args, string workDir, string iconPath)
    {
        string norm = NormalizePath(exePath);
        if (string.IsNullOrEmpty(norm))
            return;

        bool alreadyPinned = _settings.Current.PinnedApps
            .Any(p => string.Equals(NormalizePath(p.ExecutablePath), norm, StringComparison.OrdinalIgnoreCase));

        if (!alreadyPinned)
        {
            _settings.Update(s =>
            {
                s.PinnedApps.Add(new PinnedAppEntry
                {
                    Name = name,
                    ExecutablePath = exePath,
                    Arguments = args,
                    WorkingDirectory = workDir,
                    IconPath = iconPath
                });
            });
            RebuildFromSettings();
        }
    }

    private ImageSource ResolveIcon(string? iconPath, string? exePath, IntPtr hwnd)
    {
        ImageSource? icon = null;

        if (!string.IsNullOrWhiteSpace(iconPath))
            icon = IconExtractor.GetIconForFile(iconPath);

        if (icon == null && !string.IsNullOrWhiteSpace(exePath))
            icon = IconExtractor.GetIconForFile(exePath);

        if (icon == null && hwnd != IntPtr.Zero)
            icon = IconExtractor.GetIconForWindow(hwnd, exePath);

        return icon ?? _fallbackIcon;
    }

    private static string NormalizePath(string? path)
    {
        if (string.IsNullOrWhiteSpace(path)) return string.Empty;
        try
        {
            return Path.GetFullPath(Environment.ExpandEnvironmentVariables(path.Trim()));
        }
        catch
        {
            return path.Trim();
        }
    }

    private static string NormalizeAppId(string? exePath, string fallbackName)
    {
        string norm = NormalizePath(exePath);
        return string.IsNullOrEmpty(norm) ? $"pinned:{fallbackName}" : norm;
    }

    private static ImageSource CreateFallbackAppIcon()
    {
        var dv = new DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            var bg = new LinearGradientBrush(
                Color.FromRgb(64, 128, 255),
                Color.FromRgb(124, 92, 255),
                45);
            dc.DrawRoundedRectangle(bg, null, new Rect(4, 4, 56, 56), 14, 14);
            dc.DrawEllipse(new SolidColorBrush(Color.FromArgb(180, 255, 255, 255)), null, new Point(32, 32), 12, 12);
        }

        var rtb = new RenderTargetBitmap(64, 64, 96, 96, PixelFormats.Pbgra32);
        rtb.Render(dv);
        rtb.Freeze();
        return rtb;
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _refreshTimer.Stop();
    }
}
