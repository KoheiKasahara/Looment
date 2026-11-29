using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Windows;

namespace Looment.Desktop;

/// Version, author, licence and privacy facts. The two buttons that leave the app only
/// hand a target to Windows: the releases page to the default browser and the bundled
/// notices file to its default app. Looment itself makes no network request.
public partial class AboutDialog : Window
{
    private readonly string _appDirectory;
    private readonly Func<ProcessStartInfo, Process?> _start;

    internal AboutDialog(Window owner, string appDirectory, Func<ProcessStartInfo, Process?> start)
    {
        Owner = owner;
        _appDirectory = appDirectory;
        _start = start;
        InitializeComponent();
        Icon = owner.Icon;
        VersionText.Text = $"Looment v{ReleaseInfo.Version}";
        WindowTheme.Apply(this);
        Loaded += (_, _) =>
        {
            // Closing is the safe default: Enter on an untouched dialog never opens the browser.
            CloseButton.Focus();
            Motion.Pop(DialogRoot);
        };
    }

    private void CheckLatestClicked(object sender, RoutedEventArgs args)
    {
        try
        {
            _start(new ProcessStartInfo { FileName = ReleaseInfo.ReleasesUrl, UseShellExecute = true })?.Dispose();
            ShowStatus($"配布ページをブラウザで開きました。お使いの版は v{ReleaseInfo.Version} です。" +
                "新しい版があれば ZIP をダウンロードして入れ替えてください。");
        }
        catch (Exception error) when (error is Win32Exception or InvalidOperationException)
        {
            ShowStatus($"ブラウザを起動できませんでした。{ReleaseInfo.ReleasesUrl} を開いてください。", warning: true);
        }
    }

    private void OpenNoticesClicked(object sender, RoutedEventArgs args)
    {
        string path = ReleaseInfo.NoticesPath(_appDirectory);
        if (!File.Exists(path))
        {
            ShowStatus($"{ReleaseInfo.NoticesFileName} が見つかりません。開発用のビルドには含まれていません。" +
                "配布版の ZIP を展開したフォルダーから起動すると表示できます。", warning: true);
            return;
        }
        try
        {
            _start(new ProcessStartInfo { FileName = path, UseShellExecute = true })?.Dispose();
        }
        catch (Exception error) when (error is Win32Exception or InvalidOperationException)
        {
            ShowStatus($"{ReleaseInfo.NoticesFileName} を開けませんでした。Looment のフォルダーにあるこのファイルをメモ帳で開いてください。",
                warning: true);
        }
    }

    private void ShowStatus(string message, bool warning = false)
    {
        StatusText.Text = message;
        UiHints.SetTone(StatusBanner, warning ? "warning" : "success");
        if (StatusBanner.Visibility != Visibility.Visible)
        {
            StatusBanner.Visibility = Visibility.Visible;
            Motion.Enter(StatusBanner, rise: -6);
        }
        else
        {
            Motion.Refresh(StatusText);
        }
    }
}
