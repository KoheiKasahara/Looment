using System.Globalization;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;

namespace Looment.Desktop;

public partial class MainWindow
{
    private enum SimpleScreen { Folder, Settings, Save }

    private static readonly string[] SimpleTitles =
    [
        "写真を選ぶ",
        "期間と枚数",
        "確認して保存"
    ];

    private static readonly string[] SimpleStepBadges =
    [
        "ステップ 1 / 3",
        "ステップ 2 / 3",
        "ステップ 3 / 3"
    ];

    private bool _simpleMode;
    private SimpleScreen _simpleScreen = SimpleScreen.Folder;
    private bool _syncingSimple;
    private List<ProjectInfo> _allProjects = [];
    private string _simpleFilter = "all";
    private long? _simpleCatalogAfter;
    private long? _simpleCatalogNext;
    private readonly Stack<long?> _simpleCatalogBack = new();
    private List<PhotoCard> _simpleCards = [];

    internal bool IsSimpleMode => _simpleMode;

    private void SwitchToSimpleMode(object sender, RoutedEventArgs args)
    {
        if (!_simpleMode)
        {
            ApplySimpleMode(true, save: true);
        }
    }

    private void SwitchToDetailedMode(object sender, RoutedEventArgs args)
    {
        if (_simpleMode)
        {
            ApplySimpleMode(false, save: true);
        }
    }

    private void ApplySimpleMode(bool simple, bool save)
    {
        _simpleMode = simple;
        if (save)
        {
            UiPreferencesData current = _preferences.Load();
            if (current.SimpleMode != simple)
            {
                _preferences.Save(current with { SimpleMode = simple });
            }
        }

        if (Navigation is null || SimpleNavigation is null)
        {
            return;
        }
        Navigation.Visibility = simple ? Visibility.Collapsed : Visibility.Visible;
        SimpleNavigation.Visibility = simple ? Visibility.Visible : Visibility.Collapsed;
        UpdateModeToggleVisuals();

        if (!_loaded)
        {
            return;
        }

        if (simple)
        {
            _simpleScreen = _currentScreen switch
            {
                Screen.Settings => SimpleScreen.Settings,
                Screen.Review or Screen.Timeline => SimpleScreen.Save,
                Screen.Recovery when _job?.Kind == "export" => SimpleScreen.Save,
                _ => SimpleScreen.Folder
            };
            _syncingSimple = true;
            try
            {
                SimpleNavigation.SelectedIndex = (int)_simpleScreen;
            }
            finally
            {
                _syncingSimple = false;
            }
            ShowSimpleScreen(_simpleScreen);
            if (_busy)
            {
                _refreshAfterAction = true;
            }
            else
            {
                RefreshCurrentScreen();
            }
        }
        else
        {
            Screen target = _simpleScreen switch
            {
                SimpleScreen.Settings => Screen.Settings,
                SimpleScreen.Save => Screen.Timeline,
                _ => _view is null ? Screen.Home : Screen.Sources
            };
            Navigation.SelectedIndex = (int)target;
            ShowScreen(target);
            if (_busy)
            {
                _refreshAfterAction = true;
            }
            else
            {
                RefreshCurrentScreen();
            }
        }
    }

    private void UpdateModeToggleVisuals()
    {
        if (SimpleModeButton is null || DetailedModeButton is null)
        {
            return;
        }
        var activeBg = (Brush)FindResource("RailActive");
        var activeBorder = new SolidColorBrush(Color.FromRgb(0x4C, 0x6D, 0x59));
        var activeFg = (Brush)FindResource("RailText");
        var idleBg = Brushes.Transparent;
        var idleBorder = Brushes.Transparent;
        var idleFg = (Brush)FindResource("RailMuted");

        SimpleModeButton.Background = _simpleMode ? activeBg : idleBg;
        SimpleModeButton.BorderBrush = _simpleMode ? activeBorder : idleBorder;
        SimpleModeButton.Foreground = _simpleMode ? activeFg : idleFg;
        SimpleModeButton.FontWeight = _simpleMode ? FontWeights.SemiBold : FontWeights.Normal;

        DetailedModeButton.Background = !_simpleMode ? activeBg : idleBg;
        DetailedModeButton.BorderBrush = !_simpleMode ? activeBorder : idleBorder;
        DetailedModeButton.Foreground = !_simpleMode ? activeFg : idleFg;
        DetailedModeButton.FontWeight = !_simpleMode ? FontWeights.SemiBold : FontWeights.Normal;
    }

    private void OnSimpleNavigation(object sender, SelectionChangedEventArgs args)
    {
        if (_loaded && _simpleMode && !_syncingSimple && SimpleNavigation.SelectedIndex >= 0)
        {
            ShowSimpleScreen((SimpleScreen)SimpleNavigation.SelectedIndex);
            if (_busy)
            {
                _refreshAfterAction = true;
            }
            else
            {
                RefreshCurrentScreen();
            }
        }
    }

    private void NavigateSimple(SimpleScreen screen)
    {
        _simpleScreen = screen;
        if (SimpleNavigation.SelectedIndex != (int)screen)
        {
            SimpleNavigation.SelectedIndex = (int)screen;
        }
        else
        {
            ShowSimpleScreen(screen);
            if (_busy)
            {
                _refreshAfterAction = true;
            }
            else
            {
                RefreshCurrentScreen();
            }
        }
    }

