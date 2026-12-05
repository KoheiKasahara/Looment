using System.Diagnostics;
using System.Globalization;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using Looment.NativePreview;

namespace Looment.Desktop;

public partial class MainWindow : Window
{
    private enum Screen { Home, Sources, Settings, Review, Timeline, Recovery }

    private static readonly string[] Titles = [
        "はじめに", "写真を読み込む", "期間と枚数", "写真を選ぶ", "動画を作る", "処理の進捗・履歴"
    ];

    private static readonly string[] StepBadges = [
        "ステップ 1 / 5", "ステップ 2 / 5", "ステップ 3 / 5", "ステップ 4 / 5", "ステップ 5 / 5", "進捗・履歴"
    ];

    private static readonly string[] EmptyContexts = [
        "新しくムービーを作るか、保存済みのプロジェクトを開いてください。",
        "まずは「① はじめに」からプロジェクトを作成・選択してください。",
        "まずは「① はじめに」からプロジェクトを作成・選択してください。",
        "まずは「① はじめに」からプロジェクトを作成・選択してください。",
        "まずは「① はじめに」からプロジェクトを作成・選択してください。",
        "写真の読み込みや動画書き出しの進み具合・履歴を確認できます。"
    ];

    private static int PageSize => Math.Min(40, Protocol.PageItems);
    private IHostSession? _host;
    private readonly Func<IHostSession> _launchHost;
    private bool _offerHostRetry;
    private (IHostSession Session, HostFault Fault)? _pendingPollFault;
    private ProjectView? _view;
    private Screen _currentScreen;
    private bool _loaded;
    private bool _ready;
    private bool _busy;
    private bool _peopleDetectionUnavailable;
    private bool _closing;
    private bool _refreshAfterAction;
    private bool _canExport;
    private bool _exportedOnce;
    private readonly string _expectedMode;
    private bool _personalLocal => _expectedMode == "personal_local";
    private readonly bool _showWelcomeOnLaunch;
    private readonly UiPreferences _preferences;
    private long? _projectsNext;
    // Older hosts and non-candidate views can omit manual edit metadata.
    private readonly Dictionary<AssetKey, string?> _sessionEdits = [];
    private readonly DispatcherTimer _statusTimer = new() { Interval = TimeSpan.FromSeconds(7) };
    private bool _screenShown;

    internal MainWindow(IHostSession? testHost = null, Func<string?>? chooseExportDestination = null,
        bool syntheticTest = false, bool showWelcomeOnLaunch = false, UiPreferences? preferences = null, Func<IHostSession>? launchHost = null)
    {
        _host = testHost;
        _launchHost = launchHost ?? HostProcess.Launch;
        _expectedMode = syntheticTest ? "synthetic_only" : "personal_local";
        _showWelcomeOnLaunch = showWelcomeOnLaunch;
        _preferences = preferences ?? UiPreferences.ForPath(null);
        _chooseExportDestination = chooseExportDestination ?? ChooseExportDestination;
        ChooseMusicFile = ShowMusicFileDialog;
        InitializeComponent();
        if (_personalLocal)
        {
            EncoderButton.Visibility = Visibility.Collapsed;
            SimpleEncoderButton.Visibility = Visibility.Collapsed;
        }
        else
        {
            DemoButton.Content = "サンプルで試す";
        }
        FitToWorkArea();
        _jobTimer.Tick += OnJobTimer;
        _statusTimer.Tick += OnStatusTimer;
        WindowTheme.Apply(this);
        CelebrateWhenShown(JobOutputPanel, JobDoneRing, JobDoneTick);
        CelebrateWhenShown(SimpleExportDoneCard, SimpleDoneRing, SimpleDoneTick);
        LinkPresetChips(PhotoDurationBox, PhotoDurationPresets);
        LinkPresetChips(TargetCount, CountPresets);
        LinkPresetChips(TransitionDurationBox, TransitionPresets);
        LinkPresetChips(SimpleTargetCount, SimpleCountPresets);
        UiPreferencesData initialPrefs = _preferences.Load();
        ApplyCatalogViewMode(initialPrefs.CatalogGridView, save: false);
        ApplyTimelineViewMode(initialPrefs.TimelineGridView, save: false);
        ApplySimpleMode(initialPrefs.SimpleMode, save: false);
        SyncNotifyPreferenceUi(initialPrefs.NotifyOnExportComplete);
        UpdateDefaultTemplateUi();
        UpdateDurationPreview();
        UpdateControls();
    }

    // The design size is taller than a 1920x1080 screen at 150% after the taskbar.
    // Start within the work area; the content scrolls below its minimum layout.
    private void FitToWorkArea()
    {
        Rect area = SystemParameters.WorkArea;
        if (area.Width <= 0 || area.Height <= 0)
        {
            return;
        }
        MinWidth = Math.Min(MinWidth, area.Width);
        MinHeight = Math.Min(MinHeight, area.Height);
        Width = Math.Min(Width, area.Width);
        Height = Math.Min(Height, area.Height);
    }

    internal async Task CloseHostAsync()
    {
        _closing = true;
        _jobTimer.Stop();
        _imageGeneration.Cancel();
        _exportNotifier.Dispose();
        if (_host is not null)
        {
            await _host.DisposeAsync();
            _host = null;
        }
    }

    private async void WhenLoaded(object sender, RoutedEventArgs args)
    {
        if (_loaded)
        {
            return;
        }
        _loaded = true;
        if (_simpleMode)
        {
            ShowSimpleScreen(SimpleScreen.Folder);
        }
        else
        {
            ShowScreen(Screen.Home);
        }
        if (_showWelcomeOnLaunch && _preferences.ShouldShowWelcomeGuide())
        {
            _ = Dispatcher.BeginInvoke(() => ShowWelcomeGuide(isStartup: true), DispatcherPriority.Loaded);
        }
        await RunAsync(() => ConnectAsync(recovering: false));
    }

    private void OpenGuideClicked(object sender, RoutedEventArgs args) => ShowWelcomeGuide(isStartup: false);

    /// Where the About dialog looks for THIRD_PARTY_NOTICES.txt; tests point it at a scratch folder.
    internal string AboutDirectory { private get; init; } = AppContext.BaseDirectory;
    /// Hands the releases page or the notices file to Windows; tests record the request instead.
    internal Func<ProcessStartInfo, Process?> StartShell { private get; init; } = Process.Start;

    private void OpenAboutClicked(object sender, RoutedEventArgs args) => ShowAbout();

    internal void ShowAbout()
    {
        if (_closing || !IsLoaded)
        {
            return;
        }
        new AboutDialog(this, AboutDirectory, StartShell).ShowDialog();
    }

