using System.Windows;

namespace Momentia.Desktop;

public partial class MainWindow
{
    private SourceRow? AnalysisSource() =>
        _view is not null && _job?.Running != true &&
        SourcesList.SelectedItem is SourceRow { Kind: "NativeLocal", MetadataOnly: true, Available: true, Pending: > 0 } source &&
        _localSources is { State: "synthetic_test" } state && state.SourceId == source.SourceId ? source : null;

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

            if (!await ConfirmSourceAnalysisAsync(proposal.EligibleCount) || _closing)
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

    private Task<bool> ConfirmSourceAnalysisAsync(uint count) =>
        ConfirmInWindowAsync("画像解析の確認",
            $"JPEG・PNG {count:N0} 件を読み取り、候補の比較情報とサムネイルを作ります。\n原本は読み取り専用で扱います。",
            "解析を開始", "取り消す");
}
