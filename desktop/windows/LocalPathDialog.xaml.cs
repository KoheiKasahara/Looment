using System.IO;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;

namespace Momentia.Desktop;

internal sealed record KnownFolderChoice(string Label, string Directory);

public partial class LocalPathDialog : UserControl
{
    private readonly bool _output;
    private readonly bool _confirming;
    private readonly TaskCompletionSource<bool> _completion = new(TaskCreationOptions.RunContinuationsAsynchronously);
    internal Task<bool> Completion => _completion.Task;
    internal string Title => Heading.Text;
    internal string? ChosenPath { get; private set; }

    internal LocalPathDialog(string title, string guidance,
        bool output, IReadOnlyList<KnownFolderChoice>? choices,
        string accept = "この場所を使う", string cancel = "キャンセル")
    {
        _output = output;
        _confirming = choices is null;
        InitializeComponent();
        Heading.Text = title;
        AutomationProperties.SetName(this, title);
        DialogGuidance.Text = guidance;
        AcceptPath.Content = accept;
        CancelDialog.Content = cancel;
        if (_confirming)
        {
            PathFields.Visibility = Visibility.Collapsed;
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

    internal void Cancel() => _completion.TrySetResult(false);

    private void CancelClicked(object sender, RoutedEventArgs args) => Cancel();

    private void OnDialogKey(object sender, KeyEventArgs args)
    {
        if (args.Key == Key.Tab && Keyboard.Modifiers is ModifierKeys.None or ModifierKeys.Shift)
        {
            args.Handled = true;
            MoveFocusInPanel(Keyboard.Modifiers == ModifierKeys.Shift);
        }
        else if (args.Key == Key.Escape)
        {
            args.Handled = true;
            Cancel();
        }
        else if (args.Key == Key.Enter)
        {
            args.Handled = true;
            if (CancelDialog.IsKeyboardFocusWithin)
            {
                Cancel();
            }
            else if (AcceptPath.IsEnabled)
            {
                Complete();
            }
        }
    }

    private void MoveFocusInPanel(bool backward)
    {
        Control[] controls = [SuggestedPaths, PathText, AcceptPath, CancelDialog];
        Control[] available = controls.Where(control => control.IsVisible && control.IsEnabled).ToArray();
        int current = Array.FindIndex(available, control => control.IsKeyboardFocusWithin);
        int next = current < 0 ? 0 : (current + (backward ? -1 : 1) + available.Length) % available.Length;
        available[next].Focus();
    }

    private void Accept(object sender, RoutedEventArgs args) => Complete();

    private void Complete()
    {
        if (_confirming)
        {
            _completion.TrySetResult(true);
        }
        else if (LocalPathInput.TryNormalize(PathText.Text, _output, out string? path))
        {
            ChosenPath = path;
            _completion.TrySetResult(true);
        }
    }
}
