using System.Globalization;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using Momentia.NativePreview;

namespace Momentia.Desktop;

public partial class MainWindow : Window
{
    private enum Screen { Home, Sources, Settings, Review, Timeline, Recovery }

    private static readonly string[] Titles = [
        "プロジェクト", "保存元・索引", "期間・仕上がり", "候補レビュー", "タイムライン", "完了・回復"
    ];

    private static int PageSize => Math.Min(40, Protocol.PageItems);
    private IHostSession? _host;
    private ProjectView? _view;
    private Screen _currentScreen;
    private bool _loaded;
    private bool _ready;
    private bool _busy;
    private bool _closing;
    private bool _restartRequired;
    private bool _refreshAfterAction;
    private bool _canExport;
    private long? _projectsNext;
    private readonly HashSet<long> _knownEdited = [];
    internal Action<bool>? ObserveModalForTest { private get; set; }

    internal MainWindow(IHostSession? testHost = null, Func<string?>? chooseExportDestination = null)
    {
        _host = testHost;
        _chooseExportDestination = chooseExportDestination;
        InitializeComponent();
        _jobTimer.Tick += OnJobTimer;
        UpdateControls();
    }

    internal async Task CloseHostAsync()
    {
        _closing = true;
        (PathModalContent.Content as LocalPathDialog)?.Cancel();
        _jobTimer.Stop();
        _imageGeneration.Cancel();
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
        ShowScreen(Screen.Home);
        await RunAsync(ConnectAsync);
    }

    private async Task ConnectAsync()
    {
        _host ??= await Task.Run(HostProcess.Launch);
        Hello hello = await _host.CallAsync<Hello>("hello", new { });
        if (hello.Mode != "synthetic_only")
        {
            await DisconnectAsync();
            throw new HostFault("unsupported_scope");
        }
        _ready = true;
        _canExport = hello.CanExport;
        ConnectionCaption.Text = "ローカル接続済み";
        await LoadProjectsAsync(null);
        if (_currentScreen == Screen.Sources)
        {
            await LoadSourcesAsync(null);
        }
    }

    private async Task DisconnectAsync()
    {
        _ready = false;
        _canExport = false;
        _localSources = null;
        ConnectionCaption.Text = "接続待ち";
        _jobTimer.Stop();
        ResetImages();
        IHostSession? previous = _host;
        _host = null;
        if (previous is not null)
        {
            await previous.DisposeAsync();
        }
        UpdateControls();
    }

    private async void ReconnectClicked(object sender, RoutedEventArgs args) =>
        await RunAsync(async () => { await DisconnectAsync(); await ConnectAsync(); });

    private Task<T> CallAsync<T>(string operation, object arguments, CancellationToken cancellation = default)
    {
        if (!_ready || _host is null)
        {
            throw new HostFault("host_disconnected");
        }
        return _host.CallAsync<T>(operation, arguments, cancellation);
    }

    private async Task<string?> ChooseLocalPathAsync(string title, string guidance, bool output, params KnownFolderChoice?[] choices)
    {
        var dialog = new LocalPathDialog(title, guidance, output, choices.OfType<KnownFolderChoice>().ToArray());
        return await ShowModalAsync(dialog) ? dialog.ChosenPath : null;
    }

    private Task<bool> ConfirmInWindowAsync(string title, string message,
        string accept = "確認して続ける", string cancel = "キャンセル") =>
        ShowModalAsync(new LocalPathDialog(title, message, output: false, choices: null, accept, cancel));

