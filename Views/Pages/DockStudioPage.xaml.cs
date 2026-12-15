using System.Windows;
using System.Windows.Controls;
using GlassDock.ViewModels;

namespace GlassDock.Views.Pages;

public partial class DockStudioPage : UserControl
{
    private readonly MainViewModel _vm;

    public DockStudioPage(MainViewModel vm)
    {
        InitializeComponent();
        _vm = vm;
        DataContext = vm;
    }

    private void OnAddPinnedAppClick(object sender, RoutedEventArgs e)
    {
        _vm.AddPinnedAppViaDialog();
    }

    private void OnMoveUpClick(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: int idx })
            _vm.MovePinnedAppUp(idx);
    }

    private void OnMoveDownClick(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: int idx })
            _vm.MovePinnedAppDown(idx);
    }

    private void OnRemoveClick(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: int idx })
            _vm.RemovePinnedApp(idx);
    }
}