    private void ShowSimpleScreen(SimpleScreen screen)
    {
        if (_simpleScreen != screen)
        {
            CancelImageRequests();
        }
        _simpleScreen = screen;

        UIElement[] detailedPanes = [HomePane, SourcesPane, SettingsPane, ReviewPane, TimelinePane, RecoveryPane];
        foreach (UIElement pane in detailedPanes)
        {
            pane.Visibility = Visibility.Collapsed;
        }
        UIElement[] simplePanes = [SimpleFolderPane, SimpleSettingsPane, SimpleSavePane];
        for (int index = 0; index < simplePanes.Length; index++)
        {
            simplePanes[index].Visibility = index == (int)screen ? Visibility.Visible : Visibility.Collapsed;
        }

        PageTitle.Text = SimpleTitles[(int)screen];
        StepBadgeText.Text = SimpleStepBadges[(int)screen];
        StepBadgePill.Background = (Brush)FindResource("SoftMoss");
        StepBadgePill.BorderBrush = (Brush)FindResource("SoftMossBorder");
        StepBadgeText.Foreground = (Brush)FindResource("Moss");
        GoToTimelineButton.Visibility = Visibility.Collapsed;
        NoProjectBanner.Visibility = Visibility.Collapsed;
        UpdateContext();
        UpdateControls();
    }

    private async Task RefreshSimpleScreenAsync()
    {
        await EnsureSimpleProjectAsync();
        switch (_simpleScreen)
        {
            case SimpleScreen.Folder:
                await LoadSourcesAsync(null);
                break;
            case SimpleScreen.Settings:
                FillSettings();
                FillSimpleSettings();
                break;
            case SimpleScreen.Save:
                await LoadSlotsAsync(null, resetPager: true);
                await LoadSimplePhotosAsync(null, resetPager: true);
                await LoadEncoderAsync();
                UpdateSimpleSaveUi();
                break;
        }
    }

    private async Task EnsureSimpleProjectAsync()
    {
        if (!_ready || _view is not null)
        {
            return;
        }
        if (_allProjects.Count == 0)
        {
            await LoadProjectsAsync(null);
        }
        if (_allProjects.Count > 0)
        {
            SetProject(await CallAsync<ProjectView>("project_get", new { project_id = _allProjects[0].Project }));
        }
        else
        {
            ProjectView created = await CallAsync<ProjectView>("demo_create", new { });
            SetProject(created);
            await LoadProjectsAsync(null);
        }
        SyncSimpleProjectPicker();
    }

    private void SyncSimpleProjectPicker()
    {
        if (SimpleProjectPicker is null)
        {
            return;
        }
        _syncingSimple = true;
        try
        {
            SimpleProjectPicker.ItemsSource = _allProjects;
            if (_view is not null)
            {
                SimpleProjectPicker.SelectedItem = _allProjects.FirstOrDefault(p => p.Project == _view.Project.Project);
            }
            else if (_allProjects.Count > 0)
            {
                SimpleProjectPicker.SelectedIndex = 0;
            }
        }
        finally
        {
            _syncingSimple = false;
        }
    }

    private async void SimpleProjectSelected(object sender, SelectionChangedEventArgs args)
    {
        if (!_loaded || !_ready || !_simpleMode || _syncingSimple || _busy)
        {
            return;
        }
        if (SimpleProjectPicker.SelectedItem is ProjectInfo selected && selected.Project != _view?.Project.Project)
        {
            await RunAsync(async () =>
            {
                SetProject(await CallAsync<ProjectView>("project_get", new { project_id = selected.Project }));
                FillSimpleSettings();
                await LoadSourcesAsync(null);
            });
        }
    }

    private async void SimpleCreateNewProject(object sender, RoutedEventArgs args)
    {
        await RunAsync(async () =>
        {
            ProjectView created = _personalLocal && _allProjects.Count > 0
                ? await CallAsync<ProjectView>("project_create", new { name = (string?)null })
                : await CallAsync<ProjectView>("demo_create", new { });
            SetProject(created);
            await LoadProjectsAsync(null);
            await LoadSourcesAsync(null);
            FillSimpleSettings();
            ShowStatus("新しいムービーを作成しました！");
        });
    }

    // -------------------------------------------------------------------------
    // STEP 1: FOLDER & PHOTO LOADING
    // -------------------------------------------------------------------------

    private void SyncSimpleSourcesList()
    {
        if (SimpleSourcesList is null)
        {
            return;
        }
        _syncingSimple = true;
        try
        {
            var rows = SourcesList.ItemsSource as List<SourceRow>;
            SimpleSourcesList.ItemsSource = rows;
            SimpleSourcesList.SelectedItem = SourcesList.SelectedItem;
            SimpleFoldersCard.Visibility = rows is { Count: > 0 } ? Visibility.Visible : Visibility.Collapsed;
        }
        finally
        {
            _syncingSimple = false;
        }
        UpdateSimpleFolderUi();
    }

    private void SimpleSourceSelected(object sender, SelectionChangedEventArgs args)
    {
        if (_syncingSimple || !_loaded)
        {
            return;
        }
        if (SimpleSourcesList.SelectedItem is SourceRow row && !ReferenceEquals(SourcesList.SelectedItem, row))
        {
            SourcesList.SelectedItem = row;
        }
        UpdateSimpleFolderUi();
    }

