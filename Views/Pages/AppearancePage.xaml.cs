using System.Windows;
using System.Windows.Controls;
using GlassDock.ViewModels;

namespace GlassDock.Views.Pages;

public partial class AppearancePage : UserControl
{
    private readonly MainViewModel _vm;

    public AppearancePage(MainViewModel vm)
    {
        InitializeComponent();
        _vm = vm;
        DataContext = vm;
    }

    private void OnAccentSwatchClick(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: string hex })
            _vm.AccentTintHex = hex;
    }
}
