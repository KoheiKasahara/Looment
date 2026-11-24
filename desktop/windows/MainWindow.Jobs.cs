using System.Globalization;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Threading;
using Microsoft.Win32;

namespace Momentia.Desktop;

public partial class MainWindow
{
    private const int ExportSlotLimit = 120;
    private readonly Func<string?> _chooseExportDestination;
    private readonly DispatcherTimer _jobTimer = new() { Interval = TimeSpan.FromMilliseconds(650) };
    private string? _sourcesNext;
    private long? _entriesNext;
    private long? _olderJobs;
    private bool _loadingJobHistory;
    private bool _polling;
    private JobInfo? _job;
    private EncoderInfo? _encoder;
    private (long JobId, string Location)? _chosenExport;
    // A local file chosen in the native dialog. The host hashes it at export_start.
    private string? _music;
    internal string? EncoderDialogDirectory { private get; init; }
    internal string? ExportDialogDirectory { private get; init; }
    internal string? MusicDialogDirectory { private get; init; }

    private async Task LoadSourcesAsync(string? after, string? preferSource = null)
    {
        _localSources = await ReadLocalSourceStateAsync(_host ?? throw new HostFault("host_disconnected"));
        string? metadataSource = _localSources.SourceId;
        SourcePage page = await CallAsync<SourcePage>("sources_page", new { after, limit = PageSize });
        if (page.Items.Count > PageSize || _personalLocal && (page.Items.Count > 1 || page.NextAfter is not null ||
            page.Items.Any(row => row.SourceId != metadataSource || row.Kind != "NativeLocal")))
        {
            throw new HostFault("protocol_error");
        }
        string? previous = preferSource ?? (SourcesList.SelectedItem as SourceRow)?.SourceId;
        var rows = page.Items.Select(row => row with { MetadataOnly = row.SourceId == metadataSource }).ToList();
        SourcesList.ItemsSource = rows;
        _sourcesNext = page.NextAfter;
        SourcesList.SelectedItem = rows.FirstOrDefault(row => row.SourceId == previous) ?? rows.FirstOrDefault();
        await LoadEntriesAsync(null);
    }

    private async Task LoadEntriesAsync(long? after)
    {
        if (after is null)
        {
            SourceEntriesList.ItemsSource = null;
            _entriesNext = null;
        }
        if (SourcesList.SelectedItem is not SourceRow source)
        {
            SourceGuidance.Text = _personalLocal ? "登録済みの写真フォルダーがありません。"
                : "登録済みの保存元がありません。合成デモを作成してください。";
            return;
        }
        SourceGuidance.Text = Labels.Guidance(source.Guidance) +
            (source.MetadataOnly ? "\n索引にはファイルの形式と属性を記録します。画像の解析には別の確認が必要です。" : "");
        Page<SourceEntry> page = await CallAsync<Page<SourceEntry>>("source_entries_page", new
        {
            source_id = source.SourceId, after, limit = PageSize
        });
        if (!ReferenceEquals(SourcesList.SelectedItem, source))
        {
            return;
        }
        SourceEntriesList.ItemsSource = Bounded(page, PageSize);
        _entriesNext = page.NextAfter;
    }

    private async void SourceSelected(object sender, SelectionChangedEventArgs args)
    {
        if (_loaded && _ready && _currentScreen == Screen.Sources)
        {
            await RunAsync(() => LoadEntriesAsync(null), clearStatus: false);
        }
    }
    private async void RefreshSources(object sender, RoutedEventArgs args) => await RunAsync(() => LoadSourcesAsync(null));
    private async void NextSources(object sender, RoutedEventArgs args) => await RunAsync(() => LoadSourcesAsync(_sourcesNext));
    private async void NextEntries(object sender, RoutedEventArgs args) => await RunAsync(() => LoadEntriesAsync(_entriesNext));

    private async void StartScan(object sender, RoutedEventArgs args)
    {
        if (SourcesList.SelectedItem is SourceRow { Kind: "NativeLocal" } source)
        {
            await RunAsync(async () =>
            {
                SetJob(await CallAsync<JobInfo>("scan_start", new { source_id = source.SourceId }), "scan");
                Navigate(Screen.Recovery);
            });
        }
    }

    private async Task LoadEncoderAsync()
    {
        _encoder = await CallAsync<EncoderInfo>("encoder_get", new { });
        EncoderText.Text = _encoder.State switch
        {
            "verified" => "検証済みエンコーダ",
            "unconfigured" => "エンコーダ未設定",
            "unavailable" => "エンコーダを利用できません",
            _ => throw new HostFault("protocol_error")
        };
        if (_encoder is { State: "verified", Soundtrack: true })
        {
            EncoderText.Text += "（BGM 対応）";
        }
        if (_encoder.Code is not null)
        {
            EncoderText.Text += $"　{Labels.Error(_encoder.Code)}";
        }
    }