    internal void ShowWelcomeGuide(bool isStartup)
    {
        if (_closing || !IsLoaded)
        {
            return;
        }
        UiPreferencesData current = _preferences.Load();
        bool initialSimple = isStartup ? true : _simpleMode;
        var dialog = new WelcomeDialog(this, hideOnStartup: current.HideWelcomeGuide, isStartup: isStartup, simpleMode: initialSimple);
        bool? confirmed = dialog.ShowDialog();
        bool hideNextTime = dialog.DontShowAgain;
        bool chosenSimple = confirmed == true ? dialog.SimpleMode : _simpleMode;
        if (hideNextTime != current.HideWelcomeGuide || chosenSimple != current.SimpleMode)
        {
            _preferences.Save(current with { HideWelcomeGuide = hideNextTime, SimpleMode = chosenSimple });
        }
        if (confirmed == true && chosenSimple != _simpleMode)
        {
            ApplySimpleMode(chosenSimple, save: false);
        }
    }

    private async Task ConnectAsync(bool recovering)
    {
        if (ProjectsList.Items.Count == 0)
        {
            ProjectsEmpty.Text = "読み込み中です...";
        }
        if (_host is null)
        {
            IHostSession launched = await Task.Run(_launchHost);
            if (_closing)
            {
                await launched.DisposeAsync();
                return;
            }
            _host = launched;
        }
        IHostSession host = _host;
        Hello hello = await host.CallAsync<Hello>("hello", new { });
        if (hello.Mode != _expectedMode)
        {
            await DisconnectAsync();
            throw new HostFault("unsupported_scope");
        }
        _localSources = await ReadLocalSourceStateAsync(host);
        _ready = true;
        _canExport = hello.CanExport;
        ConnectionCaption.Text = "準備OK（ローカル動作）";
        ConnectionDot.Fill = (Brush)FindResource("StatusOnline");
        await LoadProjectsAsync(null);
        if (recovering)
        {
            await ReloadCurrentProjectAfterRecoveryAsync();
        }
        if (_simpleMode && (!recovering || _view is not null))
        {
            await RefreshSimpleScreenAsync();
        }
        else if (_currentScreen == Screen.Sources)
        {
            await LoadSourcesAsync(null);
        }
        if (recovering && _job is not null)
        {
            await RefreshJobCoreAsync();
        }
        if (recovering && _currentScreen == Screen.Recovery)
        {
            await LoadJobHistoryAsync(null);
        }
    }

    private async Task ReloadCurrentProjectAfterRecoveryAsync()
    {
        if (_view?.Project.Project is long projectId)
        {
            try
            {
                SetProject(await CallAsync<ProjectView>("project_get", new { project_id = projectId }), fillSettings: false);
            }
            catch (HostFault fault) when (fault.Code == "project_missing")
            {
                // A delete can be committed before its reply is lost.
                ClearCurrentProject();
            }
        }
        if (_simpleMode && _view is null && _allProjects.FirstOrDefault() is ProjectInfo saved)
        {
            SetProject(await CallAsync<ProjectView>("project_get", new { project_id = saved.Project }));
            SyncSimpleProjectPicker();
        }
    }

    private async Task DisconnectAsync()
    {
        _ready = false;
        _canExport = false;
        _localSources = null;
        ConnectionCaption.Text = "接続が切れました";
        ConnectionDot.Fill = (Brush)FindResource("StatusOffline");
        if (ProjectsList.Items.Count == 0)
        {
            ProjectsEmpty.Text = "接続できると、保存済みのプロジェクトを表示します。";
        }
        _jobTimer.Stop();
        ResetImages();
        ResetImportGallery();
        IHostSession? previous = _host;
        _host = null;
        if (previous is not null)
        {
            await previous.DisposeAsync();
        }
        UpdateControls();
    }

    private async void ReconnectClicked(object sender, RoutedEventArgs args) =>
        await RunAsync(() => RecoverHostAsync(null, manual: true), clearStatus: false);

    private async Task RecoverHostAsync(HostFault? fault, bool manual = false)
    {
        if (_closing)
        {
            return;
        }
        _offerHostRetry = false;
        _pendingPollFault = null;
        await DisconnectAsync();
        if (_closing)
        {
            return;
        }

        if (manual || (fault is not null && IsTransientConnectionFault(fault.Code)))
        {
            ShowStatus("アプリの処理を再開しています…");
            try
            {
                // Reconnect and read saved state only. The original request may have committed.
                await ConnectAsync(recovering: true);
                if (!_closing)
                {
                    ShowStatus("アプリの処理を再開しました。中断した操作は自動でやり直していません。写真の読み込みや書き出しは履歴で確認してください。");
                }
                return;
            }
            catch (HostFault retryFault)
            {
                fault = retryFault;
                await DisconnectAsync();
            }
        }

        if (!_closing && fault is not null)
        {
            _offerHostRetry = IsTransientConnectionFault(fault.Code) || fault.Code == "host_catalog_in_use";
            ShowStatus(Labels.Error(fault.Code), warning: true);
        }
    }

    private Task<T> CallAsync<T>(string operation, object arguments, CancellationToken cancellation = default)
    {
        if (!_ready || _host is null)
        {
            throw new HostFault("host_disconnected");
        }
        return _host.CallAsync<T>(operation, arguments, cancellation);
    }

    private static T RunNativeDialog<T>(Func<T> show)
    {
        if (!ProcessPrivacy.TryRunNativeDialog("Looment.Desktop.exe", show, out T result))
        {
            throw new HostFault(ProcessPrivacy.HasRequiredErrorMode() ? "privacy_policy" : "host_restart_required");
        }
        return result;
    }

    private async Task RunAsync(Func<Task> action, bool clearStatus = true)
    {
        if (_busy || _closing)
        {
            return;
        }
        _busy = true;
        _peopleDetectionUnavailable = false;
        if (clearStatus)
        {
            StatusBar.Visibility = Visibility.Collapsed;
        }
        UpdateControls();
        try
        {
            await action();
        }
        catch (HostFault fault)
        {
            ShowStatus(Labels.Error(fault.Code), warning: true);
            if (fault.Code == "project_revision_changed" && _view is not null && _ready)
            {
                await ReloadAfterConflictAsync(_view.Project.Project);
            }
            if (IsSessionFault(fault.Code))
            {
                await RecoverHostAsync(fault);
            }
        }
        catch (Exception error) when (error is InvalidOperationException or ArgumentException or FormatException)
        {
            ShowStatus("入力または応答を確認できませんでした。画面を更新してお試しください。", warning: true);
        }
        finally
        {
            try
            {
                if (_pendingPollFault is { } pending)
                {
                    _pendingPollFault = null;
                    if (ReferenceEquals(_host, pending.Session) && !_closing)
                    {
                        await RecoverHostAsync(pending.Fault);
                    }
                }
            }
            finally
            {
                _peopleDetectionUnavailable = false;
                _busy = false;
                UpdateControls();
            }
            if (_refreshAfterAction && !_closing)
            {
                _refreshAfterAction = false;
                _ = Dispatcher.BeginInvoke(RefreshCurrentScreen, DispatcherPriority.Background);
            }
        }
    }