    private async Task<bool> ShowModalAsync(LocalPathDialog dialog)
    {
        const string executable = "Momentia.Desktop.exe";
        uint before = ProcessPrivacy.ReadErrorMode();
        if (!ProcessPrivacy.CheckPreservedErrorMode(executable, before))
        {
            throw new HostFault(ProcessPrivacy.HasRequiredErrorMode() ? "privacy_policy" : "host_restart_required");
        }

        IInputElement? previous = Keyboard.FocusedElement;
        ObserveModalForTest?.Invoke(true);
        NavigationPane.IsEnabled = ShellBody.IsEnabled = false;
        PathModalContent.Content = dialog;
        PathModalOverlay.Visibility = Visibility.Visible;
        try
        {
            bool accepted = await dialog.Completion;
            if (!ProcessPrivacy.CheckPreservedErrorMode(executable, before))
            {
                throw new HostFault(ProcessPrivacy.HasRequiredErrorMode() ? "privacy_policy" : "host_restart_required");
            }
            return accepted && !_closing;
        }
        finally
        {
            PathModalOverlay.Visibility = Visibility.Collapsed;
            PathModalContent.Content = null;
            NavigationPane.IsEnabled = ShellBody.IsEnabled = true;
            ObserveModalForTest?.Invoke(false);
            if (previous is UIElement focus)
            {
                _ = Dispatcher.BeginInvoke(DispatcherPriority.Input, () =>
                {
                    if (!_closing && focus.IsEnabled && focus.IsVisible)
                    {
                        focus.Focus();
                    }
                });
            }
        }
    }

    private static KnownFolderChoice? FolderChoice(string label, string? directory) =>
        string.IsNullOrEmpty(directory) ? null : new KnownFolderChoice(label, directory);

