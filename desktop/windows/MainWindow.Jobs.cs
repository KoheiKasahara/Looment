using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Threading;
using Microsoft.Win32;

namespace Looment.Desktop;

public partial class MainWindow
{
    private readonly Func<string?> _chooseExportDestination;
    private readonly DispatcherTimer _jobTimer = new() { Interval = TimeSpan.FromMilliseconds(650) };
    private readonly JobProgressText _jobProgressText = new();
    private string? _sourcesNext;
    private readonly Stack<long?> _entriesBack = new();
    private long? _entriesAfter;
    private long? _entriesNext;
    private long? _olderJobs;
    private bool _loadingJobHistory;
    private bool _polling;
    private JobInfo? _job;
    private EncoderInfo? _encoder;
    private (long JobId, string Location)? _chosenExport;
    // A local file chosen in the native dialog. The host hashes it at export_start.
    private string? _music;
    // Tracks played after `_music`, in order (up to four).
    private readonly List<(string Path, MusicInfo Info)> _extraMusic = [];
    private MusicInfo? _firstMusicInfo;
    private MusicWaveform? _musicWaveform;
    private bool _restoringMusic;
    private const int MaxMusicTracks = 5;
    internal string? EncoderDialogDirectory { private get; init; }
    internal string? ExportDialogDirectory { private get; init; }
    internal string? MusicDialogDirectory { private get; init; }
    internal Func<string?> ChooseMusicFile { private get; init; }

    private async Task LoadSourcesAsync(string? after, string? preferSource = null)
    {
        _localSources = await ReadLocalSourceStateAsync(_host ?? throw new HostFault("host_disconnected"));
        IReadOnlyList<string> metadataSources = _localSources.All;
        SourcePage page = await CallAsync<SourcePage>("sources_page", new { after, limit = PageSize });
        if (page.Items.Count > PageSize || _personalLocal && (page.Items.Count > metadataSources.Count || page.NextAfter is not null ||
            page.Items.Any(row => !metadataSources.Contains(row.SourceId) || row.Kind != "NativeLocal")))
        {
            throw new HostFault("protocol_error");
        }
        string? previous = preferSource ?? (SourcesList.SelectedItem as SourceRow)?.SourceId;
        var rows = page.Items.Select(row => row with
        {
            MetadataOnly = metadataSources.Contains(row.SourceId),
            CanChooseForMovie = _personalLocal && _view is not null,
            UsedByMovie = _view?.Project.Settings.SourceIds?.Contains(row.SourceId) ?? true
        }).ToList();
        SourcesList.ItemsSource = rows;
        _sourcesNext = page.NextAfter;
        SourcesList.SelectedItem = rows.FirstOrDefault(row => row.SourceId == previous) ?? rows.FirstOrDefault(row => row.UsedByMovie) ?? rows.FirstOrDefault();
        SyncSimpleSourcesList();
        await LoadEntriesAsync(null);
    }

    private async Task LoadEntriesAsync(long? after, bool resetPager = true, bool back = false)
    {
        if (resetPager)
        {
            _entriesBack.Clear();
            _entriesAfter = null;
            SourceEntriesList.ItemsSource = null;
            _entriesNext = null;
        }
        if (SourcesList.SelectedItem is not SourceRow source)
        {
            SourceGuidance.Text = _personalLocal
                ? "左の「写真フォルダーを選ぶ」からフォルダーを選んでください。"
                : "「① はじめに」からサンプルを作成してください。";
            return;
        }
        SourceGuidance.Text = source switch
        {
            { Available: false, Observed: 0 } when source.MetadataOnly =>
                "下の「写真一覧を読み取る」を押して中身を確認しましょう。",
            { Available: false } when HasSavedPhotos(source) => "保存済みの写真で自動選択できます。原本は書き出し時に確認します。",
            { Available: false } => Labels.Guidance(source.Guidance),
            { Observed: 0 } => "下の「写真一覧を更新」を押してください。",
            { MetadataOnly: true, Pending: > 0 } =>
                $"下の「写真を読み込む（{source.Pending:N0}件）」を押すと準備が完了します。",
            _ => "準備完了！「次へ：期間と枚数を決める →」へ進めます。"
        };
        Page<SourceEntry> page = await CallAsync<Page<SourceEntry>>("source_entries_page", new
        {
            source_id = source.SourceId, after, limit = PageSize
        });
        if (!ReferenceEquals(SourcesList.SelectedItem, source))
        {
            return;
        }
        SourceEntriesList.ItemsSource = Bounded(page, PageSize);
        if (!resetPager)
        {
            if (back) _entriesBack.Pop();
            else _entriesBack.Push(_entriesAfter);
        }
        _entriesAfter = after;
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
    private async void NextEntries(object sender, RoutedEventArgs args)
    {
        if (_entriesNext is long next)
            await RunAsync(() => LoadEntriesAsync(next, resetPager: false));
    }

    private async void PreviousEntries(object sender, RoutedEventArgs args)
    {
        if (_entriesBack.TryPeek(out long? previous))
            await RunAsync(() => LoadEntriesAsync(previous, resetPager: false, back: true));
    }

    private async void StartScan(object sender, RoutedEventArgs args)
    {
        if (SourcesList.SelectedItem is SourceRow { Kind: "NativeLocal" } source)
        {
            await RunAsync(async () =>
            {
                SetJob(await CallAsync<JobInfo>("scan_start", new { source_id = source.SourceId }), "scan");
                if (!_simpleMode)
                {
                    Navigate(Screen.Recovery);
                }
            });
        }
    }

    private async Task LoadEncoderAsync()
    {
        _encoder = await CallAsync<EncoderInfo>("encoder_get", new { });
        bool verified = _encoder.State == "verified";
        EncoderText.Text = _encoder.State switch
        {
            "verified" => _encoder.Extended
                ? "準備OK（拡張版：BGM・ゆっくりズーム・動画素材に対応）"
                : _encoder.Soundtrack ? "準備OK（BGM対応）" : "準備OK（無音MP4対応）",
            "unconfigured" => _personalLocal ? "同梱の動画作成ツールを確認できません" : "未設定（テスト用 FFmpeg フォルダーを指定してください）",
            "unavailable" => _personalLocal ? "同梱の動画作成ツールを確認できません。パッケージ一式を入れ直してください。" : "テスト用 FFmpeg フォルダーを再指定してください",
            _ => throw new HostFault("protocol_error")
        };
        if (_encoder.Code is not null)
        {
            EncoderText.Text += $" ・ {Labels.Error(_encoder.Code)}";
        }
        EncoderButton.Content = verified ? "変更" : "フォルダー指定";
        UiHints.SetTone(EncoderCard, verified ? "neutral" : "warning");
        EncoderCard.Visibility = _personalLocal && verified ? Visibility.Collapsed : Visibility.Visible;
        RenderPlanSummary();
        UpdateVideoEditorUi();
    }

    private string? ShowMusicFileDialog()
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
        return RunNativeDialog(() => dialog.ShowDialog(this)) == true ? dialog.FileName : null;
    }