    private void UpdateSimpleFolderUi()
    {
        if (SimpleFolderPrimaryButton is null)
        {
            return;
        }
        bool jobRunning = _job is { Running: true, Kind: "scan" };
        SimpleFolderProgressCard.Visibility = jobRunning ? Visibility.Visible : Visibility.Collapsed;
        if (jobRunning && _job is not null)
        {
            SimpleFolderProgressTitle.Text = _job.Action == "image_analysis"
                ? "写真を読み込んでいます（サムネイル作成中）..."
                : "フォルダー内の写真を調べています...";
            SimpleFolderProgressDetail.Text = _job.Total is ulong count
                ? $"進み具合：{_job.Completed.ToString("N0", CultureInfo.CurrentCulture)} / {count.ToString("N0", CultureInfo.CurrentCulture)} 件"
                : $"確認済み：{_job.Completed.ToString("N0", CultureInfo.CurrentCulture)} 件";
            SimpleFolderProgress.IsIndeterminate = _job.Total is null;
            SimpleFolderProgress.Value = _job.Total is > 0 ? 100.0 * _job.Completed / _job.Total.Value : 0;
        }

        var selected = (SimpleSourcesList.SelectedItem ?? SourcesList.SelectedItem) as SourceRow;
        bool hasSources = _personalLocal
            ? (_localSources?.All.Count ?? 0) > 0
            : SourcesList.Items.Count > 0;
        bool scanned = hasSources && selected is { Available: true, Observed: > 0 };
        bool ready = scanned && selected is { Pending: 0 };

        if (!hasSources)
        {
            SimpleFolderTitle.Text = _personalLocal
                ? "写真が入っているフォルダーを選んでください"
                : "サンプル写真でお試しいただけます";
            SimpleFolderDesc.Text = _personalLocal
                ? "PC本体や外付けドライブの写真フォルダーを選ぶと、写真や動画を自動で読み込みます。元のファイルが変更・削除されることはありません。"
                : "サンプル写真を読み込んで、かんたん3ステップのムービー作成を体験できます。";
            SimpleFolderPrimaryButton.Content = _personalLocal ? "写真フォルダーを選ぶ" : "サンプル写真を準備する";
        }
        else if (!scanned)
        {
            SimpleFolderTitle.Text = "フォルダーの中身を調べましょう";
            SimpleFolderDesc.Text = "フォルダーを登録しました！下のボタンを押して、入っている写真や動画を確認します。";
            SimpleFolderPrimaryButton.Content = "フォルダーの写真を調べる";
        }
        else if (!ready && selected is { Pending: > 0 })
        {
            SimpleFolderTitle.Text = $"写真が見つかりました（{selected.Pending:N0}件）";
            SimpleFolderDesc.Text = "自動選別のために写真を読み込みます。読み込みが終わったら、期間と枚数を決めるステップへ進めます。";
            SimpleFolderPrimaryButton.Content = $"写真を読み込む（{selected.Pending:N0}件）";
        }
        else
        {
            SimpleFolderTitle.Text = $"写真の準備ができました！（{selected?.Observed ?? 0:N0}件）";
            SimpleFolderDesc.Text = "このまま「次へ：期間と枚数を決める」へ進んで、ムービーを作成しましょう。";
            SimpleFolderPrimaryButton.Content = "次へ：期間と枚数を決める →";
        }

        bool canAddMore = _personalLocal && _localSources?.CanAddMore == true && hasSources;
        SimpleAddMoreFolderButton.Visibility = canAddMore ? Visibility.Visible : Visibility.Collapsed;
        SimpleRefreshFolderButton.Visibility = ready && selected is { Kind: "NativeLocal" } ? Visibility.Visible : Visibility.Collapsed;
        SimpleRemoveFolderButton.Visibility = _personalLocal && selected is { MetadataOnly: true } ? Visibility.Visible : Visibility.Collapsed;
    }

    private async void SimpleFolderPrimaryAction(object sender, RoutedEventArgs args)
    {
        if (!_ready || _busy || _closing)
        {
            return;
        }
        if (_view is null)
        {
            await RunAsync(EnsureSimpleProjectAsync);
            if (_view is null)
            {
                return;
            }
        }

        var selected = (SimpleSourcesList.SelectedItem ?? SourcesList.SelectedItem) as SourceRow;
        bool hasSources = _personalLocal
            ? (_localSources?.All.Count ?? 0) > 0
            : SourcesList.Items.Count > 0;

        if (!hasSources)
        {
            if (_personalLocal)
            {
                await ChooseLocalSourceAsync(null);
            }
            else
            {
                await RunAsync(async () =>
                {
                    await LoadSourcesAsync(null);
                });
            }
            return;
        }

        if (selected is not { Available: true, Observed: > 0 })
        {
            if (selected is { Kind: "NativeLocal" })
            {
                await RunAsync(async () =>
                {
                    SetJob(await CallAsync<JobInfo>("scan_start", new { source_id = selected.SourceId }), "scan");
                });
            }
            else if (_personalLocal && selected is { MetadataOnly: true })
            {
                await ChooseLocalSourceAsync(selected.SourceId);
            }
            return;
        }

        if (selected is { MetadataOnly: true, Pending: > 0 })
        {
            await AnalyzeSourceCoreAsync(selected);
            return;
        }

        NavigateSimple(SimpleScreen.Settings);
    }

    private async void SimpleAddLocalSource(object sender, RoutedEventArgs args) => await ChooseLocalSourceAsync(null);

    private async void SimpleRescanSelectedSource(object sender, RoutedEventArgs args)
    {
        if ((SimpleSourcesList.SelectedItem ?? SourcesList.SelectedItem) is SourceRow { Kind: "NativeLocal" } source)
        {
            await RunAsync(async () =>
            {
                SetJob(await CallAsync<JobInfo>("scan_start", new { source_id = source.SourceId }), "scan");
            });
        }
    }

    private void SimpleRemoveSelectedSource(object sender, RoutedEventArgs args) => RemoveLocalSource(sender, args);

    // -------------------------------------------------------------------------
    // STEP 2: PERIOD, COUNT, LAYOUT & SINGLE BGM
    // -------------------------------------------------------------------------

    private void FillSimpleSettings()
    {
        if (_view?.Project.Settings is not { } settings || SimpleFirstDate is null)
        {
            return;
        }
        _syncingSimple = true;
        try
        {
            SimpleFirstDate.SelectedDate = settings.First.ToDateTime();
            SimpleLastDate.SelectedDate = settings.Last.ToDateTime();
            SimpleTargetCount.Text = settings.Target.ToString(CultureInfo.InvariantCulture);
            SimpleLayout.SelectedIndex = settings.Output switch
            {
                "Portrait1080p" => 1,
                "Square1080p" => 2,
                _ => 0
            };
        }
        finally
        {
            _syncingSimple = false;
        }
        UpdateSimpleDurationPreview();
    }

