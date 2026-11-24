using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace Momentia.Desktop;

public partial class MainWindow
{
    private SourceRow? AnalysisSource() =>
        _view is not null && _job?.Running != true &&
        SourcesList.SelectedItem is SourceRow { Kind: "NativeLocal", MetadataOnly: true, Available: true, Pending: > 0 } source &&
        _localSources is { } state && CanEnroll(state.State) && state.SourceId == source.SourceId ? source : null;

    private void UpdateSourceAnalysisControls(bool active) =>
        AnalyzeSourceButton.IsEnabled = active && AnalysisSource() is not null;

    private async void AnalyzeSource(object sender, RoutedEventArgs args)
    {
        if (!AnalyzeSourceButton.IsEnabled || _currentScreen != Screen.Sources || AnalysisSource() is not SourceRow source)
        {
            return;
        }

        await RunAsync(async () =>
        {
            LocalSourceAnalysisProposal proposal = await CallAsync<LocalSourceAnalysisProposal>(
                "local_source_analysis_prepare", new { source.SourceId });
            if (proposal.SourceId != source.SourceId || !IsSourceUuid(proposal.ConfirmationId) ||
                proposal.EligibleCount is < 1 or > 512)
            {
                throw new HostFault("protocol_error");
            }

            if (!ConfirmSourceAnalysis(proposal.EligibleCount) || _closing)
            {
                ShowStatus("画像解析を取り消しました。");
                return;
            }

            JobInfo job;
            try
            {
                job = await CallAsync<JobInfo>("local_source_analysis_confirm", new { proposal.ConfirmationId });
            }
            catch (HostFault fault) when (fault.Code == "source_confirmation_invalid")
            {
                ShowStatus("解析の確認が無効になりました。画像解析をもう一度開いてください。", warning: true);
                return;
            }
            if (job.Action != "image_analysis" || job.Total != proposal.EligibleCount)
            {
                throw new HostFault("protocol_error");
            }
            SetJob(job, "scan");
            Navigate(Screen.Recovery);
        });
    }

    private bool ConfirmSourceAnalysis(uint count)
    {
        var dialog = new Window
        {
            Owner = this, Title = "画像解析の確認", Width = 460, SizeToContent = SizeToContent.Height,
            WindowStartupLocation = WindowStartupLocation.CenterOwner, ResizeMode = ResizeMode.NoResize,
            ShowInTaskbar = false, Background = (Brush)FindResource("Paper"),
            // A separate window does not inherit the owner's Japanese font and language.
            FontFamily = FontFamily, FontSize = FontSize, Language = Language, UseLayoutRounding = true
        };
        var summary = new TextBlock
        {
            Name = "AnalysisSummary", Style = (Style)FindResource("Body"),
            Text = $"JPEG・PNG {count:N0} 件を読み取り、候補の比較情報とサムネイルを作ります。\n原本は読み取り専用で扱います。"
                + (_personalLocal ? "\n比較情報とサムネイルはこのPCに保存されます。" : "")
        };
        var cancel = new Button
        {
            Name = "CancelAnalysisConfirmation", Content = "取り消す", IsCancel = true, IsDefault = true,
            Style = (Style)FindResource(typeof(Button))
        };
        var confirm = new Button
        {
            Name = "ConfirmAnalysisButton", Content = "解析を開始", Style = (Style)FindResource("Primary")
        };
        cancel.Click += (_, _) => dialog.DialogResult = false;
        confirm.Click += (_, _) => dialog.DialogResult = true;
        dialog.Loaded += (_, _) => cancel.Focus();
        dialog.Content = new StackPanel
        {
            Margin = new Thickness(22),
            Children =
            {
                summary,
                new WrapPanel
                {
                    Margin = new Thickness(0, 14, 0, 0), HorizontalAlignment = HorizontalAlignment.Right,
                    Children = { cancel, confirm }
                }
            }
        };
        return RunNativeDialog(dialog.ShowDialog) == true;
    }
}
