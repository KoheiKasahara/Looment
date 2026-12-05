using System.Globalization;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace Looment.Desktop;

public partial class MainWindow
{
    private readonly SemaphoreSlim _thumbnailWork = new(2);
    private readonly Dictionary<AssetKey, BitmapSource> _thumbnailCache = [];
    private readonly Queue<AssetKey> _thumbnailOrder = new();
    private readonly HashSet<PhotoCard> _pendingThumbnails = [];
    private CancellationTokenSource _imageGeneration = new();
    private readonly PhotoPager _catalogPages = new();
    private long? _burstNext;
    private bool _burstCanSplit;
    private long? _noticesNext;
    private long? _slotsAfter;
    private long? _slotsNext;
    private readonly Stack<long?> _slotBack = new();
    private List<SelectionSlot> _slots = [];
    private AssetKey? _focusBurstSlot;
    private AssetKey? _previewed;
    private int? _timelineSlot;
    private (AssetKey Asset, Capture Capture)? _correctionBase;
    private bool _catalogGridView;
    private bool _timelineGridView = true;
    private string _timelineDrawerTab = "";
    private Point? _timelineDragStart;
    private SelectionSlot? _timelineDragSlot;
    private string CatalogFilterValue => CatalogFilter.SelectedIndex switch
    {
        1 => "selected",
        2 => "not_selected",
        _ => "all"
    };

    private void RenderPlanSummary()
    {
        bool canUseSlotCount = _view?.Plan is { Unfilled: > 0, SlotCount: > 0 };
        NoticeUseSlotCountButton.Visibility = TimelineUseSlotCountButton.Visibility =
            canUseSlotCount ? Visibility.Visible : Visibility.Collapsed;

        ProjectSettings? settings = _view?.Project.Settings;
        if (TimelineHeading is not null)
        {
            TimelineHeading.Text = settings is null
                ? "動画の再生順"
                : $"動画の再生順（1枚 {DurationFormatting.Seconds(settings.PhotoDurationMs)}）";
        }
        if (settings is not null)
        {
            UpdateSlideSummaryBanner(settings);
        }

        if (_view?.Plan is not { } plan)
        {
            NoticesTab.Header = "確認が必要";
            TimelineSummary.Text = "未選出（「③ 期間と枚数」で自動選出）";
            NoticeSummary.Text = "「③ 期間と枚数」で写真を自動で選ぶと、確認が必要な項目がここに表示されます。";
            ExportExplanation.Text = "「③ 期間と枚数」から写真を自動で選んでください。";
            OpenNoticesButton.Visibility = Visibility.Collapsed;
            UiHints.SetTone(ExportReadinessCard, "neutral");
            return;
        }

        ulong totalMs = settings?.TotalDurationMs(plan.SlotCount, plan.ChapterCount) ?? (ulong)plan.SlotCount * 1000;
        NoticesTab.Header = plan.BlockingNotices > 0 ? $"確認が必要 ({plan.BlockingNotices})" : "確認が必要";
        TimelineSummary.Text = $"{plan.SlotCount} 枚 ・ {DurationFormatting.Span(totalMs)}"
            + (plan.Unfilled == 0 ? "" : $"（目標 −{plan.Unfilled} 枚）");

        if (plan.BlockingNotices == 0 && plan.Unfilled == 0 && plan.UnresolvedDates == 0 &&
            plan.Unavailable == 0 && plan.PendingFeatures == 0)
        {
            NoticeSummary.Text = "確認が必要な項目はありません！このまま「⑤ 動画を作る」へ進めます。";
        }
        else
        {
            NoticeSummary.Text = $"要確認 {plan.BlockingNotices} 件 ・ 日時不明 {plan.UnresolvedDates} 件 ・ "
                + $"未接続 {plan.Unavailable} 件 ・ 読込待ち {plan.PendingFeatures} 件"
                + (plan.Unfilled == 0 ? "" : $"\n目標より {plan.Unfilled} 枚少なめです。対象期間を広げるか「今の枚数で決定」できます。");
        }

        bool hasBlocking = plan.BlockingNotices > 0;
        OpenNoticesButton.Visibility = hasBlocking ? Visibility.Visible : Visibility.Collapsed;
        if (hasBlocking)
        {
            ExportExplanation.Text = $"書き出す前に確認が必要な項目が {plan.BlockingNotices} 件あります。";
            UiHints.SetTone(ExportReadinessCard, "warning");
        }
        else if (plan.SlotCount == 0)
        {
            ExportExplanation.Text = "対象期間に選べる写真がありません。「③ 期間と枚数」を見直してください。";
            UiHints.SetTone(ExportReadinessCard, "warning");
        }
        else if (totalMs > BgmPlanner.MaxExportDurationMs)
        {
            ExportExplanation.Text = "合計時間が上限（10分）を超えています。枚数や秒数を調整してください。";
            UiHints.SetTone(ExportReadinessCard, "warning");
        }
        else if (_encoder is not null && _encoder.State != "verified")
        {
            ExportExplanation.Text = _personalLocal
                ? "同梱の動画作成ツールを確認できません。パッケージを入れ直してください。"
                : "テスト用の動画作成ツールを指定してください。";
            UiHints.SetTone(ExportReadinessCard, "warning");
        }
        else
        {
            ExportExplanation.Text = "準備OK！下のボタンから動画（MP4）を保存できます。";
            UiHints.SetTone(ExportReadinessCard, "success");
        }
        UpdateSimpleSaveUi();
    }

    private async Task LoadReviewAsync(bool preserveCatalogPage = false)
    {
        if (_view?.Plan is not null && _slots.Count == 0)
        {
            await LoadSlotsAsync(null, resetPager: true);
        }
        if (ReviewTabs.SelectedIndex == 0)
        {
            await LoadCatalogAsync(preserveCatalogPage ? _catalogPages.After : null);
        }
        await LoadReviewTabAsync();
    }

    private async Task LoadReviewTabAsync()
    {
        switch (ReviewTabs.SelectedIndex)
        {
            case 1:
                if (_view?.Plan is not null && _slots.Count == 0)
                {
                    await LoadSlotsAsync(null, resetPager: true);
                }
                await LoadBurstAsync(null);
                break;
            case 2:
                await LoadNoticesAsync(null);
                break;
            default:
                if (CatalogList.ItemsSource is null)
                {
                    await LoadCatalogAsync(null);
                }
                break;
        }
    }

