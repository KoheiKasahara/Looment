using System.Windows;
using System.Windows.Controls;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    private static int RunJobHistoryAcceptance()
    {
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var window = new MainWindow(syntheticTest: true) { Title = "Looment — 保存済み合成ジョブの受入" };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            try
            {
                window.Width = window.MinWidth;
                window.Height = window.MinHeight;
                window.Show();
                await UntilAsync(() => Element<Button>(window, "DemoButton").IsEnabled);
                var navigation = Element<ListBox>(window, "Navigation");
                navigation.SelectedIndex = 5;
                var history = Element<ListBox>(window, "JobHistoryList");
                var retry = Element<Button>(window, "RetryButton");
                var title = Element<TextBlock>(window, "JobTitle");
                var detail = Element<TextBlock>(window, "JobDetail");
                var output = Element<TextBox>(window, "JobOutputLocation");
                await UntilAsync(() => history.IsEnabled &&
                    history.Items.Cast<JobInfo>().Any(job => job is { Kind: "export", State: "interrupted" }) &&
                    history.Items.Cast<JobInfo>().Any(job => job is { Kind: "export", State: "succeeded" }));
                var interrupted = (JobInfo)history.Items[0];
                Check(interrupted is { Kind: "export", State: "interrupted", Code: "host_restarted" },
                    "interrupted export is discoverable on fresh launch");
                Check(VirtualizingPanel.GetIsVirtualizing(history) && history.Items.Count <= 40, "bounded job history list");
                var completed = history.Items.Cast<JobInfo>().First(job => job is { Kind: "export", State: "succeeded" });
                history.SelectedItem = completed;
                Check(title.Text == completed.HistoryLabel && !retry.IsEnabled && !output.IsVisible,
                    "completed export status is visible without re-disclosing its path");
                history.SelectedItem = interrupted;
                Check(title.Text == interrupted.HistoryLabel && detail.Text.Contains("前回の処理は中断", StringComparison.Ordinal),
                    "choose interrupted job and review the restart reason");
                CheckReachable(window, "RetryButton");
                Click(window, "RetryButton");
                var sources = Element<Button>(window, "OpenJobSourcesButton");
                await UntilAsync(() => history.IsEnabled && sources.IsVisible && sources.IsEnabled);
                var blocked = (JobInfo)history.Items[0];
                Check(blocked is { Kind: "export", State: "blocked", Code: "source_unavailable" } &&
                    blocked.JobId > interrupted.JobId, "unavailable source has a recovery action, with no implicit scan");
                Click(window, "OpenJobSourcesButton");
                await UntilAsync(() => navigation.SelectedIndex == 1 && Element<Button>(window, "ScanButton").IsEnabled);
                Click(window, "ScanButton");
                await UntilAsync(() => navigation.SelectedIndex == 5 && history.IsEnabled &&
                    history.Items[0] is JobInfo { Kind: "scan", State: "succeeded" });
                history.SelectedItem = history.Items.Cast<JobInfo>().First(item => item.JobId == blocked.JobId);
                Check(retry.IsEnabled && !output.IsVisible, "retry the same frozen plan after explicit scan");
                Click(window, "RetryButton");
                await UntilAsync(() => history.IsEnabled && history.Items[0] is JobInfo newest &&
                    newest.JobId > interrupted.JobId && newest is { Kind: "export", State: "succeeded" });
                var recovered = (JobInfo)history.Items[0];
                Check(title.Text == recovered.HistoryLabel && Element<ProgressBar>(window, "JobProgress").Value == 100 &&
                    !retry.IsEnabled && !output.IsVisible, "recreated report still keeps prior private path unexposed");
                Console.WriteLine("native_job_history=true native_restart_reason=true native_explicit_retry=true");
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error.Message);
                Console.Error.WriteLine(Element<TextBlock>(window, "StatusText").Text);
            }
            finally
            {
                window.Close();
                await window.CloseHostAsync();
                app.Shutdown(status);
            }
        };
        return app.Run();
    }
}