    private async Task RunAsync(Func<Task> action, bool clearStatus = true)
    {
        if (_busy || _closing || _restartRequired)
        {
            return;
        }
        _busy = true;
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
            if (fault.Code == "host_restart_required")
            {
                _restartRequired = true;
            }
            if (fault.Code is "host_restart_required" or "host_missing" or "host_disconnected" or "host_timeout" or "protocol_error")
            {
                await DisconnectAsync();
            }
        }
        catch (Exception error) when (error is InvalidOperationException or ArgumentException or FormatException)
        {
            ShowStatus("入力または応答を確認できません。画面を更新してください。", warning: true);
        }
        finally
        {
            _busy = false;
            UpdateControls();
            if (_refreshAfterAction && !_closing)
            {
                _refreshAfterAction = false;
                _ = Dispatcher.BeginInvoke(RefreshCurrentScreen, DispatcherPriority.Background);
            }
        }
    }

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
            ShowStatus("更新された版を取得できません。プロジェクトを開き直してください。", warning: true);
        }
    }

    private void ShowStatus(string message, bool warning = false)
    {
        StatusText.Text = message;
        StatusBar.Background = (Brush)FindResource(warning ? "Warning" : "SoftMoss");
        StatusBar.Visibility = Visibility.Visible;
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
        if (_currentScreen != screen)
        {
            CancelImageRequests();
        }
        _currentScreen = screen;
        UIElement[] panes = [HomePane, SourcesPane, SettingsPane, ReviewPane, TimelinePane, RecoveryPane];
        for (int index = 0; index < panes.Length; index++)
        {
            panes[index].Visibility = index == (int)screen ? Visibility.Visible : Visibility.Collapsed;
        }
        PageTitle.Text = Titles[(int)screen];
        UpdateContext();
        UpdateControls();
    }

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
        PageContext.Text = _view is null
            ? (_currentScreen == Screen.Home ? "保存済みの振り返りを開く" : "プロジェクトを開くと設定できます")
            : $"{_view.Project.Settings.Name}　　{_view.Project.Range}　　版 {_view.Project.Revision}";
    }

    private void UpdateControls()
    {
        bool active = _ready && !_busy && !_closing;
        bool project = active && _view is not null;
        bool editable = project && CurrentPhoto()?.Asset is not null;
        DemoButton.IsEnabled = active;
        RefreshHomeButton.IsEnabled = RefreshSourcesButton.IsEnabled = active;
        Reconnect.IsEnabled = !_busy && !_restartRequired;
        OpenProjectButton.IsEnabled = active && ProjectsList.SelectedItem is ProjectInfo;
        NextProjectsButton.IsEnabled = active && _projectsNext is not null;
        SaveSettingsButton.IsEnabled = SaveAndPlanButton.IsEnabled = SelectAgainButton.IsEnabled = project;
        UndoButton.IsEnabled = project && _view!.Project.CanUndo;
        RedoButton.IsEnabled = project && _view!.Project.CanRedo;
        PinButton.IsEnabled = IncludeButton.IsEnabled = ExcludeButton.IsEnabled = editable;
        ClearSelectedButton.IsEnabled = editable && CurrentPhoto()?.Asset is AssetKey editKey &&
            (_knownEdited.Contains(editKey.MediaId) || _slots.Any(slot => slot.Selected == editKey && slot.Manual is not null));
        SaveCorrectionButton.IsEnabled = editable;
        SaveEventButton.IsEnabled = editable;
        CatalogFilter.IsEnabled = project && _view!.Plan is not null;
        PrevCatalogButton.IsEnabled = active && _catalogBack.Count > 0;
        NextCatalogButton.IsEnabled = active && _catalogNext is not null;
        NoticeUseSlotCountButton.IsEnabled = TimelineUseSlotCountButton.IsEnabled = project;
        NextBurstButton.IsEnabled = active && _burstNext is not null;
        NextNoticesButton.IsEnabled = project && _noticesNext is not null;
        ClearNoticeButton.IsEnabled = project && NoticesList.SelectedItem is NoticeEntry { Notice.BlocksExport: true };
        SwapButton.IsEnabled = project && BurstSlotPicker.SelectedItem is SelectionSlot &&
            BurstList.SelectedItem is PhotoCard { Selected: false, Asset: not null };
        SplitBurstButton.IsEnabled = project && _burstCanSplit && BurstSlotPicker.SelectedItem is SelectionSlot { BurstAnchor: not null } &&
            BurstList.SelectedItem is PhotoCard { Asset: not null };
        var selectedSlot = CurrentSlot();
        EarlierButton.IsEnabled = project && selectedSlot is { Slot: > 0 };
        LaterButton.IsEnabled = project && selectedSlot is not null && selectedSlot.Slot + 1 < _view?.Plan?.SlotCount;
        ReviewBurstButton.IsEnabled = project && selectedSlot?.BurstAnchor is not null;
        NextSlotsButton.IsEnabled = project && _slotsNext is not null;
        PrevSlotsButton.IsEnabled = project && _slotBack.Count > 0;
        NextSourcesButton.IsEnabled = active && _sourcesNext is not null;
        NextEntriesButton.IsEnabled = active && _entriesNext is not null;
        SourcesList.IsEnabled = active;
        ScanButton.IsEnabled = active && SourcesList.SelectedItem is SourceRow { Kind: "NativeLocal" };
        UpdateLocalSourceControls(active);
        UpdateSourceAnalysisControls(active);
        EncoderButton.IsEnabled = active;
        ExportButton.IsEnabled = project && _canExport && _encoder?.State == "verified" &&
            _view?.Plan is { SlotCount: > 0 and <= ExportSlotLimit, BlockingNotices: 0 } && !(_job?.Running ?? false);
        CancelButton.IsEnabled = active && _job is { Running: true } && _job.State != "cancelling";
        RetryButton.IsEnabled = active && _job is { Retryable: true };
        RefreshJobButton.IsEnabled = active && _job is not null;
        OpenJobSourcesButton.IsEnabled = active;
        JobHistoryList.IsEnabled = LatestJobsButton.IsEnabled = active && _job?.Running != true;
        OlderJobsButton.IsEnabled = LatestJobsButton.IsEnabled && _olderJobs is not null;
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
        ProjectsList.ItemsSource = Bounded(page, PageSize);
        _projectsNext = page.NextAfter;
        ProjectsList.SelectedIndex = page.Items.Count > 0 ? 0 : -1;
        ProjectsEmpty.Text = page.Items.Count == 0 ? "保存済みプロジェクトはありません。" : "";
    }

    private async void CreateDemo(object sender, RoutedEventArgs args) =>
        await RunAsync(async () =>
        {
            SetProject(await CallAsync<ProjectView>("demo_create", new { }));
            await LoadProjectsAsync(null);
            await UpdateHomeCoverAsync();
            ShowStatus("合成プロジェクトを作成しました。保存元の索引を更新してください。");
            Navigate(Screen.Sources);
        });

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
                Navigate(_view?.Plan is null ? Screen.Settings : Screen.Review);
            });
        }
    }

    private void SetProject(ProjectView view, bool fillSettings = true)
    {
        if (view.Project.Project <= 0 || view.Project.Revision <= 0 ||
            view.Plan is PlanInfo plan && (plan.Project != view.Project.Project || plan.Revision != view.Project.Revision))
        {
            throw new HostFault("protocol_error");
        }
        if (_view?.Project.Project != view.Project.Project)
        {
            _knownEdited.Clear();
            CatalogFilter.SelectedIndex = 0;
            CatalogList.ItemsSource = null;
            _catalogBack.Clear();
            _catalogNext = _catalogAfter = null;
        }
        _view = view;
        _slots = [];
        TimelineList.ItemsSource = null;
        BurstSlotPicker.ItemsSource = null;
        NoticesList.ItemsSource = null;
        _slotBack.Clear();
        _slotsNext = _noticesNext = _burstNext = null;
        _burstCanSplit = false;
        ResetImages();
        if (fillSettings)
        {
            FillSettings();
        }
        UpdateContext();
        RenderPlanSummary();
    }

    private void FillSettings()
    {
        if (_view?.Project.Settings is not { } settings)
        {
            return;
        }
        SettingsName.Text = settings.Name;
        FirstDate.SelectedDate = settings.First.ToDateTime();
        LastDate.SelectedDate = settings.Last.ToDateTime();
        TargetCount.Text = settings.Target.ToString(CultureInfo.InvariantCulture);
        DayLimit.Text = settings.PerDay.ToString(CultureInfo.InvariantCulture);
        EventLimit.Text = settings.PerEvent.ToString(CultureInfo.InvariantCulture);
        MonthLimit.Text = settings.PerMonth?.ToString(CultureInfo.InvariantCulture) ?? "";
        Layout.SelectedIndex = settings.Output == "Portrait1080p" ? 1 : 0;
        GroupBursts.IsChecked = settings.GroupBursts;
    }

    private ProjectSettings? ReadSettings()
    {
        if (string.IsNullOrWhiteSpace(SettingsName.Text) || FirstDate.SelectedDate is not DateTime first ||
            LastDate.SelectedDate is not DateTime last || first > last ||
            !uint.TryParse(TargetCount.Text, out uint target) || target == 0 ||
            !uint.TryParse(DayLimit.Text, out uint perDay) || !uint.TryParse(EventLimit.Text, out uint perEvent))
        {
            ShowStatus("名前・期間と枚数の設定を確認してください。", warning: true);
            return null;
        }
        uint? perMonth = null;
        if (!string.IsNullOrWhiteSpace(MonthLimit.Text))
        {
            if (!uint.TryParse(MonthLimit.Text, out uint limit))
            {
                ShowStatus("1か月の上限は数値か空欄にしてください。", warning: true);
                return null;
            }
            perMonth = limit;
        }
        return new ProjectSettings(SettingsName.Text.Trim(), WireDay.From(first), WireDay.From(last), target,
            perMonth, perDay, perEvent, GroupBursts.IsChecked == true, Layout.SelectedIndex == 1 ? "Portrait1080p" : "Landscape1080p");
    }

    private async void SaveSettings(object sender, RoutedEventArgs args) => await SaveSettingsCoreAsync(andPlan: false);
    private async void SaveAndPlan(object sender, RoutedEventArgs args) => await SaveSettingsCoreAsync(andPlan: true);
    private void OpenSettings(object sender, RoutedEventArgs args) => Navigate(Screen.Settings);

    private async Task SaveSettingsCoreAsync(bool andPlan)
    {
        if (_view is null || ReadSettings() is not { } settings)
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
                ShowStatus("期間と仕上がりを保存しました。");
            }
        });
    }

    private async void OnWindowKey(object sender, KeyEventArgs args)
    {
        if (PathModalOverlay.Visibility == Visibility.Visible)
        {
            return;
        }
        Key key = args.Key == Key.System ? args.SystemKey : args.Key;
        ModifierKeys modifiers = Keyboard.Modifiers;
        if (modifiers == ModifierKeys.Alt && key is >= Key.D1 and <= Key.D6)
        {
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