    private void SimpleTargetCountChanged(object sender, TextChangedEventArgs args)
    {
        if (!_syncingSimple && _musicInfo is not null && SimpleAutoMatchBgmCheck is { IsChecked: true })
        {
            SimpleAutoMatchBgmCheck.IsChecked = false;
        }
        UpdateSimpleDurationPreview();
    }

    private void UpdateSimpleDurationPreview()
    {
        if (SimpleDurationPreviewText is null)
        {
            return;
        }
        if (!uint.TryParse(SimpleTargetCount.Text.Trim(), out uint count) || count == 0)
        {
            SimpleDurationPreviewText.Text = "枚数を入力してください";
            SimpleDurationPreviewText.Foreground = (Brush)FindResource("Muted");
            return;
        }
        uint photoMs = _view?.Project.Settings.PhotoDurationMs ?? 1000;
        ulong totalMs = (ulong)count * photoMs;
        string span = DurationFormatting.Span(totalMs);
        if (count > ExportSlotLimit)
        {
            SimpleDurationPreviewText.Text = $"{span}（上限 {ExportSlotLimit}枚）";
            SimpleDurationPreviewText.Foreground = (Brush)FindResource("WarningInk");
        }
        else if (totalMs > BgmPlanner.MaxExportDurationMs)
        {
            SimpleDurationPreviewText.Text = $"{span}（上限 10分）";
            SimpleDurationPreviewText.Foreground = (Brush)FindResource("WarningInk");
        }
        else
        {
            SimpleDurationPreviewText.Text = $"{span}のムービー";
            SimpleDurationPreviewText.Foreground = (Brush)FindResource("Moss");
        }
    }

    private void ApplySimpleDatePreset(DateTime first, DateTime last)
    {
        SimpleFirstDate.SelectedDate = first;
        SimpleLastDate.SelectedDate = last;
    }

    private void SimplePresetThisMonth(object sender, RoutedEventArgs args)
    {
        DateTime today = DateTime.Today;
        ApplySimpleDatePreset(new DateTime(today.Year, today.Month, 1), today);
    }

    private void SimplePresetLastMonth(object sender, RoutedEventArgs args)
    {
        DateTime first = new DateTime(DateTime.Today.Year, DateTime.Today.Month, 1).AddMonths(-1);
        ApplySimpleDatePreset(first, first.AddMonths(1).AddDays(-1));
    }

    private void SimplePresetLast3Months(object sender, RoutedEventArgs args)
    {
        DateTime today = DateTime.Today;
        ApplySimpleDatePreset(today.AddMonths(-3), today);
    }

    private void SimplePresetThisYear(object sender, RoutedEventArgs args)
    {
        DateTime today = DateTime.Today;
        ApplySimpleDatePreset(new DateTime(today.Year, 1, 1), today);
    }

    private void SimplePresetLastYear(object sender, RoutedEventArgs args)
    {
        int lastYear = DateTime.Today.Year - 1;
        ApplySimpleDatePreset(new DateTime(lastYear, 1, 1), new DateTime(lastYear, 12, 31));
    }

    private void SimplePresetCount30(object sender, RoutedEventArgs args) => SimpleTargetCount.Text = "30";
    private void SimplePresetCount60(object sender, RoutedEventArgs args) => SimpleTargetCount.Text = "60";
    private void SimplePresetCount90(object sender, RoutedEventArgs args) => SimpleTargetCount.Text = "90";
    private void SimplePresetCount120(object sender, RoutedEventArgs args) => SimpleTargetCount.Text = "120";

    private void SimpleChooseMusic(object sender, RoutedEventArgs args)
    {
        // In Simple Mode, keep BGM strictly to 1 track with default options.
        _extraMusic.Clear();
        ChooseMusic(sender, args);
    }

    private void SimpleAutoMatchBgmToggled(object sender, RoutedEventArgs args)
    {
        if (_syncingSimple || SimpleAutoMatchBgmCheck is null)
        {
            return;
        }
        if (AutoMatchBgmCheck is not null)
        {
            AutoMatchBgmCheck.IsChecked = SimpleAutoMatchBgmCheck.IsChecked;
        }
        if (SimpleAutoMatchBgmCheck.IsChecked == true && _musicInfo is not null)
        {
            ApplySimpleBgmAutoCount();
        }
    }

    private void ApplySimpleBgmAutoCount()
    {
        if (_musicInfo is null || SimpleTargetCount is null)
        {
            return;
        }
        uint photoMs = _view?.Project.Settings.PhotoDurationMs ?? 1000;
        uint openingMs = _view?.Project.Settings.OpeningMs ?? 0;
        uint endingMs = _view?.Project.Settings.EndingMs ?? 0;
        BgmCountPlan plan = BgmPlanner.Calculate(_musicInfo.DurationMs, photoMs, openingMs, endingMs, ExportSlotLimit);
        _syncingSimple = true;
        try
        {
            SimpleTargetCount.Text = plan.RecommendedCount.ToString(CultureInfo.InvariantCulture);
        }
        finally
        {
            _syncingSimple = false;
        }
        UpdateSimpleDurationPreview();
    }