    private async void ChooseMusic(object sender, RoutedEventArgs args)
    {
        await RunAsync(async () =>
        {
            if (ChooseMusicFile() is string path)
            {
                await InspectSelectedMusicAsync(path);
            }
        });
    }

    private async void AddMusic(object sender, RoutedEventArgs args)
    {
        if (_music is null || _extraMusic.Count + 1 >= MaxMusicTracks)
        {
            return;
        }
        OpenFileDialog dialog = new()
        {
            Title = "続けて流す音楽ファイルを選択",
            InitialDirectory = MusicDialogDirectory ?? "",
            Filter = "音楽ファイル (*.mp3;*.m4a;*.flac;*.wav)|*.mp3;*.m4a;*.flac;*.wav",
            Multiselect = false,
            CheckFileExists = true,
            ValidateNames = true,
            RestoreDirectory = true,
            DereferenceLinks = false
        };
        await RunAsync(async () =>
        {
            if (RunNativeDialog(() => dialog.ShowDialog(this)) == true)
            {
                MusicInfo info = await CallAsync<MusicInfo>("music_inspect", new { music_path = dialog.FileName });
                _extraMusic.Add((dialog.FileName, info));
                RecomputeMusicInfo();
                ShowStatus($"「{Path.GetFileName(dialog.FileName)}」を {_extraMusic.Count + 1} 曲目に追加しました。BGM は合計 {DurationFormatting.Span(_musicInfo?.DurationMs ?? 0)} です。");
                PersistCurrentProjectMusic();
                _ = LoadBgmWaveformAsync();
            }
        });
    }

    private void RemoveLastMusic(object sender, RoutedEventArgs args)
    {
        if (_extraMusic.Count == 0)
        {
            return;
        }
        _extraMusic.RemoveAt(_extraMusic.Count - 1);
        RecomputeMusicInfo();
        PersistCurrentProjectMusic();
        _ = LoadBgmWaveformAsync();
    }

    private void MusicCrossfadeChanged(object sender, SelectionChangedEventArgs args)
    {
        if (_loaded && !_restoringMusic)
        {
            RecomputeMusicInfo();
            PersistCurrentProjectMusic();
        }
    }

    private uint SelectedMusicCrossfadeMs() => (MusicCrossfadeCombo?.SelectedIndex ?? 0) switch
    {
        1 => 1000,
        2 => 2000,
        3 => 3000,
        _ => 0
    };

    private static int CrossfadeIndexFromMs(uint ms) => ms switch
    {
        >= 2500 => 3,
        >= 1500 => 2,
        >= 500 => 1,
        _ => 0
    };

