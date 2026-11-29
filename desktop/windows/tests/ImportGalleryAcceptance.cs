using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    private static IEnumerable<T> GalleryChildren<T>(DependencyObject root) where T : DependencyObject
    {
        for (int i = 0; i < VisualTreeHelper.GetChildrenCount(root); i++)
        {
            var child = VisualTreeHelper.GetChild(root, i);
            if (child is T match) yield return match;
            foreach (var item in GalleryChildren<T>(child)) yield return item;
        }
    }

    private static async Task CheckImportGalleryAsync(Fixtures fixtures)
    {
        var host = new ImportGalleryFixture(fixtures);
        var window = new MainWindow(host, syntheticTest: true);
        try
        {
            window.Show();
            await UntilAsync(() => Element<Button>(window, "DemoButton").IsEnabled);
            Element<ListBox>(window, "Navigation").SelectedIndex = 5;
            var gallery = Element<ContentControl>(window, "JobGallery");
            await UntilAsync(() => gallery.IsVisible && host.Polls.Contains((0, 1)));
            await UntilAsync(() => GalleryChildren<Image>(gallery).Any(i => i.Source is not null));
            Check(GalleryChildren<Image>(gallery).Count(i => i.Source is not null) == 1 &&
                ReferenceEquals(gallery.Content, Element<ContentControl>(window, "SimpleJobGallery").Content),
                "both modes share the decoded first tile during analysis");
            GalleryChildren<Button>(gallery).Single(b => Equals(b.Content, "次へ"))
                .RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            await UntilAsync(() => host.Polls.Contains((8, 1)));
            Check(GalleryChildren<Image>(gallery).Count() == 2 &&
                !GalleryChildren<Button>(gallery).Single(b => Equals(b.Content, "次へ")).IsEnabled,
                "last page has the two remaining positions");
            host.Done = true;
            await UntilAsync(() => !gallery.IsVisible && gallery.Content is null);
        }
        finally
        {
            window.Close();
            await window.CloseHostAsync();
        }
    }

    private sealed class ImportGalleryFixture(Fixtures fixtures) : IHostSession
    {
        private readonly FixtureHost _rest = new(fixtures);
        internal bool Done { get; set; }
        internal List<(int, int)> Polls { get; } = [];

        public Task<T> CallAsync<T>(string operation, object arguments, CancellationToken cancellation = default)
        {
            var job = new JobInfo("scan", 17, Done ? "succeeded" : "running", Done ? 10u : 0u, 10, null, "image_analysis");
            if (operation == "jobs_page") return Task.FromResult((T)(object)new JobPage([job], null));
            if (operation != "job_get") return _rest.CallAsync<T>(operation, arguments, cancellation);
            var args = JsonSerializer.SerializeToElement(arguments, Protocol.Json);
            int offset = args.GetProperty("preview_offset").GetInt32();
            int mask = args.GetProperty("preview_mask").GetInt32();
            Polls.Add((offset, mask));
            if (!Done && mask == 0)
            {
                string bytes = fixtures.Data("thumbnail")["bytes"]!.GetValue<string>();
                job = job with { Preview = new ImportPreviewPage(offset, 10, [new(offset, offset + 1, bytes)]) };
            }
            return Task.FromResult((T)(object)job);
        }
        public ValueTask DisposeAsync() => _rest.DisposeAsync();
    }
}