    private static bool IsTransientConnectionFault(string code) =>
        code is "host_unavailable" or "host_disconnected" or "host_reconnect" or "host_timeout" or
            "protocol_error" or "host_job_failed";

    private static bool IsSessionFault(string code) =>
        IsTransientConnectionFault(code) ||
        code is "host_missing" or "host_catalog_in_use" or "host_restart_required" or "unsupported_scope";

    private async Task ReloadAfterConflictAsync(long id)
    {
        try
        {
            SetProject(await CallAsync<ProjectView>("project_get", new { project_id = id }), fillSettings: false);
            if (_view?.Plan is not null && _currentScreen is Screen.Review or Screen.Timeline)
            {
                await LoadSlotsAsync(null, resetPager: true);
            }
        }
        catch (HostFault)
        {
            ShowStatus("最新の内容を読み込めませんでした。プロジェクトを開き直してください。", warning: true);
        }
    }

    // Last resort for an exception outside RunAsync. Keeps the window open with a
    // generic message; details are not shown or written anywhere.
    internal bool ReportUnexpected()
    {
        if (_closing)
        {
            return false;
        }
        ShowStatus("予期しない問題が発生しました。画面を更新するか、Loomentを開き直してください。", warning: true);
        UpdateControls();
        return true;
    }

    private void ShowStatus(string message, bool warning = false)
    {
        if (_peopleDetectionUnavailable && !warning)
        {
            message += " このPCでは未処理の写真の顔を検出できませんでした。";
        }
        StatusText.Text = message;
        UiHints.SetTone(StatusBar, warning ? "warning" : "success");
        bool appearing = StatusBar.Visibility != Visibility.Visible;
        StatusBar.Visibility = Visibility.Visible;
        if (appearing)
        {
            Motion.Enter(StatusBar, rise: -6);
        }
        else
        {
            Motion.Refresh(StatusText);
        }
        // Confirmations step aside on their own; warnings stay until dismissed.
        _statusTimer.Stop();
        if (!warning)
        {
            _statusTimer.Start();
        }
    }

    private void DismissStatus(object sender, RoutedEventArgs args)
    {
        _statusTimer.Stop();
        StatusBar.Visibility = Visibility.Collapsed;
    }

    private void OnStatusTimer(object? sender, EventArgs args)
    {
        if (StatusBar.IsMouseOver || StatusBar.IsKeyboardFocusWithin)
        {
            return;
        }
        _statusTimer.Stop();
        StatusBar.Visibility = Visibility.Collapsed;
    }

