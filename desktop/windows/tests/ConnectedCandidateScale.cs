using System.Buffers.Binary;
using System.Diagnostics;
using System.Security.Cryptography;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Threading;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    private const int ScaleRows = 50_000;
    private const int ScalePageSize = 40;
    private const int ScaleWarmupSteps = 5;

    private static int RunConnectedCandidateScale()
    {
        const string projectName = "合成索引 50,000 件";
        const int expectedSelected = 3;
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            MainWindow? window = null;
            Process? child = null;
            try
            {
                HostProcess host = HostProcess.Launch(settings => child = Process.Start(settings));
                window = new MainWindow(host, syntheticTest: true) { Title = "Looment — 実索引5万件の試験" };
                window.Width = window.MinWidth;
                window.Height = window.MinHeight;
                window.Show();
                await UntilAsync(() => Element<Button>(window, "OpenProjectButton").IsEnabled);
                var projects = Element<ListBox>(window, "ProjectsList");
                Check(projects.Items.Count == 1 && projects.SelectedItem is ProjectInfo project &&
                    project.Name == projectName, "only the seeded scale project may be opened");
                Click(window, "OpenProjectButton");
                var list = Element<ListBox>(window, "CatalogList");
                var filter = Element<ComboBox>(window, "CatalogFilter");
                await UntilAsync(() => list.IsVisible && filter.IsEnabled && list.Items.Count > 0);

                using Process desktop = Process.GetCurrentProcess();
                await CheckRealCandidatePagesAsync(window, desktop, child!, expectedSelected);
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error.Message);
                if (window is not null)
                {
                    Console.Error.WriteLine(Element<TextBlock>(window, "StatusText").Text);
                }
            }
            finally
            {
                if (window is not null)
                {
                    window.Close();
                    await window.CloseHostAsync();
                }
                app.Shutdown(status);
            }
        };
        return app.Run();
    }

    private static async Task CheckRealCandidatePagesAsync(
        MainWindow window, Process desktop, Process host, int expectedSelected)
    {
        var list = Element<ListBox>(window, "CatalogList");
        var next = Element<Button>(window, "NextCatalogButton");
        var previous = Element<Button>(window, "PrevCatalogButton");
        var filter = Element<ComboBox>(window, "CatalogFilter");
        Check(VirtualizingPanel.GetIsVirtualizing(list) &&
            VirtualizingPanel.GetVirtualizationMode(list) == VirtualizationMode.Recycling, "candidate row recycling");
        var accepted = new Dictionary<AssetKey, int>();
        using IncrementalHash expectedNotSelected = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        using IncrementalHash actualNotSelected = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        var filteredSlots = new HashSet<int>();
        var allTimes = new List<double>();
        var unselectedTimes = new List<double>();
        long desktopInitial = PrivateBytes(desktop);
        long hostInitial = PrivateBytes(host);
        long desktopPeak = desktopInitial;
        long hostPeak = hostInitial;
        int largestPage = 0;
        int mostRealized = 0;
        int thumbnailEligible = 0;

        await WalkAsync("all", ScaleRows, allTimes, card =>
        {
            string state = card.Selected ? "採用中・枠 " : "不採用";
            Check(card.Selected == card.SelectionSlot.HasValue && card.Description.StartsWith(state, StringComparison.Ordinal),
                "candidate state matches its visible label and slot");
            if (card.ThumbnailKey is not null)
            {
                thumbnailEligible++;
            }
            if (card.SelectionSlot is int slot)
            {
                Check(accepted.TryAdd(card.Asset!, slot), "one selection slot per candidate");
            }
            else
            {
                AppendCandidateKey(expectedNotSelected, card.Asset!);
            }
        });
        Check(((PhotoCard)list.Items[^1]).Asset!.MediaId == ScaleRows, "candidate keys cover the entire seeded index");
        Check(accepted.Count == expectedSelected &&
            accepted.Keys.Select(key => key.MediaId).Order().SequenceEqual([4L, 25_000L, 49_999L]) &&
            accepted.Values.Order().SequenceEqual(Enumerable.Range(0, expectedSelected)), "seeded slots span the candidate collection");
        var savedSlots = Element<ComboBox>(window, "BurstSlotPicker").Items;
        Check(savedSlots.Count == Math.Min(ScalePageSize, expectedSelected) &&
            savedSlots.Cast<SelectionSlot>().All(row => accepted.TryGetValue(row.Selected, out int slot) && slot == row.Slot),
            "candidate selection matches the saved plan displayed by WPF");

        long tailFirst = ((PhotoCard)list.Items[0]).Asset!.MediaId;
        double previousMs = await ChangeCandidatePageAsync(window, list, filter, () => Click(window, "PrevCatalogButton"));
        Check(next.IsEnabled && ((PhotoCard)list.Items[^1]).Asset!.MediaId < tailFirst,
            "previous loads the page before the real tail");

        double selectedMs = await ChangeCandidatePageAsync(window, list, filter, () => filter.SelectedIndex = 1);
        Check(!previous.IsEnabled, "selected filter resets the page position");
        await WalkAsync("selected", expectedSelected, [], card =>
        {
            Check(card.Selected && accepted.TryGetValue(card.Asset!, out int slot) &&
                card.SelectionSlot == slot && filteredSlots.Add(slot), "selected filter matches the saved asset and slot");
        });
        Check(filteredSlots.Count == expectedSelected, "selected filter includes all saved slots");

        double unselectedMs = await ChangeCandidatePageAsync(window, list, filter, () => filter.SelectedIndex = 2);
        Check(!previous.IsEnabled, "not-selected filter resets the page position");
        await WalkAsync("not_selected", ScaleRows - expectedSelected, unselectedTimes, card =>
        {
            Check(!card.Selected && card.SelectionSlot is null && !accepted.ContainsKey(card.Asset!),
                "not-selected filter excludes all saved slots");
            AppendCandidateKey(actualNotSelected, card.Asset!);
        });
        Check(expectedNotSelected.GetHashAndReset().AsSpan().SequenceEqual(actualNotSelected.GetHashAndReset()),
            "filtered keys and revisions exactly match unselected rows in the full candidate list");

        double allP95 = P95(allTimes);
        double unselectedP95 = P95(unselectedTimes);
        Console.WriteLine($"viewport_dip={window.ActualWidth:F0}x{window.ActualHeight:F0} " +
            $"rows={ScaleRows} selected={expectedSelected} not_selected={ScaleRows - expectedSelected} " +
            $"max_page={largestPage} max_sampled_realized={mostRealized} thumbnail_eligible_rows={thumbnailEligible}");
        Console.WriteLine($"all_next_samples={allTimes.Count} all_next_p95_ms={allP95:F2} " +
            $"not_selected_next_samples={unselectedTimes.Count} not_selected_next_p95_ms={unselectedP95:F2} " +
            $"previous_ms={previousMs:F2} selected_filter_ms={selectedMs:F2} not_selected_filter_ms={unselectedMs:F2}");
        Console.WriteLine($"desktop_initial_private_bytes={desktopInitial} desktop_peak_private_bytes={desktopPeak} " +
            $"host_initial_private_bytes={hostInitial} host_peak_private_bytes={hostPeak}");
        Check(allP95 <= 200 && unselectedP95 <= 200, "connected candidate paging exceeds the 200 ms p95 target");

        async Task WalkAsync(string label, int expectedCount, List<double> times, Action<PhotoCard> checkCard)
        {
            int total = 0;
            int pageCount = (expectedCount + ScalePageSize - 1) / ScalePageSize;
            long previousMedia = 0;
            for (int page = 1; page <= pageCount; page++)
            {
                int count = list.Items.Count;
                Check(count == Math.Min(ScalePageSize, expectedCount - total) && next.IsEnabled == (page < pageCount)
                    && previous.IsEnabled == (page > 1), "candidate page bound and navigation");
                foreach (PhotoCard card in list.Items)
                {
                    Check(card.Asset is { MediaId: > 0, RevisionId: > 0 } && card.Asset.MediaId > previousMedia,
                        "real candidate keys are distinct and strictly ordered");
                    previousMedia = card.Asset!.MediaId;
                    checkCard(card);
                }
                total += count;
                largestPage = Math.Max(largestPage, count);
                // Sample the realized viewport where it contains a full page of available rows.
                if (page == 1 || page == (pageCount + 1) / 2 || page == pageCount)
                {
                    window.UpdateLayout();
                    await Dispatcher.Yield(DispatcherPriority.Render);
                    int realized = Enumerable.Range(0, count).Count(index =>
                        list.ItemContainerGenerator.ContainerFromIndex(index) is not null);
                    Check(realized > 0 && (count < ScalePageSize || realized < count), "recycling limits realized candidate rows");
                    mostRealized = Math.Max(mostRealized, realized);
                    Console.WriteLine($"filter={label} page={page}/{pageCount} rows={count} realized={realized}");
                }
                desktopPeak = Math.Max(desktopPeak, PrivateBytes(desktop));
                hostPeak = Math.Max(hostPeak, PrivateBytes(host));
                if (page < pageCount)
                {
                    double elapsed = await ChangeCandidatePageAsync(window, list, filter, () => Click(window, "NextCatalogButton"));
                    if (page > ScaleWarmupSteps)
                    {
                        times.Add(elapsed);
                    }
                }
            }
            Check(total == expectedCount, "real candidate count");
        }
    }

    private static async Task<double> ChangeCandidatePageAsync(MainWindow window, ListBox list, ComboBox filter, Action action)
    {
        object? previous = list.ItemsSource;
        var enabled = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        void OnAvailability(object sender, DependencyPropertyChangedEventArgs args)
        {
            if (filter.IsEnabled)
            {
                enabled.TrySetResult();
            }
        }
        filter.IsEnabledChanged += OnAvailability;
        try
        {
            long started = Stopwatch.GetTimestamp();
            action();
            await enabled.Task.WaitAsync(TimeSpan.FromSeconds(20));
            Check(!ReferenceEquals(previous, list.ItemsSource), "page action replaced the candidate rows");
            window.UpdateLayout();
            await Dispatcher.Yield(DispatcherPriority.Render);
            return Stopwatch.GetElapsedTime(started).TotalMilliseconds;
        }
        finally
        {
            filter.IsEnabledChanged -= OnAvailability;
        }
    }

    private static void AppendCandidateKey(IncrementalHash hash, AssetKey key)
    {
        Span<byte> bytes = stackalloc byte[sizeof(long) * 2];
        BinaryPrimitives.WriteInt64LittleEndian(bytes, key.MediaId);
        BinaryPrimitives.WriteInt64LittleEndian(bytes[sizeof(long)..], key.RevisionId);
        hash.AppendData(bytes);
    }

    private static long PrivateBytes(Process process)
    {
        process.Refresh();
        return process.PrivateMemorySize64;
    }
}
