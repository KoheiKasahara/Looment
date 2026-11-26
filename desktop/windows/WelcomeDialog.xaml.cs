using System.Windows;
using System.Windows.Input;

namespace Looment.Desktop;

public partial class WelcomeDialog : Window
{
    internal bool DontShowAgain => DontShowAgainCheck.IsChecked == true;
    internal bool SimpleMode => SimpleModeRadio.IsChecked == true;

    internal WelcomeDialog(Window owner, bool hideOnStartup, bool isStartup, bool simpleMode = false)
    {
        Owner = owner;
        InitializeComponent();
        Icon = owner.Icon;
        DontShowAgainCheck.IsChecked = hideOnStartup;
        SimpleModeRadio.IsChecked = simpleMode;
        DetailedModeRadio.IsChecked = !simpleMode;
        StartButton.Content = isStartup ? "はじめる" : "閉じる";
        FitToWorkArea();
    }

    private void FitToWorkArea()
    {
        Rect area = SystemParameters.WorkArea;
        if (area.Width <= 0 || area.Height <= 0)
        {
            return;
        }
        Width = Math.Min(Width, Math.Max(480, area.Width - 40));
        MaxHeight = Math.Min(MaxHeight, Math.Max(420, area.Height - 40));
    }

    private void CloseClicked(object sender, RoutedEventArgs args)
    {
        DialogResult = true;
    }

    private void OnDialogKey(object sender, KeyEventArgs args)
    {
        if (args.Key == Key.Escape)
        {
            args.Handled = true;
            Close();
        }
    }
}