    private async Task LoadBgmWaveformAsync()
    {
        if (_music is null || _encoder is not { State: "verified", Soundtrack: true } || _job?.Running == true)
        {
            _musicWaveform = null;
            RenderBgmWaveform();
            return;
        }
        string requestedFirst = _music;
        string[] requestedExtra = _extraMusic.Select(t => t.Path).ToArray();
        try
        {
            MusicWaveform wave = await CallAsync<MusicWaveform>("music_waveform", new
            {
                music_path = requestedFirst,
                extra_music_paths = requestedExtra,
                bars = 96
            });
            if (_music == requestedFirst && _extraMusic.Count == requestedExtra.Length)
            {
                _musicWaveform = wave;
                RenderBgmWaveform();
            }
        }
        catch (HostFault)
        {
            // Waveform is an optional visual aid; ignore transient/unsupported failures.
            _musicWaveform = null;
            RenderBgmWaveform();
        }
    }

    private void RenderBgmWaveform()
    {
        if (BgmWaveformBorder is null || BgmWaveformCanvas is null)
        {
            return;
        }
        if (_musicWaveform is not { Peaks.Count: > 0, DurationMs: > 0 } wave)
        {
            BgmWaveformBorder.Visibility = Visibility.Collapsed;
            BgmWaveformCanvas.Children.Clear();
            return;
        }
        BgmWaveformBorder.Visibility = Visibility.Visible;
        BgmWaveformCanvas.Children.Clear();
        double width = BgmWaveformCanvas.ActualWidth > 10 ? BgmWaveformCanvas.ActualWidth : 240;
        double height = BgmWaveformCanvas.ActualHeight > 6 ? BgmWaveformCanvas.ActualHeight : 38;
        int n = wave.Peaks.Count;
        double barStep = width / n;
        double barW = Math.Max(1.0, barStep - 1.0);
        uint startMs = ReadMusicStartMs() ?? 0;
        double startRatio = Math.Clamp(startMs / (double)wave.DurationMs, 0.0, 1.0);
        Brush activeBrush = (Brush)FindResource("Moss");
        Brush mutedBrush = (Brush)FindResource("Line");
        for (int i = 0; i < n; i++)
        {
            double frac = (i + 0.5) / n;
            double amp = Math.Max(0.08, wave.Peaks[i] / 100.0);
            double barH = Math.Max(2.0, amp * (height - 4));
            var rect = new System.Windows.Shapes.Rectangle
            {
                Width = barW,
                Height = barH,
                RadiusX = 1,
                RadiusY = 1,
                Fill = frac < startRatio ? mutedBrush : activeBrush
            };
            Canvas.SetLeft(rect, i * barStep);
            Canvas.SetTop(rect, (height - barH) / 2.0);
            BgmWaveformCanvas.Children.Add(rect);
        }
        // Vertical marker at the chosen start position.
        double markerX = Math.Clamp(startRatio * width, 0, Math.Max(0, width - 2));
        var marker = new System.Windows.Shapes.Rectangle
        {
            Width = 2,
            Height = height,
            Fill = (Brush)FindResource("Ink")
        };
        Canvas.SetLeft(marker, markerX);
        Canvas.SetTop(marker, 0);
        BgmWaveformCanvas.Children.Add(marker);
        if (BgmWaveformHint is not null)
        {
            BgmWaveformHint.Text = startMs > 0
                ? $"開始：{DurationFormatting.Clock(startMs)} / 全長 {DurationFormatting.Clock(wave.DurationMs)}（波形クリックで移動）"
                : $"全長 {DurationFormatting.Clock(wave.DurationMs)}（波形クリックで開始位置を指定）";
        }
    }

    private void BgmWaveformResized(object sender, SizeChangedEventArgs args) => RenderBgmWaveform();

    private void BgmWaveformClicked(object sender, System.Windows.Input.MouseButtonEventArgs args)
    {
        if (_musicWaveform is not { DurationMs: > 0 } wave || BgmWaveformCanvas is null || MusicStartBox is null)
        {
            return;
        }
        double width = BgmWaveformCanvas.ActualWidth;
        if (width <= 1)
        {
            return;
        }
        double x = Math.Clamp(args.GetPosition(BgmWaveformCanvas).X, 0, width);
        ulong clickedMs = (ulong)Math.Round(x / width * wave.DurationMs);
        double clickedSec = Math.Round(clickedMs / 1000.0, 1);
        MusicStartBox.Text = clickedSec.ToString("0.#", CultureInfo.InvariantCulture);
        RenderBgmWaveform();
    }

    private void MusicOptionsChanged(object sender, TextChangedEventArgs args)
    {
        if (_loaded && !_restoringMusic)
        {
            RecomputeMusicInfo();
            PersistCurrentProjectMusic();
            RenderBgmWaveform();
        }
    }

    private void MusicOptionsToggled(object sender, RoutedEventArgs args)
    {
        if (_loaded && !_restoringMusic)
        {
            RecomputeMusicInfo();
            PersistCurrentProjectMusic();
            RenderBgmWaveform();
        }
    }

    private void MusicVolumeChanged(object sender, RoutedPropertyChangedEventArgs<double> args)
    {
        if (MusicVolumeLabel is not null)
        {
            MusicVolumeLabel.Content = $"音量：{(int)Math.Round(args.NewValue)}%";
        }
        if (_loaded && !_restoringMusic)
        {
            PersistCurrentProjectMusic();
        }
    }

