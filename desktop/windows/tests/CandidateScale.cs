using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Threading;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    private static int RunConnectedCandidatePaging()
    {
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var window = new MainWindow(syntheticTest: true) { Title = "Looment — 採用候補の実ホスト試験" };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            try
            {
                window.Show();
                await OpenSyntheticReviewAsync(window);
                var list = Element<ListBox>(window, "CatalogList");
                var next = Element<Button>(window, "NextCatalogButton");
                var previous = Element<Button>(window, "PrevCatalogButton");
                var filter = Element<ComboBox>(window, "CatalogFilter");
                var ready = Element<Button>(window, "PinButton");
                await UntilAsync(() => filter.IsEnabled);
                filter.SelectedIndex = 1;
                await UntilAsync(() => next.IsEnabled && list.Items.Count == 40 &&
                    list.Items.Cast<PhotoCard>().All(card => card.Selected));
                var allAccepted = list.Items.Cast<PhotoCard>().ToList();
                Click(window, "NextCatalogButton");
                await UntilAsync(() => ready.IsEnabled && !next.IsEnabled && previous.IsEnabled);
                allAccepted.AddRange(list.Items.Cast<PhotoCard>());
                Check(allAccepted.Count == 48 && allAccepted.All(card => card.Selected) &&
                    allAccepted.Select(card => card.SelectionSlot).Distinct().Count() == 48, "revision-wide selection across candidate pages");

                PhotoCard? tail = list.Items.Cast<PhotoCard>().FirstOrDefault(card => card.SelectionSlot is >= 40);
                if (tail is null)
                {
                    Click(window, "PrevCatalogButton");
                    await UntilAsync(() => next.IsEnabled);
                    tail = list.Items.Cast<PhotoCard>().First(card => card.SelectionSlot is >= 40);
                }
                list.SelectedItem = tail;
                await UntilAsync(() => Element<TextBlock>(window, "ReviewDetails").Text.Contains("鮮明さ", StringComparison.Ordinal));
                filter.SelectedIndex = 2;
                await UntilAsync(() => filter.IsEnabled && !previous.IsEnabled && list.Items.Count > 0 &&
                    list.Items.Cast<PhotoCard>().All(card => !card.Selected));
                Check(!list.Items.Cast<PhotoCard>().Select(card => card.Asset).Intersect(allAccepted.Select(card => card.Asset)).Any(),
                    "selected and unselected candidate keys are disjoint");
                Console.WriteLine($"real_accepted={allAccepted.Count} real_unaccepted={list.Items.Count} accepted_tail_detail=true");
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

    private static int RunCandidateScale(Fixtures fixtures)
    {
        const int candidateCount = 50_000;
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var window = new MainWindow(new FixtureHost(fixtures, candidateCount), syntheticTest: true) { Title = "Looment — 5万件のページ試験" };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            try
            {
                window.Width = window.MinWidth;
                window.Height = window.MinHeight;
                window.Show();
                await UntilAsync(() => Element<Button>(window, "OpenProjectButton").IsEnabled);
                Click(window, "OpenProjectButton");
                var list = Element<ListBox>(window, "CatalogList");
                var next = Element<Button>(window, "NextCatalogButton");
                var filter = Element<ComboBox>(window, "CatalogFilter");
                await UntilAsync(() => next.IsEnabled);

                int largestPage = 0;
                int mostRealized = 0;
                int rows = 0;
                for (int page = 1; ; page++)
                {
                    int count = list.Items.Count;
                    Check(count is > 0 and <= 40, "candidate page bound");
                    Check(((PhotoCard)list.Items[0]).Asset?.MediaId == rows + 1, "candidate cursor follows last visible page");
                    rows += count;
                    largestPage = Math.Max(largestPage, count);
                    if (page % 250 == 1 || !next.IsEnabled)
                    {
                        window.UpdateLayout();
                        await Dispatcher.Yield(DispatcherPriority.Render);
                        int realized = Enumerable.Range(0, count).Count(index => list.ItemContainerGenerator.ContainerFromIndex(index) is not null);
                        Check(realized is > 0 && realized < count, "candidate list recycles row containers");
                        mostRealized = Math.Max(mostRealized, realized);
                    }
                    if (!next.IsEnabled)
                    {
                        Check(rows == candidateCount && page == 1250, "all candidate pages traversed");
                        break;
                    }
                    Click(window, "NextCatalogButton");
                }
                Click(window, "PrevCatalogButton");
                Check(((PhotoCard)list.Items[0]).Asset?.MediaId == candidateCount - 79 && next.IsEnabled, "candidate previous page");
                filter.SelectedIndex = 1;
                Check(list.Items.Cast<PhotoCard>().Select(card => card.Asset?.MediaId).SequenceEqual([4L, candidateCount - 1L]) &&
                    list.Items.Cast<PhotoCard>().Last().SelectionSlot == 1 && !next.IsEnabled &&
                    !Element<Button>(window, "PrevCatalogButton").IsEnabled, "selected filter includes saved tail and resets cursor");
                filter.SelectedIndex = 2;
                Check(list.Items.Count == 40 && list.Items.Cast<PhotoCard>().All(card => !card.Selected) &&
                    list.Items.Cast<PhotoCard>().All(card => card.Asset?.MediaId != 4), "not selected filter");

                Element<ListBox>(window, "Navigation").SelectedIndex = 4;
                await UntilAsync(() => Element<Button>(window, "TimelineUseSlotCountButton").IsEnabled);
                Click(window, "TimelineUseSlotCountButton");
                Check(Element<TextBox>(window, "TargetCount").Text == "2" &&
                    Element<Button>(window, "SaveAndPlanButton").IsEnabled, "shortage fills settings with current count for explicit save");
                Console.WriteLine($"candidate_rows={rows} max_page={largestPage} max_sampled_realized={mostRealized}");
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error.Message);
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

    private static Page<CatalogRow> MakeCandidatePage(int count, object arguments)
    {
        JsonElement request = JsonSerializer.SerializeToElement(arguments, Protocol.Json);
        int limit = request.GetProperty("limit").GetInt32();
        string? filter = request.GetProperty("filter").GetString();
        JsonElement cursor = request.GetProperty("after");
        int after = cursor.ValueKind == JsonValueKind.Null ? 0 : cursor.GetInt32();
        Check(limit == 40 && after >= 0 && after < count, "fixture candidate bounds");
        var rows = new List<CatalogRow>(limit + 1);
        for (int id = after + 1; id <= count && rows.Count <= limit; id++)
        {
            int? slot = id == 4 ? 0 : id == count - 1 ? 1 : null;
            bool selected = slot.HasValue;
            if (filter == "selected" && !selected || filter == "not_selected" && selected)
            {
                continue;
            }
            rows.Add(new CatalogRow(id, id, false, false, false, "png", null, null, selected, slot));
        }
        if (rows.Count <= limit)
        {
            return new Page<CatalogRow>(rows, null);
        }
        rows.RemoveAt(limit);
        return new Page<CatalogRow>(rows, rows[^1].MediaId);
    }
}