    private void UpdateSimpleMusicControls(bool project)
    {
        if (SimpleMusicButton is null)
        {
            return;
        }
        bool idle = !(_job?.Running ?? false);
        SimpleMusicButton.IsEnabled = project && idle;
        SimpleClearMusicButton.IsEnabled = project && _music is not null && idle;
        SimpleClearMusicButton.Visibility = _music is not null ? Visibility.Visible : Visibility.Collapsed;
        string durationTag = _firstMusicInfo is { } info ? $"（{DurationFormatting.Span(info.DurationMs)}）" : "";
        SimpleMusicInfoText.Text = _music is null
            ? "音楽ファイル（MP3・M4A・WAV 等）を選ぶと、BGM付きのムービーになります。"
            : $"選択中：♪ {Path.GetFileName(_music)}{durationTag}";
        SimpleAutoMatchBgmCheck.Visibility = _musicInfo is not null ? Visibility.Visible : Visibility.Collapsed;
        if (_simpleMode && _musicInfo is not null && SimpleAutoMatchBgmCheck.IsChecked == true)
        {
            ApplySimpleBgmAutoCount();
        }
        UpdateSimpleSaveUi();
    }

    private void SimpleBackToFolder(object sender, RoutedEventArgs args) => NavigateSimple(SimpleScreen.Folder);

    private async void SimpleSaveAndPlan(object sender, RoutedEventArgs args)
    {
        if (_view is null)
        {
            await RunAsync(EnsureSimpleProjectAsync);
            if (_view is null)
            {
                return;
            }
        }
        if (SimpleFirstDate.SelectedDate is not DateTime first ||
            SimpleLastDate.SelectedDate is not DateTime last || first > last ||
            !uint.TryParse(SimpleTargetCount.Text.Trim(), out uint target) || target == 0)
        {
            ShowStatus("期間（開始日≦終了日）と写真の枚数を確認してください。", warning: true);
            return;
        }

        ProjectSettings existing = _view.Project.Settings;
        string output = SimpleLayout.SelectedIndex switch
        {
            1 => "Portrait1080p",
            2 => "Square1080p",
            _ => "Landscape1080p"
        };
        ProjectSettings updated = existing with
        {
            First = WireDay.From(first),
            Last = WireDay.From(last),
            Target = target,
            Output = output
        };

        var baseProject = _view.Project;
        await RunAsync(async () =>
        {
            SetProject(await CallAsync<ProjectView>("project_settings", new
            {
                project_id = baseProject.Project,
                expected_revision = baseProject.Revision,
                settings = updated
            }));
            await RegenerateAsync();
            NavigateSimple(SimpleScreen.Save);
        });
    }

    // -------------------------------------------------------------------------
    // STEP 3: PREVIEW, QUICK CHECK & EXPORT
    // -------------------------------------------------------------------------

    private void UpdateSimpleSaveUi()
    {
        if (SimpleSaveHeading is null)
        {
            return;
        }
        ProjectSettings? settings = _view?.Project.Settings;
        PlanInfo? plan = _view?.Plan;

        if (plan is null || plan.SlotCount == 0)
        {
            SimpleSaveHeading.Text = "まだ写真が選ばれていません";
            SimpleSaveSummary.Text = "「② 期間と枚数」から期間と枚数を決めて、写真を自動で選んでください。";
        }
        else
        {
            ulong totalMs = settings?.TotalDurationMs(plan.SlotCount) ?? (ulong)plan.SlotCount * 1000;
            string orientation = Labels.Output(settings?.Output ?? "Landscape1080p");
            string bgm = _music is not null ? $"・BGM：♪ {Path.GetFileName(_music)}" : "・BGM なし";
            SimpleSaveHeading.Text = _exportedOnce ? "ムービーを作成しました！" : "ムービーの準備ができました！";
            SimpleSaveSummary.Text = $"写真 {plan.SlotCount} 枚 ・ {DurationFormatting.Span(totalMs)} ・ {orientation}{bgm}";
        }

        bool hasBlocking = plan is { BlockingNotices: > 0 };
        SimpleBlockingBanner.Visibility = hasBlocking ? Visibility.Visible : Visibility.Collapsed;
        if (hasBlocking)
        {
            SimpleBlockingText.Text = $"保存する前に確認が必要な項目が {plan!.BlockingNotices} 件あります。詳細モードで確認・解消できます。";
        }

        bool needsEncoder = _encoder is not null && _encoder.State != "verified";
        SimpleEncoderCard.Visibility = needsEncoder ? Visibility.Visible : Visibility.Collapsed;
        if (needsEncoder && _encoder is not null)
        {
            SimpleEncoderText.Text = _personalLocal
                ? "パッケージ一式を入れ直すと、MP4 を保存できるようになります。"
                : "試験用の FFmpeg フォルダーを指定してください。";
        }

        bool exporting = _job is { Running: true, Kind: "export" };
        SimpleExportProgressCard.Visibility = exporting ? Visibility.Visible : Visibility.Collapsed;
        if (exporting && _job is not null)
        {
            SimpleExportProgressTitle.Text = "動画（MP4）を作成しています...";
            SimpleExportProgressDetail.Text = _job.Total is ulong total
                ? $"進み具合：{_job.Completed.ToString("N0", CultureInfo.CurrentCulture)} / {total.ToString("N0", CultureInfo.CurrentCulture)} 件"
                : $"処理済み：{_job.Completed.ToString("N0", CultureInfo.CurrentCulture)} 件";
            SimpleExportProgress.IsIndeterminate = _job.Total is null;
            SimpleExportProgress.Value = _job.Total is > 0 ? 100.0 * _job.Completed / _job.Total.Value : 0;
        }

        string? published = _job is { Kind: "export", State: "succeeded" } &&
            _chosenExport is { } chosen && chosen.JobId == _job.JobId ? chosen.Location : null;
        SimpleExportDoneCard.Visibility = published is not null ? Visibility.Visible : Visibility.Collapsed;
        if (published is not null)
        {
            SimpleExportOutputPath.Text = published;
        }

        SimpleSlotsEmpty.Visibility = _simpleCards.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        if (_simpleCards.Count == 0)
        {
            SimpleSlotsEmpty.Text = plan is null
                ? "まだ写真が選ばれていません。「② 期間と枚数」から写真を自動で選んでください。"
                : _simpleFilter == "all"
                    ? "表示できる写真がありません。フォルダーの読み込みや期間を確認してください。"
                    : _simpleFilter == "selected"
                        ? "動画に入る写真がまだありません。"
                        : "入らない・外した写真はありません。";
        }
        UpdateSimpleFilterVisuals();
        UpdateSimpleSelectedSlotText();
    }