    /// The music as the video will hear it: every track joined, minus the
    /// skipped start. This drives the photo-count suggestion.
    private void RecomputeMusicInfo()
    {
        if (_firstMusicInfo is null)
        {
            _musicInfo = null;
        }
        else
        {
            ulong total = _firstMusicInfo.DurationMs + (ulong)_extraMusic.Sum(track => (long)track.Info.DurationMs);
            uint xfade = _extraMusic.Count > 0 ? SelectedMusicCrossfadeMs() : 0;
            ulong overlap = (ulong)_extraMusic.Count * xfade;
            if (total > overlap + 100)
            {
                total -= overlap;
            }
            ulong start = ReadMusicStartMs() ?? 0;
            _musicInfo = new MusicInfo(_firstMusicInfo.Format, Math.Max(100, total > start ? total - start : 100));
        }
        if (AutoMatchBgmCheck?.IsChecked == true && _musicInfo is not null)
        {
            ApplyBgmAutoCount();
        }
        else
        {
            UpdateBgmMatchHint();
        }
        UpdateDurationPreview();
        UpdateControls();
    }

    private uint? ReadMusicStartMs()
    {
        if (MusicStartBox is null || string.IsNullOrWhiteSpace(MusicStartBox.Text))
        {
            return 0;
        }
        return decimal.TryParse(MusicStartBox.Text.Trim(), NumberStyles.Number, CultureInfo.InvariantCulture, out decimal seconds)
            && seconds >= 0 && seconds <= 3600
            ? (uint)Math.Round(seconds * 1000m)
            : null;
    }

    /// Null when every option is at its default, so plain exports stay unchanged.
    private MusicOptions? CurrentMusicOptions(out string? problem)
    {
        problem = null;
        uint? start = ReadMusicStartMs();
        if (start is null)
        {
            problem = "BGM の開始位置は 0〜3600 秒の数字で入力してください。";
            return null;
        }
        ushort volume = (ushort)Math.Clamp((int)Math.Round(MusicVolumeSlider?.Value ?? 100), 10, 200);
        bool loop = MusicLoopCheck?.IsChecked == true;
        uint crossfade = _extraMusic.Count > 0 ? SelectedMusicCrossfadeMs() : 0;
        return start == 0 && volume == 100 && !loop && crossfade == 0
            ? null
            : new MusicOptions(start.Value, volume, loop, crossfade);
    }

    private void ResetMusicState()
    {
        _restoringMusic = true;
        try
        {
            _music = null;
            _firstMusicInfo = null;
            _musicWaveform = null;
            _extraMusic.Clear();
            _musicInfo = null;
            if (MusicStartBox is not null)
            {
                MusicStartBox.Text = "0";
            }
            if (MusicVolumeSlider is not null)
            {
                MusicVolumeSlider.Value = 100;
            }
            if (MusicLoopCheck is not null)
            {
                MusicLoopCheck.IsChecked = false;
            }
            if (MusicCrossfadeCombo is not null)
            {
                MusicCrossfadeCombo.SelectedIndex = 0;
            }
        }
        finally
        {
            _restoringMusic = false;
        }
        RenderBgmWaveform();
        UpdateBgmMatchHint();
        UpdateDurationPreview();
        UpdateControls();
    }

    private void PersistCurrentProjectMusic()
    {
        if (_restoringMusic || _view is null)
        {
            return;
        }
        long projectId = _view.Project.Project;
        SavedProjectMusic? music = null;
        if (_music is not null)
        {
            var tracks = new List<string> { _music };
            tracks.AddRange(_extraMusic.Select(track => track.Path));
            uint startMs = ReadMusicStartMs() ?? 0;
            ushort volume = (ushort)Math.Clamp((int)Math.Round(MusicVolumeSlider?.Value ?? 100), 10, 200);
            uint crossfadeMs = SelectedMusicCrossfadeMs();
            music = new SavedProjectMusic(tracks, startMs, volume, MusicLoopCheck?.IsChecked == true, crossfadeMs);
        }
        if (!_preferences.SaveProjectMusic(projectId, music))
        {
            ShowStatus("BGM の設定を保存できませんでした。今回のプレビューと書き出しには反映されます。", warning: true);
        }
    }

