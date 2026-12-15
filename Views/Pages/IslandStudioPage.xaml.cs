using System.Windows;
using System.Windows.Controls;
using GlassDock.ViewModels;

namespace GlassDock.Views.Pages;

public partial class IslandStudioPage : UserControl
{
    private readonly MainViewModel _vm;

    public IslandStudioPage(MainViewModel vm)
    {
        InitializeComponent();
        _vm = vm;
        DataContext = vm;
    }

    private void OnPreviewVolumeClick(object sender, RoutedEventArgs e)
    {
        _vm.PreviewIslandVolume();
    }

    private void OnPreviewBatteryClick(object sender, RoutedEventArgs e)
    {
        _vm.PreviewIslandBattery();
    }
}
