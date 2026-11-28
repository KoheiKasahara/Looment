using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace Looment.Desktop;

internal sealed record DialogChoice(string Label, MessageBoxResult Result, string Style);

/// A confirmation dialog in the app's own look, replacing the system MessageBox
/// so questions keep the same type, colours and button wording as the rest of Looment.
internal static class ThemedDialog
{
    internal static MessageBoxResult Ask(Window owner, string title, string heading, IReadOnlyList<string> points,
        string tone, IReadOnlyList<DialogChoice> choices, MessageBoxResult cancelResult, MessageBoxResult focusResult)
    {
        MessageBoxResult result = cancelResult;
        var dialog = new Window
        {
            Owner = owner,
            Title = title,
            Icon = owner.Icon,
            Width = 520,
            SizeToContent = SizeToContent.Height,
            ResizeMode = ResizeMode.NoResize,
            WindowStartupLocation = WindowStartupLocation.CenterOwner,
            ShowInTaskbar = false,
            FontFamily = owner.FontFamily,
            FontSize = owner.FontSize,
            Language = owner.Language,
            UseLayoutRounding = true,
            SnapsToDevicePixels = true
        };
        dialog.Resources.MergedDictionaries.Add(new ResourceDictionary
        {
            Source = new Uri("/Looment.Desktop;component/Theme.xaml", UriKind.Relative)
        });
        dialog.Background = (Brush)dialog.FindResource("Paper");
        WindowTheme.Apply(dialog);

        bool caution = tone is "warning" or "danger";
        var badge = new Border
        {
            Width = 40,
            Height = 40,
            CornerRadius = new CornerRadius(20),
            Background = (Brush)dialog.FindResource(caution ? "SoftDanger" : "SoftMoss"),
            VerticalAlignment = VerticalAlignment.Top,
            Margin = new Thickness(0, 0, 14, 0),
            Child = new Viewbox
            {
                Width = 20,
                Height = 20,
                Child = new System.Windows.Shapes.Path
                {
                    Style = (Style)dialog.FindResource("IconPath"),
                    Data = (Geometry)dialog.FindResource(caution ? "IconAlert" : "IconHelp"),
                    Stroke = (Brush)dialog.FindResource(caution ? "DangerInk" : "Moss")
                }
            }
        };
        var text = new StackPanel();
        text.Children.Add(new TextBlock
        {
            Text = heading,
            FontSize = 16,
            FontWeight = FontWeights.SemiBold,
            TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(0, 8, 0, 10)
        });
        foreach (string point in points)
        {
            var row = new Grid { Margin = new Thickness(0, 0, 0, 6) };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            row.ColumnDefinitions.Add(new ColumnDefinition());
            row.Children.Add(new Border
            {
                Width = 5,
                Height = 5,
                CornerRadius = new CornerRadius(2.5),
                Background = (Brush)dialog.FindResource("LineHover"),
                Margin = new Thickness(1, 8, 9, 0),
                VerticalAlignment = VerticalAlignment.Top
            });
            var line = new TextBlock { Text = point, Style = (Style)dialog.FindResource("Body") };
            Grid.SetColumn(line, 1);
            row.Children.Add(line);
            text.Children.Add(row);
        }
        var header = new Grid { Margin = new Thickness(24, 22, 24, 14) };
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        header.ColumnDefinitions.Add(new ColumnDefinition());
        header.Children.Add(badge);
        Grid.SetColumn(text, 1);
        header.Children.Add(text);

        var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
        Button? focus = null;
        foreach (DialogChoice choice in choices)
        {
            var button = new Button
            {
                Content = choice.Label,
                Style = (Style)(choice.Style == "Button" ? dialog.FindResource(typeof(Button)) : dialog.FindResource(choice.Style)),
                Margin = new Thickness(8, 0, 0, 0),
                MinWidth = 96,
                IsCancel = choice.Result == cancelResult
            };
            button.Click += (_, _) =>
            {
                result = choice.Result;
                dialog.DialogResult = true;
            };
            if (choice.Result == focusResult)
            {
                focus = button;
                button.IsDefault = true;
            }
            buttons.Children.Add(button);
        }
        var footer = new Border
        {
            Background = (Brush)dialog.FindResource("SurfaceSubtle"),
            BorderBrush = (Brush)dialog.FindResource("Line"),
            BorderThickness = new Thickness(0, 1, 0, 0),
            Padding = new Thickness(24, 14, 24, 14),
            Child = buttons
        };
        var root = new DockPanel();
        DockPanel.SetDock(footer, Dock.Bottom);
        root.Children.Add(footer);
        root.Children.Add(header);
        dialog.Content = root;
        dialog.KeyDown += (_, args) =>
        {
            if (args.Key == Key.Escape)
            {
                result = cancelResult;
                dialog.Close();
            }
        };
        dialog.Loaded += (_, _) =>
        {
            focus?.Focus();
            Motion.Pop(root);
        };
        dialog.ShowDialog();
        return result;
    }
}