    private async Task RestoreProjectMusicAsync(long projectId)
    {
        if (!_ready || _closing)
        {
            return;
        }
        SavedProjectMusic? saved = _preferences.GetProjectMusic(projectId);
        if (saved?.Tracks is not { Count: > 0 } tracks)
        {
            return;
        }
        var inspected = new List<(string Path, MusicInfo Info)>();
        foreach (string path in tracks.Take(MaxMusicTracks))
        {
            if (string.IsNullOrWhiteSpace(path) || !File.Exists(path))
            {
                continue;
            }
            try
            {
                MusicInfo info = await CallAsync<MusicInfo>("music_inspect", new { music_path = path });
                inspected.Add((path, info));
            }
            catch (HostFault)
            {
                // Skip unavailable or unsupported tracks silently during restore.
            }
        }
        if (_closing || _view?.Project.Project != projectId || inspected.Count == 0)
        {
            return;
        }
        _restoringMusic = true;
        try
        {
            _music = inspected[0].Path;
            _firstMusicInfo = inspected[0].Info;
            _extraMusic.Clear();
            for (int i = 1; i < inspected.Count; i++)
            {
                _extraMusic.Add(inspected[i]);
            }
            if (MusicStartBox is not null)
            {
                MusicStartBox.Text = (saved.StartMs / 1000m).ToString("0.###", CultureInfo.InvariantCulture);
            }
            if (MusicVolumeSlider is not null)
            {
                MusicVolumeSlider.Value = Math.Clamp((int)saved.VolumePercent, 10, 200);
            }
            if (MusicLoopCheck is not null)
            {
                MusicLoopCheck.IsChecked = saved.LoopMusic;
            }
            if (MusicCrossfadeCombo is not null)
            {
                MusicCrossfadeCombo.SelectedIndex = CrossfadeIndexFromMs(saved.CrossfadeMs);
            }
        }
        finally
        {
            _restoringMusic = false;
        }
        RecomputeMusicInfo();
        _ = LoadBgmWaveformAsync();
    }

    private void ClearMusic(object sender, RoutedEventArgs args)
    {
        ResetMusicState();
        PersistCurrentProjectMusic();
    }

    private void UpdateMusicControls(bool project)
    {
        bool soundtrack = _encoder is { State: "verified", Soundtrack: true };
        bool idle = !(_job?.Running ?? false);
        string durationTag = _firstMusicInfo is { } info ? $"（{DurationFormatting.Span(info.DurationMs)}）" : "";
        MusicText.Text = _music is null
            ? "BGM なし（無音）"
            : _extraMusic.Count == 0
                ? $"♪ {Path.GetFileName(_music)}{durationTag}"
                : $"♪ {_extraMusic.Count + 1} 曲（合計 {DurationFormatting.Span(_musicInfo?.DurationMs ?? 0)}）";
        MusicDetailsPanel.Visibility = _music is not null ? Visibility.Visible : Visibility.Collapsed;
        AddMusicButton.IsEnabled = project && idle && _music is not null && _extraMusic.Count + 1 < MaxMusicTracks;
        RemoveLastMusicButton.Visibility = _extraMusic.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        RemoveLastMusicButton.IsEnabled = project && idle;
        MusicOptionsExpander.IsEnabled = project && idle;
        if (_music is not null && _extraMusic.Count > 0)
        {
            var names = new List<string> { $"1曲目：{Path.GetFileName(_music)}" };
            names.AddRange(_extraMusic.Select((track, index) =>
                $"{index + 2}曲目：{Path.GetFileName(track.Path)}（{DurationFormatting.Span(track.Info.DurationMs)}）"));
            ExtraMusicText.Text = string.Join("\n", names);
            ExtraMusicText.Visibility = Visibility.Visible;
        }
        else
        {
            ExtraMusicText.Visibility = Visibility.Collapsed;
        }
        MusicButton.IsEnabled = project && idle;
        ClearMusicButton.IsEnabled = project && _music is not null && idle;
        ClearMusicButton.Visibility = _music is not null ? Visibility.Visible : Visibility.Collapsed;
        SettingsMusicButton.IsEnabled = project && idle;
        SettingsClearMusicButton.IsEnabled = project && _music is not null && idle;
        SettingsClearMusicButton.Visibility = _music is not null ? Visibility.Visible : Visibility.Collapsed;
        SettingsMusicInfoText.Text = _music is null
            ? "未選択（選ぶと曲の長さに合わせて枚数を自動計算）"
            : $"選択中：♪ {Path.GetFileName(_music)}{durationTag}";

        if (soundtrack)
        {
            MusicExplanation.Text = "";
            MusicExplanation.Visibility = Visibility.Collapsed;
        }
        else if (_music is not null)
        {
            MusicExplanation.Text = "枚数計算に使用中（この環境での書き出しは無音になります）";
            MusicExplanation.Visibility = Visibility.Visible;
        }
        else
        {
            MusicExplanation.Text = "この環境での書き出しは無音です";
            MusicExplanation.Visibility = Visibility.Visible;
        }

        bool showFit = false;
        if (project && idle && _musicInfo is not null && _view?.Project.Settings is { } settings)
        {
            BgmCountPlan bgmPlan = BgmPlanner.Calculate(
                _musicInfo.DurationMs, settings.PhotoDurationMs, settings.OpeningMs, settings.EndingMs);
            int currentCount = _view.Plan?.SlotCount ?? (int)settings.Target;
            if (bgmPlan.RecommendedCount != currentCount)
            {
                FitBgmCountButton.Content = $"BGMに合わせて {bgmPlan.RecommendedCount} 枚に調整";
                showFit = true;
            }
        }
        FitBgmCountButton.Visibility = showFit ? Visibility.Visible : Visibility.Collapsed;
        FitBgmCountButton.IsEnabled = showFit;
        UpdateSimpleMusicControls(project);
    }