    private async Task LoadCatalogAsync(long? after)
    {
        PlanInfo? plan = _view?.Plan;
        string filter = plan is null ? "all" : CatalogFilterValue;
        if (plan is null)
        {
            CatalogFilter.SelectedIndex = 0;
        }
        Page<CatalogRow> page = plan is null
            ? await CallAsync<Page<CatalogRow>>("catalog_page", new { project_id = _view?.Project.Project, after, limit = PageSize })
            : await CallAsync<Page<CatalogRow>>("project_candidates_page", new
            {
                project_id = plan.Project, selection_revision = plan.Revision, after, limit = PageSize, filter
            });
        var rows = Bounded(page, PageSize);
        if (page.NextAfter is long cursor && (cursor <= (after ?? 0) || rows.Count == 0) ||
            plan is not null && rows.Any(row => row.Selected != row.Slot.HasValue ||
                row.Slot is int slot && (slot < 0 || slot >= plan.SlotCount || row.Asset is null)))
        {
            throw new HostFault("protocol_error");
        }
        AssetKey? previous = after == _catalogPages.After ? (CatalogList.SelectedItem as PhotoCard)?.Asset : null;
        bool restoreFocus = CatalogList.IsKeyboardFocusWithin;
        CancelImageRequests();
        List<PhotoCard> cards = rows.Select(row =>
        {
            AssetKey? asset = row.Asset;
            string caption = $"{Labels.Format(row.Format)}　{row.Status}　{row.Capture?.ShortLabel ?? "撮影日時不明"}";
            if (plan is not null)
            {
                caption = row.Slot is int slot ? $"採用中・枠 {slot + 1}　{caption}" : $"不採用　{caption}";
            }
            if (row.Reason is not null)
            {
                caption += $"　{Labels.Error(row.Reason)}";
            }
            string cardTitle = row.Capture?.ShortLabel ?? $"写真 #{row.MediaId}";
            string cardSubtitle = $"{Labels.Format(row.Format)} ・ 写真 #{row.MediaId}"
                + (row.Reason is not null ? $" ・ {Labels.Error(row.Reason)}"
                    : row.PendingAnalysis ? " ・ 読み込み待ち"
                    : !row.Available ? " ・ 原本は使用時に確認" : "");
            (string badge, bool excluded) = plan is null
                ? (row.PendingAnalysis ? "読込待ち" : "", false)
                : CandidateBadge(row);
            return new PhotoCard(asset, row.ThumbnailReady ? asset : null,
                $"写真 #{row.MediaId}", caption, selectionSlot: row.Slot, selected: row.Selected == true,
                cardTitle: cardTitle, cardSubtitle: cardSubtitle, badgeText: badge,
                excluded: excluded, hasSelectionState: plan is not null, hasManualEdit: row.HasManualEdit,
                isVideo: row.Format == "video");
        }).ToList();
        _catalogPages.SetPage(after, page.NextAfter, cards.Count);
        CatalogList.ItemsSource = cards;
        CatalogPageText.Text = _catalogPages.RangeLabel;
        int previousIndex = previous is null ? -1 : cards.FindIndex(card => card.Asset == previous);
        CatalogList.SelectedIndex = previousIndex >= 0 ? previousIndex : rows.Count > 0 ? 0 : -1;
        CatalogEmpty.Visibility = rows.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        CatalogEmpty.Text = filter == "all"
            ? "表示できる写真がまだありません。「② 写真を読み込む」からフォルダーを読み込んでください。"
            : "この条件に当てはまる写真はありません。";
        if (restoreFocus)
        {
            FocusSelectedItem(CatalogList);
        }
    }

    private (string Text, bool Excluded) CandidateBadge(CatalogRow row)
    {
        string? decision = row.ManualDecision;
        if (!row.HasManualEdit.HasValue && row.Asset is AssetKey key)
        {
            _sessionEdits.TryGetValue(key, out decision);
            decision ??= _slots.FirstOrDefault(item => item.Selected == key)?.Manual?.Decision;
        }
        if (row.Slot is not int slot)
        {
            return decision == "Exclude" ? ("✕ 外した", true) : ("見送り", false);
        }
        return (decision == "Pin" ? $"★ 採用 #{slot + 1}" : $"採用 #{slot + 1}", false);
    }

    private bool CanClearPhoto(PhotoCard? card) => card?.Asset is AssetKey key &&
        (card.HasManualEdit ?? (_sessionEdits.ContainsKey(key) || _slots.Any(slot => slot.Selected == key && slot.Manual is not null)));

    private static void FocusSelectedItem(ListBox list)
    {
        if (list.SelectedItem is not { } selected)
        {
            return;
        }
        list.ScrollIntoView(selected);
        _ = list.Dispatcher.BeginInvoke(() =>
        {
            if (ReferenceEquals(list.SelectedItem, selected))
            {
                (list.ItemContainerGenerator.ContainerFromItem(selected) as ListBoxItem)?.Focus();
            }
        }, System.Windows.Threading.DispatcherPriority.Loaded);
    }

    private async Task LoadSlotsAsync(long? after, bool resetPager)
    {
        if (resetPager)
        {
            _slotBack.Clear();
        }
        if (_view?.Plan is not { } plan)
        {
            _slots = [];
            _slotsNext = null;
            TimelineList.ItemsSource = null;
            if (SimpleSlotsList is not null)
            {
                SimpleSlotsList.ItemsSource = null;
            }
            BurstSlotPicker.ItemsSource = null;
            UpdateSimpleSaveUi();
            return;
        }
        Page<SelectionSlot> page = await CallAsync<Page<SelectionSlot>>("plan_page", new
        {
            project_id = plan.Project, selection_revision = plan.Revision, after, limit = PageSize
        });
        _slots = Bounded(page, PageSize);
        CancelImageRequests();
        _slotsAfter = after;
        _slotsNext = page.NextAfter;
        ProjectSettings settings = _view.Project.Settings;
        List<PhotoCard> slotCards = _slots.Select(slot =>
        {
            ulong startMs = SlotStartMs(settings, slot);
            string subtitle = !string.IsNullOrWhiteSpace(slot.Caption)
                ? $"文字「{slot.Caption}」"
                : !string.IsNullOrEmpty(slot.Insight)
                    ? slot.Insight
                    : Labels.Reason(slot.Reason);
            string pinPrefix = slot.Manual?.Decision == "Pin" ? "★ " : "";
            string insight = slot.Insight;
            string detailTip = string.IsNullOrEmpty(insight)
                ? $"{slot.Description}\n{slot.Quality.Label}"
                : $"{slot.Description}\n選んだ理由：{insight}\n{slot.Quality.Label}";
            if (slot.Chapter is { } div)
            {
                detailTip = $"{ChapterBandText(div)}\n{detailTip}";
            }
            return new PhotoCard(slot.Selected, slot.Source,
                slot.Label, detailTip,
                selected: true, slot.Quality,
                cardTitle: slot.Capture?.ShortLabel ?? slot.Selected.Label,
                cardSubtitle: subtitle,
                badgeText: $"{pinPrefix}#{slot.Slot + 1} ({DurationFormatting.Clock(startMs)})",
                isVideo: slot.IsVideo, insight: string.IsNullOrWhiteSpace(slot.Caption) ? "" : Labels.Reason(slot.Reason),
                chapterText: slot.Chapter is { } chapter ? ChapterBandText(chapter) : null,
                captionText: slot.Caption);
        }).ToList();
        TimelineList.ItemsSource = slotCards;
        TimelineList.SelectedIndex = _slots.Count > 0 ? 0 : -1;
        UpdateSimpleSaveUi();
        int slotStart = _slots.Count > 0 ? _slots[0].Slot + 1 : 0;
        int slotEnd = _slots.Count > 0 ? _slots[^1].Slot + 1 : 0;
        TimelinePageText.Text = _slots.Count == 0
            ? ""
            : $"{slotStart}〜{slotEnd} / 全 {plan.SlotCount} 枚";
        SyncSelectedSlotCaption();
        SyncSelectedSlotChapter();
        SyncSelectedSlotAdjust();
        UpdateChapterEditorUi();
        _ = UpdateTimelineSelectedPreviewAsync();
        BurstSlotPicker.ItemsSource = _slots;
        SelectionSlot? focus = _slots.FirstOrDefault(slot => slot.Selected == _focusBurstSlot);
        BurstSlotPicker.SelectedItem = focus ?? _slots.FirstOrDefault();
    }

