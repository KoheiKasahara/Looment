using System.IO;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;

namespace Momentia.Desktop;

internal sealed record KnownFolderChoice(string Label, string Directory);

public partial class LocalPathDialog : Window
{
    private readonly bool _output;
    private readonly bool _confirming;
    internal string? ChosenPath { get; private set; }

    internal LocalPathDialog(string title, string guidance,
        bool output, IReadOnlyList<KnownFolderChoice>? choices)
    {
        _output = output;
        _confirming = choices is null;
        InitializeComponent();
        Title = Heading.Text = title;
        DialogGuidance.Text = guidance;
        if (_confirming)
        {
            PathFields.Visibility = Visibility.Collapsed;
            AcceptPath.Content = "確認して続ける";
            AcceptPath.IsDefault = false;
            CancelDialog.IsDefault = true;
            Loaded += (_, _) => CancelDialog.Focus();
            return;
        }

        PathLabel.Content = output ? "MP4のフルパス" : "フォルダーのフルパス";
        AutomationProperties.SetName(PathText, (string)PathLabel.Content);
        var safe = new List<KnownFolderChoice>();
        foreach (KnownFolderChoice choice in choices!)
        {
            if (LocalPathInput.TryNormalize(choice.Directory, output: false, out string? folder) &&
                !safe.Any(item => item.Directory.Equals(folder, StringComparison.OrdinalIgnoreCase)))
            {
                safe.Add(choice with { Directory = folder! });
            }
        }
        SuggestionsPanel.Visibility = safe.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
        SuggestedPaths.ItemsSource = safe;
        UpdateValidity();
        Loaded += (_, _) => PathText.Focus();
    }

    private void SuggestionChanged(object sender, SelectionChangedEventArgs args)
    {
        if (SuggestedPaths.SelectedItem is KnownFolderChoice choice)
        {
            PathText.Text = _output ? Path.Combine(choice.Directory, "Momentia.mp4") : choice.Directory;
            PathText.CaretIndex = PathText.Text.Length;
        }
    }

    private void PathChanged(object sender, TextChangedEventArgs args)
    {
        if (AcceptPath is not null && !_confirming)
        {
            UpdateValidity();
        }
    }

    private void UpdateValidity()
    {
        AcceptPath.IsEnabled = LocalPathInput.TryNormalize(PathText.Text, _output, out _);
        PathAdvice.Text = AcceptPath.IsEnabled
            ? (_output ? "選択後に空き容量と同期の案内を確認できます。" : "選択後にこの場所を使うか確認できます。")
            : (_output ? @"ドライブ名から始まるMP4のフルパスを入力してください（例 C:\Video\Momentia.mp4）。"
                : @"ドライブ名から始まるフォルダーのフルパスを入力してください（例 C:\Video）。");
    }

    private void Accept(object sender, RoutedEventArgs args)
    {
        if (_confirming)
        {
            DialogResult = true;
        }
        else if (LocalPathInput.TryNormalize(PathText.Text, _output, out string? path))
        {
            ChosenPath = path;
            DialogResult = true;
        }
    }
}
