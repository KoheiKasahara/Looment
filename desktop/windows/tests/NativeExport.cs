using System.Diagnostics;
using System.IO;
using System.Security.Cryptography;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Threading;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    private static int RunNativeExport(string encoderDirectory)
    {
        string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        Check(HostProcess.IsLocalAppDirectory(local), "local native export test root");
        string directory = Path.Combine(local, $"LoomentDesktopSmokeExport-{Guid.NewGuid():N}");
        Directory.CreateDirectory(directory);
        Check(HostProcess.IsLocalAppDirectory(directory), "local native export test directory");
        string output = Path.Combine(directory, "synthetic.mp4");
        string recovered = Path.Combine(directory, "synthetic-recovered.mp4");
        var destinations = new Queue<string?>([null, output, output, recovered]);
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
                Check(hello.Mode == "synthetic_only", "native export test scope");
                EncoderInfo encoder = await host.CallAsync<EncoderInfo>("encoder_configure", new { directory = encoderDirectory });
                Check(encoder.State == "verified", "native export test encoder");
                window = new MainWindow(host, syntheticTest: true, chooseExportDestination: destinations.Dequeue);
                window.Width = window.MinWidth;
                window.Height = window.MinHeight;
                window.Show();
                await OpenSyntheticReviewAsync(window);
                await UntilAsync(() => Element<Button>(window, "PinButton").IsEnabled);
                CheckReachable(window, "PinButton");
                await MeasureConnectedNavigationAsync(window);
                await CheckNativeExportAsync(window, output, recovered);
                Check(destinations.Count == 0, "all native export choices used");
                Console.WriteLine($"minimum_width={window.ActualWidth} minimum_height={window.ActualHeight}");
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error.Message);
                if (window is not null)
                {
                    Console.Error.WriteLine(Element<TextBlock>(window, "StatusText").Text);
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

    private static async Task CheckNativeExportAsync(MainWindow window, string output, string recovered)
    {
        var nav = Element<ListBox>(window, "Navigation");
        var title = Element<TextBlock>(window, "JobTitle");
        var detail = Element<TextBlock>(window, "JobDetail");
        var progress = Element<ProgressBar>(window, "JobProgress");
        var cancel = Element<Button>(window, "CancelButton");
        var retry = Element<Button>(window, "RetryButton");
        var outputLocation = Element<TextBox>(window, "JobOutputLocation");
        await GoToConnectedScreenAsync(window, 4, "ExportButton");
        CheckReachable(window, "ExportButton");
        string previousTitle = title.Text;
        Click(window, "ExportButton");
        Check(nav.SelectedIndex == 4 && title.Text == previousTitle && !File.Exists(output), "dismissed chooser is a no-op");

        Click(window, "ExportButton");
        await UntilAsync(() => nav.SelectedIndex == 5 && cancel.IsEnabled);
        string cancelledJob = title.Text.Split('　')[0];
        CheckReachable(window, "CancelButton");
        long cancelling = Stopwatch.GetTimestamp();
        Click(window, "CancelButton");
        await UntilAsync(() => retry.IsEnabled && title.Text.EndsWith("キャンセル済み", StringComparison.Ordinal));
        double cancelledMilliseconds = Stopwatch.GetElapsedTime(cancelling).TotalMilliseconds;
        Check(!cancel.IsEnabled && !File.Exists(output) && !outputLocation.IsVisible, "cancelled native job published output");
        CheckReachable(window, "RetryButton");

        Click(window, "RetryButton");
        await UntilAsync(() => title.Text.EndsWith("完了", StringComparison.Ordinal) &&
            !title.Text.StartsWith(cancelledJob + '　', StringComparison.Ordinal));
        Check(progress.Value == 100 && !cancel.IsEnabled && !retry.IsEnabled, "retry terminal controls");
        Check(outputLocation.IsVisible && outputLocation.Text == output, "retry shows explicitly chosen output");
        byte[] originalHash = CheckMp4(output);

        await GoToConnectedScreenAsync(window, 4, "ExportButton");
        Click(window, "ExportButton");
        await UntilAsync(() => nav.SelectedIndex == 5 && title.Text.EndsWith("失敗", StringComparison.Ordinal) && retry.IsEnabled);
        Check(detail.Text.Contains("同じ名前のファイルがすでにあります。別のファイル名を選んでください。", StringComparison.Ordinal),
            "renderer's output conflict should name a concrete recovery");
        Check(originalHash.AsSpan().SequenceEqual(CheckMp4(output)), "existing MP4 changed during collision");
        Check(!outputLocation.IsVisible, "collision does not display a completed output");

        await GoToConnectedScreenAsync(window, 4, "ExportButton");
        Click(window, "ExportButton");
        await UntilAsync(() => nav.SelectedIndex == 5 && title.Text.EndsWith("完了", StringComparison.Ordinal));
        Check(progress.Value == 100 && !cancel.IsEnabled && !retry.IsEnabled, "recovery terminal controls");
        Check(outputLocation.IsVisible && outputLocation.Text == recovered, "recovery displays newly chosen output");
        CheckMp4(recovered);
        Console.WriteLine($"native_export=completed native_cancel=confirmed native_retry=completed native_conflict=preserved "
            + $"native_recovery=completed cancel_to_display_ms={cancelledMilliseconds:F2}");
    }

    private static async Task MeasureConnectedNavigationAsync(MainWindow window)
    {
        var review = new List<double>();
        var timeline = new List<double>();
        for (int round = 0; round < 22; round++)
        {
            double toTimeline = await GoToConnectedScreenAsync(window, 4, "ExportButton");
            Check(Element<ListBox>(window, "TimelineList").Items.Count > 0, "connected timeline page");
            double toReview = await GoToConnectedScreenAsync(window, 3, "PinButton");
            if (round >= 2)
            {
                timeline.Add(toTimeline);
                review.Add(toReview);
            }
        }
        Console.WriteLine($"connected_timeline_samples={timeline.Count} connected_timeline_p95_ms={P95(timeline):F2} "
            + $"connected_review_samples={review.Count} connected_review_p95_ms={P95(review):F2}");
    }

    private static async Task<double> GoToConnectedScreenAsync(MainWindow window, int screen, string readyButton)
    {
        var navigation = Element<ListBox>(window, "Navigation");
        var button = Element<Button>(window, readyButton);
        var usable = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        void OnAvailability(object sender, DependencyPropertyChangedEventArgs args)
        {
            if (button.IsEnabled && button.IsVisible)
            {
                usable.TrySetResult();
            }
        }
        button.IsEnabledChanged += OnAvailability;
        try
        {
            long started = Stopwatch.GetTimestamp();
            navigation.SelectedIndex = screen;
            if (!button.IsEnabled)
            {
                await usable.Task.WaitAsync(TimeSpan.FromSeconds(20));
            }
            window.UpdateLayout();
            await Dispatcher.Yield(DispatcherPriority.Render);
            Check(button.IsVisible && button.IsEnabled, $"connected control {readyButton}");
            return Stopwatch.GetElapsedTime(started).TotalMilliseconds;
        }
        finally
        {
            button.IsEnabledChanged -= OnAvailability;
        }
    }

    private static void CheckReachable(MainWindow window, string name)
    {
        window.UpdateLayout();
        var root = (FrameworkElement)window.Content;
        var button = Element<Button>(window, name);
        Rect bounds = button.TransformToAncestor(root).TransformBounds(new Rect(button.RenderSize));
        var center = new Point(bounds.Left + bounds.Width / 2, bounds.Top + bounds.Height / 2);
        Check(button.IsEnabled && button.IsVisible && button.Focusable && !bounds.IsEmpty &&
            new Rect(root.RenderSize).Contains(bounds) &&
            root.InputHitTest(center) is Visual hit && (ReferenceEquals(hit, button) || button.IsAncestorOf(hit)),
            $"minimum-window {name} reachable");
    }

    private static byte[] CheckMp4(string path)
    {
        using FileStream file = File.OpenRead(path);
        byte[] header = new byte[8];
        file.ReadExactly(header);
        Check(header.AsSpan(4).SequenceEqual("ftyp"u8), "native export MP4 file type");
        file.Position = 0;
        return SHA256.HashData(file);
    }
}
