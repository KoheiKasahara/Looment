using System.Windows;
using System.Windows.Media.Imaging;

namespace Looment.Desktop;

public partial class MainWindow
{
    private async void OpenPreview(object sender, RoutedEventArgs args)
    {
        if (!await ConfirmApplyUnsavedVideoEditsAsync("プレビューを再生"))
        {
            return;
        }
        if (_view is not { Plan: { SlotCount: > 0 } plan, Project.Settings: { } settings })
        {
            ShowStatus("プレビューするには、先に「写真を選ぶ」で写真を選んでください。", warning: true);
            return;
        }
        if (settings.TotalDurationMs(plan.SlotCount, plan.ChapterCount) > BgmPlanner.MaxExportDurationMs)
        {
            ShowStatus("プレビューするには動画の合計時間を10分以内にしてください。", warning: true);
            return;
        }
        List<SelectionSlot> slots = [];
        await RunAsync(async () =>
        {
            long? after = null;
            do
            {
                Page<SelectionSlot> page = await CallAsync<Page<SelectionSlot>>("plan_page", new
                {
                    project_id = plan.Project, selection_revision = plan.Revision, after, limit = Protocol.PageItems
                });
                slots.AddRange(Bounded(page, Protocol.PageItems));
                if (slots.Count > plan.SlotCount || page.NextAfter is long next && next <= (after ?? -1))
                {
                    throw new HostFault("protocol_error");
                }
                after = page.NextAfter;
            } while (after is not null);
        });
        if (slots.Count != plan.SlotCount)
        {
            return;
        }

        var items = new List<PreviewItem>();
        if (settings.OpeningSlide is { } opening)
        {
            items.Add(new PreviewItem("opening", null, null, null, null, opening, -1));
        }
        string chapterTheme = settings.Chapters?.Theme ?? "Dark";
        foreach (SelectionSlot slot in slots.OrderBy(slot => slot.Slot))
        {
            if (slot.Chapter is { } chapter)
            {
                items.Add(new PreviewItem("chapter", null, null, null, null,
                    new TitleSlide(chapter.Title, chapter.Subtitle, settings.ChapterMs, chapterTheme), slot.Slot));
            }
            string? date = settings.ShowCaptureDate ? slot.Capture?.Day.ToString() : null;
            items.Add(new PreviewItem(slot.IsVideo ? "video" : "photo", slot.Source, slot.Selected, slot.Caption, date, null, slot.Slot));
        }
        if (settings.EndingSlide is { } ending)
        {
            items.Add(new PreviewItem("ending", null, null, null, null, ending, -1));
        }

        var tracks = new List<PreviewTrack>();
        if (_music is not null && _firstMusicInfo is not null)
        {
            tracks.Add(new PreviewTrack(_music, _firstMusicInfo.DurationMs));
            tracks.AddRange(_extraMusic.Select(track => new PreviewTrack(track.Path, track.Info.DurationMs)));
        }
        MusicOptions? options = CurrentMusicOptions(out _);
        var window = new PreviewWindow(this, settings, items,
            (item, token) => LoadPreviewFrameAsync(item, settings, token), tracks, options,
            item => item.Source is { } key ? _thumbnailCache.GetValueOrDefault(key) : null,
            (item, token) => item.Source is { } key ? TryThumbnailAsync(key, token, foreground: true)
                : Task.FromResult<BitmapSource?>(null));
        window.Show();
    }

    /// The photo fitted exactly as the export will fit it. Video clips and
    /// photos the host cannot read fall back to the catalog thumbnail.
    private async Task<BitmapSource?> LoadPreviewFrameAsync(PreviewItem item, ProjectSettings settings, CancellationToken cancellation)
    {
        if (item.Source is not { } source)
        {
            return null;
        }
        if (item.Kind != "video")
        {
            try
            {
                return await ReadPreviewFrameAsync(source, settings.Output, settings.PhotoFit, "movie", cancellation);
            }
            catch (HostFault)
            {
                // Fall back to the small thumbnail below.
            }
        }
        return await TryThumbnailAsync(item.Selected ?? source, cancellation);
    }

    private async Task<BitmapSource> ReadPreviewFrameAsync(AssetKey key, string output, string fit, string view,
        CancellationToken cancellation)
    {
        // Go straight to the single host command queue, ahead of queued grid thumbnails.
        PreviewFrameReply reply = await CallAsync<PreviewFrameReply>("preview_frame",
            new { asset = key, output, photo_fit = fit, view }, cancellation);
        return await Task.Run(() => reply.Decode(key), cancellation);
    }
}