    private async Task ReloadSimpleSaveAsync()
    {
        await LoadSlotsAsync(null, resetPager: true);
        await LoadSimplePhotosAsync(_simpleCatalogAfter, resetPager: false);
        UpdateSimpleSaveUi();
    }

    private async Task LoadSimplePhotosAsync(long? after, bool resetPager = false)
    {
        if (SimpleSlotsList is null)
        {
            return;
        }
        if (resetPager)
        {
            _simpleCatalogBack.Clear();
        }
        PlanInfo? plan = _view?.Plan;
        if (plan is null)
        {
            _simpleCards = [];
            _simpleCatalogAfter = _simpleCatalogNext = null;
            SimpleSlotsList.ItemsSource = null;
            if (SimplePhotosPageText is not null)
            {
                SimplePhotosPageText.Text = "";
            }
            UpdateSimpleSaveUi();
            return;
        }
        string filter = _simpleFilter;
        Page<CatalogRow> page = await CallAsync<Page<CatalogRow>>("project_candidates_page", new
        {
            project_id = plan.Project,
            selection_revision = plan.Revision,
            after,
            limit = PageSize,
            filter
        });
        List<CatalogRow> rows = Bounded(page, PageSize);
        if (page.NextAfter is long cursor && (cursor <= (after ?? 0) || rows.Count == 0) ||
            rows.Any(row => row.Selected != row.Slot.HasValue ||
                row.Slot is int slot && (slot < 0 || slot >= plan.SlotCount || row.Asset is null)))
        {
            throw new HostFault("protocol_error");
        }
        AssetKey? previous = after == _simpleCatalogAfter ? (SimpleSlotsList.SelectedItem as PhotoCard)?.Asset : null;
        CancelImageRequests();
        List<PhotoCard> cards = rows.Select(row =>
        {
            AssetKey? asset = row.Asset;
            string cardTitle = row.Capture?.ShortLabel ?? $"写真 #{row.MediaId}";
            string cardSubtitle = $"{Labels.Format(row.Format)} ・ #{row.MediaId}"
                + (row.Reason is not null ? $" ・ {Labels.Error(row.Reason)}"
                    : row.PendingAnalysis ? " ・ 読込待ち"
                    : !row.Available ? " ・ 利用不可" : "");
            bool isSelected = row.Selected == true && row.Slot.HasValue;
            bool isPinned = isSelected && (
                _slots.FirstOrDefault(item => item.Slot == row.Slot)?.Manual?.Decision == "Pin" ||
                (_manualDecisions.TryGetValue(row.MediaId, out string? dec) && dec == "Pin"));
            bool isExcluded = !isSelected &&
                _manualDecisions.TryGetValue(row.MediaId, out string? exDec) && exDec == "Exclude";
            string badge = row.Slot is int s
                ? (isPinned ? $"★ 採用 #{s + 1}" : $"採用 #{s + 1}")
                : isExcluded ? "✕ 外した" : "見送り";
            return new PhotoCard(
                asset,
                row.Available && row.ThumbnailReady ? asset : null,
                $"写真 #{row.MediaId}",
                cardSubtitle,
                selected: isSelected,
                selectionSlot: row.Slot,
                cardTitle: (row.Format == "video" ? "🎬 " : "") + cardTitle,
                cardSubtitle: cardSubtitle,
                badgeText: badge,
                excluded: isExcluded,
                hasSelectionState: true);
        }).ToList();

        _simpleCards = cards;
        _simpleCatalogAfter = after;
        _simpleCatalogNext = page.NextAfter;
        SimpleSlotsList.ItemsSource = cards;
        int previousIndex = previous is null ? -1 : cards.FindIndex(card => card.Asset == previous);
        SimpleSlotsList.SelectedIndex = previousIndex >= 0 ? previousIndex : cards.Count > 0 ? 0 : -1;

        if (SimplePhotosPageText is not null)
        {
            int startIndex = _simpleCatalogBack.Count * PageSize + 1;
            SimplePhotosPageText.Text = rows.Count == 0
                ? ""
                : $"{startIndex}〜{startIndex + rows.Count - 1}件目" + (_simpleCatalogNext is not null ? "（続きあり）" : "");
        }
        UpdateSimpleSaveUi();
    }

    private void UpdateSimpleFilterVisuals()
    {
        if (SimpleFilterAllButton is null || SimpleFilterSelectedButton is null || SimpleFilterUnselectedButton is null)
        {
            return;
        }
        ApplyFilterChipStyle(SimpleFilterAllButton, _simpleFilter == "all");
        ApplyFilterChipStyle(SimpleFilterSelectedButton, _simpleFilter == "selected");
        ApplyFilterChipStyle(SimpleFilterUnselectedButton, _simpleFilter == "not_selected");
    }

    private void ApplyFilterChipStyle(Button button, bool active)
    {
        button.Background = (Brush)FindResource(active ? "SoftMoss" : "SurfaceSubtle");
        button.BorderBrush = (Brush)FindResource(active ? "Moss" : "Line");
        button.Foreground = (Brush)FindResource(active ? "Moss" : "InkSecondary");
        button.FontWeight = active ? FontWeights.SemiBold : FontWeights.Medium;
    }

    private async void SimpleFilterAll(object sender, RoutedEventArgs args) => await SetSimpleFilterAsync("all");
    private async void SimpleFilterSelected(object sender, RoutedEventArgs args) => await SetSimpleFilterAsync("selected");
    private async void SimpleFilterUnselected(object sender, RoutedEventArgs args) => await SetSimpleFilterAsync("not_selected");