    private async Task LoadBurstAsync(long? after)
    {
        if (_view?.Plan is not { } plan || BurstSlotPicker.SelectedItem is not SelectionSlot slot || slot.BurstAnchor is not { } anchor)
        {
            BurstList.ItemsSource = null;
            _burstNext = null;
            _burstCanSplit = false;
            BurstSummary.Text = "上のリストから確認したい採用写真を選んでください。";
            return;
        }
        Page<BurstMember> page = await CallAsync<Page<BurstMember>>("burst_members_page", new
        {
            project_id = plan.Project, selection_revision = plan.Revision, anchor, after, limit = PageSize
        });
        if (_view?.Plan?.Revision != plan.Revision || !ReferenceEquals(BurstSlotPicker.SelectedItem, slot))
        {
            return;
        }
        List<BurstMember> members = Bounded(page, PageSize);
        CancelImageRequests();
        _burstNext = page.NextAfter;
        _burstCanSplit = members.Count > 1 || members.Count == 1 && (after.HasValue || _burstNext.HasValue);
        BurstList.ItemsSource = members.Select(member => new PhotoCard(member.Asset, member.Source, member.Asset.Label,
            $"{(member.Selected ? "採用中" : "入れ替え候補")}　{member.Quality.Label}", member.Selected, member.Quality,
            cardTitle: member.Asset.Label,
            cardSubtitle: member.Quality.Label,
            badgeText: member.Selected ? "いま採用中" : "入れ替え候補")).ToList();
        BurstList.SelectedIndex = members.FindIndex(member => !member.Selected);
        if (BurstList.SelectedIndex < 0 && members.Count > 0)
        {
            BurstList.SelectedIndex = 0;
        }
        BurstSummary.Text = members.Count == 0
            ? "連写・似た写真の候補がまだありません。「自動で選び直す」を押すと確認できます。"
            : members.Count == 1 && after is null && page.NextAfter is null
                ? "この写真と同じ連写・似た写真の候補はほかにありません。"
                : "同じ場面で撮られた連写や、撮り直した似た写真です。気に入ったものを選んで「この写真に入れ替える」を押せます。";
    }

    private async Task LoadNoticesAsync(long? after)
    {
        if (_view?.Plan is not { } plan)
        {
            NoticesList.ItemsSource = null;
            _noticesNext = null;
            return;
        }
        Page<NoticeEntry> page = await CallAsync<Page<NoticeEntry>>("notices_page", new
        {
            project_id = plan.Project, selection_revision = plan.Revision, after, limit = PageSize
        });
        List<NoticeEntry> entries = Bounded(page, PageSize);
        NoticesList.ItemsSource = entries;
        _noticesNext = page.NextAfter;
        ClearMissingButton.Visibility = entries.Any(entry => entry.Notice.Name == "MissingTarget") || page.NextAfter is not null
            ? Visibility.Visible : Visibility.Collapsed;
    }

    private async Task PreparePeopleAsync(ProjectInfo project)
    {
        if (!project.Settings.PreferPeople)
        {
            return;
        }
        long? after = null;
        int processed = 0;
        do
        {
            PeoplePreparation page = await CallAsync<PeoplePreparation>("people_prepare", new
            {
                project_id = project.Project, expected_revision = project.Revision, after
            });
            if (page.Processed is < 0 or > 32 || page.NextAfter is long cursor && cursor <= (after ?? 0))
            {
                throw new HostFault("protocol_error");
            }
            if (!page.Available)
            {
                _peopleDetectionUnavailable = true;
                return;
            }
            processed += page.Processed;
            after = page.NextAfter;
            if (after is not null)
            {
                ShowStatus($"人物優先のために顔を検出しています（{processed:N0} 枚処理済み）");
            }
        } while (after is not null);
    }

    private async Task RegenerateAsync()
    {
        if (_view?.Project is not { } project)
        {
            return;
        }
        await PreparePeopleAsync(project);
        SetProject(await CallAsync<ProjectView>("reselect", new
        {
            project_id = project.Project, expected_revision = project.Revision
        }), fillSettings: false);
        ShowPlanStatus();
    }

    private void ShowPlanStatus()
    {
        if (_view?.Plan is not { } plan)
        {
            throw new HostFault("protocol_error");
        }
        ulong totalMs = _view.Project.Settings.TotalDurationMs(plan.SlotCount, plan.ChapterCount);
        ShowStatus(plan.SlotCount == 0
            ? "選べる写真がありませんでした。フォルダーの読み込みや対象期間を確認してみてください。"
            : plan.BlockingNotices > 0
                ? $"{plan.SlotCount} 枚を選びました（確認が必要な項目が {plan.BlockingNotices} 件あります）。"
                : $"{plan.SlotCount} 枚の写真を選びました（{DurationFormatting.Span(totalMs)}）！確認したら「次へ：動画を作る →」へ進めます。",
            warning: plan.SlotCount == 0 || plan.BlockingNotices != 0);
    }

    private Task ReloadAfterEditAsync(bool timelineFocus, int? timelineSlot = null) =>
        _simpleMode
            ? (_simpleScreen == SimpleScreen.Save ? ReloadSimpleSaveAsync() : Task.CompletedTask)
            : _currentScreen switch
            {
                Screen.Review => LoadReviewAsync(preserveCatalogPage: true),
                Screen.Timeline => ReloadTimelineAsync(timelineSlot ?? _timelineSlot ?? 0, timelineFocus),
                _ => Task.CompletedTask
            };

    // Stay on the page that holds the chosen slot. Returning to page 1 after each
    // move left slot 0 selected, so the next Ctrl+Down moved a different photo.
    private async Task ReloadTimelineAsync(int slot, bool restoreFocus)
    {
        if (_view?.Plan is { SlotCount: > 0 } plan)
        {
            slot = Math.Clamp(slot, 0, plan.SlotCount - 1);
        }
        int page = Math.Max(0, slot) / PageSize;
        _slotBack.Clear();
        for (int index = 0; index < page; index++)
        {
            _slotBack.Push(index == 0 ? null : (long)index * PageSize - 1);
        }
        await LoadSlotsAsync(page == 0 ? null : (long)page * PageSize - 1, resetPager: false);
        int selected = _slots.FindIndex(item => item.Slot == slot);
        if (selected >= 0)
        {
            TimelineList.SelectedIndex = selected;
        }
        if (restoreFocus)
        {
            FocusSelectedItem(TimelineList);
        }
    }

    private async Task ApplyCoreAsync(object[] edits, AssetKey? edited = null, int? timelineSlot = null, Action? onSaved = null)
    {
        if (_view?.Project is not { } project)
        {
            return;
        }
        bool timelineFocus = TimelineList.IsKeyboardFocusWithin;
        await PreparePeopleAsync(project);
        // The host saves the edit and the new selection in one transaction.
        SetProject(await CallAsync<ProjectView>("apply_edits", new
        {
            project_id = project.Project, expected_revision = project.Revision, edits, reselect = true
        }), fillSettings: false);
        if (edited is not null)
        {
            _sessionEdits.TryAdd(edited, null);
        }
        onSaved?.Invoke();
        ShowPlanStatus();
        await ReloadAfterEditAsync(timelineFocus, timelineSlot);
    }

    private async Task HistoryCoreAsync(string action)
    {
        if (_view?.Project is not { } project || (action == "undo" ? !project.CanUndo : !project.CanRedo))
        {
            return;
        }
        bool timelineFocus = TimelineList.IsKeyboardFocusWithin;
        await RunAsync(async () =>
        {
            await PreparePeopleAsync(project);
            SetProject(await CallAsync<ProjectView>(action, new
            {
                project_id = project.Project, expected_revision = project.Revision, reselect = true
            }), fillSettings: false);
            _sessionEdits.Clear();
            ShowPlanStatus();
            await ReloadAfterEditAsync(timelineFocus);
        });
    }