    private void OnNavigation(object sender, SelectionChangedEventArgs args)
    {
        if (_loaded && Navigation.SelectedIndex >= 0)
        {
            ShowScreen((Screen)Navigation.SelectedIndex);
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

    private void ShowScreen(Screen screen)
    {
        bool changed = _currentScreen != screen || !_screenShown;
        if (_currentScreen != screen)
        {
            CancelImageRequests();
        }
        _currentScreen = screen;
        _screenShown = true;
        UIElement[] simplePanes = [SimpleFolderPane, SimpleSettingsPane, SimpleSavePane];
        foreach (UIElement simplePane in simplePanes)
        {
            simplePane.Visibility = Visibility.Collapsed;
        }
        UIElement[] panes = [HomePane, SourcesPane, SettingsPane, ReviewPane, TimelinePane, RecoveryPane];
        for (int index = 0; index < panes.Length; index++)
        {
            panes[index].Visibility = index == (int)screen ? Visibility.Visible : Visibility.Collapsed;
        }
        PageTitle.Text = Titles[(int)screen];
        StepBadgeText.Text = StepBadges[(int)screen];
        UiHints.SetTone(StepBadgePill, screen == Screen.Recovery ? "neutral" : "success");
        if (changed)
        {
            Motion.Enter(panes[(int)screen]);
            Motion.Refresh(PageHeader);
        }
        GoToTimelineButton.Visibility = screen == Screen.Review ? Visibility.Visible : Visibility.Collapsed;
        NoProjectBanner.Visibility = _view is null && screen is Screen.Sources or Screen.Settings or Screen.Review or Screen.Timeline
            ? Visibility.Visible : Visibility.Collapsed;
        UpdateContext();
        UpdateControls();
    }

    private void OpenHome(object sender, RoutedEventArgs args) => Navigate(Screen.Home);

    private void Navigate(Screen screen)
    {
        if (Navigation.SelectedIndex != (int)screen)
        {
            Navigation.SelectedIndex = (int)screen;
        }
    }

    private async void RefreshCurrentScreen()
    {
        if (!_ready)
        {
            return;
        }
        await RunAsync(async () =>
        {
            if (_simpleMode)
            {
                await RefreshSimpleScreenAsync();
                return;
            }
            switch (_currentScreen)
            {
                case Screen.Home:
                    await LoadProjectsAsync(null);
                    await UpdateHomeCoverAsync();
                    break;
                case Screen.Sources:
                    await LoadSourcesAsync(null);
                    break;
                case Screen.Settings:
                    FillSettings();
                    break;
                case Screen.Review:
                    await LoadReviewAsync();
                    break;
                case Screen.Timeline:
                    await LoadSlotsAsync(null, resetPager: true);
                    await LoadEncoderAsync();
                    break;
                case Screen.Recovery:
                    await LoadRecoveryAsync();
                    break;
            }
        }, clearStatus: false);
    }

    private void UpdateContext()
    {
        if (_view is null)
        {
            PageContext.Text = EmptyContexts[(int)_currentScreen];
            return;
        }
        string summary = _view.Plan is { SlotCount: > 0 } plan
            ? $"　・　採用中 {plan.SlotCount} 枚（{DurationFormatting.Span(_view.Project.Settings.TotalDurationMs(plan.SlotCount, plan.ChapterCount))}）"
            : "";
        PageContext.Text = $"プロジェクト：{_view.Project.Settings.Name}　（{_view.Project.Settings.PeriodLabel}）{summary}";
    }

    private void UpdateStepIndicators()
    {
        bool hasProject = _view is not null;
        UiHints.SetStepDone(NavHome, hasProject);
        UiHints.SetStepSubtitle(NavHome, hasProject ? _view!.Project.Settings.Name : "ムービーを作成・開く");

        var source = SourcesList.SelectedItem as SourceRow;
        bool sourceReady = source is not null
            ? (source is { Available: true, Observed: > 0, Pending: 0 } || HasSavedPhotos(source))
            : _view?.Plan is { SlotCount: > 0 };
        UiHints.SetStepDone(NavSources, sourceReady);
        if (_personalLocal && _localSources?.SourceId is null && !sourceReady)
        {
            UiHints.SetStepBadge(NavSources, hasProject ? "未登録" : "");
            UiHints.SetStepAlert(NavSources, hasProject);
        }
        else if (source is { Pending: > 0 })
        {
            UiHints.SetStepBadge(NavSources, "解析待ち");
            UiHints.SetStepAlert(NavSources, true);
        }
        else if (source is { Observed: > 0 })
        {
            UiHints.SetStepBadge(NavSources, $"{source.Observed:N0}件");
            UiHints.SetStepAlert(NavSources, false);
        }
        else
        {
            UiHints.SetStepBadge(NavSources, "");
            UiHints.SetStepAlert(NavSources, false);
        }

        bool hasPlan = _view?.Plan is not null;
        UiHints.SetStepDone(NavSettings, hasPlan);
        UiHints.SetStepSubtitle(NavSettings, hasProject
            ? $"目標 {_view!.Project.Settings.Target} 枚・1枚 {DurationFormatting.Seconds(_view.Project.Settings.PhotoDurationMs)}"
            : "日付・長さ・向き");

        PlanInfo? plan = _view?.Plan;
        UiHints.SetStepDone(NavReview, plan is { SlotCount: > 0, BlockingNotices: 0 });
        if (plan is { BlockingNotices: > 0 })
        {
            UiHints.SetStepBadge(NavReview, $"要確認 {plan.BlockingNotices}");
            UiHints.SetStepAlert(NavReview, true);
        }
        else if (plan is { SlotCount: > 0 })
        {
            UiHints.SetStepBadge(NavReview, $"{plan.SlotCount}枚");
            UiHints.SetStepAlert(NavReview, false);
        }
        else
        {
            UiHints.SetStepBadge(NavReview, "");
            UiHints.SetStepAlert(NavReview, false);
        }

        UiHints.SetStepDone(NavTimeline, _exportedOnce);
        bool durationOk = _view?.Plan is { } currentPlan &&
            _view.Project.Settings.TotalDurationMs(currentPlan.SlotCount, currentPlan.ChapterCount) <= BgmPlanner.MaxExportDurationMs;
        bool canExportNow = _ready && _view?.Plan is { SlotCount: > 0, BlockingNotices: 0 } &&
            durationOk && _canExport && _encoder?.State == "verified";
        UiHints.SetStepBadge(NavTimeline, _exportedOnce ? "完成" : canExportNow ? "保存OK" : "");
        UiHints.SetStepAlert(NavTimeline, false);

        if (_job?.Running == true)
        {
            UiHints.SetStepBadge(NavRecovery, "処理中");
            UiHints.SetStepAlert(NavRecovery, true);
        }
        else
        {
            UiHints.SetStepBadge(NavRecovery, "");
            UiHints.SetStepAlert(NavRecovery, false);
        }
        UpdateSimpleStepIndicators();
    }

    private void UpdateControls()
    {
        bool active = _ready && !_busy && !_closing;
        bool project = active && _view is not null;
        bool editable = project && CurrentPhoto()?.Asset is not null;

        DemoButton.IsEnabled = active;
        RefreshHomeButton.IsEnabled = RefreshSourcesButton.IsEnabled = active;
        Reconnect.IsEnabled = _offerHostRetry && !_busy && !_closing;
        Reconnect.Visibility = _offerHostRetry ? Visibility.Visible : Visibility.Collapsed;
        DismissStatusButton.Visibility = _offerHostRetry ? Visibility.Collapsed : Visibility.Visible;

        bool hasSelectedProject = active && ProjectsList.SelectedItem is ProjectInfo;
        OpenProjectButton.IsEnabled = hasSelectedProject;
        RenameProjectButton.IsEnabled = hasSelectedProject;
        DuplicateProjectButton.IsEnabled = hasSelectedProject;
        DeleteProjectButton.IsEnabled = hasSelectedProject;
        NextProjectsButton.IsEnabled = active && _projectsNext is not null;
        NextProjectsButton.Visibility = _projectsNext is not null ? Visibility.Visible : Visibility.Collapsed;

        SaveSettingsButton.IsEnabled = project;
        SaveAndPlanButton.IsEnabled = SelectAgainButton.IsEnabled = project && HasMovieFolders;
        GoToTimelineButton.IsEnabled = project && _view?.Plan is { SlotCount: > 0 };
        UndoButton.IsEnabled = TimelineUndoButton.IsEnabled = project && _view!.Project.CanUndo;
        RedoButton.IsEnabled = TimelineRedoButton.IsEnabled = project && _view!.Project.CanRedo;
        PinButton.IsEnabled = IncludeButton.IsEnabled = ExcludeButton.IsEnabled = editable;
        ClearSelectedButton.IsEnabled = editable && CanClearPhoto(CurrentPhoto());
        SaveCorrectionButton.IsEnabled = editable;
        SaveEventButton.IsEnabled = editable;
        CatalogFilter.IsEnabled = project && _view!.Plan is not null;
        CatalogViewModeButton.IsEnabled = active;
        if (TimelineViewModeButton is not null)
        {
            TimelineViewModeButton.IsEnabled = active;
        }
        PrevCatalogButton.IsEnabled = active && _catalogPages.CanGoBack;
        NextCatalogButton.IsEnabled = active && _catalogPages.Next is not null;
        NoticeUseSlotCountButton.IsEnabled = TimelineUseSlotCountButton.IsEnabled = project;
        NextBurstButton.IsEnabled = active && _burstNext is not null;
        NextBurstButton.Visibility = _burstNext is not null ? Visibility.Visible : Visibility.Collapsed;
        NextNoticesButton.IsEnabled = project && _noticesNext is not null;
        NextNoticesButton.Visibility = _noticesNext is not null ? Visibility.Visible : Visibility.Collapsed;
        ClearNoticeButton.IsEnabled = project && NoticesList.SelectedItem is NoticeEntry { Notice.BlocksExport: true };
        ClearMissingButton.IsEnabled = SimpleClearMissingButton.IsEnabled = project && _view!.Plan is not null;
        SwapButton.IsEnabled = project && BurstSlotPicker.SelectedItem is SelectionSlot &&
            BurstList.SelectedItem is PhotoCard { Selected: false, Asset: not null };
        SplitBurstButton.IsEnabled = project && _burstCanSplit && BurstSlotPicker.SelectedItem is SelectionSlot { BurstAnchor: not null } &&
            BurstList.SelectedItem is PhotoCard { Asset: not null };

        var selectedSlot = CurrentSlot();
        MoveFirstButton.IsEnabled = EarlierButton.IsEnabled = project && selectedSlot is { Slot: > 0 };
        MoveLastButton.IsEnabled = LaterButton.IsEnabled = project && selectedSlot is not null && selectedSlot.Slot + 1 < _view?.Plan?.SlotCount;
        ReviewBurstButton.IsEnabled = project && selectedSlot?.BurstAnchor is not null;
        SlotCaptionBox.IsEnabled = SaveCaptionButton.IsEnabled = project && selectedSlot is not null;
        ClearCaptionButton.IsEnabled = project && selectedSlot is { Caption: { Length: > 0 } };
        UpdateChapterControls();
        SaveVideoEditButton.IsEnabled = project;
        // Preview reads photos through the host, which is busy while a job runs.
        ExportPreviewButton.IsEnabled =
            project && _view?.Plan is { SlotCount: > 0 } && !(_job?.Running ?? false);
        NextSlotsButton.IsEnabled = project && _slotsNext is not null;
        PrevSlotsButton.IsEnabled = project && _slotBack.Count > 0;

        NextSourcesButton.IsEnabled = active && _sourcesNext is not null;
        NextSourcesButton.Visibility = _sourcesNext is not null ? Visibility.Visible : Visibility.Collapsed;
        PreviousEntriesButton.IsEnabled = active && _entriesBack.Count > 0;
        PreviousEntriesButton.Visibility = _entriesBack.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        NextEntriesButton.IsEnabled = active && _entriesNext is not null;
        NextEntriesButton.Visibility = _entriesNext is not null ? Visibility.Visible : Visibility.Collapsed;
        SourcesList.IsEnabled = active;
        ScanButton.IsEnabled = active && SourcesList.SelectedItem is SourceRow { Kind: "NativeLocal" };
        UpdateLocalSourceControls(active);
        UpdateSourceAnalysisControls(active);
        UpdateSourceSteps();

        EncoderButton.IsEnabled = active;
        UpdateMusicControls(project);
        bool exportDurationOk = _view?.Plan is { } exportPlan &&
            _view.Project.Settings.TotalDurationMs(exportPlan.SlotCount, exportPlan.ChapterCount) <= BgmPlanner.MaxExportDurationMs;
        bool jobIdle = !(_job?.Running ?? false);
        bool hasCleanPlan = project && _view?.Plan is { SlotCount: > 0, BlockingNotices: 0 } && jobIdle;
        ExportButton.IsEnabled = hasCleanPlan && _canExport && _encoder?.State == "verified" && exportDurationOk;
        ExportPhotosButton.IsEnabled = hasCleanPlan;
        ExportCoverButton.IsEnabled = hasCleanPlan;
        UpdateAspectDuplicateButtons(project && jobIdle);
        SaveDefaultTemplateButton.IsEnabled = project;
        ResetDefaultTemplateButton.IsEnabled = active;
        CancelButton.IsEnabled = active && _job is { Running: true } && _job.State != "cancelling";
        RetryButton.IsEnabled = active && _job is { Retryable: true };
        RefreshJobButton.IsEnabled = active && _job is not null;
        OpenJobSourcesButton.IsEnabled = active;
        GoToSettingsFromJobButton.IsEnabled = project;
        JobHistoryList.IsEnabled = LatestJobsButton.IsEnabled = active && _job?.Running != true;
        OlderJobsButton.IsEnabled = LatestJobsButton.IsEnabled && _olderJobs is not null;
        OlderJobsButton.Visibility = _olderJobs is not null ? Visibility.Visible : Visibility.Collapsed;

        UpdateSimpleControls(active, project);
        UpdateStepIndicators();
    }

    private static List<T> Bounded<T>(Page<T> page, int count)
    {
        if (page.Items.Count > count || page.NextAfter is < 0)
        {
            throw new HostFault("protocol_error");
        }
        return page.Items;
    }

    private async Task LoadProjectsAsync(long? after)
    {
        Page<ProjectInfo> page = await CallAsync<Page<ProjectInfo>>("projects_page", new { after, limit = PageSize });
        List<ProjectInfo> items = Bounded(page, PageSize);
        if (after is null)
        {
            _allProjects = items;
            SyncSimpleProjectPicker();
        }
        ProjectsList.ItemsSource = items;
        _projectsNext = page.NextAfter;
        ProjectsList.SelectedIndex = items.Count > 0 ? 0 : -1;
        ProjectsEmpty.Text = items.Count == 0
            ? (_personalLocal ? "まだプロジェクトがありません。上の「新しいムービーを作る」から始めましょう！"
                : "まだプロジェクトがありません。上の「サンプルで試す」から始めましょう！")
            : "";
        ProjectsEmpty.Visibility = items.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        ProjectsPageText.Text = items.Count == 0
            ? ""
            : _projectsNext is not null ? $"{items.Count} 件表示中（続きあり）" : $"全 {items.Count} 件";
    }

    private async Task<ProjectView> CreateMovieProjectAsync()
    {
        ProjectView created = _personalLocal
            ? await CallAsync<ProjectView>("project_create", new { select_folders = true })
            : await CallAsync<ProjectView>("demo_create", new { });
        return await ApplyDefaultTemplateAsync(created);
    }

    private async void CreateDemo(object sender, RoutedEventArgs args) =>
        await RunAsync(async () =>
        {
            ProjectView created = await CreateMovieProjectAsync();
            SetProject(created);
            await LoadProjectsAsync(null);
            await UpdateHomeCoverAsync();
            ShowStatus(_personalLocal
                ? "このムービーで使う写真フォルダーを選びましょう。"
                : "サンプルプロジェクトを作成しました。「写真一覧を更新」を押して写真を読み込みましょう。");
            Navigate(Screen.Sources);
        });

    private async void RenameProject(object sender, RoutedEventArgs args)
    {
        if (ProjectsList.SelectedItem is not ProjectInfo selected)
        {
            return;
        }
        string? newName = PromptTextDialog(
            "プロジェクト名の変更",
            "新しいプロジェクト名を入力してください。",
            selected.Name,
            "変更を保存");
        if (string.IsNullOrWhiteSpace(newName) || newName.Trim() == selected.Name)
        {
            return;
        }
        await RunAsync(async () =>
        {
            ProjectView current = await CallAsync<ProjectView>("project_get", new { project_id = selected.Project });
            ProjectSettings updated = current.Project.Settings with { Name = newName.Trim() };
            ProjectView saved = await CallAsync<ProjectView>("project_settings", new
            {
                project_id = current.Project.Project,
                expected_revision = current.Project.Revision,
                settings = updated
            });
            if (_view?.Project.Project == saved.Project.Project)
            {
                SetProject(saved);
            }
            await LoadProjectsAsync(null);
            ShowStatus($"プロジェクト名を「{saved.Project.Settings.Name}」に変更しました。");
        });
    }

    private async void DuplicateProject(object sender, RoutedEventArgs args)
    {
        if (ProjectsList.SelectedItem is not ProjectInfo selected)
        {
            return;
        }
        DuplicateProjectChoice? choice = ShowDuplicateProjectDialog(selected);
        if (choice is null)
        {
            return;
        }
        await RunAsync(async () =>
        {
            ProjectView duplicated = await CallAsync<ProjectView>("project_duplicate", new
            {
                project_id = selected.Project,
                name = choice.Name,
                include_plan = choice.IncludePlan,
                output = choice.Output
            });
            bool musicCopied = _preferences.CopyProjectMusic(selected.Project, duplicated.Project.Project);
            await LoadProjectsAsync(null);
            string kindNote = choice.IncludePlan && duplicated.Plan is not null
                ? "（選別結果・編集込み）"
                : "";
            string message = $"プロジェクト「{duplicated.Project.Settings.Name}」{kindNote}を複製しました。";
            ShowStatus(musicCopied ? message : message + "BGM の設定を保存できませんでした。", warning: !musicCopied);
        });
    }

    private async void DeleteProject(object sender, RoutedEventArgs args)
    {
        if (ProjectsList.SelectedItem is not ProjectInfo selected)
        {
            return;
        }
        MessageBoxResult answer = RunNativeDialog(() => ThemedDialog.Ask(this, "プロジェクトの削除",
            $"プロジェクト「{selected.Name}」を削除しますか？",
            ["このプロジェクトの設定・選別履歴は削除され、元に戻せません。",
             "PC内の写真・動画・BGM ファイル自体は削除されません。"],
            "danger",
            [new("キャンセル", MessageBoxResult.No, "GhostButton"), new("削除する", MessageBoxResult.Yes, "DangerButton")],
            cancelResult: MessageBoxResult.No, focusResult: MessageBoxResult.No));
        if (answer != MessageBoxResult.Yes)
        {
            return;
        }
        await RunAsync(async () =>
        {
            await CallAsync<ProjectDeleted>("project_delete", new { project_id = selected.Project });
            bool musicRemoved = _preferences.RemoveProjectMusic(selected.Project);
            if (_view?.Project.Project == selected.Project)
            {
                ClearCurrentProject();
            }
            await LoadProjectsAsync(null);
            string message = $"プロジェクト「{selected.Name}」を削除しました。";
            ShowStatus(musicRemoved ? message : message + "BGM の設定を削除できませんでした。", warning: !musicRemoved);
        });
    }

    private string? PromptTextDialog(string title, string message, string initialValue, string confirmText)
    {
        var dialog = new Window
        {
            Owner = this,
            Title = title,
            Width = 440,
            SizeToContent = SizeToContent.Height,
            ResizeMode = ResizeMode.NoResize,
            WindowStartupLocation = WindowStartupLocation.CenterOwner,
            ShowInTaskbar = false,
            Background = (Brush)FindResource("Paper"),
            FontFamily = FontFamily,
            FontSize = FontSize,
            Language = Language,
            UseLayoutRounding = true
        };
        WindowTheme.Apply(dialog);
        var input = new TextBox
        {
            Text = initialValue,
            MaxLength = 120,
            Margin = new Thickness(0, 10, 0, 0)
        };
        var cancel = new Button
        {
            Content = "キャンセル",
            IsCancel = true,
            Style = (Style)FindResource(typeof(Button))
        };
        var ok = new Button
        {
            Content = confirmText,
            IsDefault = true,
            Style = (Style)FindResource("Primary")
        };
        cancel.Click += (_, _) => dialog.DialogResult = false;
        ok.Click += (_, _) =>
        {
            if (!string.IsNullOrWhiteSpace(input.Text))
            {
                dialog.DialogResult = true;
            }
        };
        dialog.Loaded += (_, _) =>
        {
            input.Focus();
            input.SelectAll();
        };
        dialog.Content = new StackPanel
        {
            Margin = new Thickness(22, 18, 22, 18),
            Children =
            {
                new TextBlock { Text = message, Style = (Style)FindResource("Body"), Foreground = (Brush)FindResource("Ink") },
                input,
                new WrapPanel
                {
                    Margin = new Thickness(0, 16, 0, 0),
                    HorizontalAlignment = HorizontalAlignment.Right,
                    Children = { cancel, ok }
                }
            }
        };
        return RunNativeDialog(dialog.ShowDialog) == true ? input.Text.Trim() : null;
    }

    private async void RefreshHome(object sender, RoutedEventArgs args) => await RunAsync(() => LoadProjectsAsync(null));
    private async void NextProjects(object sender, RoutedEventArgs args) =>
        await RunAsync(() => LoadProjectsAsync(_projectsNext));

    private async void OpenProject(object sender, RoutedEventArgs args) => await OpenProjectCoreAsync();
    private async void OpenSelectedProject(object sender, MouseButtonEventArgs args) => await OpenProjectCoreAsync();
    private async void ProjectsKey(object sender, KeyEventArgs args)
    {
        if (args.Key == Key.Enter)
        {
            args.Handled = true;
            await OpenProjectCoreAsync();
        }
    }

    private async Task OpenProjectCoreAsync()
    {
        if (ProjectsList.SelectedItem is ProjectInfo selected)
        {
            await RunAsync(async () =>
            {
                SetProject(await CallAsync<ProjectView>("project_get", new { project_id = selected.Project }));
                Screen target = _view?.Plan is not null
                    ? Screen.Review
                    : _personalLocal && _localSources?.SourceId is null ? Screen.Sources : Screen.Settings;
                Navigate(target);
            });
        }
    }

    private void ClearCurrentProject()
    {
        _view = null;
        _slots = [];
        TimelineList.ItemsSource = null;
        SimpleSlotsList.ItemsSource = null;
        BurstSlotPicker.ItemsSource = null;
        NoticesList.ItemsSource = null;
        ResetMusicState();
        ResetImages();
        UpdateContext();
        RenderPlanSummary();
    }

    private void SetProject(ProjectView view, bool fillSettings = true)
    {
        if (view.Project.Project <= 0 || view.Project.Revision <= 0 ||
            view.Plan is PlanInfo plan && (plan.Project != view.Project.Project || plan.Revision != view.Project.Revision))
        {
            throw new HostFault("protocol_error");
        }
        bool switchedProject = _view?.Project.Project != view.Project.Project;
        if (switchedProject)
        {
            _sessionEdits.Clear();
            _simpleFilter = "all";
            _simpleCatalogPages.Reset();
            _simpleCards = [];
            if (SimpleSlotsList is not null)
            {
                SimpleSlotsList.ItemsSource = null;
            }
            CatalogFilter.SelectedIndex = 0;
            CatalogList.ItemsSource = null;
            _catalogPages.Reset();
            // Slot pages are positions, so a new revision of the same project keeps its page.
            _slotBack.Clear();
            _slotsAfter = null;
            _timelineSlot = null;
            ResetMusicState();
        }
        _view = view;
        _slots = [];
        TimelineList.ItemsSource = null;
        BurstSlotPicker.ItemsSource = null;
        NoticesList.ItemsSource = null;
        _slotsNext = _noticesNext = _burstNext = null;
        _burstCanSplit = false;
        ResetImages();
        if (fillSettings)
        {
            FillSettings();
        }
        NoProjectBanner.Visibility = Visibility.Collapsed;
        UpdateContext();
        RenderPlanSummary();
        if (switchedProject)
        {
            _ = RestoreProjectMusicAsync(view.Project.Project);
        }
    }

    private void FillSettings()
    {
        if (_view?.Project.Settings is not { } settings)
        {
            return;
        }
        _syncingTiming = true;
        try
        {
            SettingsName.Text = settings.Name;
            FirstDate.SelectedDate = settings.First?.ToDateTime();
            LastDate.SelectedDate = settings.Last?.ToDateTime();
            TargetCount.Text = settings.Target.ToString(CultureInfo.InvariantCulture);
            DayLimit.Text = settings.PerDay?.ToString(CultureInfo.InvariantCulture) ?? "";
            EventLimit.Text = settings.PerEvent?.ToString(CultureInfo.InvariantCulture) ?? "";
            MonthLimit.Text = settings.PerMonth?.ToString(CultureInfo.InvariantCulture) ?? "";
            Layout.SelectedIndex = settings.Output switch
            {
                "Portrait1080p" => 1,
                "Square1080p" => 2,
                _ => 0
            };
            GroupBursts.IsChecked = settings.GroupBursts;
            SelectionStylePicker.SelectedValue = settings.SelectionStyle;
            PreferPeople.IsChecked = settings.PreferPeople;
        }
        finally
        {
            _syncingTiming = false;
        }
        FillVideoEditor(settings);
        FillSimpleSettings();
        UpdateBgmMatchHint();
        UpdateDurationPreview();
    }

    /// The finished-movie card pops in and its check mark draws itself the
    /// moment an export completes; this is the payoff of the whole flow.
    private static void CelebrateWhenShown(FrameworkElement card, System.Windows.Shapes.Shape ring, System.Windows.Shapes.Shape tick)
    {
        var visibility = System.ComponentModel.DependencyPropertyDescriptor.FromProperty(VisibilityProperty, typeof(UIElement));
        visibility.AddValueChanged(card, (_, _) =>
        {
            if (card.Visibility == Visibility.Visible)
            {
                Motion.Pop(card);
                Motion.Draw(ring, 56.6, delayMs: 60);
                Motion.Draw(tick, 12.5, delayMs: 320);
            }
        });
    }

    /// Highlights the preset chip whose Tag matches the field's value, so a
    /// preset reads as the current choice rather than a one-shot command.
    private static void LinkPresetChips(TextBox field, Panel presets)
    {
        void Sync()
        {
            bool parsed = double.TryParse(field.Text.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out double value);
            foreach (Button chip in presets.Children.OfType<Button>())
            {
                bool match = parsed && chip.Tag is string tag &&
                    double.TryParse(tag, NumberStyles.Float, CultureInfo.InvariantCulture, out double preset) &&
                    Math.Abs(preset - value) < 0.0001;
                UiHints.SetIsActive(chip, match);
            }
        }
        field.TextChanged += (_, _) => Sync();
        Sync();
    }

    private void TargetCountChanged(object sender, TextChangedEventArgs args)
    {
        if (!_syncingTiming && _musicInfo is not null && AutoMatchBgmCheck is not null && AutoMatchBgmCheck.IsChecked == true)
        {
            // User manually typed a count; keep their choice and switch off auto-overwrite.
            AutoMatchBgmCheck.IsChecked = false;
        }
        UpdateDurationPreview();
    }

    private void UpdateDurationPreview()
    {
        if (DurationPreviewText is null)
        {
            return;
        }
        if (!uint.TryParse(TargetCount.Text.Trim(), out uint count) || count == 0)
        {
            DurationPreviewText.Text = "枚数を入力してください";
            DurationPreviewText.Foreground = (Brush)FindResource("Muted");
            return;
        }
        if (PhotoDurationBox is not null &&
            !DurationFormatting.TryParseSecondsToMs(PhotoDurationBox.Text, BgmPlanner.MinPhotoDurationMs, BgmPlanner.MaxPhotoDurationMs, out _))
        {
            DurationPreviewText.Text = "1枚の表示秒数を確認してください（0.5〜10秒）";
            DurationPreviewText.Foreground = (Brush)FindResource("WarningInk");
            return;
        }
        uint photoMs = CurrentPhotoDurationMsOrDefault();
        uint slidesMs = (_view?.Project.Settings.OpeningMs ?? 0) + (_view?.Project.Settings.EndingMs ?? 0);
        ulong totalMs = (ulong)count * photoMs + slidesMs;
        string span = $"{DurationFormatting.Span(totalMs)}のムービー"
            + (slidesMs > 0 ? $"（写真 {count}枚×{DurationFormatting.Seconds(photoMs)} ＋ 前後スライド）" : $"（1枚 {DurationFormatting.Seconds(photoMs)}）");
        if (totalMs > BgmPlanner.MaxExportDurationMs)
        {
            DurationPreviewText.Text = $"{span}（上限は10分）";
            DurationPreviewText.Foreground = (Brush)FindResource("WarningInk");
        }
        else
        {
            DurationPreviewText.Text = span;
            DurationPreviewText.Foreground = (Brush)FindResource("Moss");
        }
    }

    private void ApplyDatePreset(DateTime first, DateTime last)
    {
        FirstDate.SelectedDate = first;
        LastDate.SelectedDate = last;
    }

    private void PresetThisMonth(object sender, RoutedEventArgs args)
    {
        DateTime today = DateTime.Today;
        ApplyDatePreset(new DateTime(today.Year, today.Month, 1), today);
    }

    private void PresetLastMonth(object sender, RoutedEventArgs args)
    {
        DateTime first = new DateTime(DateTime.Today.Year, DateTime.Today.Month, 1).AddMonths(-1);
        ApplyDatePreset(first, first.AddMonths(1).AddDays(-1));
    }

    private void PresetLast3Months(object sender, RoutedEventArgs args)
    {
        DateTime today = DateTime.Today;
        ApplyDatePreset(today.AddMonths(-3), today);
    }

    private void PresetThisYear(object sender, RoutedEventArgs args)
    {
        DateTime today = DateTime.Today;
        ApplyDatePreset(new DateTime(today.Year, 1, 1), today);
    }

    private void PresetLastYear(object sender, RoutedEventArgs args)
    {
        int lastYear = DateTime.Today.Year - 1;
        ApplyDatePreset(new DateTime(lastYear, 1, 1), new DateTime(lastYear, 12, 31));
    }

    private void PresetCount30(object sender, RoutedEventArgs args) => TargetCount.Text = "30";
    private void PresetCount60(object sender, RoutedEventArgs args) => TargetCount.Text = "60";
    private void PresetCount90(object sender, RoutedEventArgs args) => TargetCount.Text = "90";
    private void PresetCount120(object sender, RoutedEventArgs args) => TargetCount.Text = "120";

    private ProjectSettings? ReadSettings(ProjectSettings existing)
    {
        DateTime? first = FirstDate.SelectedDate;
        DateTime? last = LastDate.SelectedDate;
        if (string.IsNullOrWhiteSpace(SettingsName.Text) || first > last ||
            !uint.TryParse(TargetCount.Text, out uint target) || target == 0)
        {
            ShowStatus("タイトル・期間（開始日≦終了日）・枚数の入力を確認してください。", warning: true);
            return null;
        }
        if (!DurationFormatting.TryParseSecondsToMs(PhotoDurationBox.Text, BgmPlanner.MinPhotoDurationMs, BgmPlanner.MaxPhotoDurationMs, out uint photoDurationMs))
        {
            ShowStatus("1枚の表示秒数は 0.5〜10.0 秒（0.1秒刻み）で入力してください。", warning: true);
            return null;
        }
        if (!TryReadLimit(DayLimit.Text, "1日あたりの上限", out uint? perDay) ||
            !TryReadLimit(EventLimit.Text, "場面ごとの上限", out uint? perEvent) ||
            !TryReadLimit(MonthLimit.Text, "1か月の上限", out uint? perMonth))
        {
            return null;
        }
        return existing with
        {
            Name = SettingsName.Text.Trim(),
            First = WireDay.From(first),
            Last = WireDay.From(last),
            Target = target,
            PerMonth = perMonth,
            PerDay = perDay,
            PerEvent = perEvent,
            GroupBursts = GroupBursts.IsChecked == true,
            SelectionStyle = (string)SelectionStylePicker.SelectedValue,
            PreferPeople = PreferPeople.IsChecked == true,
            Output = Layout.SelectedIndex switch
            {
                1 => "Portrait1080p",
                2 => "Square1080p",
                _ => "Landscape1080p"
            },
            PhotoDurationMs = photoDurationMs
        };
    }

    /// A blank limit leaves the allocation to the selected style.
    private bool TryReadLimit(string text, string label, out uint? limit)
    {
        limit = null;
        if (string.IsNullOrWhiteSpace(text))
        {
            return true;
        }
        if (!uint.TryParse(text.Trim(), NumberStyles.None, CultureInfo.InvariantCulture, out uint value) || value == 0)
        {
            ShowStatus($"{label}は 1 以上の数字にするか、空欄（自動）にしてください。", warning: true);
            return false;
        }
        limit = value;
        return true;
    }

    private async void SaveSettings(object sender, RoutedEventArgs args) => await SaveSettingsCoreAsync(andPlan: false);
    private async void SaveAndPlan(object sender, RoutedEventArgs args) => await SaveSettingsCoreAsync(andPlan: true);
    private void OpenSettings(object sender, RoutedEventArgs args) => Navigate(Screen.Settings);
    private void OpenTimeline(object sender, RoutedEventArgs args) => Navigate(Screen.Timeline);

    private async Task SaveSettingsCoreAsync(bool andPlan)
    {
        if (_view is null || ReadSettings(_view.Project.Settings) is not { } settings)
        {
            return;
        }
        var baseProject = _view.Project;
        await RunAsync(async () =>
        {
            SetProject(await CallAsync<ProjectView>("project_settings", new
            {
                project_id = baseProject.Project, expected_revision = baseProject.Revision, settings
            }));
            if (andPlan)
            {
                await RegenerateAsync();
                Navigate(Screen.Review);
            }
            else
            {
                ShowStatus("期間と枚数の設定を保存しました。");
            }
        });
    }

    private async void OnWindowKey(object sender, KeyEventArgs args)
    {
        Key key = args.Key == Key.System ? args.SystemKey : args.Key;
        ModifierKeys modifiers = Keyboard.Modifiers;
        if (modifiers == ModifierKeys.Alt && key is >= Key.D1 and <= Key.D6)
        {
            if (_simpleMode)
            {
                if (key is >= Key.D1 and <= Key.D3)
                {
                    args.Handled = true;
                    NavigateSimple((SimpleScreen)((int)key - (int)Key.D1));
                    if (SimpleNavigation.SelectedItem is ListBoxItem simpleItem)
                    {
                        simpleItem.Focus();
                    }
                }
                return;
            }
            args.Handled = true;
            Navigate((Screen)((int)key - (int)Key.D1));
            if (Navigation.SelectedItem is ListBoxItem item)
            {
                item.Focus();
            }
            return;
        }
        if (!_ready || args.OriginalSource is TextBoxBase)
        {
            return;
        }
        if (modifiers == ModifierKeys.Control && _view is not null && key is Key.Z or Key.Y)
        {
            args.Handled = true;
            await HistoryCoreAsync(key == Key.Z ? "undo" : "redo");
        }
        else if (modifiers == ModifierKeys.Control && _currentScreen == Screen.Timeline && key is Key.Up or Key.Down)
        {
            args.Handled = true;
            await MoveCoreAsync(key == Key.Up ? -1 : 1);
        }
        else if (modifiers == ModifierKeys.None && _currentScreen == Screen.Review &&
            (CatalogList.IsKeyboardFocusWithin || BurstList.IsKeyboardFocusWithin) && key is Key.F or Key.I or Key.E)
        {
            args.Handled = true;
            await SetDecisionAsync(key == Key.F ? "Pin" : key == Key.I ? "Include" : "Exclude");
        }
    }
}