    private async void ChooseMusic(object sender, RoutedEventArgs args)
    {
        OpenFileDialog dialog = new()
        {
            Title = "動画に付ける音楽ファイルを選択",
            InitialDirectory = MusicDialogDirectory ?? "",
            Filter = "音楽ファイル (*.mp3;*.m4a;*.flac;*.wav)|*.mp3;*.m4a;*.flac;*.wav",
            Multiselect = false,
            CheckFileExists = true,
            ValidateNames = true,
            RestoreDirectory = true,
            DereferenceLinks = false
        };
        await RunAsync(() =>
        {
            if (RunNativeDialog(() => dialog.ShowDialog(this)) == true)
            {
                _music = dialog.FileName;
                ShowStatus($"BGM に {Path.GetFileName(_music)} を選びました。書き出し時に読み込みます。");
            }
            return Task.CompletedTask;
        });
    }

    private void ClearMusic(object sender, RoutedEventArgs args)
    {
        _music = null;
        UpdateControls();
    }

    private void UpdateMusicControls(bool project)
    {
        bool soundtrack = _encoder is { State: "verified", Soundtrack: true };
        bool idle = !(_job?.Running ?? false);
        MusicText.Text = _music is null ? "BGM なし（無音）" : $"BGM: {Path.GetFileName(_music)}";
        MusicButton.IsEnabled = project && soundtrack && idle;
        ClearMusicButton.IsEnabled = project && _music is not null && idle;
        MusicExplanation.Text = soundtrack
            ? "MP3・M4A・FLAC・WAV を選べます。曲は動画の長さで切り、最後の2秒をフェードアウトします。曲が短い場合、残りは無音です。"
            : "BGM を付けるには、BGM 対応の FFmpeg 一式をエンコーダに設定してください。";
    }

    private async void ConfigureEncoder(object sender, RoutedEventArgs args)
    {
        OpenFolderDialog dialog = new()
        {
            Title = "検証対象の FFmpeg / ffprobe があるフォルダーを選択",
            InitialDirectory = EncoderDialogDirectory ?? "",
            Multiselect = false
        };
        await RunAsync(async () =>
        {
            if (RunNativeDialog(() => dialog.ShowDialog(this)) != true)
            {
                return;
            }
            _encoder = await CallAsync<EncoderInfo>("encoder_configure", new { directory = dialog.FolderName });
            Hello hello = await CallAsync<Hello>("hello", new { });
            if (hello.Mode != _expectedMode)
            {
                await DisconnectAsync();
                throw new HostFault("unsupported_scope");
            }
            _canExport = hello.CanExport;
            await LoadEncoderAsync();
            if (_encoder?.State == "verified")
            {
                ShowStatus("エンコーダの検証結果を確認しました。");
            }
        });
    }

    private async void StartExport(object sender, RoutedEventArgs args)
    {
        if (_view?.Plan is not { SlotCount: > 0 and <= ExportSlotLimit, BlockingNotices: 0 } plan ||
            !_canExport || _encoder?.State != "verified")
        {
            return;
        }
        await RunAsync(async () =>
        {
            string? destination = _chooseExportDestination();
            if (destination is null)
            {
                return;
            }
            JobInfo job = await CallAsync<JobInfo>("export_start", new
            {
                project_id = plan.Project, expected_revision = plan.Revision, output_path = destination,
                music_path = _music
            });
            _chosenExport = (job.JobId, destination);
            SetJob(job, "export");
            Navigate(Screen.Recovery);
        });
    }

    private string? ChooseExportDestination()
    {
        SaveFileDialog dialog = new()
        {
            Title = "書き出す MP4 の保存先を選択",
            InitialDirectory = ExportDialogDirectory ?? "",
            AddExtension = true,
            DefaultExt = ".mp4",
            Filter = "MP4 動画 (*.mp4)|*.mp4",
            FileName = "Momentia.mp4",
            OverwritePrompt = false,
            CheckPathExists = true,
            ValidateNames = true,
            RestoreDirectory = true,
            DereferenceLinks = false
        };
        if (RunNativeDialog(() => dialog.ShowDialog(this)) != true)
        {
            return null;
        }
        string destination = dialog.FileName;
        bool knownOneDrive = IsUnderKnownOneDrive(destination, [
            Environment.GetEnvironmentVariable("OneDrive"),
            Environment.GetEnvironmentVariable("OneDriveConsumer"),
            Environment.GetEnvironmentVariable("OneDriveCommercial")
        ]);
        string sync = knownOneDrive
            ? "OneDrive の設定先に含まれます。保存後に OneDrive が MP4 を転送する場合があります。"
            : "この保存先の同期設定は確認できません。同期フォルダーに保存すると、同期サービスが MP4 を転送する場合があります。";
        string music = _music is null ? "BGM なし（無音）" : $"BGM: {Path.GetFileName(_music)}";
        string summary = $"{destination}\n{music}\n\n{OutputVolumeSpace(destination)}\n{sync}";
        return RunNativeDialog(() => MessageBox.Show(this, summary, "書き出し先の確認", MessageBoxButton.OKCancel,
            MessageBoxImage.Information, MessageBoxResult.Cancel)) == MessageBoxResult.OK ? destination : null;
    }

