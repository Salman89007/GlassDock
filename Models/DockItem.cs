using System.ComponentModel;
using System.Runtime.CompilerServices;
using System.Windows.Media;

namespace GlassDock.Models;

public enum DockItemKind
{
    Application,
    Separator,
    DownloadsFolder,
    StudioShortcut,
    RecycleBin
}

/// <summary>
/// Represents an icon slot on the Floating Dock.
/// Layout dimensions (BaseSize) stay constant during hover; all magnification, horizontal neighbor push,
/// vertical lift, and launch bounce are driven strictly via GPU RenderTransform properties.
/// </summary>
public sealed class DockItem : INotifyPropertyChanged
{
    private string _title = string.Empty;
    private string _executablePath = string.Empty;
    private string _arguments = string.Empty;
    private string _workingDirectory = string.Empty;
    private string _iconPath = string.Empty;
    private ImageSource? _icon;
    private bool _isPinned;
    private bool _isRunning;
    private bool _isActive;
    private bool _isMinimized;
    private bool _isSeparator;

    // Layout properties (only change when user edits settings in Dock Studio, NEVER on hover)
    private double _baseSize = 50.0;
    private double _halfSpacing = 4.0;

    // GPU RenderTransform-only animation state (mutated at 60-120+ FPS with zero WPF layout passes)
    private double _renderScale = 1.0;
    private double _renderOffsetX;
    private double _renderOffsetY;

    // Internal spring simulation fields (accessed directly by DockWindow's render loop)
    internal double TargetScale = 1.0;
    internal double TargetOffsetX;
    internal double TargetLift;
    internal double CurrentLift;
    internal double BouncePhase = -1.0; // >= 0 while playing launch bounce

    public string Id { get; init; } = string.Empty;

    public DockItemKind Kind { get; init; } = DockItemKind.Application;

    public bool IsUtility => Kind is DockItemKind.DownloadsFolder or DockItemKind.StudioShortcut or DockItemKind.RecycleBin;

    public bool IsSeparator
    {
        get => _isSeparator;
        set => SetField(ref _isSeparator, value);
    }

    public string Title
    {
        get => _title;
        set => SetField(ref _title, value);
    }

    public string ExecutablePath
    {
        get => _executablePath;
        set => SetField(ref _executablePath, value);
    }

    public string Arguments
    {
        get => _arguments;
        set => SetField(ref _arguments, value);
    }

    public string WorkingDirectory
    {
        get => _workingDirectory;
        set => SetField(ref _workingDirectory, value);
    }

    public string IconPath
    {
        get => _iconPath;
        set => SetField(ref _iconPath, value);
    }

    public ImageSource? Icon
    {
        get => _icon;
        set => SetField(ref _icon, value);
    }

    public bool IsPinned
    {
        get => _isPinned;
        set => SetField(ref _isPinned, value);
    }

    public bool IsRunning
    {
        get => _isRunning;
        set
        {
            if (SetField(ref _isRunning, value))
            {
                OnPropertyChanged(nameof(IndicatorWidth));
                OnPropertyChanged(nameof(IndicatorOpacity));
            }
        }
    }

    public bool IsActive
    {
        get => _isActive;
        set
        {
            if (SetField(ref _isActive, value))
            {
                OnPropertyChanged(nameof(IndicatorWidth));
            }
        }
    }

    public bool IsMinimized
    {
        get => _isMinimized;
        set => SetField(ref _isMinimized, value);
    }

    public double BaseSize
    {
        get => _baseSize;
        set => SetField(ref _baseSize, value);
    }

    public double HalfSpacing
    {
        get => _halfSpacing;
        set
        {
            if (SetField(ref _halfSpacing, value))
                OnPropertyChanged(nameof(ItemMargin));
        }
    }

    public System.Windows.Thickness ItemMargin => new(_halfSpacing, 0, _halfSpacing, 0);

    public double RenderScale
    {
        get => _renderScale;
        set => SetField(ref _renderScale, value);
    }

    public double RenderOffsetX
    {
        get => _renderOffsetX;
        set => SetField(ref _renderOffsetX, value);
    }

    public double RenderOffsetY
    {
        get => _renderOffsetY;
        set => SetField(ref _renderOffsetY, value);
    }

    public double IndicatorWidth => IsActive ? 14.0 : 5.0;
    public double IndicatorOpacity => IsRunning ? (IsActive ? 1.0 : 0.72) : 0.0;

    public List<IntPtr> WindowHandles { get; } = new();

    public IntPtr PrimaryHwnd => WindowHandles.Count > 0 ? WindowHandles[0] : IntPtr.Zero;

    public event PropertyChangedEventHandler? PropertyChanged;

    private bool SetField<T>(ref T field, T value, [CallerMemberName] string? name = null)
    {
        if (EqualityComparer<T>.Default.Equals(field, value))
            return false;
        field = value;
        OnPropertyChanged(name);
        return true;
    }

    private void OnPropertyChanged([CallerMemberName] string? name = null) =>
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}
