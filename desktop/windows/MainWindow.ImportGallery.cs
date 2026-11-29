using System.Windows;
using System.Windows.Media.Imaging;

namespace Looment.Desktop;

public partial class MainWindow
{
    private const int ImportPageSize = 8;
    private sealed record ImportTile(int Number, BitmapSource? Image)
    {
        public override string ToString() => $"写真 {Number}";
    }
    private sealed record ImportPageView(string RangeLabel, bool HasPrevious, bool HasNext, ImportTile[] Tiles);

    private long? _galleryJob;
    private int _galleryTotal;
    private int _galleryOffset;
    private int _galleryMask;
    private ImportTile[] _galleryTiles = [];

    private void ResetImportGallery()
    {
        _galleryJob = null;
        _galleryOffset = _galleryTotal = _galleryMask = 0;
        _galleryTiles = [];
        JobGallery.Content = SimpleJobGallery.Content = null;
        JobGallery.Visibility = SimpleJobGallery.Visibility = Visibility.Collapsed;
    }

    private void SyncImportGallery(JobInfo job)
    {
        if (job is not { Action: "image_analysis", State: "queued" or "running", Total: > 0 and <= 10_000 })
        {
            if (_galleryJob.HasValue) ResetImportGallery();
            return;
        }
        if (_galleryJob == job.JobId && _galleryTotal == (int)job.Total.Value) return;
        _galleryJob = job.JobId;
        _galleryTotal = (int)job.Total.Value;
        ShowImportPage(0);
    }

    private void ShowImportPage(int offset)
    {
        if (offset < 0 || offset >= _galleryTotal) return;
        _galleryOffset = offset;
        _galleryMask = 0;
        _galleryTiles = Enumerable.Range(offset + 1, Math.Min(ImportPageSize, _galleryTotal - offset))
            .Select(number => new ImportTile(number, null)).ToArray();
        DisplayImportTiles();
    }

    private void DisplayImportTiles()
    {
        int end = _galleryOffset + _galleryTiles.Length;
        JobGallery.Content = SimpleJobGallery.Content = new ImportPageView(
            $"写真一覧　{_galleryOffset + 1:N0}～{end:N0} / {_galleryTotal:N0} 件",
            _galleryOffset > 0, end < _galleryTotal, _galleryTiles);
        JobGallery.Visibility = SimpleJobGallery.Visibility = Visibility.Visible;
    }

    private void PreviousImportPage(object sender, RoutedEventArgs e) => ShowImportPage(_galleryOffset - ImportPageSize);
    private void NextImportPage(object sender, RoutedEventArgs e) => ShowImportPage(_galleryOffset + ImportPageSize);

    private async Task ApplyImportPageAsync(ImportPreviewPage page, long jobId)
    {
        bool Current() => _galleryJob == jobId && _galleryOffset == page.Offset && _galleryTotal == page.Total;
        if (!Current() || page.Items.Count == 0) return;
        if (page.Items.Count > ImportPageSize || page.Items.Any(item => item.LocationId < 1 ||
            item.Position < page.Offset || item.Position >= page.Offset + _galleryTiles.Length))
            throw new HostFault("protocol_error");
        var images = await Task.Run(() => page.Items.Select(item => (
            Index: item.Position - page.Offset, Image: ThumbnailReply.DecodePng(item.Bytes, 80 * 1024, 160))).ToArray());
        if (!Current()) return;
        var tiles = (ImportTile[])_galleryTiles.Clone();
        foreach (var (index, image) in images)
        {
            _galleryMask |= 1 << index;
            tiles[index] = new ImportTile(page.Offset + index + 1, image);
        }
        _galleryTiles = tiles;
        DisplayImportTiles();
    }
}
