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
        WindowTheme.Apply(this);
        Loaded += (_, _) => RevealCards();
    }

    /// Feature cards arrive one after another instead of all at once.
    private void RevealCards()
    {
        FrameworkElement[] sequence = [FeatureLocal, FeatureSelect, FeatureEffects, FeatureExport, ModeCard, TipsCard];
        for (int index = 0; index < sequence.Length; index++)
        {
            FrameworkElement card = sequence[index];
            card.Opacity = 0;
            int delay = 60 + index * 55;
            var timer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(delay) };
            timer.Tick += (_, _) =>
            {
                timer.Stop();
                card.Opacity = 1;
                Motion.Enter(card, rise: 8);
            };
            timer.Start();
        }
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
