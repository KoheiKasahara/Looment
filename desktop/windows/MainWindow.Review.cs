using System.Globalization;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media.Imaging;

namespace Momentia.Desktop;

public partial class MainWindow
{
    private readonly SemaphoreSlim _thumbnailWork = new(2);
    private readonly Dictionary<AssetKey, BitmapSource> _thumbnailCache = [];
    private readonly Queue<AssetKey> _thumbnailOrder = new();
    private readonly HashSet<PhotoCard> _pendingThumbnails = [];
    private CancellationTokenSource _imageGeneration = new();
    private long? _catalogAfter;
    private long? _catalogNext;
    private long? _burstNext;
    private long? _noticesNext;
    private long? _slotsAfter;
    private long? _slotsNext;
    private readonly Stack<long?> _slotBack = new();
    private List<SelectionSlot> _slots = [];
    private AssetKey? _focusBurstSlot;
    private AssetKey? _previewed;

    private void RenderPlanSummary()
    {
        if (_view?.Plan is not { } plan)
        {
            TimelineSummary.Text = "選別結果なし";
            NoticeSummary.Text = "再選別すると確認できます。";
            ExportExplanation.Text = "期間と素材を確認し、再選別してください。";
            return;
        }
        TimelineSummary.Text = $"{plan.SlotCount} 枚・{plan.SlotCount} 秒"
            + (plan.Unfilled == 0 ? "" : $"　不足 {plan.Unfilled} 枠");
        NoticeSummary.Text = $"要確認 {plan.BlockingNotices}　日時不明 {plan.UnresolvedDates}　"
            + $"未接続・未取得 {plan.Unavailable}　解析待ち {plan.PendingFeatures}";
        ExportExplanation.Text = plan.BlockingNotices > 0
            ? $"{plan.BlockingNotices} 件の要確認項目を解決してください。"
            : plan.SlotCount == 0 ? "対象期間に採用できる素材がありません。"
            : plan.SlotCount > ExportSlotLimit ? $"書き出し上限は {ExportSlotLimit} 枚です。期間設定で目標枚数を調整してください。"
            : "出力先を明示して書き出します。既存のMP4は上書きしません。";
    }

