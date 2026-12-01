using System.IO;
using System.Windows;
using System.Windows.Controls;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    private static void CheckJobProgressText()
    {
        var text = new JobProgressText();
        DateTime start = new(2026, 1, 1, 0, 0, 0, DateTimeKind.Utc);
        JobInfo Analysis(ulong completed, string state = "running", long id = 7) =>
            new("scan", id, state, completed, 956, null, "image_analysis");

        string? first = text.Describe(Analysis(0), start);
        Check(first is not null && first.Contains("0 / 956 件", StringComparison.Ordinal) &&
            first.Contains("1 件目", StringComparison.Ordinal), "a just-started analysis says the first photo is in progress");
        string? early = text.Describe(Analysis(2), start.AddSeconds(2));
        Check(early is not null && early.Contains("（0%）", StringComparison.Ordinal) &&
            early.Contains("計算", StringComparison.Ordinal), "no estimate from too few photos or seconds");
        // 64 photos in 32 s is 0.5 s each; 892 left is 446 s, shown rounded up.
        Check(text.Describe(Analysis(64), start.AddSeconds(32)) == "進み具合：64 / 956 件（6%）・残り約 8 分",
            "steady pace gives a minute estimate");
        Check(text.Describe(Analysis(950), start.AddSeconds(475))?.EndsWith("残り 1 分未満", StringComparison.Ordinal) == true,
            "the last seconds are not shown as minutes");

        // A new job starts its own pace, even if it is already under way when first seen.
        string? next = text.Describe(Analysis(100, id: 8), start.AddSeconds(600));
        Check(next?.Contains("計算", StringComparison.Ordinal) == true, "a different job restarts the estimate");
        Check(text.Describe(Analysis(956, "succeeded", 8), start.AddSeconds(900)) is null, "finished jobs keep the plain count");
        Check(text.Describe(new JobInfo("scan", 9, "running", 5, null, null), start) is null, "folder listing without a total");
        var export = new JobInfo("export", 10, "running", 2, 3, null);
        Check(text.Describe(export, start) is null, "exports skip the time estimate");
        Check(JobProgressText.DescribeCount(export) == "進み具合：2 / 3 件（66%）", "export shows whole percent");
        Check(JobProgressText.DescribeCount(export with { Completed = 3 }) == "進み具合：3 / 3 件（100%）", "full export count");
        Check(JobProgressText.DescribeCount(export with { Completed = 0, Total = 0 }) == "進み具合：0 / 0 件", "zero total");
        Check(JobProgressText.DescribeCount(export with { Total = null }) == "処理済み：2 件", "unknown total");
        Check(JobProgressText.Left(TimeSpan.FromMinutes(61)) == "残り約 1 時間 1 分", "hours past the first");
    }

    private static int RunLocalAnalysisAcceptance(string? fixture, string? encoderDirectory, bool personal = false)
    {
        if (fixture is not null)
        {
            Check(Path.GetFileName(fixture) == "external-fixture" && HostProcess.IsLocalAppDirectory(fixture),
                "dedicated generated fixture container");
        }
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            IHostSession? host = null;
            MainWindow? window = null;
            try
            {
                host = HostProcess.Launch();
                Hello hello = await host.CallAsync<Hello>("hello", new { });
                string mode = personal ? "personal_local" : "synthetic_only";
                Check(hello.Mode == mode, "analysis host mode");
                LocalSourcesState gate = await host.CallAsync<LocalSourcesState>("local_sources_get", new { });
                string expectedGate = fixture is null ? "privacy_gate_pending" : personal ? "personal_local" : "synthetic_test";
                Check(gate.State == expectedGate && gate.SourceId is null, "analysis gate and fresh folder scope");
                if (personal)
                {
                    var existing = await host.CallAsync<Page<ProjectInfo>>("projects_page", new { after = (long?)null, limit = 1 });
                    Check(existing.Items.Count == 0, "personal analysis test requires a fresh generated project namespace");
                }
                ProjectView project = personal
                    ? await host.CallAsync<ProjectView>("project_create", new { name = (string?)null })
                    : await host.CallAsync<ProjectView>("demo_create", new { });
                string? output = null;
                string? source = null;
                if (fixture is not null)
                {
                    string directory = Path.Combine(fixture, "画像を選ぶ");
                    LocalSourceProposal register = await host.CallAsync<LocalSourceProposal>("local_source_prepare",
                        new { directory, reconnect_source_id = (string?)null });
                    LocalSourceResult enrollment = await host.CallAsync<LocalSourceResult>("local_source_confirm",
                        new { register.ConfirmationId });
                    source = enrollment.SourceId;
                    EncoderInfo encoder = personal
                        ? await host.CallAsync<EncoderInfo>("encoder_get", new { })
                        : await host.CallAsync<EncoderInfo>("encoder_configure", new { directory = encoderDirectory });
                    Check(encoder.State == "verified" && (!personal || encoder.Soundtrack), "verified local encoder");
                    output = Path.Combine(fixture, "外部合成の振り返り.mp4");
                    Check(!File.Exists(output), "fresh test export destination");
                }

                window = new MainWindow(host, syntheticTest: !personal, chooseExportDestination: () => output)
                { Title = "Looment 合成画像解析試験" };
                window.Width = window.MinWidth;
                window.Height = window.MinHeight;
                window.Show();
                await UntilAsync(() => Element<Button>(window, "OpenProjectButton").IsEnabled);
                Check(Element<TextBlock>(window, "LocalProcessingNotice").IsVisible, "local processing notice");
                Click(window, "OpenProjectButton");
                await UntilAsync(() => Element<TextBlock>(window, "PageContext").Text.Contains(project.Project.Settings.Name));
                Element<ListBox>(window, "Navigation").SelectedIndex = 1;
                await UntilAsync(() => Element<Button>(window, "ScanButton").IsEnabled);
                if (source is null)
                {
                    Check(!Element<Button>(window, "AnalyzeSourceButton").IsEnabled, "ordinary build cannot request analysis");
                    Click(window, "AnalyzeSourceButton");
                    Check(AnalysisDialog() is null && Element<ListBox>(window, "Navigation").SelectedIndex == 1,
                        "locked control cannot show an analysis prompt");
                    Console.WriteLine("analysis_ui_locked=true");
                }
                else
                {
                    if (personal)
                    {
                        Check(Element<ListBox>(window, "SourcesList").Items.Cast<SourceRow>().All(row => row.SourceId == source),
                            "personal UI can see only its enrolled source");
                    }
                    await CheckLocalAnalysisAsync(window, host, source, output!);
                }
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error.Message);
                if (window is not null)
                {
                    Console.Error.WriteLine(Element<TextBlock>(window, "StatusText").Text);
                    Console.Error.WriteLine(Element<TextBlock>(window, "JobTitle").Text);
                    Console.Error.WriteLine(Element<TextBlock>(window, "JobDetail").Text);
                }
            }
            finally
            {
                if (window is not null)
                {
                    window.Close();
                    await window.CloseHostAsync();
                }
                else if (host is not null)
                {
                    await host.DisposeAsync();
                }
                app.Shutdown(status);
            }
        };
        return app.Run();
    }

    private static async Task CheckLocalAnalysisAsync(MainWindow window, IHostSession host, string source, string output)
    {
        var nav = Element<ListBox>(window, "Navigation");
        var sources = Element<ListBox>(window, "SourcesList");
        var analyze = Element<Button>(window, "AnalyzeSourceButton");
        var title = Element<TextBlock>(window, "JobTitle");
        var cancel = Element<Button>(window, "CancelButton");
        var returnButton = Element<Button>(window, "OpenJobSourcesButton");
        sources.SelectedItem = sources.Items.Cast<SourceRow>().Single(row => row.SourceId == source);
        await UntilAsync(() => Element<Button>(window, "ScanButton").IsEnabled);
        Check(!analyze.IsEnabled, "metadata scan is required first");
        await ScanSourceAndReturnAsync(window, "完了");
        await UntilAsync(() => analyze.IsEnabled);
        CheckReachable(window, "AnalyzeSourceButton");
        JobPage before = await host.CallAsync<JobPage>("jobs_page", new { before = (long?)null, limit = 10 });

        await ActOnAnalysisDialogAsync(window, approve: false, expectedCount: 4);
        await UntilAsync(() => analyze.IsEnabled && Element<TextBlock>(window, "StatusText").Text == "画像解析を取り消しました。");
        var entries = await host.CallAsync<Page<SourceEntry>>("source_entries_page", new { source_id = source, after = (long?)null, limit = 10 });
        var catalog = await host.CallAsync<Page<CatalogRow>>("catalog_page", new { after = (long?)null, limit = 10 });
        JobPage after = await host.CallAsync<JobPage>("jobs_page", new { before = (long?)null, limit = 10 });
        Check(nav.SelectedIndex == 1 && entries.Items.Count(row => row.Status == "pending") == 4 &&
            entries.Items.All(row => row.MediaId is null && row.RevisionId is null) && catalog.Items.Count == 0 &&
            before.Items.SequenceEqual(after.Items), "cancelled confirmation created no analysis job, revision, or thumbnail");

        await ActOnAnalysisDialogAsync(window, approve: true, expectedCount: 4);
        await UntilAsync(() => nav.SelectedIndex == 5 && cancel.IsEnabled);
        Click(window, "CancelButton");
        await UntilAsync(() => title.Text.EndsWith("キャンセル済み", StringComparison.Ordinal) && returnButton.IsVisible);
        Check(!Element<Button>(window, "RetryButton").IsEnabled, "analysis cannot use job retry");
        Click(window, "OpenJobSourcesButton");
        await UntilAsync(() => analyze.IsEnabled);
        await ActOnAnalysisDialogAsync(window, approve: true, expectedCount: null);
        await UntilAsync(() => nav.SelectedIndex == 5 && title.Text.StartsWith("画像解析", StringComparison.Ordinal) &&
            title.Text.EndsWith("完了", StringComparison.Ordinal));
        Check(returnButton.Content as string == "写真を確認する →", "analysis completion links to review");

        Click(window, "OpenJobSourcesButton");
        await UntilAsync(() => nav.SelectedIndex == 3 && Element<Button>(window, "SelectAgainButton").IsEnabled);
        Click(window, "SelectAgainButton");
        await UntilAsync(() => Element<Button>(window, "PinButton").IsEnabled && Element<Image>(window, "ReviewPreview").Source is not null);
        var finalRows = await host.CallAsync<Page<SourceEntry>>("source_entries_page", new { source_id = source, after = (long?)null, limit = 10 });
        Check(finalRows.Items.Count(row => row.Status == "ready" && row.MediaId.HasValue) == 4 &&
            finalRows.Items.Any(row => row.Format == "heic" && row.Status == "unsupported"), "four external images and one unsupported item");

        await GoToConnectedScreenAsync(window, 4, "ExportButton");
        Check(Element<ListBox>(window, "TimelineList").Items.Count == 3, "three selected slots from the external source");
        Click(window, "ExportButton");
        await UntilAsync(() => nav.SelectedIndex == 5 && title.Text.StartsWith("MP4", StringComparison.Ordinal) &&
            title.Text.EndsWith("完了", StringComparison.Ordinal));
        Check(Element<TextBox>(window, "JobOutputLocation").Text == output, "only the chosen synthetic MP4 is displayed");
        CheckMp4(output);
        Console.WriteLine("analysis_ui_cancel=no_job_or_assets analysis_ui_retry=fresh_consent analysis_ui_review=thumbnail analysis_ui_export=completed");
    }

    private static Window? AnalysisDialog() => Application.Current.Windows.OfType<Window>()
        .SingleOrDefault(window => window.Title == "画像解析の確認" && window.IsVisible);

    private static async Task ActOnAnalysisDialogAsync(MainWindow window, bool approve, int? expectedCount)
    {
        Click(window, "AnalyzeSourceButton");
        await UntilAsync(() => AnalysisDialog() is not null);
        Window dialog = AnalysisDialog()!;
        var panel = (StackPanel)dialog.Content;
        var text = (TextBlock)panel.Children[0];
        var choices = (WrapPanel)panel.Children[1];
        var cancel = (Button)choices.Children[0];
        var confirm = (Button)choices.Children[1];
        bool namesCount = expectedCount.HasValue
            ? text.Text.Contains($"JPEG・PNG {expectedCount.Value} 件", StringComparison.Ordinal)
            : Enumerable.Range(1, 4).Any(count => text.Text.Contains($"JPEG・PNG {count} 件", StringComparison.Ordinal));
        bool verified = dialog.Owner == window && namesCount &&
            text.Text.Contains("サムネイル", StringComparison.Ordinal) && text.Text.Contains("読み取り専用", StringComparison.Ordinal) &&
            cancel.IsDefault && cancel.IsCancel &&
            !confirm.IsDefault && (GetErrorMode() & 3) == 3;
        (approve && verified ? confirm : cancel).RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
        Check(verified, "owned modal shows the exact operation and defaults to cancel with process guards intact");
        await UntilAsync(() => AnalysisDialog() is null);
    }
}