    private PhotoCard? CurrentPhoto() => ReviewTabs.SelectedIndex switch
    {
        0 => CatalogList.SelectedItem as PhotoCard,
        1 => BurstList.SelectedItem as PhotoCard,
        2 => NoticesList.SelectedItem is NoticeEntry entry
            ? new PhotoCard(entry.Notice.Target, entry.Notice.Target, entry.Notice.Target.Label, entry.Notice.Label,
                selected: _slots.Any(slot => slot.Selected == entry.Notice.Target),
                selectionSlot: _slots.FirstOrDefault(slot => slot.Selected == entry.Notice.Target)?.Slot,
                cardTitle: entry.Notice.Target.Label, cardSubtitle: entry.Notice.Label)
            : null,
        _ => null
    };

    private SelectionSlot? CurrentSlot() => TimelineList.SelectedItem is PhotoCard { Asset: { } asset }
        ? _slots.FirstOrDefault(slot => slot.Selected == asset) : null;

    private async void ReviewPhotoSelected(object sender, SelectionChangedEventArgs args)
    {
        if (!_loaded)
        {
            return;
        }
        UpdateControls();
        await DisplayPhotoAsync();
    }

    private async Task DisplayPhotoAsync()
    {
        PhotoCard? photo = CurrentPhoto();
        _previewed = photo?.Asset;
        ReviewPreview.Source = photo?.Thumbnail;
        ReviewTitle.Text = photo?.CardTitle ?? "左の一覧から写真を選んでください";
        ReviewDetails.Text = photo?.CardSubtitle ?? "";

        if (photo is null || _view?.Plan is null)
        {
            ReviewStatusPill.Visibility = Visibility.Collapsed;
        }
        else if (photo.Selected)
        {
            ReviewStatusPill.Visibility = Visibility.Visible;
            UiHints.SetTone(ReviewStatusPill, "success");
            ReviewStatusPillText.Text = photo.SelectionSlot is int s ? $"動画に入る（{s + 1}番目）" : "動画に入る";
        }
        else
        {
            ReviewStatusPill.Visibility = Visibility.Visible;
            UiHints.SetTone(ReviewStatusPill, "neutral");
            ReviewStatusPillText.Text = "動画に入らない";
        }

        CorrectionDate.SelectedDate = null;
        CorrectionTime.Text = CorrectionOffset.Text = CorrectionEvent.Text = "";
        _correctionBase = null;
        SelectionSlot? saved = await PreviewSlotAsync(photo);
        if (CurrentPhoto() != photo)
        {
            return;
        }
        if (saved is not null)
        {
            ReviewDetails.Text += $"\n選ばれた理由：{Labels.Reason(saved.Reason)}\n{saved.Quality.Label}";
            if (saved.Manual?.BurstSeparated == true)
            {
                ReviewDetails.Text += " ・ 連写から分離済み";
            }
            if (saved.Capture is { } capture)
            {
                _correctionBase = (saved.Selected, capture);
                CorrectionDate.SelectedDate = capture.Day.ToDateTime();
                CorrectionTime.Text = CorrectionClock(capture.Millis);
                CorrectionOffset.Text = capture.OffsetMinutes is int offset
                    ? $"{(offset < 0 ? "-" : "+")}{Math.Abs(offset) / 60:00}:{Math.Abs(offset) % 60:00}" : "";
            }
            if (saved.Event.ValueKind == System.Text.Json.JsonValueKind.Object &&
                saved.Event.TryGetProperty("Manual", out var manual) &&
                manual.ValueKind == System.Text.Json.JsonValueKind.Number && manual.TryGetInt64(out long manualEvent))
            {
                CorrectionEvent.Text = manualEvent.ToString(CultureInfo.InvariantCulture);
            }
        }
        if (photo?.ThumbnailKey is AssetKey key && _ready)
        {
            BitmapSource? image = await TryThumbnailAsync(key, _imageGeneration.Token);
            if (CurrentPhoto() == photo && _previewed == photo.Asset)
            {
                ReviewPreview.Source = image;
            }
        }
    }

    private async Task<SelectionSlot?> PreviewSlotAsync(PhotoCard? photo)
    {
        if (photo?.Asset is not AssetKey asset)
        {
            return null;
        }
        SelectionSlot? saved = _slots.FirstOrDefault(slot => slot.Selected == asset);
        if (saved is not null || photo.SelectionSlot is not int slot || _view?.Plan is not { } plan)
        {
            return saved;
        }
        try
        {
            Page<SelectionSlot> page = await CallAsync<Page<SelectionSlot>>("plan_page", new
            {
                project_id = plan.Project, selection_revision = plan.Revision,
                after = slot == 0 ? (long?)null : slot - 1, limit = 1
            }, _imageGeneration.Token);
            return Bounded(page, 1).FirstOrDefault(item => item.Slot == slot && item.Selected == asset);
        }
        catch (Exception error) when (error is HostFault or OperationCanceledException)
        {
            return null;
        }
    }

    private void CancelImageRequests()
    {
        var previous = _imageGeneration;
        _imageGeneration = new CancellationTokenSource();
        previous.Cancel();
        previous.Dispose();
    }

    private void ResetImages()
    {
        CancelImageRequests();
        _thumbnailCache.Clear();
        _thumbnailOrder.Clear();
        _pendingThumbnails.Clear();
        ReviewPreview.Source = null;
        HomeCover.Source = null;
        HomeCoverFrame.Visibility = Visibility.Collapsed;
    }

    private async Task UpdateHomeCoverAsync()
    {
        if (_view?.Plan is not { SlotCount: > 0 } plan)
        {
            return;
        }
        Page<SelectionSlot> page = await CallAsync<Page<SelectionSlot>>("plan_page", new
        {
            project_id = plan.Project, selection_revision = plan.Revision, after = (long?)null, limit = 1
        });
        if (Bounded(page, 1).FirstOrDefault() is SelectionSlot slot &&
            await TryThumbnailAsync(slot.Source, _imageGeneration.Token) is BitmapSource image)
        {
            HomeCover.Source = image;
            HomeCoverFrame.Visibility = Visibility.Visible;
        }
    }

    private async void ThumbnailLoaded(object sender, RoutedEventArgs args) =>
        await LoadVisibleThumbnailAsync((Image)sender);

    private async void ThumbnailRebound(object sender, DependencyPropertyChangedEventArgs args) =>
        await LoadVisibleThumbnailAsync((Image)sender);

    private async Task LoadVisibleThumbnailAsync(Image control)
    {
        if (!_ready || !control.IsVisible || control.DataContext is not PhotoCard { ThumbnailKey: { } key } card ||
            card.Thumbnail is not null || !_pendingThumbnails.Add(card))
        {
            return;
        }
        try
        {
            CancellationToken cancellation = _imageGeneration.Token;
            await Task.Delay(35, cancellation);
            if (control.IsVisible && ReferenceEquals(control.DataContext, card))
            {
                card.Thumbnail = await TryThumbnailAsync(key, cancellation);
            }
        }
        catch (OperationCanceledException)
        {
            // A new page has replaced this container.
        }
        finally
        {
            _pendingThumbnails.Remove(card);
        }
    }