    private async Task LoadReviewAsync()
    {
        if (_view?.Plan is not null && _slots.Count == 0)
        {
            await LoadSlotsAsync(null, resetPager: true);
        }
        if (ReviewTabs.SelectedIndex == 0)
        {
            await LoadCatalogAsync(null);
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
        Page<CatalogRow> page = await CallAsync<Page<CatalogRow>>("catalog_page", new { after, limit = PageSize });
        var rows = Bounded(page, PageSize);
        CancelImageRequests();
        var selected = _slots.Select(slot => slot.Selected).ToHashSet();
        CatalogList.ItemsSource = rows.Select(row =>
        {
            AssetKey? asset = row.Asset;
            bool knownSelected = asset is not null && selected.Contains(asset);
            string caption = $"{Labels.Format(row.Format)}　{row.Status}　{row.Capture?.Label ?? "撮影日時不明"}";
            if (knownSelected)
            {
                caption = $"採用中　{caption}";
            }
            if (row.Reason is not null)
            {
                caption += $"　{Labels.Error(row.Reason)}";
            }
            return new PhotoCard(asset, row.Available && row.ThumbnailReady ? asset : null,
                $"写真 {row.MediaId}", caption, knownSelected);
        }).ToList();
        _catalogAfter = after;
        _catalogNext = page.NextAfter;
        CatalogList.SelectedIndex = rows.Count > 0 ? 0 : -1;
        CatalogEmpty.Visibility = rows.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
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
            BurstSlotPicker.ItemsSource = null;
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
        TimelineList.ItemsSource = _slots.Select(slot => new PhotoCard(slot.Selected, slot.Source,
            slot.Label, $"{slot.Description}\n{slot.Quality.Label}", selected: true, slot.Quality)).ToList();
        TimelineList.SelectedIndex = _slots.Count > 0 ? 0 : -1;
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
            BurstSummary.Text = "撮影日時と採用枠を確認してください。";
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
        BurstList.ItemsSource = members.Select(member => new PhotoCard(member.Asset, member.Source, member.Asset.Label,
            $"{(member.Selected ? "採用中" : "入れ替え候補")}　{member.Quality.Label}", member.Selected, member.Quality)).ToList();
        BurstList.SelectedIndex = members.FindIndex(member => !member.Selected);
        if (BurstList.SelectedIndex < 0 && members.Count > 0)
        {
            BurstList.SelectedIndex = 0;
        }
        BurstSummary.Text = members.Count == 0
            ? "連写の内訳がまだありません。再選別すると内訳を確認できます。"
            : members.Count == 1 && after is null && page.NextAfter is null
                ? "この連写に入れ替え候補はありません。"
                : $"{anchor.Label} を基準にした連写";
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
        NoticesList.ItemsSource = Bounded(page, PageSize);
        _noticesNext = page.NextAfter;
    }

    private async Task RegenerateAsync()
    {
        if (_view?.Project is not { } project)
        {
            return;
        }
        SetProject(await CallAsync<ProjectView>("reselect", new
        {
            project_id = project.Project, expected_revision = project.Revision
        }), fillSettings: false);
        if (_view?.Plan is not { } plan)
        {
            throw new HostFault("protocol_error");
        }
        ShowStatus(plan.SlotCount == 0
            ? "採用枠がありません。索引、期間、撮影日時を確認してください。"
            : $"選別結果を保存しました。採用 {plan.SlotCount} 枚・要確認 {plan.BlockingNotices} 件。",
            warning: plan.SlotCount == 0 || plan.BlockingNotices != 0);
    }

    private Task ReloadAfterEditAsync() => _currentScreen switch
    {
        Screen.Review => LoadReviewAsync(),
        Screen.Timeline => LoadSlotsAsync(null, resetPager: true),
        _ => Task.CompletedTask
    };

    private async Task ApplyCoreAsync(object[] edits, AssetKey? edited = null)
    {
        if (_view?.Project is not { } project)
        {
            return;
        }
        SetProject(await CallAsync<ProjectView>("apply_edits", new
        {
            project_id = project.Project, expected_revision = project.Revision, edits
        }), fillSettings: false);
        if (edited is not null)
        {
            _knownEdited.Add(edited.MediaId);
        }
        // A mutation can commit even if the following reselect is refused by the host.
        // Keep the new revision visible and do not retry the edit automatically.
        await RegenerateAsync();
        await ReloadAfterEditAsync();
    }

    private async Task HistoryCoreAsync(string action)
    {
        if (_view?.Project is not { } project || (action == "undo" ? !project.CanUndo : !project.CanRedo))
        {
            return;
        }
        await RunAsync(async () =>
        {
            SetProject(await CallAsync<ProjectView>(action, new
            {
                project_id = project.Project, expected_revision = project.Revision
            }), fillSettings: false);
            await RegenerateAsync();
            await ReloadAfterEditAsync();
        });
    }

    private PhotoCard? CurrentPhoto() => ReviewTabs.SelectedIndex switch
    {
        0 => CatalogList.SelectedItem as PhotoCard,
        1 => BurstList.SelectedItem as PhotoCard,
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
        ReviewTitle.Text = photo?.Label ?? "写真を選択";
        ReviewDetails.Text = photo?.Description ?? "";
        CorrectionDate.SelectedDate = null;
        CorrectionTime.Text = CorrectionOffset.Text = CorrectionEvent.Text = "";
        if (photo?.Asset is AssetKey asset && _slots.FirstOrDefault(slot => slot.Selected == asset) is SelectionSlot saved)
        {
            ReviewDetails.Text += $"\n{Labels.Reason(saved.Reason)}　{saved.Quality.Label}";
            if (saved.Capture is { } capture)
            {
                CorrectionDate.SelectedDate = capture.Day.ToDateTime();
                CorrectionTime.Text = TimeSpan.FromMilliseconds(capture.Millis).ToString(@"hh\:mm", CultureInfo.InvariantCulture);
                CorrectionOffset.Text = capture.OffsetMinutes is int offset
                    ? $"{(offset < 0 ? "-" : "+")}{Math.Abs(offset) / 60:00}:{Math.Abs(offset) % 60:00}" : "";
            }
            if (saved.Event.ValueKind == System.Text.Json.JsonValueKind.Object &&
                saved.Event.TryGetProperty("Manual", out var manual))
            {
                CorrectionEvent.Text = manual.GetInt64().ToString(CultureInfo.InvariantCulture);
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

    private async Task<BitmapSource?> TryThumbnailAsync(AssetKey key, CancellationToken cancellation)
    {
        if (_thumbnailCache.TryGetValue(key, out BitmapSource? cached))
        {
            return cached;
        }
        try
        {
            await _thumbnailWork.WaitAsync(cancellation);
            try
            {
                if (_thumbnailCache.TryGetValue(key, out cached))
                {
                    return cached;
                }
                ThumbnailReply reply = await CallAsync<ThumbnailReply>("thumbnail", new { asset = key }, cancellation);
                BitmapSource image = await Task.Run(() => reply.Decode(key), cancellation);
                cancellation.ThrowIfCancellationRequested();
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
                _thumbnailWork.Release();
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

    private void NoticeSelected(object sender, SelectionChangedEventArgs args) { if (_loaded) UpdateControls(); }
    private void TimelineSlotChanged(object sender, SelectionChangedEventArgs args) { if (_loaded) UpdateControls(); }
    private async void NextCatalog(object sender, RoutedEventArgs args) =>
        await RunAsync(() => LoadCatalogAsync(_catalogNext ?? _catalogAfter));
    private async void NextBurst(object sender, RoutedEventArgs args) => await RunAsync(() => LoadBurstAsync(_burstNext));
    private async void NextNotices(object sender, RoutedEventArgs args) => await RunAsync(() => LoadNoticesAsync(_noticesNext));
    private async void ReselectClicked(object sender, RoutedEventArgs args) =>
        await RunAsync(async () => { await RegenerateAsync(); await ReloadAfterEditAsync(); });
    private async void UndoClicked(object sender, RoutedEventArgs args) => await HistoryCoreAsync("undo");
    private async void RedoClicked(object sender, RoutedEventArgs args) => await HistoryCoreAsync("redo");

    private async void PinSelected(object sender, RoutedEventArgs args) => await SetDecisionAsync("Pin");
    private async void IncludeSelected(object sender, RoutedEventArgs args) => await SetDecisionAsync("Include");
    private async void ExcludeSelected(object sender, RoutedEventArgs args) => await SetDecisionAsync("Exclude");
    private async Task SetDecisionAsync(string decision)
    {
        if (CurrentPhoto()?.Asset is AssetKey key)
        {
            await RunAsync(() => ApplyCoreAsync([Edits.Media(key, "Decision", decision)], key));
        }
    }

    private async void ClearSelected(object sender, RoutedEventArgs args)
    {
        if (CurrentPhoto()?.Asset is AssetKey key)
        {
            await RunAsync(() => ApplyCoreAsync([Edits.Clear(key)]));
            _knownEdited.Remove(key.MediaId);
        }
    }

    private async void ClearNotice(object sender, RoutedEventArgs args)
    {
        if (NoticesList.SelectedItem is NoticeEntry { Notice: { BlocksExport: true, Target: { } key } })
        {
            await RunAsync(() => ApplyCoreAsync([Edits.Clear(key)]));
        }
    }

    private async void BurstListKey(object sender, KeyEventArgs args)
    {
        if (args.Key == Key.Enter && SwapButton.IsEnabled)
        {
            args.Handled = true;
            await SwapBurstCoreAsync();
        }
    }

    private async void SwapBurst(object sender, RoutedEventArgs args) => await SwapBurstCoreAsync();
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
            !TimeOnly.TryParseExact(CorrectionTime.Text, "HH:mm", CultureInfo.InvariantCulture, DateTimeStyles.None, out TimeOnly time) ||
            !TryOffset(CorrectionOffset.Text, out int? offset))
        {
            ShowStatus("撮影日・時刻・時差の形式を確認してください。時差が不明なら空欄のまま指定できます。", warning: true);
            return;
        }
        var capture = new Capture(WireDay.From(date), (int)time.ToTimeSpan().TotalMilliseconds, offset);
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
                ShowStatus("イベント番号は整数か空欄にしてください。", warning: true);
                return;
            }
            value = eventId;
        }
        await RunAsync(() => ApplyCoreAsync([Edits.Media(key, "Event", value)], key));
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
            await ApplyCoreAsync(Edits.Move(slot, other), slot.Selected);
            var moved = _slots.FindIndex(item => item.Selected == slot.Selected);
            if (moved >= 0)
            {
                TimelineList.SelectedIndex = moved;
            }
        });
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
}