    private async Task SetSimpleFilterAsync(string filter)
    {
        if (_simpleFilter == filter)
        {
            return;
        }
        _simpleFilter = filter;
        UpdateSimpleFilterVisuals();
        if (_view?.Plan is not null)
        {
            await RunAsync(() => LoadSimplePhotosAsync(null, resetPager: true), clearStatus: false);
        }
    }

    private async void SimplePrevPhotos(object sender, RoutedEventArgs args)
    {
        if (_simpleCatalogBack.TryPeek(out long? previous))
        {
            await RunAsync(async () =>
            {
                await LoadSimplePhotosAsync(previous, resetPager: false);
                _simpleCatalogBack.Pop();
            }, clearStatus: false);
        }
    }

    private async void SimpleNextPhotos(object sender, RoutedEventArgs args)
    {
        if (_simpleCatalogNext is long next)
        {
            await RunAsync(async () =>
            {
                long? previous = _simpleCatalogAfter;
                await LoadSimplePhotosAsync(next, resetPager: false);
                _simpleCatalogBack.Push(previous);
            }, clearStatus: false);
        }
    }

    private void SimpleSlotSelected(object sender, SelectionChangedEventArgs args)
    {
        UpdateSimpleSelectedSlotText();
        UpdateControls();
    }

    private void UpdateSimpleSelectedSlotText()
    {
        if (SimpleSelectedPhotoText is null)
        {
            return;
        }
        if (SimpleSlotsList.SelectedItem is PhotoCard card)
        {
            string state = card.Selected
                ? $"動画に入る（{card.BadgeText}）"
                : card.Excluded ? "手動で外した写真" : "今は入っていない写真";
            SimpleSelectedPhotoText.Text = $"{state}：{card.CardTitle}";
        }
        else
        {
            SimpleSelectedPhotoText.Text = "写真を選ぶと、動画に入れる・外す・大きく見るができます。";
        }
    }

    private async void SimpleIncludeSelectedPhoto(object sender, RoutedEventArgs args)
    {
        if (SimpleSlotsList.SelectedItem is PhotoCard { Asset: AssetKey key })
        {
            await RunAsync(async () =>
            {
                _manualDecisions[key.MediaId] = "Pin";
                await ApplyCoreAsync([Edits.Media(key, "Decision", "Pin")], key);
                ShowStatus("選んだ写真を動画に入れました！");
            });
        }
    }

    private async void SimpleExcludeSelectedPhoto(object sender, RoutedEventArgs args)
    {
        if (SimpleSlotsList.SelectedItem is PhotoCard { Asset: AssetKey key })
        {
            await RunAsync(async () =>
            {
                _manualDecisions[key.MediaId] = "Exclude";
                await ApplyCoreAsync([Edits.Media(key, "Decision", "Exclude")], key);
                ShowStatus("選んだ写真を動画から外しました（「動画に入れる」や「元に戻す」で戻せます）。");
            });
        }
    }

    private async void SimpleResetSelectedPhoto(object sender, RoutedEventArgs args)
    {
        if (SimpleSlotsList.SelectedItem is PhotoCard { Asset: AssetKey key })
        {
            await RunAsync(async () =>
            {
                _manualDecisions.Remove(key.MediaId);
                _knownEdited.Remove(key.MediaId);
                await ApplyCoreAsync([Edits.Clear(key)]);
                ShowStatus("選んだ写真の手動指定を取り消し、自動選別に戻しました。");
            });
        }
    }

    private async void SimpleUndoClicked(object sender, RoutedEventArgs args) => await HistoryCoreAsync("undo");

    private async void SimpleZoomSelectedPhoto(object sender, RoutedEventArgs args)
    {
        if (SimpleSlotsList.SelectedItem is PhotoCard { Asset: AssetKey key } card)
        {
            await ShowPhotoZoomAsync(key, $"{card.BadgeText}　{card.CardTitle}");
        }
    }

    private async void SimpleSlotDoubleClicked(object sender, MouseButtonEventArgs args)
    {
        if (SimpleSlotsList.SelectedItem is PhotoCard { Asset: AssetKey key } card)
        {
            await ShowPhotoZoomAsync(key, $"{card.BadgeText}　{card.CardTitle}");
        }
    }

    private async void SimpleReselectClicked(object sender, RoutedEventArgs args)
    {
        await RunAsync(async () =>
        {
            await RegenerateAsync();
            await LoadSlotsAsync(null, resetPager: true);
            await LoadSimplePhotosAsync(null, resetPager: true);
        });
    }

    private void SimpleStartExport(object sender, RoutedEventArgs args) => StartExport(sender, args);

    private void SimpleOpenNoticesInDetailed(object sender, RoutedEventArgs args)
    {
        ApplySimpleMode(false, save: true);
        ReviewTabs.SelectedIndex = 2;
        Navigate(Screen.Review);
    }

    // -------------------------------------------------------------------------
    // SHARED CONTROLS, INDICATORS & JOB SYNC FOR SIMPLE MODE
    // -------------------------------------------------------------------------