    private async Task<BitmapSource?> TryThumbnailAsync(AssetKey key, CancellationToken cancellation, bool foreground = false)
    {
        if (_thumbnailCache.TryGetValue(key, out BitmapSource? cached))
        {
            return cached;
        }
        try
        {
            if (!foreground)
            {
                await _thumbnailWork.WaitAsync(cancellation);
            }
            try
            {
                if (_thumbnailCache.TryGetValue(key, out cached))
                {
                    return cached;
                }
                ThumbnailReply reply = await CallAsync<ThumbnailReply>("thumbnail", new { asset = key }, cancellation);
                BitmapSource image = await Task.Run(() => reply.Decode(key), cancellation);
                cancellation.ThrowIfCancellationRequested();
                if (_thumbnailCache.TryGetValue(key, out cached))
                {
                    return cached;
                }
                if (_thumbnailCache.Count >= 96)
                {
                    _thumbnailCache.Remove(_thumbnailOrder.Dequeue());
                }
                _thumbnailCache[key] = image;
                _thumbnailOrder.Enqueue(key);
                return image;
            }
            finally
            {
                if (!foreground)
                {
                    _thumbnailWork.Release();
                }
            }
        }
        catch (Exception error) when (error is HostFault or OperationCanceledException)
        {
            return null;
        }
    }

    private async void ReviewTabChanged(object sender, SelectionChangedEventArgs args)
    {
        if (_loaded && ReferenceEquals(sender, args.OriginalSource) && _ready && _currentScreen == Screen.Review)
        {
            await RunAsync(LoadReviewTabAsync, clearStatus: false);
            await DisplayPhotoAsync();
        }
    }

    private async void BurstSlotChanged(object sender, SelectionChangedEventArgs args)
    {
        if (_loaded && _currentScreen == Screen.Review && ReviewTabs.SelectedIndex == 1)
        {
            await RunAsync(() => LoadBurstAsync(null), clearStatus: false);
        }
    }

    private async void NoticeSelected(object sender, SelectionChangedEventArgs args)
    {
        if (_loaded)
        {
            UpdateControls();
            await DisplayPhotoAsync();
        }
    }

    private async void TimelineSlotChanged(object sender, SelectionChangedEventArgs args)
    {
        if (CurrentSlot() is SelectionSlot slot)
        {
            _timelineSlot = slot.Slot;
        }
        SyncSelectedSlotCaption();
        SyncSelectedSlotChapter();
        SyncSelectedSlotAdjust();
        if (_loaded)
        {
            UpdateControls();
            await UpdateTimelineSelectedPreviewAsync();
        }
    }

    private async Task UpdateTimelineSelectedPreviewAsync()
    {
        if (TimelineSelectedPreview is null || TimelineSelectedInfo is null)
        {
            return;
        }
        SelectionSlot? slot = CurrentSlot();
        if (slot is null)
        {
            TimelineSelectedPreview.Source = null;
            TimelineSelectedInfo.Text = "写真を選ぶと「ひとこと文字」や「区切りスライド」を設定できます";
            UpdateSlotEditorDrawerHeaders();
            return;
        }
        string kindTag = slot.IsVideo ? "動画 ・ " : "";
        var notes = new List<string>();
        if (!string.IsNullOrWhiteSpace(slot.Caption))
        {
            notes.Add($"文字「{slot.Caption}」");
        }
        if (slot.Chapter is { } ch)
        {
            notes.Add($"区切り「{ch.Title}」");
        }
        if (slot.DurationMs is uint customMs)
        {
            notes.Add($"{DurationFormatting.Seconds(customMs)}");
        }
        if (slot.Focus is not null)
        {
            notes.Add("切り抜き調整済");
        }
        if (slot.IsVideo && (slot.VideoStartMs is not null || slot.VideoAudio is not null))
        {
            notes.Add("動画設定済");
        }
        string suffix = notes.Count > 0 ? $"　・　{string.Join(" ／ ", notes)}" : "";
        TimelineSelectedInfo.Text = $"#{slot.Slot + 1}　{kindTag}{slot.Capture?.ShortLabel ?? slot.Selected.Label}{suffix}";
        UpdateSlotEditorDrawerHeaders();
        TimelineSelectedPreview.Source = (TimelineList.SelectedItem as PhotoCard)?.Thumbnail;
        if (_ready)
        {
            BitmapSource? image = await TryThumbnailAsync(slot.Source, _imageGeneration.Token);
            if (CurrentSlot()?.Selected == slot.Selected)
            {
                TimelineSelectedPreview.Source = image;
            }
        }
    }

    private void ToggleTimelineCaptionTab(object sender, RoutedEventArgs args) =>
        SetTimelineDrawerTab(_timelineDrawerTab == "caption" ? "" : "caption");

    private void ToggleTimelineChapterTab(object sender, RoutedEventArgs args) =>
        SetTimelineDrawerTab(_timelineDrawerTab == "chapter" ? "" : "chapter");

    private void ToggleTimelineAdjustTab(object sender, RoutedEventArgs args) =>
        SetTimelineDrawerTab(_timelineDrawerTab == "adjust" ? "" : "adjust");

    private void CollapseTimelineSlotEditor(object sender, RoutedEventArgs args) =>
        SetTimelineDrawerTab("");

    private void SetTimelineDrawerTab(string tab)
    {
        _timelineDrawerTab = tab;
        if (TimelineSlotEditorBody is not null)
        {
            TimelineSlotEditorBody.Visibility = string.IsNullOrEmpty(tab) ? Visibility.Collapsed : Visibility.Visible;
        }
        if (TimelineCaptionEditorPanel is not null)
        {
            TimelineCaptionEditorPanel.Visibility = tab == "caption" ? Visibility.Visible : Visibility.Collapsed;
        }
        if (TimelineChapterEditorPanel is not null)
        {
            TimelineChapterEditorPanel.Visibility = tab == "chapter" ? Visibility.Visible : Visibility.Collapsed;
        }
        if (TimelineAdjustEditorPanel is not null)
        {
            TimelineAdjustEditorPanel.Visibility = tab == "adjust" ? Visibility.Visible : Visibility.Collapsed;
        }
        if (CollapseSlotEditorButton is not null)
        {
            CollapseSlotEditorButton.Visibility = string.IsNullOrEmpty(tab) ? Visibility.Collapsed : Visibility.Visible;
        }
        UpdateSlotEditorDrawerHeaders();
    }

    private void UpdateSlotEditorDrawerHeaders()
    {
        SelectionSlot? slot = CurrentSlot();
        if (ToggleCaptionDrawerButton is not null)
        {
            bool hasCaption = !string.IsNullOrWhiteSpace(slot?.Caption);
            ToggleCaptionDrawerButton.Content = hasCaption ? "ひとこと文字 ●" : "ひとこと文字";
            UiHints.SetIsActive(ToggleCaptionDrawerButton, _timelineDrawerTab == "caption");
        }
        if (ToggleChapterDrawerButton is not null)
        {
            bool hasChapter = slot?.Chapter is not null;
            ToggleChapterDrawerButton.Content = hasChapter ? "区切りスライド ●" : "区切りスライド";
            UiHints.SetIsActive(ToggleChapterDrawerButton, _timelineDrawerTab == "chapter");
        }
        if (ToggleAdjustDrawerButton is not null)
        {
            bool hasAdjust = slot is not null && (slot.DurationMs is not null || slot.Focus is not null
                || slot.VideoStartMs is not null || slot.VideoAudio is not null);
            ToggleAdjustDrawerButton.Content = hasAdjust ? "秒数・位置・動画 ●" : "秒数・位置・動画";
            UiHints.SetIsActive(ToggleAdjustDrawerButton, _timelineDrawerTab == "adjust");
        }
    }

    private void ToggleCatalogViewMode(object sender, RoutedEventArgs args) =>
        ApplyCatalogViewMode(!_catalogGridView, save: true);

