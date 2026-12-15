using System.ComponentModel;
using System.Runtime.CompilerServices;
using System.Windows.Media;

namespace GlassDock.Models;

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
    private double _currentSize = 50.0;
    private double _liftOffset;
    private double _bounceOffset;

    public string Id { get; init; } = string.Empty;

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

    public double CurrentSize
    {
        get => _currentSize;
        set => SetField(ref _currentSize, value);
    }

    public double LiftOffset
    {
        get => _liftOffset;
        set
        {
            if (SetField(ref _liftOffset, value))
            {
                OnPropertyChanged(nameof(TotalVerticalOffset));
            }
        }
    }

    public double BounceOffset
    {
        get => _bounceOffset;
        set
        {
            if (SetField(ref _bounceOffset, value))
            {
                OnPropertyChanged(nameof(TotalVerticalOffset));
            }
        }
    }

    public double TotalVerticalOffset => -(_liftOffset + _bounceOffset);

    public double IndicatorWidth => IsActive ? 14.0 : 5.0;
    public double IndicatorOpacity => IsRunning ? 1.0 : 0.0;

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