    private async void ConfigureEncoder(object sender, RoutedEventArgs args)
    {
        if (_personalLocal) return;
        OpenFolderDialog dialog = new()
        {
            Title = "動画作成ツール（FFmpeg / ffprobe）があるフォルダーを選択",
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
                ShowStatus("動画作成ツール（FFmpeg）の設定が完了しました！動画を書き出せます。");
            }
        });
    }

    private async void StartExport(object sender, RoutedEventArgs args)
    {
        if (!await ConfirmApplyUnsavedVideoEditsAsync("動画を書き出し"))
        {
            return;
        }
        if (_view?.Plan is not { SlotCount: > 0, BlockingNotices: 0 } plan ||
            _view.Project.Settings.TotalDurationMs(plan.SlotCount, plan.ChapterCount) > BgmPlanner.MaxExportDurationMs ||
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
            string? exportMusic = _encoder.Soundtrack ? _music : null;
            MusicOptions? options = null;
            if (exportMusic is not null)
            {
                options = CurrentMusicOptions(out string? problem);
                if (problem is not null)
                {
                    ShowStatus(problem, warning: true);
                    return;
                }
            }
            JobInfo job = await CallAsync<JobInfo>("export_start", new
            {
                project_id = plan.Project, expected_revision = plan.Revision, output_path = destination,
                music_path = exportMusic,
                extra_music_paths = exportMusic is null ? Array.Empty<string>() : _extraMusic.Select(track => track.Path).ToArray(),
                music_options = options
            });
            _chosenExport = (job.JobId, destination);
            SetJob(job, "export");
            if (!_simpleMode)
            {
                Navigate(Screen.Recovery);
            }
        });
    }

    private static string DefaultExportFileName(string? projectName)
    {
        if (string.IsNullOrWhiteSpace(projectName))
        {
            return "Looment.mp4";
        }
        char[] invalid = Path.GetInvalidFileNameChars();
        string cleaned = new string(projectName.Trim().Select(ch => invalid.Contains(ch) ? '_' : ch).ToArray()).Trim(' ', '.');
        return string.IsNullOrEmpty(cleaned) ? "Looment.mp4" : $"{cleaned}.mp4";
    }

    internal static string AvailableExportPath(string requested)
    {
        if (!Path.Exists(requested))
        {
            return requested;
        }
        string directory = Path.GetDirectoryName(requested)!;
        string stem = Path.GetFileNameWithoutExtension(requested);
        string extension = Path.GetExtension(requested);
        for (int number = 2; ; number++)
        {
            string candidate = Path.Combine(directory, $"{stem} ({number}){extension}");
            if (!Path.Exists(candidate))
            {
                return candidate;
            }
        }
    }

    private string? ChooseExportDestination()
    {
        SaveFileDialog dialog = new()
        {
            Title = "完成した動画（MP4）の保存先を選択",
            InitialDirectory = ExportDialogDirectory ?? "",
            AddExtension = true,
            DefaultExt = ".mp4",
            Filter = "MP4 動画 (*.mp4)|*.mp4",
            FileName = DefaultExportFileName(_view?.Project.Settings.Name),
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
        string destination = AvailableExportPath(dialog.FileName);
        bool knownOneDrive = IsUnderKnownOneDrive(destination, [
            Environment.GetEnvironmentVariable("OneDrive"),
            Environment.GetEnvironmentVariable("OneDriveConsumer"),
            Environment.GetEnvironmentVariable("OneDriveCommercial")
        ]);
        string sync = knownOneDrive
            ? "※ OneDrive 内のフォルダーです。保存後、OneDrive によってクラウドへ自動アップロードされる場合があります。"
            : "※ 同期フォルダーに保存した場合、クラウドサービスによって自動転送される場合があります。";
        string music = _encoder?.Soundtrack == true && _music is not null
            ? _extraMusic.Count == 0
                ? $"BGM：{Path.GetFileName(_music)}"
                : $"BGM：{Path.GetFileName(_music)} ほか {_extraMusic.Count} 曲"
            : "BGM なし（無音）";
        if (_view is { Project.Settings: { } settings, Plan: { } plan })
        {
            string total = DurationFormatting.Span(settings.TotalDurationMs(plan.SlotCount, plan.ChapterCount));
            string edit = $"長さ：{total}（写真 {plan.SlotCount}枚 × {DurationFormatting.Seconds(settings.PhotoDurationMs)}・切替：{Labels.Transition(settings.Transition)}）";
            music = $"{edit}\n{music}";
        }
        return ConfirmExportDialog(destination, destination != dialog.FileName, music, OutputVolumeSpace(destination), sync) ? destination : null;
    }

    private bool ConfirmExportDialog(string destination, bool numbered, string music, string space, string sync)
    {
        var dialog = new Window
        {
            Owner = this,
            Title = "動画書き出しの最終確認",
            Width = 500,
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
        var heading = new TextBlock
        {
            Text = "この内容で動画（MP4）を作成しますか？",
            FontSize = 16,
            FontWeight = FontWeights.SemiBold,
            Foreground = (Brush)FindResource("Ink"),
            Margin = new Thickness(0, 0, 0, 10)
        };
        var infoCard = new Border
        {
            Style = (Style)FindResource("InsetCard"),
            Margin = new Thickness(0, 0, 0, 10),
            Child = new StackPanel
            {
                Children =
                {
                    new TextBlock { Text = "保存先", Style = (Style)FindResource("Caption"), FontWeight = FontWeights.SemiBold },
                    new TextBlock { Text = destination, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 2, 0, 8), FontSize = 13 },
                    new TextBlock
                    {
                        Text = "同じ名前が使われているため、ファイル名の末尾に番号を付けました。",
                        Style = (Style)FindResource("Caption"), TextWrapping = TextWrapping.Wrap,
                        Margin = new Thickness(0, 0, 0, 8), Visibility = numbered ? Visibility.Visible : Visibility.Collapsed
                    },
                    new TextBlock { Text = $"{music}　／　{space}", Style = (Style)FindResource("Caption"), TextWrapping = TextWrapping.Wrap }
                }
            }
        };
        var syncNote = new TextBlock
        {
            Text = sync,
            Style = (Style)FindResource("Caption"),
            TextWrapping = TextWrapping.Wrap
        };
        var cancel = new Button
        {
            Content = "取り消す",
            IsCancel = true,
            IsDefault = true,
            Style = (Style)FindResource(typeof(Button))
        };
        var confirm = new Button
        {
            Content = "動画の作成を開始",
            Style = (Style)FindResource("Primary")
        };
        cancel.Click += (_, _) => dialog.DialogResult = false;
        confirm.Click += (_, _) => dialog.DialogResult = true;
        dialog.Loaded += (_, _) => cancel.Focus();
        dialog.Content = new StackPanel
        {
            Margin = new Thickness(24, 20, 24, 20),
            Children =
            {
                heading,
                infoCard,
                syncNote,
                new WrapPanel
                {
                    Margin = new Thickness(0, 18, 0, 0),
                    HorizontalAlignment = HorizontalAlignment.Right,
                    Children = { cancel, confirm }
                }
            }
        };
        return RunNativeDialog(dialog.ShowDialog) == true;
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
        const string unknown = "空き容量を確認してください";
        try
        {
            if (Path.GetPathRoot(destination) is { Length: 3 } root && root[1] == ':' &&
                new DriveInfo(root) is { DriveType: DriveType.Fixed } drive)
            {
                double gib = drive.AvailableFreeSpace / (1024.0 * 1024 * 1024);
                return $"{root} の空き容量 {gib:N1} GiB";
            }
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or ArgumentException)
        {
            return unknown;
        }
        return unknown;
    }

    private void PlayOutputFile(object sender, RoutedEventArgs args)
    {
        string path = JobOutputLocation.Text.Trim();
        if (string.IsNullOrEmpty(path) || !File.Exists(path))
        {
            ShowStatus("動画ファイルが見つかりませんでした。移動または削除された可能性があります。", warning: true);
            return;
        }
        try
        {
            Process.Start(new ProcessStartInfo { FileName = path, UseShellExecute = true });
        }
        catch (Exception error) when (error is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            ShowStatus("動画プレーヤーを起動できませんでした。保存先フォルダーから直接開いてください。", warning: true);
        }
    }

    private void OpenOutputFolder(object sender, RoutedEventArgs args)
    {
        string path = JobOutputLocation.Text.Trim();
        if (string.IsNullOrEmpty(path) || !File.Exists(path))
        {
            ShowStatus("保存先ファイルが見つかりませんでした。", warning: true);
            return;
        }
        try
        {
            Process.Start(new ProcessStartInfo
            {
                FileName = "explorer.exe",
                Arguments = $"/select,\"{path}\"",
                UseShellExecute = true
            });
        }
        catch (Exception error) when (error is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            ShowStatus("フォルダーを開けませんでした。パスをコピーしてエクスプローラーで開いてください。", warning: true);
        }
    }

    private void CopyOutputPath(object sender, RoutedEventArgs args)
    {
        if (!string.IsNullOrWhiteSpace(JobOutputLocation.Text))
        {
            try
            {
                Clipboard.SetText(JobOutputLocation.Text);
                ShowStatus("保存先のパスをクリップボードにコピーしました。");
            }
            catch (System.Runtime.InteropServices.ExternalException)
            {
                ShowStatus("クリップボードへコピーできませんでした。テキストボックスから選択してコピーしてください。", warning: true);
            }
        }
    }

    private void SetJob(JobInfo job, string kind)
    {
        if (job.Kind != kind || !job.Valid)
        {
            throw new HostFault("protocol_error");
        }
        bool becameReady = _job?.Running == true && job.State == "succeeded";
        bool exportFinished = _job is { Kind: "export", Running: true } && !job.Running && job.State != "cancelled";
        if (job.Kind == "export" && job.State == "succeeded")
        {
            _exportedOnce = true;
        }
        _job = job with { Preview = null };
        SyncImportGallery(job);
        string? published = job.Kind == "export" && job.State == "succeeded" &&
            _chosenExport is { } chosen && chosen.JobId == job.JobId ? chosen.Location : null;
        JobOutputLocation.Text = published ?? "";
        JobOutputPanel.Visibility = published is null ? Visibility.Collapsed : Visibility.Visible;
        JobTitle.Text = job.HistoryLabel;
        JobDetail.Text = _jobProgressText.Describe(job, DateTime.UtcNow) ?? JobProgressText.DescribeCount(job);
        if (job.Code is not null)
        {
            JobDetail.Text += $"　{Labels.Error(job.Code)}";
        }
        bool analysis = job.Action == "image_analysis";
        OpenJobSourcesButton.Content = analysis && job.State == "succeeded"
            ? "写真を確認する →"
            : _personalLocal && job is { Kind: "scan", State: "succeeded" }
                ? "次へ：写真の読み込みへ進む →"
                : "写真フォルダーを開く";
        OpenJobSourcesButton.Visibility = analysis && !job.Running ||
            _personalLocal && job is { Kind: "scan", State: "succeeded" } ||
            job.Retryable && job.Code is "source_unavailable" or "source_eligibility_unverified"
            ? Visibility.Visible : Visibility.Collapsed;
        GoToSettingsFromJobButton.Visibility = analysis && job.State == "succeeded"
            ? Visibility.Visible : Visibility.Collapsed;

        // Keep the bar moving until the first item lands, so a slow first
        // photo does not look like a stalled job.
        JobProgress.IsIndeterminate = job.Running && (job.Total is null || job.Completed == 0);
        JobProgress.Value = job.Total is > 0
            ? 100.0 * job.Completed / job.Total.Value
            : job.State == "succeeded" ? 100 : 0;
        if (SleepInhibitNotice is not null)
        {
            SleepInhibitNotice.Visibility = job is { Kind: "export", Running: true }
                ? Visibility.Visible : Visibility.Collapsed;
        }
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
                { Action: "image_analysis" } => "写真の読み込みが完了しました！「期間と枚数を決める」または「写真を確認する」へ進みましょう。",
                { Kind: "scan" } when _personalLocal => "写真一覧の確認が完了しました！次は「次へ：写真の読み込みへ進む →」を押して写真を解析しましょう。",
                { Kind: "scan" } => "写真一覧の読み込みが完了しました！次は「③ 期間と枚数」を設定しましょう。",
                _ => "動画（MP4）が完成しました！下の保存先から再生してご確認ください。"
            });
        }
        if (analysis && !job.Running && job.State != "succeeded")
        {
            ShowStatus("写真の解析をやり直すには、「写真フォルダーを開く」からもう一度開始してください。", warning: true);
        }
        if (exportFinished)
        {
            NotifyExportFinished(job);
        }
        UpdateControls();
        SyncSimpleJobState(job, becameReady);
    }

    private async Task RefreshJobCoreAsync()
    {
        if (_job is JobInfo previous)
        {
            IHostSession? session = _host;
            object args = previous.Running && previous.Action == "image_analysis"
                ? new { previous.Kind, previous.JobId, preview_offset = _galleryOffset, preview_mask = _galleryMask }
                : new { previous.Kind, previous.JobId };
            JobInfo current = await CallAsync<JobInfo>("job_get", args);
            if (!ReferenceEquals(_host, session) || _job?.JobId != previous.JobId || _job.Kind != previous.Kind)
            {
                // Another action chose a different job while this status was in flight.
                return;
            }
            SetJob(current, previous.Kind);
            if (current.Preview is { } page)
            {
                await ApplyImportPageAsync(page, current.JobId);
            }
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
            JobHistoryPageText.Text = page.Items.Count == 0
                ? ""
                : _olderJobs is not null ? $"{page.Items.Count} 件表示中（さらに前あり）" : $"{page.Items.Count} 件";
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
        IHostSession? session = _host;
        _polling = true;
        try
        {
            await RefreshJobCoreAsync();
        }
        catch (HostFault fault) when (session is not null && ReferenceEquals(session, _host) && _ready && !_closing)
        {
            if (!IsSessionFault(fault.Code))
            {
                ShowStatus(Labels.Error(fault.Code), warning: true);
            }
            else if (_busy)
            {
                // Let the action finish before replacing the session; ignore faults from disposed sessions.
                _pendingPollFault = (session, fault);
            }
            else
            {
                await RunAsync(() => RecoverHostAsync(fault), clearStatus: false);
            }
        }
        catch (HostFault)
        {
            // The session closed while this status was in flight.
        }
        catch (Exception error) when (error is InvalidOperationException or ArgumentException or FormatException)
        {
            ShowStatus("処理状況を確認できませんでした。「状態を更新」を押してお試しください。", warning: true);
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
}