    private void ApplyCatalogViewMode(bool grid, bool save)
    {
        _catalogGridView = grid;
        if (CatalogList is not null)
        {
            CatalogList.ItemTemplate = (DataTemplate)FindResource(grid ? "PhotoGridTemplate" : "PhotoTemplate");
            var panelFactory = grid
                ? new FrameworkElementFactory(typeof(TileWrapPanel))
                : new FrameworkElementFactory(typeof(VirtualizingStackPanel));
            if (grid)
            {
                panelFactory.SetValue(TileWrapPanel.MinItemWidthProperty, 124.0);
            }
            CatalogList.ItemsPanel = new ItemsPanelTemplate(panelFactory);
            CatalogList.ItemContainerStyle = grid ? (Style)FindResource("TileItem") : null;
        }
        if (CatalogViewModeButton is not null)
        {
            CatalogViewModeButton.Content = grid ? "リスト" : "グリッド";
            UiHints.SetIcon(CatalogViewModeButton, (Geometry)FindResource(grid ? "IconList" : "IconGrid"));
        }
        if (save)
        {
            UiPreferencesData current = _preferences.Load();
            if (current.CatalogGridView != grid)
            {
                _preferences.Save(current with { CatalogGridView = grid });
            }
        }
    }

    private void ToggleTimelineViewMode(object sender, RoutedEventArgs args) =>
        ApplyTimelineViewMode(!_timelineGridView, save: true);

    private void ApplyTimelineViewMode(bool grid, bool save)
    {
        _timelineGridView = grid;
        if (TimelineList is not null)
        {
            TimelineList.ItemTemplate = (DataTemplate)FindResource(grid ? "PhotoGridTemplate" : "PhotoTemplate");
            var panelFactory = grid
                ? new FrameworkElementFactory(typeof(TileWrapPanel))
                : new FrameworkElementFactory(typeof(VirtualizingStackPanel));
            if (grid)
            {
                panelFactory.SetValue(TileWrapPanel.MinItemWidthProperty, 124.0);
            }
            TimelineList.ItemsPanel = new ItemsPanelTemplate(panelFactory);
            TimelineList.ItemContainerStyle = grid ? (Style)FindResource("TileItem") : null;
        }
        if (TimelineViewModeButton is not null)
        {
            TimelineViewModeButton.Content = grid ? "リスト" : "グリッド";
            UiHints.SetIcon(TimelineViewModeButton, (Geometry)FindResource(grid ? "IconList" : "IconGrid"));
        }
        if (save)
        {
            UiPreferencesData current = _preferences.Load();
            if (current.TimelineGridView != grid)
            {
                _preferences.Save(current with { TimelineGridView = grid });
            }
        }
    }

    private void TimelineListDoubleClicked(object sender, MouseButtonEventArgs args)
    {
        if (CurrentSlot() is SelectionSlot slot)
        {
            ShowPhotoZoom(slot.Source, $"#{slot.Slot + 1}　{slot.Capture?.ShortLabel ?? slot.Selected.Label}",
                (TimelineList.SelectedItem as PhotoCard)?.Thumbnail ?? TimelineSelectedPreview?.Source as BitmapSource,
                slot.IsVideo);
        }
    }

    private void OpenPhotoZoom(object sender, MouseButtonEventArgs args)
    {
        if (CurrentPhoto() is { Asset: AssetKey key } card)
        {
            ShowPhotoZoom(card.ThumbnailKey ?? key, ReviewTitle.Text,
                card.Thumbnail ?? ReviewPreview.Source as BitmapSource, card.IsVideo);
        }
    }

    private void OpenTimelinePhotoZoom(object sender, MouseButtonEventArgs args)
    {
        if (CurrentSlot() is SelectionSlot slot)
        {
            ShowPhotoZoom(slot.Source, $"#{slot.Slot + 1}　{slot.Capture?.ShortLabel ?? slot.Selected.Label}",
                TimelineSelectedPreview.Source as BitmapSource, slot.IsVideo);
        }
    }

    private void ShowPhotoZoom(AssetKey key, string title, BitmapSource? thumbnail, bool isVideo)
    {
        if (!_ready || _closing)
        {
            return;
        }
        using var closing = new CancellationTokenSource();
        CancellationToken token = closing.Token;
        var dialog = new Window
        {
            Owner = this,
            Title = title,
            Icon = Icon,
            Width = 820,
            Height = 620,
            MinWidth = 480,
            MinHeight = 360,
            WindowStartupLocation = WindowStartupLocation.CenterOwner,
            ShowInTaskbar = false,
            Background = (Brush)FindResource("Stage"),
            FontFamily = FontFamily,
            FontSize = FontSize,
            Language = Language,
            UseLayoutRounding = true
        };
        WindowTheme.Apply(dialog, dark: true);
        dialog.KeyDown += (_, e) => { if (e.Key == Key.Escape) dialog.Close(); };
        var img = new Image { Source = thumbnail ?? _thumbnailCache.GetValueOrDefault(key), Stretch = Stretch.Uniform, Margin = new Thickness(18) };
        RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
        UiHints.SetClipRadius(img, 8);
        // The opening double-click can release its button over this image.
        // Only a new press inside the zoom window should dismiss it.
        bool pressedOnPhoto = false;
        img.MouseLeftButtonDown += (_, _) => pressedOnPhoto = true;
        img.MouseLeave += (_, _) => pressedOnPhoto = false;
        img.MouseLeftButtonUp += (_, _) =>
        {
            if (pressedOnPhoto)
            {
                dialog.Close();
            }
        };
        var status = new TextBlock
        {
            Text = isVideo ? "読み込み中…" : "元の写真を読み込み中…", Foreground = Brushes.White,
            Background = Brushes.Black, IsHitTestVisible = false,
            HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom,
            Visibility = !isVideo || img.Source is null ? Visibility.Visible : Visibility.Collapsed
        };
        var content = new Grid();
        content.Children.Add(img);
        content.Children.Add(status);
        dialog.Content = content;
        dialog.Loaded += (_, _) => Motion.Pop(img);
        dialog.ContentRendered += async (_, _) =>
        {
            try
            {
                if (img.Source is null)
                {
                    img.Source = await TryThumbnailAsync(key, token, foreground: true);
                    token.ThrowIfCancellationRequested();
                    if (isVideo && img.Source is not null)
                    {
                        status.Visibility = Visibility.Collapsed;
                    }
                }
                if (!isVideo)
                {
                    img.Source = await ReadPreviewFrameAsync(key, "Landscape1080p", "Letterbox", "detail", token);
                }
            }
            catch (HostFault)
            {
                if (img.Source is not null)
                {
                    status.Text = "元の写真を開けないため、サムネイルを表示しています";
                    status.Visibility = Visibility.Visible;
                    return;
                }
            }
            catch (OperationCanceledException)
            {
                return;
            }
            status.Text = "この写真はプレビューできません";
            status.Visibility = img.Source is null ? Visibility.Visible : Visibility.Collapsed;
        };
        dialog.Closed += (_, _) => closing.Cancel();
        dialog.ShowDialog();
    }
    private async void CatalogFilterChanged(object sender, SelectionChangedEventArgs args)
    {
        if (_loaded && _currentScreen == Screen.Review && _view?.Plan is not null)
        {
            await RunAsync(() => LoadCatalogAsync(null));
        }
    }

    private async void NextCatalog(object sender, RoutedEventArgs args)
    {
        if (_catalogPages.Next is long next)
        {
            await RunAsync(() => LoadCatalogAsync(next));
        }
    }

