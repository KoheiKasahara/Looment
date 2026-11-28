using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace Looment.Desktop;

public partial class MainWindow
{
    private SourceRow? AnalysisSource() =>
        _view is not null && _job?.Running != true &&
        SourcesList.SelectedItem is SourceRow { Kind: "NativeLocal", MetadataOnly: true, Available: true, Pending: > 0 } source &&
        _localSources is { } state && CanEnroll(state.State) && state.All.Contains(source.SourceId) ? source : null;

    private void UpdateSourceAnalysisControls(bool active)
    {
        SourceRow? source = AnalysisSource();
        AnalyzeSourceButton.IsEnabled = active && source is not null;
        AnalyzeSourceButton.Content = source is not null
            ? $"写真を読み込む（{source.Pending:N0}件）"
            : "写真を読み込む（解析）";
    }

    // One folder may contribute this many photos and videos (host: MAX_PERSONAL_ITEMS).
    private const uint MaxAnalysisItems = 10_000;

    private async void AnalyzeSource(object sender, RoutedEventArgs args)
    {
        if (!AnalyzeSourceButton.IsEnabled || _currentScreen != Screen.Sources || AnalysisSource() is not SourceRow source)
        {
            return;
        }
        await AnalyzeSourceCoreAsync(source);
    }

    private async Task AnalyzeSourceCoreAsync(SourceRow source)
    {
        await RunAsync(async () =>
        {
            LocalSourceAnalysisProposal proposal = await CallAsync<LocalSourceAnalysisProposal>(
                "local_source_analysis_prepare", new { source.SourceId });
            if (proposal.SourceId != source.SourceId || !IsSourceUuid(proposal.ConfirmationId) ||
                proposal.EligibleCount is < 1 or > MaxAnalysisItems)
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
                ShowStatus("確認の有効期限が切れました。もう一度「写真を読み込む」を押してください。", warning: true);
                return;
            }
            if (job.Action != "image_analysis" || job.Total != proposal.EligibleCount)
            {
                throw new HostFault("protocol_error");
            }
            SetJob(job, "scan");
            if (!_simpleMode)
            {
                Navigate(Screen.Recovery);
            }
        });
    }

    private bool ConfirmSourceAnalysis(uint count)
    {
        var dialog = new Window
        {
            Owner = this,
            Title = "画像解析の確認",
            Width = 470,
            SizeToContent = SizeToContent.Height,
            WindowStartupLocation = WindowStartupLocation.CenterOwner,
            ResizeMode = ResizeMode.NoResize,
            ShowInTaskbar = false,
            Background = (Brush)FindResource("Paper"),
            // A separate window does not inherit the owner's Japanese font and language.
            FontFamily = FontFamily,
            FontSize = FontSize,
            Language = Language,
            UseLayoutRounding = true
        };
        WindowTheme.Apply(dialog);
        var summary = new TextBlock
        {
            Name = "AnalysisSummary",
            Style = (Style)FindResource("Body"),
            Foreground = (Brush)FindResource("Ink"),
            Text = $"写真・動画 {count:N0} 件（JPEG・PNG・HEIC・MP4・MOV）を読み込み、サムネイルと自動選別用の情報を作ります。\n原本は読み取り専用で扱うため、元の写真が変更・削除されることはありません。"
                + (_personalLocal ? "\n作成したサムネイルや比較情報は、このPCの中だけに保存されます。" : "")
        };
        var cancel = new Button
        {
            Name = "CancelAnalysisConfirmation",
            Content = "取り消す",
            IsCancel = true,
            IsDefault = true,
            Style = (Style)FindResource(typeof(Button))
        };
        var confirm = new Button
        {
            Name = "ConfirmAnalysisButton",
            Content = "読み込みを開始する",
            Style = (Style)FindResource("Primary")
        };
        cancel.Click += (_, _) => dialog.DialogResult = false;
        confirm.Click += (_, _) => dialog.DialogResult = true;
        dialog.Loaded += (_, _) => cancel.Focus();
        dialog.Content = new StackPanel
        {
            Margin = new Thickness(24, 20, 24, 20),
            Children =
            {
                summary,
                new WrapPanel
                {
                    Margin = new Thickness(0, 18, 0, 0),
                    HorizontalAlignment = HorizontalAlignment.Right,
                    Children = { cancel, confirm }
                }
            }
        };
        return RunNativeDialog(dialog.ShowDialog) == true;
    }
}
