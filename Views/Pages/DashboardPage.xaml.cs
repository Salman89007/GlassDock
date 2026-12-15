using System.Windows;
using System.Windows.Controls;
using GlassDock.ViewModels;

namespace GlassDock.Views.Pages;

public partial class DashboardPage : UserControl
{
    private readonly MainViewModel _vm;

    public DashboardPage(MainViewModel vm)
    {
        InitializeComponent();
        _vm = vm;
        DataContext = vm;
    }

    private async void OnTestMagicLampClick(object sender, RoutedEventArgs e)
    {
        await _vm.TestMagicLampAsync();
    }

    private void OnReloadDockClick(object sender, RoutedEventArgs e)
    {
        _vm.ReloadDock();
    }
}