    private async void PrevCatalog(object sender, RoutedEventArgs args)
    {
        if (_catalogPages.CanGoBack)
        {
            await RunAsync(() => LoadCatalogAsync(_catalogPages.Previous));
        }
    }
    private async void NextBurst(object sender, RoutedEventArgs args) => await RunAsync(() => LoadBurstAsync(_burstNext));
    private async void NextNotices(object sender, RoutedEventArgs args) => await RunAsync(() => LoadNoticesAsync(_noticesNext));
    private async void ReselectClicked(object sender, RoutedEventArgs args)
    {
        bool timelineFocus = TimelineList.IsKeyboardFocusWithin;
        await RunAsync(async () => { await RegenerateAsync(); await ReloadAfterEditAsync(timelineFocus); });
    }
    private async void UndoClicked(object sender, RoutedEventArgs args) => await HistoryCoreAsync("undo");
    private async void RedoClicked(object sender, RoutedEventArgs args) => await HistoryCoreAsync("redo");

    private async void PinSelected(object sender, RoutedEventArgs args) => await SetDecisionAsync("Pin");
    private async void IncludeSelected(object sender, RoutedEventArgs args) => await SetDecisionAsync("Include");
    private async void ExcludeSelected(object sender, RoutedEventArgs args) => await SetDecisionAsync("Exclude");
    private async Task SetDecisionAsync(string decision)
    {
        if (CurrentPhoto()?.Asset is AssetKey key)
        {
            await RunAsync(() => SetPhotoDecisionAsync(key, decision));
        }
    }

    private async void ClearSelected(object sender, RoutedEventArgs args)
    {
        if (CurrentPhoto()?.Asset is AssetKey key)
        {
            await RunAsync(() => ClearPhotoEditsAsync(key));
        }
    }

    private async void ClearNotice(object sender, RoutedEventArgs args)
    {
        if (NoticesList.SelectedItem is NoticeEntry { Notice: { BlocksExport: true, Target: { } key } })
        {
            await RunAsync(() => ClearPhotoEditsAsync(key));
        }
    }

    private async void ClearMissingNotices(object sender, RoutedEventArgs args) =>
        await RunAsync(ClearMissingPhotoEditsCoreAsync);

    /// Clears every saved choice ("必ず入れる", "使わない", order, date, ...) on
    /// photos that no registered folder holds any more, typically after a folder
    /// was removed. Such a choice cannot be applied, and a forcing one holds the
    /// MP4 export, so this is the one-step way out. Undo brings them back.
    private async Task ClearMissingPhotoEditsCoreAsync()
    {
        if (_view?.Plan is not { } plan)
        {
            return;
        }
        var missing = new List<AssetKey>();
        long? after = null;
        do
        {
            Page<NoticeEntry> page = await CallAsync<Page<NoticeEntry>>("notices_page", new
            {
                project_id = plan.Project, selection_revision = plan.Revision, after, limit = PageSize
            });
            missing.AddRange(Bounded(page, PageSize)
                .Where(entry => entry.Notice.Name == "MissingTarget")
                .Select(entry => entry.Notice.Target));
            after = page.NextAfter;
        } while (after is not null);
        AssetKey[] keys = missing.Distinct().ToArray();
        if (keys.Length == 0)
        {
            ShowStatus("見つからない写真への指定はありませんでした。「確認が必要」の内容を確認してください。", warning: true);
            return;
        }
        await ApplyCoreAsync(keys.Select(Edits.Clear).ToArray(), onSaved: () =>
        {
            foreach (AssetKey key in keys)
            {
                _sessionEdits.Remove(key);
            }
        });
        ShowStatus($"見つからない写真 {keys.Length:N0} 枚への指定を解除しました。「元に戻す」で取り消せます。");
    }

    private Task SetPhotoDecisionAsync(AssetKey key, string decision) =>
        ApplyCoreAsync([Edits.Media(key, "Decision", decision)], onSaved: () => _sessionEdits[key] = decision);

    private Task ClearPhotoEditsAsync(AssetKey key) =>
        ApplyCoreAsync([Edits.Clear(key)], onSaved: () => _sessionEdits.Remove(key));

    private async void BurstListKey(object sender, KeyEventArgs args)
    {
        if (args.Key == Key.Enter && SwapButton.IsEnabled)
        {
            args.Handled = true;
            await SwapBurstCoreAsync();
        }
    }

    private async void SwapBurst(object sender, RoutedEventArgs args) => await SwapBurstCoreAsync();

    private async void SplitBurst(object sender, RoutedEventArgs args)
    {
        if (_burstCanSplit && BurstSlotPicker.SelectedItem is SelectionSlot { BurstAnchor: { } anchor } &&
            BurstList.SelectedItem is PhotoCard { Asset: { } member })
        {
            await RunAsync(() => ApplyCoreAsync([Edits.SplitBurst(anchor, member)]));
        }
    }

    private async Task SwapBurstCoreAsync()
    {
        if (BurstSlotPicker.SelectedItem is SelectionSlot slot &&
            BurstList.SelectedItem is PhotoCard { Selected: false, Asset: { } replacement } &&
            replacement != slot.Selected)
        {
            await RunAsync(() => ApplyCoreAsync(Edits.Replace(slot, replacement), replacement));
        }
    }

    private async void SaveCorrection(object sender, RoutedEventArgs args)
    {
        if (CurrentPhoto()?.Asset is not AssetKey key)
        {
            return;
        }
        if (CorrectionDate.SelectedDate is not DateTime date ||
            !TryCorrectionMillis(CorrectionTime.Text, _correctionBase is { } current && current.Asset == key ? current.Capture : null,
                out int millis) ||
            !TryOffset(CorrectionOffset.Text, out int? offset))
        {
            ShowStatus("撮影日・時刻・時差の入力形式を確認してください（時刻は 14:30 のように入力します。時差は空欄でOKです）。", warning: true);
            return;
        }
        var capture = new Capture(WireDay.From(date), millis, offset);
        await RunAsync(() => ApplyCoreAsync([Edits.Media(key, "Capture", capture)], key));
    }

    private async void SaveEvent(object sender, RoutedEventArgs args)
    {
        if (CurrentPhoto()?.Asset is not AssetKey key)
        {
            return;
        }
        long? value = null;
        if (!string.IsNullOrWhiteSpace(CorrectionEvent.Text))
        {
            if (!long.TryParse(CorrectionEvent.Text, out long eventId))
            {
                ShowStatus("イベント番号は数字か空欄にしてください。", warning: true);
                return;
            }
            value = eventId;
        }
        await RunAsync(() => ApplyCoreAsync([Edits.Media(key, "Event", value)], key));
    }

    // Show seconds when the saved time has them, so a date-only correction does not
    // move the photo to the start of its minute and out of its burst.
    internal static string CorrectionClock(int millis)
    {
        var time = TimeSpan.FromMilliseconds(millis);
        return time.ToString(time.Seconds == 0 && time.Milliseconds == 0 ? @"hh\:mm" : @"hh\:mm\:ss", CultureInfo.InvariantCulture);
    }

    internal static bool TryCorrectionMillis(string text, Capture? saved, out int millis)
    {
        text = text.Trim();
        if (saved is not null && text == CorrectionClock(saved.Millis))
        {
            // Unchanged clock text keeps the stored sub-second value.
            millis = saved.Millis;
            return true;
        }
        millis = 0;
        if (!TimeOnly.TryParseExact(text, ["HH:mm", "HH:mm:ss"], CultureInfo.InvariantCulture, DateTimeStyles.None,
                out TimeOnly time))
        {
            return false;
        }
        millis = (int)time.ToTimeSpan().TotalMilliseconds;
        return true;
    }