    internal static bool IsUnderKnownOneDrive(string destination, IEnumerable<string?> roots)
    {
        foreach (string? path in roots)
        {
            if (string.IsNullOrEmpty(path) || !Path.IsPathFullyQualified(path))
            {
                continue;
            }
            try
            {
                string root = Path.TrimEndingDirectorySeparator(Path.GetFullPath(path));
                string relative = Path.GetRelativePath(root, destination);
                if (!Path.IsPathRooted(relative) && relative != ".." &&
                    !relative.StartsWith(".." + Path.DirectorySeparatorChar, StringComparison.Ordinal))
                {
                    return true;
                }
            }
            catch (Exception error) when (error is IOException or ArgumentException)
            {
                // Ignore an invalid environment value without opening any directory.
            }
        }
        return false;
    }

    private static string OutputVolumeSpace(string destination)
    {
        const string unknown = "固定ドライブの空き容量を表示できません。空き容量を確認してください。";
        try
        {
            if (Path.GetPathRoot(destination) is { Length: 3 } root && root[1] == ':' &&
                new DriveInfo(root) is { DriveType: DriveType.Fixed } drive)
            {
                double gib = drive.AvailableFreeSpace / (1024.0 * 1024 * 1024);
                return $"{root} の空き容量 {gib:N1} GiB（ドライブ全体）";
            }
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or ArgumentException)
        {
            return unknown;
        }
        return unknown;
    }

    private void SetJob(JobInfo job, string kind)
    {
        if (job.Kind != kind || !job.Valid)
        {
            throw new HostFault("protocol_error");
        }
        bool becameReady = _job?.Running == true && job.State == "succeeded";
        _job = job;
        string? published = job.Kind == "export" && job.State == "succeeded" &&
            _chosenExport is { } chosen && chosen.JobId == job.JobId ? chosen.Location : null;
        JobOutputLocation.Text = published ?? "";
        JobOutputPanel.Visibility = published is null ? Visibility.Collapsed : Visibility.Visible;
        JobTitle.Text = job.HistoryLabel;
        JobDetail.Text = job.Total is ulong count
            ? $"{job.Completed.ToString("N0", CultureInfo.CurrentCulture)} / {count.ToString("N0", CultureInfo.CurrentCulture)}"
            : $"処理済み {job.Completed.ToString("N0", CultureInfo.CurrentCulture)}";
        if (job.Code is not null)
        {
            JobDetail.Text += $"　{Labels.Error(job.Code)}";
        }
        bool analysis = job.Action == "image_analysis";
        OpenJobSourcesButton.Content = analysis && job.State == "succeeded" ? "候補レビューへ" : "保存元・索引を開く";
        OpenJobSourcesButton.Visibility = analysis && !job.Running ||
            _personalLocal && job is { Kind: "scan", State: "succeeded" } ||
            job.Retryable && job.Code is "source_unavailable" or "source_eligibility_unverified"
            ? Visibility.Visible : Visibility.Collapsed;
        JobProgress.IsIndeterminate = job.Running && job.Total is null;
        JobProgress.Value = job.Total is > 0
            ? 100.0 * job.Completed / job.Total.Value
            : job.State == "succeeded" ? 100 : 0;
        if (job.Running)
        {
            _jobTimer.Start();
        }
        else
        {
            _jobTimer.Stop();
        }
        if (becameReady)
        {
            ShowStatus(job switch
            {
                { Action: "image_analysis" } => "画像解析の処理が完了しました。候補レビューを開けます。",
                { Kind: "scan" } when _personalLocal => "メタデータの走査が完了しました。保存元・索引から画像解析を確認できます。",
                { Kind: "scan" } => "索引の更新が完了しました。期間を設定して選別できます。",
                _ => "MP4の書き出しが完了しました。選択した保存先で確認できます。"
            });
        }
        if (analysis && !job.Running && job.State != "succeeded")
        {
            ShowStatus("画像解析を再試行するには、保存元で対象を確認して解析を承認してください。", warning: true);
        }
        UpdateControls();
    }

    private async Task RefreshJobCoreAsync()
    {
        if (_job is JobInfo previous)
        {
            JobInfo current = await CallAsync<JobInfo>("job_get", new { previous.Kind, previous.JobId });
            if (_job?.JobId != previous.JobId || _job.Kind != previous.Kind)
            {
                // Another action chose a different job while this status was in flight.
                return;
            }
            SetJob(current, previous.Kind);
            if (previous.Running && !current.Running && _currentScreen == Screen.Recovery)
            {
                await LoadJobHistoryAsync(null);
            }
        }
    }

