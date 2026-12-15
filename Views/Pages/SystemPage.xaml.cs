using System.Windows;
using System.Windows.Controls;
using GlassDock.ViewModels;

namespace GlassDock.Views.Pages;

public partial class SystemPage : UserControl
{
    private readonly MainViewModel _vm;

    public SystemPage(MainViewModel vm)
    {
        InitializeComponent();
        _vm = vm;
        DataContext = vm;
    }

    private void OnOpenGitHubClick(object sender, RoutedEventArgs e)
    {
        _vm.OpenUrl("https://github.com/Salman89007/GlassDock");
    }

    private void OnOpenReleasesClick(object sender, RoutedEventArgs e)
    {
        _vm.OpenUrl("https://github.com/Salman89007/GlassDock/releases");
    }

    private void OnOpenConfigFolderClick(object sender, RoutedEventArgs e)
    {
        _vm.OpenConfigFolder();
    }

    private void OnResetDefaultsClick(object sender, RoutedEventArgs e)
    {
        _vm.ResetDefaults();
    }
}