    internal static bool TryOffset(string text, out int? offset)
    {
        offset = null;
        text = text.Trim();
        if (text.Length == 0)
        {
            return true;
        }
        if (text.Length != 6 || text[0] is not ('+' or '-') ||
            !TimeOnly.TryParseExact(text[1..], "HH:mm", CultureInfo.InvariantCulture, DateTimeStyles.None, out TimeOnly clock))
        {
            return false;
        }
        offset = (text[0] == '-' ? -1 : 1) * (clock.Hour * 60 + clock.Minute);
        return true;
    }

    private async void NextSlots(object sender, RoutedEventArgs args)
    {
        if (_slotsNext is long next)
        {
            await RunAsync(async () =>
            {
                long? previous = _slotsAfter;
                await LoadSlotsAsync(next, resetPager: false);
                _slotBack.Push(previous);
            });
        }
    }

    private async void PrevSlots(object sender, RoutedEventArgs args)
    {
        if (_slotBack.TryPeek(out long? previous))
        {
            await RunAsync(async () =>
            {
                await LoadSlotsAsync(previous, resetPager: false);
                _slotBack.Pop();
            });
        }
    }

    private async void MoveFirst(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot() is SelectionSlot slot && slot.Slot > 0)
        {
            await MoveToSlotAsync(slot.Slot, 0);
        }
    }

    private async void MoveLast(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot() is SelectionSlot slot && _view?.Plan is PlanInfo plan && slot.Slot + 1 < plan.SlotCount)
        {
            await MoveToSlotAsync(slot.Slot, plan.SlotCount - 1);
        }
    }

    private async void MoveEarlier(object sender, RoutedEventArgs args) => await MoveCoreAsync(-1);
    private async void MoveLater(object sender, RoutedEventArgs args) => await MoveCoreAsync(1);
    private async Task MoveCoreAsync(int change)
    {
        if (CurrentSlot() is not SelectionSlot slot || _view?.Plan is not PlanInfo plan)
        {
            return;
        }
        int adjacent = slot.Slot + change;
        if (adjacent < 0 || adjacent >= plan.SlotCount)
        {
            return;
        }
        await RunAsync(async () =>
        {
            SelectionSlot? other = _slots.FirstOrDefault(item => item.Slot == adjacent);
            if (other is null)
            {
                Page<SelectionSlot> page = await CallAsync<Page<SelectionSlot>>("plan_page", new
                {
                    project_id = plan.Project, selection_revision = plan.Revision,
                    after = adjacent == 0 ? (long?)null : adjacent - 1, limit = 1
                });
                other = Bounded(page, 1).FirstOrDefault(item => item.Slot == adjacent);
            }
            if (other is null)
            {
                throw new HostFault("protocol_error");
            }
            await ApplyCoreAsync(Edits.Move(slot, other), slot.Selected, timelineSlot: adjacent);
        });
    }

    private async Task MoveToSlotAsync(int fromSlot, int toSlot)
    {
        if (_view?.Plan is not PlanInfo plan || fromSlot == toSlot ||
            fromSlot < 0 || fromSlot >= plan.SlotCount || toSlot < 0 || toSlot >= plan.SlotCount)
        {
            return;
        }
        await RunAsync(async () =>
        {
            int min = Math.Min(fromSlot, toSlot);
            int max = Math.Max(fromSlot, toSlot);
            var range = new List<SelectionSlot>();
            long? after = min == 0 ? null : min - 1;
            while (range.Count < max - min + 1)
            {
                int need = Math.Min(PageSize, max - min + 1 - range.Count);
                Page<SelectionSlot> page = await CallAsync<Page<SelectionSlot>>("plan_page", new
                {
                    project_id = plan.Project, selection_revision = plan.Revision, after, limit = need
                });
                List<SelectionSlot> items = Bounded(page, need);
                if (items.Count == 0)
                {
                    break;
                }
                range.AddRange(items);
                after = page.NextAfter;
                if (after is null)
                {
                    break;
                }
            }
            SelectionSlot? moved = range.FirstOrDefault(item => item.Slot == fromSlot);
            if (moved is null || range.Count < max - min + 1)
            {
                throw new HostFault("protocol_error");
            }
            var edits = new List<object> { Edits.Media(moved.Selected, "Order", toSlot) };
            foreach (SelectionSlot item in range)
            {
                if (item.Slot == fromSlot)
                {
                    continue;
                }
                int shifted = fromSlot < toSlot ? item.Slot - 1 : item.Slot + 1;
                edits.Add(Edits.Media(item.Selected, "Order", shifted));
            }
            await ApplyCoreAsync([.. edits], moved.Selected, timelineSlot: toSlot);
        });
    }

    private void TimelineListMouseDown(object sender, MouseButtonEventArgs args)
    {
        _timelineDragStart = args.GetPosition(TimelineList);
        _timelineDragSlot = SlotFromVisual(args.OriginalSource as DependencyObject);
    }

    private void TimelineListMouseMove(object sender, MouseEventArgs args)
    {
        if (args.LeftButton != MouseButtonState.Pressed || _timelineDragStart is not Point start ||
            _timelineDragSlot is not SelectionSlot dragged || _busy)
        {
            return;
        }
        Point current = args.GetPosition(TimelineList);
        if (Math.Abs(current.X - start.X) < SystemParameters.MinimumHorizontalDragDistance &&
            Math.Abs(current.Y - start.Y) < SystemParameters.MinimumVerticalDragDistance)
        {
            return;
        }
        _timelineDragStart = null;
        DragDrop.DoDragDrop(TimelineList, new DataObject(typeof(SelectionSlot), dragged), DragDropEffects.Move);
        _timelineDragSlot = null;
    }

    private void TimelineListDragOver(object sender, DragEventArgs args)
    {
        args.Effects = args.Data.GetDataPresent(typeof(SelectionSlot)) ? DragDropEffects.Move : DragDropEffects.None;
        args.Handled = true;
    }

    private async void TimelineListDrop(object sender, DragEventArgs args)
    {
        if (args.Data.GetData(typeof(SelectionSlot)) is not SelectionSlot dragged)
        {
            return;
        }
        SelectionSlot? target = SlotFromVisual(args.OriginalSource as DependencyObject);
        if (target is not null && target.Slot != dragged.Slot)
        {
            await MoveToSlotAsync(dragged.Slot, target.Slot);
        }
    }

    private SelectionSlot? SlotFromVisual(DependencyObject? source)
    {
        while (source is not null && source is not ListBoxItem)
        {
            source = VisualTreeHelper.GetParent(source);
        }
        return (source as ListBoxItem)?.DataContext is PhotoCard { Asset: { } asset }
            ? _slots.FirstOrDefault(slot => slot.Selected == asset)
            : null;
    }

    private void ReviewBurst(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot() is SelectionSlot slot)
        {
            _focusBurstSlot = slot.Selected;
            ReviewTabs.SelectedIndex = 1;
            BurstSlotPicker.SelectedItem = slot;
            Navigate(Screen.Review);
        }
    }

    private void OpenNotices(object sender, RoutedEventArgs args)
    {
        ReviewTabs.SelectedIndex = 2;
        Navigate(Screen.Review);
    }

    private void UseSlotCount(object sender, RoutedEventArgs args)
    {
        if (_view?.Plan is { SlotCount: > 0, Unfilled: > 0 } plan)
        {
            Navigate(Screen.Settings);
            TargetCount.Text = plan.SlotCount.ToString(CultureInfo.InvariantCulture);
            TargetCount.Focus();
            TargetCount.SelectAll();
            ShowStatus("現在の枚数を目標枚数に入力しました。よろしければ「この条件で写真を自動で選ぶ →」を押してください。");
        }
    }
}