    private Task LoadRecoveryAsync() => _job?.Running == true ? RefreshJobCoreAsync() : LoadJobHistoryAsync(null);

    private async Task LoadJobHistoryAsync(long? before)
    {
        JobPage page = await CallAsync<JobPage>("jobs_page", new { before, limit = PageSize });
        ValidateJobPage(page, before);
        _loadingJobHistory = true;
        try
        {
            JobHistoryList.ItemsSource = page.Items;
            _olderJobs = page.NextBefore;
            JobHistoryEmpty.Visibility = page.Items.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
            JobInfo? selected = page.Items.FirstOrDefault(job => job.JobId == _job?.JobId)
                ?? page.Items.FirstOrDefault();
            JobHistoryList.SelectedItem = selected;
            if (selected is not null)
            {
                SetJob(selected, selected.Kind);
            }
        }
        finally
        {
            _loadingJobHistory = false;
        }
    }

    private static void ValidateJobPage(JobPage page, long? before)
    {
        if (page.Items.Count > PageSize ||
            page.NextBefore is long next && (page.Items.Count == 0 || page.Items[^1].JobId != next))
        {
            throw new HostFault("protocol_error");
        }
        foreach (JobInfo job in page.Items)
        {
            if (!job.Valid || before is long previous && job.JobId >= previous)
            {
                throw new HostFault("protocol_error");
            }
            before = job.JobId;
        }
    }

    private void JobHistorySelected(object sender, SelectionChangedEventArgs args)
    {
        if (_ready && !_busy && !_loadingJobHistory && _job?.Running != true &&
            JobHistoryList.SelectedItem is JobInfo selected)
        {
            SetJob(selected, selected.Kind);
        }
    }

    private async void LatestJobs(object sender, RoutedEventArgs args) =>
        await RunAsync(() => LoadJobHistoryAsync(null));

    private async void OlderJobs(object sender, RoutedEventArgs args)
    {
        if (_olderJobs is long before)
        {
            await RunAsync(() => LoadJobHistoryAsync(before));
        }
    }

    private void OpenJobSources(object sender, RoutedEventArgs args) =>
        Navigate(_job is { Action: "image_analysis", State: "succeeded" } ? Screen.Review : Screen.Sources);

    // Polling runs beside user actions. Routing it through RunAsync disabled every
    // control twice a second during a job, which flickered and dropped focus.
    private async void OnJobTimer(object? sender, EventArgs args)
    {
        if (_busy || _polling || _closing || !_ready)
        {
            return;
        }
        _polling = true;
        try
        {
            await RefreshJobCoreAsync();
        }
        catch (HostFault fault) when (_ready && !_closing)
        {
            ShowStatus(Labels.Error(fault.Code), warning: true);
            if (IsConnectionFault(fault.Code))
            {
                await DisconnectAsync();
            }
        }
        catch (HostFault)
        {
            // The session closed while this status was in flight.
        }
        catch (Exception error) when (error is InvalidOperationException or ArgumentException or FormatException)
        {
            ShowStatus("処理状態を確認できません。完了・回復で進捗を更新してください。", warning: true);
        }
        finally
        {
            _polling = false;
        }
    }
    private async void RefreshJob(object sender, RoutedEventArgs args) =>
        await RunAsync(RefreshJobCoreAsync);

    private async void CancelJob(object sender, RoutedEventArgs args)
    {
        if (_job is { Running: true } job)
        {
            await RunAsync(async () => SetJob(await CallAsync<JobInfo>("job_cancel", new { job.Kind, job.JobId }), job.Kind));
        }
    }

    private async void RetryJob(object sender, RoutedEventArgs args)
    {
        if (_job is { Retryable: true } job)
        {
            await RunAsync(async () =>
            {
                JobInfo retried = await CallAsync<JobInfo>("job_retry", new { job.Kind, job.JobId });
                if (job.Kind == "export" && _chosenExport is { } chosen && chosen.JobId == job.JobId)
                {
                    _chosenExport = (retried.JobId, chosen.Location);
                }
                SetJob(retried, job.Kind);
            });
        }
    }

    private async void OpenJob(object sender, RoutedEventArgs args)
    {
        if (!long.TryParse(JobIdField.Text, out long id) || id <= 0)
        {
            ShowStatus("ジョブ番号は正の整数で指定してください。", warning: true);
            return;
        }
        string kind = JobKindPicker.SelectedIndex == 1 ? "scan" : "export";
        await RunAsync(async () => SetJob(await CallAsync<JobInfo>("job_get", new { kind, job_id = id }), kind));
    }
}
