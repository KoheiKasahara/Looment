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
        await OpenPreviewCoreAsync(null, null);
    }

    /// Opens the preview, at `startSlot` when given, with `note` above it.
    private async Task OpenPreviewCoreAsync(int? startSlot, string? note)
    {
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
        if (slots.Count != plan.SlotCount || !IsCurrentPreviewPlan(plan, _view?.Plan))
        {
            return;
        }

        var orderedSlots = slots.OrderBy(slot => slot.Slot).ToList();
        var items = new List<PreviewItem>();
        AssetKey? firstPhoto = orderedSlots.FirstOrDefault(s => !s.IsVideo)?.Source;
        AssetKey? lastPhoto = orderedSlots.LastOrDefault(s => !s.IsVideo)?.Source;
        if (settings.OpeningSlide is { } opening)
        {
            items.Add(new PreviewItem("opening", null, null, null, null, opening, -1,
                BackdropSource: opening.Theme == "PhotoBlur" ? firstPhoto : null));
        }
        string chapterTheme = settings.Chapters?.Theme ?? "Dark";
        bool pairPortraits = settings.PairPortraitPhotos && settings.Output == "Landscape1080p";
        int idx = 0;
        while (idx < orderedSlots.Count)
        {
            SelectionSlot slot = orderedSlots[idx];
            if (slot.Chapter is { } chapter)
            {
                AssetKey? chBg = chapterTheme == "PhotoBlur"
                    ? (orderedSlots.Skip(idx).FirstOrDefault(s => !s.IsVideo)?.Source ?? firstPhoto)
                    : null;
                items.Add(new PreviewItem("chapter", null, null, null, null,
                    new TitleSlide(chapter.Title, chapter.Subtitle, settings.ChapterMs, chapterTheme), slot.Slot,
                    BackdropSource: chBg));
            }
            string? dateA = settings.ShowCaptureDate ? slot.Capture?.Day.ToString() : null;
            if (pairPortraits && idx + 1 < orderedSlots.Count && !slot.IsVideo && slot.IsPortrait)
            {
                SelectionSlot next = orderedSlots[idx + 1];
                string? dateB = settings.ShowCaptureDate ? next.Capture?.Day.ToString() : null;
                if (!next.IsVideo && next.IsPortrait && next.Chapter is null && dateA == dateB)
                {
                    uint durA = slot.DurationMs ?? settings.PhotoDurationMs;
                    uint durB = next.DurationMs ?? settings.PhotoDurationMs;
                    uint combinedMs = Math.Min(BgmPlanner.MaxPhotoDurationMs, durA + durB);
                    string? combinedCaption = (string.IsNullOrWhiteSpace(slot.Caption), string.IsNullOrWhiteSpace(next.Caption)) switch
                    {
                        (false, false) when slot.Caption!.Trim() == next.Caption!.Trim() => slot.Caption.Trim(),
                        (false, false) => $"{slot.Caption!.Trim()}  /  {next.Caption!.Trim()}",
                        (false, true) => slot.Caption!.Trim(),
                        (true, false) => next.Caption!.Trim(),
                        _ => null
                    };
                    items.Add(new PreviewItem("photo", slot.Source, slot.Selected, combinedCaption, dateA ?? dateB, null, slot.Slot,
                        DurationMs: combinedMs, Focus: slot.Focus, SecondSource: next.Source, SecondFocus: next.Focus));
                    idx += 2;
                    continue;
                }
            }
            items.Add(new PreviewItem(slot.IsVideo ? "video" : "photo", slot.Source, slot.Selected, slot.Caption, dateA, null, slot.Slot,
                DurationMs: slot.DurationMs, Focus: slot.Focus));
            idx++;
        }
        if (settings.EndingSlide is { } ending)
        {
            items.Add(new PreviewItem("ending", null, null, null, null, ending, -1,
                BackdropSource: ending.Theme == "PhotoBlur" ? lastPhoto : null));
        }

        var tracks = new List<PreviewTrack>();
        if (_music is not null && _firstMusicInfo is not null)
        {
            tracks.Add(new PreviewTrack(_music, _firstMusicInfo.DurationMs));
            tracks.AddRange(_extraMusic.Select(track => new PreviewTrack(track.Path, track.Info.DurationMs)));
        }
        MusicOptions? options = CurrentMusicOptions(out _);
        List<uint>? photoFrames = null;
        if (settings.BeatSync && tracks.Count > 0 && _encoder?.Soundtrack == true && plan.BlockingNotices == 0)
        {
            BeatCuts? cuts = null;
            ShowStatus("BGM のビートを調べています…");
            // On failure RunAsync explains why; the preview still opens with even cuts.
            await RunAsync(async () =>
            {
                cuts = await CallAsync<BeatCuts>("beat_cuts", new
                {
                    project_id = plan.Project, expected_revision = plan.Revision,
                    music_path = _music,
                    extra_music_paths = _extraMusic.Select(track => track.Path).ToArray(),
                    music_options = options
                });
            }, clearStatus: false);
            int visualUnits = items.Count(item => item.Slide is null);
            if (cuts is { PhotoFrames.Count: > 0 } found && found.PhotoFrames.Count == visualUnits)
            {
                StatusBar.Visibility = Visibility.Collapsed;
                photoFrames = found.PhotoFrames;
                string beat = found.OnBeat > 0
                    ? $"BGM のビート（約 {found.TempoBpm} BPM）に合わせて、{found.OnBeat} か所で切り替えます。"
                    : "この曲ではビートをはっきり検出できなかったため、一定の間隔で切り替えます。";
                note = note is null ? beat : $"{note}\n{beat}";
            }
        }
        if (!IsCurrentPreviewPlan(plan, _view?.Plan))
        {
            return;
        }
        PreviewWindow? window = null;
        window = new PreviewWindow(this, settings, items,
            (item, token) => LoadPreviewFrameAsync(item, settings, token), tracks, options,
            item => (item.BackdropSource ?? item.Source) is { } key ? _thumbnailCache.GetValueOrDefault(key) : null,
            (item, token) => (item.BackdropSource ?? item.Source) is { } key ? TryThumbnailAsync(key, token, foreground: true)
                : Task.FromResult<BitmapSource?>(null),
            photoFrames, note, startSlot,
            request => EditFromPreviewAsync(window!, plan, request));
        window.Show();
    }

    internal static bool IsCurrentPreviewPlan(PlanInfo preview, PlanInfo? current) =>
        current is not null && preview.Project == current.Project && preview.Revision == current.Revision;

    /// Applies a change asked for in the preview (re-selecting as the list
    /// view does), then reopens the preview on the same position with the
    /// new selection. Returns false when nothing was saved.
    private async Task<bool> EditFromPreviewAsync(PreviewWindow window, PlanInfo plan, PreviewEditRequest request)
    {
        if (!IsCurrentPreviewPlan(plan, _view?.Plan))
        {
            window.Close();
            ShowStatus("ムービーまたは写真の選択が変わりました。編集するムービーのプレビューを開き直してください。", warning: true);
            return false;
        }
        if (request.Item.Selected is not { } key)
        {
            return false;
        }
        (object[] edits, string done) = request.Action switch
        {
            "exclude" => ((object[])[Edits.Media(key, "Decision", "Exclude")],
                $"#{request.Item.Position + 1} の写真を「使わない」にして、選び直しました。"),
            "pin" => ([Edits.Media(key, "Decision", "Pin")],
                $"#{request.Item.Position + 1} の写真を「必ず入れる」にしました。"),
            "caption" => ([Edits.Caption(key, request.Caption)],
                request.Caption is null
                    ? $"#{request.Item.Position + 1} の写真の文字を消しました。"
                    : $"#{request.Item.Position + 1} の写真に文字「{request.Caption}」を入れました。"),
            _ => ([], "")
        };
        if (edits.Length == 0)
        {
            return false;
        }
        string? decision = request.Action switch { "exclude" => "Exclude", "pin" => "Pin", _ => null };
        bool saved = false;
        await RunAsync(() => ApplyCoreAsync(edits, key, request.Item.Position, onSaved: () =>
        {
            saved = true;
            if (decision is not null)
            {
                _sessionEdits[key] = decision;
            }
        }));
        if (!saved || _view?.Project.Project != plan.Project)
        {
            return false;
        }
        window.Close();
        await OpenPreviewCoreAsync(request.Item.Position, done);
        return true;
    }

    /// The photo fitted exactly as the export will fit it. Video clips and
    /// photos the host cannot read fall back to the catalog thumbnail.
    private async Task<BitmapSource?> LoadPreviewFrameAsync(PreviewItem item, ProjectSettings settings, CancellationToken cancellation)
    {
        if (item.Slide is { Theme: "PhotoBlur" } && item.BackdropSource is { } backdrop)
        {
            try
            {
                return await ReadPreviewFrameAsync(backdrop, settings.Output, "Fill", "movie", cancellation, null, false);
            }
            catch (HostFault)
            {
                return await TryThumbnailAsync(backdrop, cancellation);
            }
        }
        if (item.Source is not { } source)
        {
            return null;
        }
        if (item.Kind != "video")
        {
            try
            {
                if (item.SecondSource is { } second)
                {
                    BitmapSource left = await ReadPreviewFrameAsync(source, "Portrait1080p", settings.PhotoFit, "movie", cancellation, item.Focus, settings.SmartCrop);
                    BitmapSource right = await ReadPreviewFrameAsync(second, "Portrait1080p", settings.PhotoFit, "movie", cancellation, item.SecondFocus, settings.SmartCrop);
                    return ComposePreviewPair(left, right);
                }
                return await ReadPreviewFrameAsync(source, settings.Output, settings.PhotoFit, "movie", cancellation, item.Focus, settings.SmartCrop);
            }
            catch (HostFault)
            {
                // Fall back to the small thumbnail below.
            }
        }
        return await TryThumbnailAsync(item.Selected ?? source, cancellation);
    }

    private static BitmapSource ComposePreviewPair(BitmapSource left, BitmapSource right)
    {
        const int width = 1280;
        const int height = 720;
        const int gap = 8;
        int panelW = (width - gap) / 2;
        var visual = new System.Windows.Media.DrawingVisual();
        using (var dc = visual.RenderOpen())
        {
            dc.DrawRectangle(new System.Windows.Media.SolidColorBrush(System.Windows.Media.Color.FromRgb(16, 18, 20)), null, new Rect(0, 0, width, height));
            DrawFittedPanel(dc, left, new Rect(0, 0, panelW, height));
            DrawFittedPanel(dc, right, new Rect(panelW + gap, 0, panelW, height));
        }
        var rtb = new RenderTargetBitmap(width, height, 96, 96, System.Windows.Media.PixelFormats.Pbgra32);
        rtb.Render(visual);
        rtb.Freeze();
        return rtb;
    }

    private static void DrawFittedPanel(System.Windows.Media.DrawingContext dc, BitmapSource image, Rect target)
    {
        double scale = Math.Min(target.Width / Math.Max(1, image.PixelWidth), target.Height / Math.Max(1, image.PixelHeight));
        double drawW = image.PixelWidth * scale;
        double drawH = image.PixelHeight * scale;
        var rect = new Rect(target.X + (target.Width - drawW) / 2, target.Y + (target.Height - drawH) / 2, drawW, drawH);
        dc.DrawImage(image, rect);
    }

    private async Task<BitmapSource> ReadPreviewFrameAsync(AssetKey key, string output, string fit, string view,
        CancellationToken cancellation, FocusPoint? focus = null, bool smartCrop = false)
    {
        // Go straight to the single host command queue, ahead of queued grid thumbnails.
        PreviewFrameReply reply = await CallAsync<PreviewFrameReply>("preview_frame",
            new PreviewFrameRequest(key, output, fit, view, focus, smartCrop), cancellation);
        return await Task.Run(() => reply.Decode(key, view == "detail"), cancellation);
    }
}