    private void UpdateSimpleControls(bool active, bool project)
    {
        if (SimpleFolderPrimaryButton is null)
        {
            return;
        }
        bool jobRunning = _job?.Running ?? false;
        SimpleProjectPicker.IsEnabled = active && !jobRunning;
        SimpleNewProjectButton.IsEnabled = active && !jobRunning;
        SimpleFolderPrimaryButton.IsEnabled = active && !jobRunning;
        SimpleAddMoreFolderButton.IsEnabled = active && !jobRunning && _localSources?.CanAddMore == true;
        SimpleRefreshFolderButton.IsEnabled = active && !jobRunning;
        SimpleRemoveFolderButton.IsEnabled = active && !jobRunning && SimpleSourcesList.SelectedItem is SourceRow { MetadataOnly: true };
        SimpleFolderCancelJobButton.IsEnabled = active && _job is { Running: true } && _job.State != "cancelling";

        SimpleCreateMovieButton.IsEnabled = project && !jobRunning;

        bool exportDurationOk = _view?.Plan is { } exportPlan &&
            _view.Project.Settings.TotalDurationMs(exportPlan.SlotCount) <= BgmPlanner.MaxExportDurationMs;
        SimplePreviewButton.IsEnabled = project && _view?.Plan is { SlotCount: > 0 } && !jobRunning;
        SimpleExportButton.IsEnabled = project && _canExport && _encoder?.State == "verified" &&
            _view?.Plan is { SlotCount: > 0 and <= ExportSlotLimit, BlockingNotices: 0 } &&
            exportDurationOk && !jobRunning;
        SimpleEncoderButton.IsEnabled = active;
        SimpleExportCancelButton.IsEnabled = active && _job is { Running: true } && _job.State != "cancelling";
        SimpleUndoButton.IsEnabled = project && _view!.Project.CanUndo && !jobRunning;
        SimpleReselectButton.IsEnabled = project && !jobRunning;
        bool hasPlan = project && _view?.Plan is not null;
        SimpleFilterAllButton.IsEnabled = hasPlan && !jobRunning;
        SimpleFilterSelectedButton.IsEnabled = hasPlan && !jobRunning;
        SimpleFilterUnselectedButton.IsEnabled = hasPlan && !jobRunning;
        SimplePrevSlotsButton.IsEnabled = hasPlan && _simpleCatalogBack.Count > 0 && !jobRunning;
        SimpleNextSlotsButton.IsEnabled = hasPlan && _simpleCatalogNext is not null && !jobRunning;

        PhotoCard? selectedCard = SimpleSlotsList.SelectedItem as PhotoCard;
        bool hasPhotoSelected = project && selectedCard?.Asset is not null;
        SimpleIncludePhotoButton.IsEnabled = hasPhotoSelected && !selectedCard!.Selected && !jobRunning;
        SimpleExcludePhotoButton.IsEnabled = hasPhotoSelected && selectedCard!.Selected && !jobRunning;
        bool hasManualEdit = hasPhotoSelected && selectedCard!.Asset is AssetKey editKey &&
            (_knownEdited.Contains(editKey.MediaId) ||
             _manualDecisions.ContainsKey(editKey.MediaId) ||
             _slots.Any(slot => slot.Selected == editKey && slot.Manual is not null));
        SimpleResetPhotoButton.IsEnabled = hasManualEdit && !jobRunning;
        SimpleZoomPhotoButton.IsEnabled = hasPhotoSelected && !jobRunning;

        UpdateSimpleFolderUi();
        UpdateSimpleSaveUi();
    }

    private void UpdateSimpleStepIndicators()
    {
        if (SimpleNavFolder is null)
        {
            return;
        }
        var source = (SimpleSourcesList.SelectedItem ?? SourcesList.SelectedItem) as SourceRow;
        bool sourceReady = source is not null
            ? source is { Available: true, Observed: > 0, Pending: 0 }
            : _view?.Plan is { SlotCount: > 0 };
        UiHints.SetStepDone(SimpleNavFolder, sourceReady);
        if (_job is { Running: true, Kind: "scan" })
        {
            UiHints.SetStepBadge(SimpleNavFolder, "読込中");
            UiHints.SetStepAlert(SimpleNavFolder, true);
        }
        else if (source is { Pending: > 0 })
        {
            UiHints.SetStepBadge(SimpleNavFolder, "読込待ち");
            UiHints.SetStepAlert(SimpleNavFolder, true);
        }
        else if (source is { Observed: > 0 })
        {
            UiHints.SetStepBadge(SimpleNavFolder, $"{source.Observed:N0}件");
            UiHints.SetStepAlert(SimpleNavFolder, false);
        }
        else
        {
            UiHints.SetStepBadge(SimpleNavFolder, "");
            UiHints.SetStepAlert(SimpleNavFolder, false);
        }

        bool hasPlan = _view?.Plan is { SlotCount: > 0 };
        UiHints.SetStepDone(SimpleNavSettings, hasPlan);
        UiHints.SetStepSubtitle(SimpleNavSettings, _view is not null
            ? $"目標 {_view.Project.Settings.Target} 枚・{Labels.Output(_view.Project.Settings.Output)}"
            : "日付・長さ・向き・BGM");

        UiHints.SetStepDone(SimpleNavSave, _exportedOnce);
        if (_job is { Running: true, Kind: "export" })
        {
            UiHints.SetStepBadge(SimpleNavSave, "作成中");
            UiHints.SetStepAlert(SimpleNavSave, true);
        }
        else if (_exportedOnce)
        {
            UiHints.SetStepBadge(SimpleNavSave, "完成");
            UiHints.SetStepAlert(SimpleNavSave, false);
        }
        else if (hasPlan)
        {
            UiHints.SetStepBadge(SimpleNavSave, $"{_view!.Plan!.SlotCount}枚");
            UiHints.SetStepAlert(SimpleNavSave, false);
        }
        else
        {
            UiHints.SetStepBadge(SimpleNavSave, "");
            UiHints.SetStepAlert(SimpleNavSave, false);
        }
    }

    private void SyncSimpleJobState(JobInfo job, bool becameReady)
    {
        if (!_simpleMode)
        {
            return;
        }
        UpdateSimpleFolderUi();
        UpdateSimpleSaveUi();
        if (becameReady && job.Kind == "scan" && !_closing)
        {
            _ = Dispatcher.BeginInvoke(async () =>
            {
                if (_ready && !_busy && !_closing)
                {
                    await RunAsync(() => LoadSourcesAsync(null), clearStatus: false);
                }
            }, DispatcherPriority.Background);
        }
    }
}
