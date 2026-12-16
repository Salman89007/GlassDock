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
    private readonly DispatcherTimer _windowPollTimer;
    private readonly ImageSource _fallbackIcon;

    private IntPtr _lastExternalForegroundHwnd = IntPtr.Zero;
    private DateTime _lastRecycleCheckUtc = DateTime.MinValue;
    private bool? _lastRecycleBinFull;
    private bool _disposed;

    public ObservableCollection<DockItem> Items { get; } = new();

    public int RunningAppsCount => Items.Count(i => !i.IsSeparator && !i.IsUtility && i.IsRunning);
    public int PinnedAppsCount => _settings.Current.PinnedApps.Count;

    public event Action? ItemsLayoutChanged;
    public event Action? OpenStudioRequested;

    public DockAppService(SettingsService settings, MagicLampService magicLamp)
    {
        _settings = settings;
        _magicLamp = magicLamp;
        _fallbackIcon = CreateFallbackAppIcon();

        _windowPollTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(550)
        };
        _windowPollTimer.Tick += (_, _) => RefreshRunningWindows();

        RebuildFromSettings();
        _settings.SettingsChanged += OnSettingsChanged;
        _windowPollTimer.Start();
    }

    private void OnSettingsChanged(AppSettings s)
    {
        if (_disposed) return;
        Application.Current?.Dispatcher.InvokeAsync(() =>
        {
            if (_disposed) return;
            if (SyncUtilityShelf(s.DockIconSize, s.DockIconSpacing * 0.5))
                ItemsLayoutChanged?.Invoke();
        });
    }

    public void Reload()
    {
        IconExtractor.ClearCache();
        RebuildFromSettings();
        RefreshRunningWindows();
    }

    public void ApplyItemBaseMetrics(double baseSize, double spacing)
    {
        double halfSpacing = spacing * 0.5;
        foreach (var item in Items)
        {
            item.BaseSize = baseSize;
            item.HalfSpacing = halfSpacing;
        }
    }

    public void RebuildFromSettings()
    {
        double baseSize = _settings.Current.DockIconSize;
        double halfSpacing = _settings.Current.DockIconSpacing * 0.5;

        var existingById = new Dictionary<string, DockItem>(StringComparer.OrdinalIgnoreCase);
        foreach (var existingItem in Items)
        {
            if (!existingItem.IsSeparator && !existingItem.IsUtility && !string.IsNullOrEmpty(existingItem.Id))
                existingById.TryAdd(existingItem.Id, existingItem);
        }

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
                existing.BaseSize = baseSize;
                existing.HalfSpacing = halfSpacing;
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
                    BaseSize = baseSize,
                    HalfSpacing = halfSpacing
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
        double halfSpacing = _settings.Current.DockIconSpacing * 0.5;

        var matchedKeys = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var item in Items.Where(i => i.IsPinned))
        {
            string key = NormalizePath(item.ExecutablePath);
            string? matchedGroupKey = FindMatchingRunningGroupKey(key, grouped, matchedKeys);
            if (matchedGroupKey != null && grouped.TryGetValue(matchedGroupKey, out var wins))
            {
                matchedKeys.Add(matchedGroupKey);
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

        var existingUnpinned = new Dictionary<string, DockItem>(StringComparer.OrdinalIgnoreCase);
        foreach (var unpinnedItem in Items)
        {
            if (!unpinnedItem.IsPinned && !unpinnedItem.IsSeparator && !unpinnedItem.IsUtility && !string.IsNullOrEmpty(unpinnedItem.Id))
                existingUnpinned.TryAdd(unpinnedItem.Id, unpinnedItem);
        }

        for (int i = Items.Count - 1; i >= 0; i--)
        {
            var item = Items[i];
            if (!item.IsPinned && !item.IsSeparator && !item.IsUtility && !grouped.ContainsKey(item.Id))
            {
                Items.RemoveAt(i);
                structureChanged = true;
            }
        }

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
                    Kind = DockItemKind.Application,
                    Title = WindowEnumerator.GetFriendlyAppName(first.ExecutablePath, first.Title),
                    ExecutablePath = first.ExecutablePath,
                    Icon = ResolveIcon(null, first.ExecutablePath, first.Hwnd),
                    IsPinned = false,
                    BaseSize = baseSize,
                    HalfSpacing = halfSpacing
                };
                UpdateItemFromWindows(item, wins);
                int insertPos = FindUtilityShelfStartIndex();
                Items.Insert(insertPos, item);
                structureChanged = true;
            }
        }

        bool hasPinned = Items.Any(i => i.IsPinned && !i.IsUtility);
        bool hasUnpinned = Items.Any(i => !i.IsPinned && !i.IsSeparator && !i.IsUtility);
        var separator = Items.FirstOrDefault(i => i.IsSeparator && i.Id == "__separator__");

        if (hasPinned && hasUnpinned)
        {
            int targetIndex = Items.TakeWhile(i => i.IsPinned && !i.IsUtility).Count();
            if (separator == null)
            {
                Items.Insert(targetIndex, new DockItem { Id = "__separator__", Kind = DockItemKind.Separator, IsSeparator = true });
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

        if (SyncUtilityShelf(baseSize, halfSpacing))
            structureChanged = true;

        RefreshRecycleBinStateIfDue();

        if (structureChanged)
            ItemsLayoutChanged?.Invoke();
    }

    private int FindUtilityShelfStartIndex()
    {
        for (int i = 0; i < Items.Count; i++)
        {
            if (Items[i].Id == "__utility_separator__" || Items[i].IsUtility)
                return i;
        }
        return Items.Count;
    }

    private bool SyncUtilityShelf(double baseSize, double halfSpacing)
    {
        bool changed = false;
        bool wantShelf = _settings.Current.DockShowUtilityShelf;

        if (!wantShelf)
        {
            for (int i = Items.Count - 1; i >= 0; i--)
            {
                if (Items[i].Id == "__utility_separator__" || Items[i].IsUtility)
                {
                    Items.RemoveAt(i);
                    changed = true;
                }
            }
            return changed;
        }

        bool hasUtilitySep = Items.Any(i => i.Id == "__utility_separator__");
        bool hasDownloads = Items.Any(i => i.Kind == DockItemKind.DownloadsFolder);
        bool hasStudio = Items.Any(i => i.Kind == DockItemKind.StudioShortcut);
        bool hasTrash = Items.Any(i => i.Kind == DockItemKind.RecycleBin);

        if (!hasUtilitySep)
        {
            Items.Add(new DockItem
            {
                Id = "__utility_separator__",
                Kind = DockItemKind.Separator,
                IsSeparator = true
            });
            changed = true;
        }

        if (!hasDownloads)
        {
            string downloadsPath = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
                "Downloads");
            Items.Add(new DockItem
            {
                Id = "__utility_downloads__",
                Kind = DockItemKind.DownloadsFolder,
                Title = "Downloads",
                ExecutablePath = downloadsPath,
                Icon = IconExtractor.GetIconForFile(downloadsPath) ?? _fallbackIcon,
                BaseSize = baseSize,
                HalfSpacing = halfSpacing
            });
            changed = true;
        }

        if (!hasStudio)
        {
            Items.Add(new DockItem
            {
                Id = "__utility_studio__",
                Kind = DockItemKind.StudioShortcut,
                Title = "GlassDock Studio",
                Icon = LoadStudioAppIcon() ?? _fallbackIcon,
                BaseSize = baseSize,
                HalfSpacing = halfSpacing
            });
            changed = true;
        }

        if (!hasTrash)
        {
            bool isFull = IconExtractor.GetRecycleBinItemCount() > 0;
            _lastRecycleBinFull = isFull;
            _lastRecycleCheckUtc = DateTime.UtcNow;

            Items.Add(new DockItem
            {
                Id = "__utility_trash__",
                Kind = DockItemKind.RecycleBin,
                Title = isFull ? "Recycle Bin (Items Inside)" : "Recycle Bin",
                Icon = IconExtractor.GetStockIcon(isFull ? Win32Native.SIID_RECYCLERFULL : Win32Native.SIID_RECYCLER) ?? _fallbackIcon,
                BaseSize = baseSize,
                HalfSpacing = halfSpacing
            });
            changed = true;
        }

        return changed;
    }

    private void RefreshRecycleBinStateIfDue(bool force = false)
    {
        if (!_settings.Current.DockShowUtilityShelf)
            return;

        if (!force && (DateTime.UtcNow - _lastRecycleCheckUtc).TotalSeconds < 2.5)
            return;

        _lastRecycleCheckUtc = DateTime.UtcNow;
        var trashItem = Items.FirstOrDefault(i => i.Kind == DockItemKind.RecycleBin);
        if (trashItem == null)
            return;

        long count = IconExtractor.GetRecycleBinItemCount();
        bool isFull = count > 0;
        if (_lastRecycleBinFull != isFull || force)
        {
            _lastRecycleBinFull = isFull;
            trashItem.Title = isFull ? $"Recycle Bin ({count} {(count == 1 ? "item" : "items")})" : "Recycle Bin";
            trashItem.Icon = IconExtractor.GetStockIcon(isFull ? Win32Native.SIID_RECYCLERFULL : Win32Native.SIID_RECYCLER) ?? _fallbackIcon;
        }
    }

    public void EmptyRecycleBinNow()
    {
        IconExtractor.EmptyRecycleBin();
        RefreshRecycleBinStateIfDue(force: true);
    }

    public void OpenRecycleBin()
    {
        try
        {
            Process.Start(new ProcessStartInfo("explorer.exe", "shell:RecycleBinFolder") { UseShellExecute = true });
        }
        catch { }
    }

    public void OpenDownloadsFolder()
    {
        try
        {
            string downloads = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
                "Downloads");
            if (!Directory.Exists(downloads))
                downloads = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            Process.Start(new ProcessStartInfo(downloads) { UseShellExecute = true });
        }
        catch { }
    }

    private static ImageSource? LoadStudioAppIcon()
    {
        try
        {
            var bmp = new BitmapImage();
            bmp.BeginInit();
            bmp.UriSource = new Uri("pack://application:,,,/Assets/GlassDock.ico", UriKind.Absolute);
            bmp.CacheOption = BitmapCacheOption.OnLoad;
            bmp.DecodePixelWidth = 96;
            bmp.EndInit();
            bmp.Freeze();
            return bmp;
        }
        catch
        {
            return null;
        }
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

        if (item.Kind == DockItemKind.DownloadsFolder)
        {
            OpenDownloadsFolder();
            return;
        }
        if (item.Kind == DockItemKind.StudioShortcut)
        {
            OpenStudioRequested?.Invoke();
            return;
        }
        if (item.Kind == DockItemKind.RecycleBin)
        {
            OpenRecycleBin();
            return;
        }

        if (!item.IsRunning || item.PrimaryHwnd == IntPtr.Zero)
        {
            LaunchItem(item);
            return;
        }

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

    public async Task RestoreSpecificWindowAsync(IntPtr hwnd, Rect iconScreenPixels, string appTitle, ImageSource? appIcon)
    {
        if (hwnd == IntPtr.Zero || !Win32Native.IsWindow(hwnd))
            return;

        await _magicLamp.RestoreWithMagicLampAsync(hwnd, iconScreenPixels, appTitle, appIcon);
        _lastExternalForegroundHwnd = hwnd;
        RefreshRunningWindows();
    }

    private static string? FindMatchingRunningGroupKey(
        string pinnedNormalizedPath,
        Dictionary<string, List<RunningWindowInfo>> grouped,
        HashSet<string> alreadyMatched)
    {
        if (string.IsNullOrEmpty(pinnedNormalizedPath))
            return null;

        if (!alreadyMatched.Contains(pinnedNormalizedPath) && grouped.ContainsKey(pinnedNormalizedPath))
            return pinnedNormalizedPath;

        // Match WindowsApps execution aliases (e.g. wt.exe -> WindowsTerminal.exe) or updated versioned paths
        string pinnedFileName = Path.GetFileNameWithoutExtension(pinnedNormalizedPath);
        if (string.IsNullOrEmpty(pinnedFileName))
            return null;

        string? aliasFileName = pinnedFileName.ToLowerInvariant() switch
        {
            "wt" => "windowsterminal",
            "windowsterminal" => "wt",
            _ => null
        };

        foreach (string groupKey in grouped.Keys)
        {
            if (alreadyMatched.Contains(groupKey) || groupKey.StartsWith("hwnd:", StringComparison.OrdinalIgnoreCase))
                continue;

            string runningFileName = Path.GetFileNameWithoutExtension(groupKey);
            if (string.Equals(runningFileName, pinnedFileName, StringComparison.OrdinalIgnoreCase) ||
                (aliasFileName != null && string.Equals(runningFileName, aliasFileName, StringComparison.OrdinalIgnoreCase)))
            {
                return groupKey;
            }
        }

        return null;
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
            // Ignore launch failures
        }
    }

    public void CloseItemWindows(DockItem item)
    {
        foreach (var hwnd in item.WindowHandles.ToList())
            WindowEnumerator.CloseWindow(hwnd);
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

    public void RemovePinnedAppAt(int index)
    {
        if (index < 0 || index >= _settings.Current.PinnedApps.Count)
            return;

        _settings.Update(s => s.PinnedApps.RemoveAt(index));
        RebuildFromSettings();
    }

    public void MovePinnedApp(int oldIndex, int newIndex)
    {
        int count = _settings.Current.PinnedApps.Count;
        if (oldIndex < 0 || oldIndex >= count || newIndex < 0 || newIndex >= count || oldIndex == newIndex)
            return;

        _settings.Update(s =>
        {
            var entry = s.PinnedApps[oldIndex];
            s.PinnedApps.RemoveAt(oldIndex);
            s.PinnedApps.Insert(newIndex, entry);
        });
        RebuildFromSettings();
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

    public ImageSource GetIconForEntry(PinnedAppEntry entry) =>
        ResolveIcon(entry.IconPath, entry.ExecutablePath, IntPtr.Zero);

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
        _settings.SettingsChanged -= OnSettingsChanged;
        _windowPollTimer.Stop();
    }
}
