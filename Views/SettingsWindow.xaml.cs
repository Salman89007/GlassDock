using System.Windows;
using GlassDock.Native;
using GlassDock.Services;
using GlassDock.ViewModels;

namespace GlassDock.Views;

public partial class SettingsWindow : Window
{
    private readonly SettingsViewModel _vm;

    public SettingsWindow(SettingsService settings)
    {
        InitializeComponent();
        _vm = new SettingsViewModel(settings);
        DataContext = _vm;

        SourceInitialized += (_, _) =>
        {
            WindowBlurHelper.ApplyModernBackdrop(this, darkTheme: true, useAcrylic: true);
        };
    }

    public void RefreshState() => _vm.RefreshAll();

    private void OnResetDefaultsClick(object sender, RoutedEventArgs e)
    {
        _vm.ResetDefaults();
    }

    private void OnCloseClick(object sender, RoutedEventArgs e)
    {
        Close();
    }
}
