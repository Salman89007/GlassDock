using System.ComponentModel;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;
using GlassDock.Services;
using GlassDock.ViewModels;
using GlassDock.Views.Pages;
using Wpf.Ui.Appearance;
using Wpf.Ui.Controls;

namespace GlassDock.Views;

public partial class MainWindow : FluentWindow
{
    private readonly MainViewModel _vm;
    private readonly SettingsService _settings;
    private readonly DispatcherTimer _telemetryTimer;

    private readonly DashboardPage _dashboardPage;
    private readonly DockStudioPage _dockStudioPage;
    private readonly IslandStudioPage _islandStudioPage;
    private readonly AppearancePage _appearancePage;
    private readonly SystemPage _systemPage;

    private bool _allowRealClose;
    private string? _lastAppliedThemeKey;
    private string? _lastAppliedAccentHex;

    public MainWindow(MainViewModel viewModel, SettingsService settings)
    {
        InitializeComponent();

        _vm = viewModel;
        _settings = settings;
        DataContext = _vm;

        _dashboardPage = new DashboardPage(_vm);
        _dockStudioPage = new DockStudioPage(_vm);
        _islandStudioPage = new IslandStudioPage(_vm);
        _appearancePage = new AppearancePage(_vm);
        _systemPage = new SystemPage(_vm);

        PageHost.Content = _dashboardPage;

        _settings.SettingsChanged += OnSettingsChanged;
        ApplyFluentTheme(force: true);
        Loaded += (_, _) => ApplyFluentTheme(force: true);

        // Background telemetry sampler ONLY while Dashboard window is visible
        _telemetryTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(900)
        };
        _telemetryTimer.Tick += (_, _) =>
        {
            if (IsVisible)
                _vm.RefreshTelemetry();
        };

        IsVisibleChanged += (_, _) =>
        {
            if (IsVisible)
            {
                _vm.RefreshTelemetry();
                _telemetryTimer.Start();
            }
            else
            {
                _telemetryTimer.Stop();
            }
        };
    }

    public void ForceClose()
    {
        _allowRealClose = true;
        Close();
    }

    public void ShowAndActivate()
    {
        if (!IsVisible)
            Show();
        if (WindowState == WindowState.Minimized)
            WindowState = WindowState.Normal;
        Activate();
        _vm.RefreshTelemetry();
    }

    protected override void OnClosing(CancelEventArgs e)
    {
        if (!_allowRealClose)
        {
            // Hide to system tray cleanly so Dock & Dynamic Island stay running
            e.Cancel = true;
            Hide();
            return;
        }

        _telemetryTimer.Stop();
        _settings.SettingsChanged -= OnSettingsChanged;
        base.OnClosing(e);
    }

    private void OnSettingsChanged(Models.AppSettings s)
    {
        Dispatcher.InvokeAsync(() => ApplyFluentTheme(force: false));
    }

    private void ApplyFluentTheme(bool force = false)
    {
        try
        {
            bool isDark = ThemeHelper.ResolveIsDarkTheme(_settings.Current.GlassTheme);
            string themeKey = isDark ? "Dark" : "Light";
            string accentHex = _settings.Current.AccentTintHex ?? "#60A5FA";

            if (!force &&
                string.Equals(_lastAppliedThemeKey, themeKey, StringComparison.Ordinal) &&
                string.Equals(_lastAppliedAccentHex, accentHex, StringComparison.OrdinalIgnoreCase))
            {
                return;
            }

            _lastAppliedThemeKey = themeKey;
            _lastAppliedAccentHex = accentHex;

            var appTheme = isDark ? ApplicationTheme.Dark : ApplicationTheme.Light;

            // Update WPF-UI theme resources globally without applying Mica to transparent overlay windows.
            ApplicationThemeManager.Apply(appTheme, WindowBackdropType.None, updateAccent: false);

            var accent = ThemeHelper.ParseAccentColor(accentHex);
            ApplicationAccentColorManager.Apply(accent, appTheme);

            // Re-assert pure transparent layered DWM state on every non-MainWindow overlay (Dock, Island, Magic Lamp)
            if (Application.Current != null)
            {
                foreach (Window win in Application.Current.Windows)
                {
                    if (ReferenceEquals(win, this))
                        continue;

                    win.ClearValue(BackgroundProperty);
                    win.Background = null;
                    var hwnd = new System.Windows.Interop.WindowInteropHelper(win).Handle;
                    if (hwnd != IntPtr.Zero)
                    {
                        GlassDock.Native.WindowBlurHelper.SuppressDwmWindowFrameBorder(hwnd);
                        GlassDock.Native.WindowBlurHelper.DisableLegacyBlurBehind(hwnd);
                    }
                }
            }

            // Apply Mica backdrop strictly to this FluentWindow (Dashboard Studio) only.
            if (IsLoaded)
            {
                WindowBackdrop.ApplyBackdrop(this, WindowBackdropType.Mica);
            }
        }
        catch
        {
            // Fallback gracefully if DWM/registry accent queries are restricted
        }
    }

    private void OnNavSelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (PageHost == null || NavList.SelectedItem is not ListBoxItem item)
            return;

        UserControl nextPage = (item.Tag as string) switch
        {
            "dock" => _dockStudioPage,
            "island" => _islandStudioPage,
            "appearance" => _appearancePage,
            "system" => _systemPage,
            _ => _dashboardPage
        };

        if (ReferenceEquals(PageHost.Content, nextPage))
            return;

        PageHost.Opacity = 0;
        if (PageHost.RenderTransform is TranslateTransform slide)
            slide.Y = 8;
        PageHost.Content = nextPage;

        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        PageHost.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(190))
        {
            EasingFunction = ease
        });
        if (PageHost.RenderTransform is TranslateTransform translate)
            translate.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(8, 0, TimeSpan.FromMilliseconds(230))
            {
                EasingFunction = ease
            });
    }
}
