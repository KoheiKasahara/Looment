using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;

namespace Looment.Desktop;

/// One thing shown in the preview, in playback order.
internal sealed record PreviewItem(
    string Kind, AssetKey? Source, AssetKey? Selected, string? Caption, string? DateLabel, TitleSlide? Slide,
    int Position, uint? DurationMs = null, FocusPoint? Focus = null,
    AssetKey? SecondSource = null, FocusPoint? SecondFocus = null, AssetKey? BackdropSource = null);

/// A music file for the preview, with its length.
internal sealed record PreviewTrack(string Path, ulong DurationMs);

/// A change asked for from the preview: "exclude", "pin" or "caption".
internal sealed record PreviewEditRequest(string Action, PreviewItem Item, string? Caption = null);

/// A quick, approximate playback of the movie before it is exported. Photos
/// come from the host already fitted exactly as the export fits them; the
/// zoom, text, slides and transitions are drawn here, so they can differ
/// slightly from the exported video.
internal sealed class PreviewWindow : Window
{
    private const double MusicBaseVolume = 0.8;
    private readonly ProjectSettings _settings;
    private readonly IReadOnlyList<PreviewItem> _items;
    private readonly Func<PreviewItem, CancellationToken, Task<BitmapSource?>> _load;
    private readonly IReadOnlyList<PreviewTrack> _tracks;
    private readonly MusicOptions _music;
    private readonly PreviewTimeline _timeline;
    private readonly Dictionary<int, BitmapSource?> _frames = [];
    private readonly Func<PreviewItem, BitmapSource?>? _thumbnail;
    private readonly Func<PreviewItem, CancellationToken, Task<BitmapSource?>>? _loadThumbnail;
    private readonly Dictionary<int, BitmapSource?> _posters = [];
    private readonly int _photoCount;
    private bool _prefetching;
    private int _prefetchIndex = -1;
    private readonly CancellationTokenSource _closing = new();
    private readonly Stopwatch _clock = new();
    private readonly (int Width, int Height) _size;
    private readonly Layer _from;
    private readonly Layer _to;
    private readonly Rectangle _black = new() { Fill = Brushes.Black, Opacity = 0, IsHitTestVisible = false };
    private readonly Button _play;
    private readonly Button _mute;
    private readonly ComboBox _speed;
    private readonly Slider _seek;
    private readonly TextBlock _time;
    private readonly TextBlock _where;
    private readonly MediaPlayer _player = new();
    private int _playerTrack = -1;
    private double _offsetMs;
    private double _playbackRate = 1.0;
    private readonly Slider _previewVolume = new()
    {
        Name = "PreviewVolume", Minimum = 0, Maximum = 100, Value = 100, Width = 130,
        SmallChange = 1, IsMoveToPointEnabled = true
    };
    private bool _muted;
    private bool _seeking;
    private bool _rendering;
    // Playing, but held on the last complete picture until the photos for
    // `_stallMs` arrive, as a video player buffers.
    private bool _waiting;
    private double _stallMs;
    private double _lastReadyMs;
    // Photos fetched ahead of the one on screen.
    private const int Ahead = 6;

    private readonly Func<PreviewEditRequest, Task<bool>>? _edit;
    private readonly int? _startPosition;
    private bool _editing;

    internal PreviewWindow(Window owner, ProjectSettings settings, IReadOnlyList<PreviewItem> items,
        Func<PreviewItem, CancellationToken, Task<BitmapSource?>> load, IReadOnlyList<PreviewTrack> tracks,
        MusicOptions? music, Func<PreviewItem, BitmapSource?>? thumbnail = null,
        Func<PreviewItem, CancellationToken, Task<BitmapSource?>>? loadThumbnail = null,
        IReadOnlyList<uint>? photoFrames = null, string? note = null, int? startPosition = null,
        Func<PreviewEditRequest, Task<bool>>? edit = null)
    {
        _edit = edit;
        _startPosition = startPosition;
        Owner = owner;
        _settings = settings;
        _items = items;
        _load = load;
        _thumbnail = thumbnail;
        _loadThumbnail = loadThumbnail;
        _photoCount = items.Count(item => item.Slide is null);
        _tracks = tracks;
        _music = music ?? new MusicOptions(0, 100, false);
        _size = settings.Output switch
        {
            "Portrait1080p" => (1080, 1920),
            "Square1080p" => (1080, 1080),
            _ => (1920, 1080)
        };
        _timeline = new PreviewTimeline(Durations(items, settings.PhotoDurationMs, photoFrames),
            settings.Transition, settings.TransitionDurationMs,
            items.Count > 0 && items[0].Kind == "opening", items.Count > 0 && items[^1].Kind == "ending");

        Title = "プレビュー（仕上がりの確認）";
        Icon = owner.Icon;
        Width = settings.Output == "Landscape1080p" ? 900 : 620;
        Height = settings.Output == "Portrait1080p" ? 860 : 680;
        MinWidth = 520;
        MinHeight = 480;
        WindowStartupLocation = WindowStartupLocation.CenterOwner;
        Resources.MergedDictionaries.Add(new ResourceDictionary
        {
            Source = new Uri("/Looment.Desktop;component/Theme.xaml", UriKind.Relative)
        });
        Background = (Brush)FindResource("Canvas");
        WindowTheme.Apply(this);
        FontFamily = owner.FontFamily;
        FontSize = owner.FontSize;
        Language = owner.Language;
        UseLayoutRounding = true;
        SnapsToDevicePixels = true;
        ShowInTaskbar = false;

        var stage = new Grid { Width = _size.Width, Height = _size.Height, ClipToBounds = true, Background = Brushes.Black };
        _from = new Layer(_size, settings.PhotoFit);
        _to = new Layer(_size, settings.PhotoFit);
        stage.Children.Add(_from.Root);
        stage.Children.Add(_to.Root);
        stage.Children.Add(_black);

        var screen = new Border
        {
            Background = Brushes.Black,
            CornerRadius = new CornerRadius(10),
            Margin = new Thickness(16, 0, 16, 12),
            Child = new Viewbox { Stretch = Stretch.Uniform, Child = stage }
        };
        if (edit is not null)
        {
            screen.ContextMenu = new ContextMenu();
            screen.ContextMenuOpening += (_, args) =>
            {
                if (!FillEditMenu(screen.ContextMenu))
                {
                    args.Handled = true;
                }
            };
        }

        var hint = new TextBlock
        {
            Text = (note is null ? "" : note + "\n") +
                   "書き出す前に、だいたいの仕上がりを確認できます。文字の位置や動きは、実際の動画と少しちがうことがあります。" +
                   "（「編集内容を動画に反映する」で保存した内容を再生します）" +
                   (edit is null ? "" : "\n写真を右クリック（または「この写真を編集」）で、その場で「使わない」「必ず入れる」や文字入れができます。"),
            TextWrapping = TextWrapping.Wrap,
            Foreground = (Brush)FindResource("Muted"),
            FontSize = 12,
            Margin = new Thickness(16, 12, 16, 8)
        };

        var primaryStyle = (Style)FindResource("Primary");
        var ghostStyle = (Style)FindResource("GhostButton");

        _play = new Button
        {
            Content = "再生",
            Style = primaryStyle,
            MinWidth = 104,
            MinHeight = 36,
            Padding = new Thickness(14, 6, 14, 6),
            Margin = new Thickness(0, 0, 8, 0),
            VerticalAlignment = VerticalAlignment.Center
        };
        _play.Click += (_, _) => TogglePlay();
        var restart = new Button
        {
            Style = ghostStyle,
            MinWidth = 36,
            MinHeight = 34,
            Padding = new Thickness(8, 4, 8, 4),
            Margin = new Thickness(0, 0, 4, 0),
            VerticalAlignment = VerticalAlignment.Center,
            ToolTip = "最初から再生"
        };
        UiHints.SetIcon(restart, Glyph("IconRestart"));
        UiHints.SetIcon(_play, Glyph("IconPlay"));
        restart.Click += (_, _) => Seek(0, keepPlaying: Playing);
        var prevItem = new Button
        {
            Style = ghostStyle,
            MinWidth = 36,
            MinHeight = 34,
            Padding = new Thickness(8, 4, 8, 4),
            Margin = new Thickness(0, 0, 4, 0),
            VerticalAlignment = VerticalAlignment.Center,
            ToolTip = "前の写真（←キー）"
        };
        UiHints.SetIcon(prevItem, Glyph("IconArrowLeft"));
        prevItem.Click += (_, _) => StepItem(-1);
        var nextItem = new Button
        {
            Style = ghostStyle,
            MinWidth = 36,
            MinHeight = 34,
            Padding = new Thickness(8, 4, 8, 4),
            Margin = new Thickness(0, 0, 10, 0),
            VerticalAlignment = VerticalAlignment.Center,
            ToolTip = "次の写真（→キー）"
        };
        UiHints.SetIcon(nextItem, Glyph("IconArrowRight"));
        nextItem.Click += (_, _) => StepItem(1);
        var editItem = new Button
        {
            Content = "この写真を編集",
            Style = ghostStyle,
            MinHeight = 34,
            Padding = new Thickness(10, 4, 10, 4),
            Margin = new Thickness(0, 0, 10, 0),
            VerticalAlignment = VerticalAlignment.Center,
            ToolTip = "いま表示している写真を「使わない」「必ず入れる」にしたり、文字を入れたりします",
            Visibility = edit is null ? Visibility.Collapsed : Visibility.Visible
        };
        UiHints.SetIcon(editItem, Glyph("IconEdit"));
        editItem.Click += (_, _) => OpenEditMenu(editItem);
        _seek = new Slider
        {
            Minimum = 0,
            Maximum = Math.Max(1, _timeline.TotalMs),
            VerticalAlignment = VerticalAlignment.Center,
            IsMoveToPointEnabled = true
        };
        System.Windows.Automation.AutomationProperties.SetName(_seek, "再生位置");
        _seek.AddHandler(Thumb.DragStartedEvent, new DragStartedEventHandler((_, _) => _seeking = true));
        _seek.AddHandler(Thumb.DragCompletedEvent, new DragCompletedEventHandler((_, _) =>
        {
            _seeking = false;
            Seek(_seek.Value, keepPlaying: Playing);
        }));
        _seek.PreviewMouseLeftButtonUp += (_, _) =>
        {
            if (!_seeking)
            {
                Seek(_seek.Value, keepPlaying: Playing);
            }
        };
        _time = new TextBlock
        {
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(10, 0, 0, 0),
            MinWidth = 86,
            TextAlignment = TextAlignment.Right,
            FontSize = 13,
            Foreground = (Brush)FindResource("InkSecondary")
        };
        _speed = new ComboBox
        {
            MinWidth = 72,
            MinHeight = 34,
            Margin = new Thickness(8, 0, 0, 0),
            VerticalAlignment = VerticalAlignment.Center,
            ToolTip = "再生速度（プレビュー用）",
            ItemsSource = new[] { "0.5x", "1x", "1.5x", "2x" },
            SelectedIndex = 1
        };
        _speed.SelectionChanged += (_, _) => ChangePlaybackRate();
        _mute = new Button
        {
            Style = ghostStyle,
            MinWidth = 38,
            MinHeight = 34,
            Padding = new Thickness(8, 4, 8, 4),
            Margin = new Thickness(6, 0, 0, 0),
            VerticalAlignment = VerticalAlignment.Center,
            ToolTip = "BGM ミュート切替（Mキー）",
            Visibility = tracks.Count > 0 ? Visibility.Visible : Visibility.Collapsed
        };
        UiHints.SetIcon(_mute, Glyph("IconVolume"));
        _mute.Click += (_, _) => ToggleMute();
        var close = new Button
        {
            Content = "閉じる",
            Style = ghostStyle,
            MinHeight = 34,
            Padding = new Thickness(12, 5, 12, 5),
            Margin = new Thickness(8, 0, 0, 0),
            VerticalAlignment = VerticalAlignment.Center
        };
        close.Click += (_, _) => Close();

        var controls = new Grid();
        controls.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        controls.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        controls.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        controls.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        controls.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        controls.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        controls.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        controls.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        controls.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        controls.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        controls.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        foreach ((UIElement element, int column) in new (UIElement, int)[]
        {
            (_play, 0), (restart, 1), (prevItem, 2), (nextItem, 3), (editItem, 4), (_seek, 5), (_time, 6), (_speed, 7),
            (_mute, 8), (close, 9)
        })
        {
            Grid.SetColumn(element, column);
            controls.Children.Add(element);
        }
        _where = new TextBlock
        {
            Foreground = (Brush)FindResource("Muted"),
            FontSize = 12,
            Margin = new Thickness(0, 8, 0, 0)
        };

        var footerStack = new StackPanel();
        footerStack.Children.Add(controls);
        if (tracks.Count > 0)
        {
            var volumeRow = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 8, 0, 0) };
            var volumeLabel = new Label { Content = "プレビュー音量", Target = _previewVolume };
            System.Windows.Automation.AutomationProperties.SetName(_previewVolume, "プレビュー音量");
            _previewVolume.VerticalAlignment = VerticalAlignment.Center;
            var percent = new TextBlock { Text = "100%", Margin = new Thickness(6, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
            _previewVolume.ValueChanged += (_, _) =>
            {
                percent.Text = $"{_previewVolume.Value:0}%";
                FadeMusic(NowMs);
            };
            volumeRow.Children.Add(volumeLabel);
            volumeRow.Children.Add(_previewVolume);
            volumeRow.Children.Add(percent);
            footerStack.Children.Add(volumeRow);
        }
        footerStack.Children.Add(_where);
        var footerBar = new Border
        {
            Background = (Brush)FindResource("Paper"),
            BorderBrush = (Brush)FindResource("Line"),
            BorderThickness = new Thickness(0, 1, 0, 0),
            Padding = new Thickness(16, 12, 16, 12),
            Child = footerStack
        };

        var root = new DockPanel();
        DockPanel.SetDock(hint, Dock.Top);
        DockPanel.SetDock(footerBar, Dock.Bottom);
        root.Children.Add(hint);
        root.Children.Add(footerBar);
        root.Children.Add(screen);
        Content = root;

        _player.MediaEnded += (_, _) => NextTrack();
        Loaded += (_, _) =>
        {
            FixTimeWidth();
            int start = _startPosition is int position
                ? Math.Max(0, _items.ToList().FindIndex(item => item.Slide is null && item.Position == position))
                : 0;
            if (start > 0)
            {
                Seek(_timeline.StartOf(start), keepPlaying: false);
            }
            else
            {
                DrawAt(0);
            }
        };
        Closed += (_, _) =>
        {
            StopRendering();
            _closing.Cancel();
            _player.Close();
        };
        PreviewKeyDown += (_, args) =>
        {
            if (args.Key == System.Windows.Input.Key.Space)
            {
                TogglePlay();
                args.Handled = true;
            }
            else if (args.Key == System.Windows.Input.Key.Left && !_previewVolume.IsKeyboardFocusWithin)
            {
                StepItem(-1);
                args.Handled = true;
            }
            else if (args.Key == System.Windows.Input.Key.Right && !_previewVolume.IsKeyboardFocusWithin)
            {
                StepItem(1);
                args.Handled = true;
            }
            else if (args.Key == System.Windows.Input.Key.M && _tracks.Count > 0)
            {
                ToggleMute();
                args.Handled = true;
            }
            else if (args.Key == System.Windows.Input.Key.Escape)
            {
                Close();
                args.Handled = true;
            }
        };
    }

    /// Each item's length in milliseconds. Photos use the beat-aligned frame
    /// counts from the host when they match the plan, else the set duration.
    internal static List<double> Durations(IReadOnlyList<PreviewItem> items, uint photoMs, IReadOnlyList<uint>? photoFrames)
    {
        int photos = items.Count(item => item.Slide is null);
        long expectedFrames = items
            .Where(item => item.Slide is null)
            .Sum(item => (long)((item.DurationMs ?? photoMs) / 100) * 3);
        bool aligned = photoFrames is not null && photoFrames.Count == photos &&
            photoFrames.All(frames => frames > 0) &&
            photoFrames.Sum(frames => (long)frames) == expectedFrames;
        var durations = new List<double>(items.Count);
        int photo = 0;
        foreach (PreviewItem item in items)
        {
            if (item.Slide is { } slide)
            {
                durations.Add(slide.DurationMs);
                continue;
            }
            durations.Add(aligned ? photoFrames![photo] * 100.0 / 3.0 : (item.DurationMs ?? photoMs));
            photo++;
        }
        return durations;
    }

    private PreviewItem? CurrentItem()
    {
        if (_items.Count == 0)
        {
            return null;
        }
        double now = Math.Clamp(NowMs, 0, Math.Max(0, _timeline.TotalMs - 0.001));
        return _items[_timeline.IndexAt(now)];
    }

    private void OpenEditMenu(FrameworkElement anchor)
    {
        var menu = new ContextMenu { PlacementTarget = anchor, Placement = PlacementMode.Top };
        if (FillEditMenu(menu))
        {
            menu.IsOpen = true;
        }
    }

    /// Fill `menu` for the picture on screen; false when there is nothing to edit.
    private bool FillEditMenu(ContextMenu menu)
    {
        menu.Items.Clear();
        if (_edit is null || _editing || CurrentItem() is not { Slide: null, Selected: not null } item)
        {
            return false;
        }
        if (Playing)
        {
            TogglePlay();
        }
        var header = new MenuItem { Header = $"#{item.Position + 1} の{(item.Kind == "video" ? "動画" : "写真")}", IsEnabled = false };
        var exclude = new MenuItem { Header = "この写真を使わない（ほかの写真と入れ替える）" };
        exclude.Click += async (_, _) => await RunEditAsync(new PreviewEditRequest("exclude", item));
        var pin = new MenuItem { Header = "★ 必ず入れる（選び直しても残す）" };
        pin.Click += async (_, _) => await RunEditAsync(new PreviewEditRequest("pin", item));
        var caption = new MenuItem { Header = string.IsNullOrEmpty(item.Caption) ? "文字を入れる…" : "文字を直す…" };
        caption.Click += async (_, _) =>
        {
            if (AskCaption(item.Caption) is { } text)
            {
                await RunEditAsync(new PreviewEditRequest("caption", item, text.Length == 0 ? null : text));
            }
        };
        menu.Items.Add(header);
        menu.Items.Add(new Separator());
        menu.Items.Add(exclude);
        menu.Items.Add(pin);
        menu.Items.Add(caption);
        return true;
    }

    private async Task RunEditAsync(PreviewEditRequest request)
    {
        if (_edit is null || _editing)
        {
            return;
        }
        _editing = true;
        Cursor = System.Windows.Input.Cursors.Wait;
        try
        {
            // On success the owner reopens the preview with the new selection.
            await _edit(request);
        }
        finally
        {
            _editing = false;
            Cursor = null;
        }
    }

    /// The new caption ("" removes it), or null when cancelled.
    private string? AskCaption(string? current)
    {
        var box = new TextBox { Text = current ?? "", MaxLength = 80, MinWidth = 360, Margin = new Thickness(0, 8, 0, 12) };
        System.Windows.Automation.AutomationProperties.SetName(box, "写真の文字");
        var save = new Button { Content = "保存", IsDefault = true, MinWidth = 88, Style = (Style)FindResource("Primary"), Margin = new Thickness(8, 0, 0, 0) };
        var cancel = new Button { Content = "キャンセル", IsCancel = true, MinWidth = 88, Style = (Style)FindResource("GhostButton") };
        var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
        buttons.Children.Add(cancel);
        buttons.Children.Add(save);
        var body = new StackPanel { Margin = new Thickness(16) };
        body.Children.Add(new TextBlock { Text = "写真に入れる文字（80 文字まで。空欄で消します）", TextWrapping = TextWrapping.Wrap });
        body.Children.Add(box);
        body.Children.Add(buttons);
        var dialog = new Window
        {
            Owner = this,
            Title = "写真の文字",
            Content = body,
            SizeToContent = SizeToContent.WidthAndHeight,
            ResizeMode = ResizeMode.NoResize,
            WindowStartupLocation = WindowStartupLocation.CenterOwner,
            ShowInTaskbar = false,
            Background = Background,
            FontFamily = FontFamily,
            FontSize = FontSize,
            Language = Language
        };
        dialog.Resources.MergedDictionaries.Add(new ResourceDictionary
        {
            Source = new Uri("/Looment.Desktop;component/Theme.xaml", UriKind.Relative)
        });
        WindowTheme.Apply(dialog);
        save.Click += (_, _) => dialog.DialogResult = true;
        dialog.Loaded += (_, _) =>
        {
            box.Focus();
            box.SelectAll();
        };
        return dialog.ShowDialog() == true ? box.Text.Trim() : null;
    }

    private double NowMs => _offsetMs + _clock.Elapsed.TotalMilliseconds * _playbackRate;

    private bool Playing => _clock.IsRunning || _waiting;

    /// Every photo drawn at `ms` has arrived (a failed one counts: it shows black).
    private bool FramesReady(double ms)
    {
        PreviewState state = _timeline.At(ms);
        return Arrived(state.From) && Arrived(state.To);

        bool Arrived(int? index) =>
            index is not int i || i < 0 || i >= _items.Count || _items[i].Slide is not null ||
            _frames.ContainsKey(i) || Poster(i) is not null;
    }

    private BitmapSource? Poster(int index) =>
        _posters.GetValueOrDefault(index) ?? _thumbnail?.Invoke(_items[index]);

    private void StepItem(int delta)
    {
        double now = Math.Clamp(NowMs, 0, Math.Max(0, _timeline.TotalMs - 0.001));
        int current = _timeline.IndexAt(now);
        int target = Math.Clamp(current + delta, 0, Math.Max(0, _items.Count - 1));
        Seek(_timeline.StartOf(target), keepPlaying: Playing);
    }

    private void ToggleMute()
    {
        _muted = !_muted;
        UiHints.SetIcon(_mute, Glyph(_muted ? "IconMute" : "IconVolume"));
        _player.IsMuted = _muted;
    }

    private void ChangePlaybackRate()
    {
        double rate = _speed.SelectedIndex switch
        {
            0 => 0.5,
            2 => 1.5,
            3 => 2.0,
            _ => 1.0
        };
        if (_clock.IsRunning)
        {
            _offsetMs = NowMs;
            _clock.Restart();
        }
        _playbackRate = rate;
        _player.SpeedRatio = rate;
    }

    private void TogglePlay()
    {
        if (Playing)
        {
            _offsetMs = NowMs;
            _waiting = false;
            _clock.Reset();
            _player.Pause();
            _play.Content = "再生";
            UiHints.SetIcon(_play, Glyph("IconPlay"));
            StopRendering();
            return;
        }
        if (_offsetMs >= _timeline.TotalMs)
        {
            _offsetMs = 0;
        }
        _lastReadyMs = _offsetMs;
        _clock.Restart();
        _play.Content = "一時停止";
        UiHints.SetIcon(_play, Glyph("IconPause"));
        SyncMusic(_offsetMs);
        if (!_rendering)
        {
            CompositionTarget.Rendering += OnRendering;
            _rendering = true;
        }
    }

    private void StopRendering()
    {
        if (_rendering)
        {
            CompositionTarget.Rendering -= OnRendering;
            _rendering = false;
        }
    }

    private void Seek(double ms, bool keepPlaying)
    {
        _offsetMs = Math.Clamp(ms, 0, _timeline.TotalMs);
        _lastReadyMs = _offsetMs;
        _waiting = false;
        if (keepPlaying)
        {
            _clock.Restart();
            SyncMusic(_offsetMs);
        }
        else
        {
            _clock.Reset();
        }
        DrawAt(_offsetMs);
    }

    private void OnRendering(object? sender, EventArgs args)
    {
        if (_waiting)
        {
            if (!FramesReady(_stallMs))
            {
                return;
            }
            _waiting = false;
            _offsetMs = _stallMs;
            _clock.Restart();
            SyncMusic(_offsetMs);
        }
        double now = NowMs;
        if (now < _timeline.TotalMs && !FramesReady(now))
        {
            // Hold the last complete picture (and the music) instead of
            // playing on over a photo that has not arrived yet.
            _waiting = true;
            _stallMs = now;
            _offsetMs = _lastReadyMs;
            _clock.Reset();
            _player.Pause();
            DrawAt(_offsetMs);
            return;
        }
        _lastReadyMs = Math.Min(now, _timeline.TotalMs);
        if (now >= _timeline.TotalMs)
        {
            now = _timeline.TotalMs;
            _offsetMs = now;
            _clock.Reset();
            _player.Pause();
            _play.Content = "もう一度再生";
            UiHints.SetIcon(_play, Glyph("IconRestart"));
            StopRendering();
        }
        DrawAt(now);
        FadeMusic(now);
    }

    private string TimeText(double ms) =>
        $"{DurationFormatting.PlaybackClock((ulong)ms)} / {DurationFormatting.PlaybackClock((ulong)_timeline.TotalMs)}";

    // Lock the time label to the width of its longest possible text so the seek bar next to it
    // never resizes during playback. The position never exceeds the total, so "total / total"
    // with every digit set to '0' (digits are tabular) is the upper bound.
    private void FixTimeWidth()
    {
        _time.Text = new string(TimeText(_timeline.TotalMs).Select(c => char.IsAsciiDigit(c) ? '0' : c).ToArray());
        _time.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        _time.Width = Math.Max(_time.MinWidth, Math.Ceiling(_time.DesiredSize.Width) + 2);
    }

    private void DrawAt(double ms)
    {
        PreviewState state = _timeline.At(ms);
        PreviewState needed = _waiting ? _timeline.At(_stallMs) : state;
        Prefetch(needed.From ?? needed.To ?? 0);
        _black.Opacity = 0;
        _from.Root.Visibility = Visibility.Collapsed;
        _to.Root.Visibility = Visibility.Collapsed;
        double width = _size.Width;
        switch (state.Kind)
        {
            case MixKind.None:
                Show(_from, state.From, state.FromProgress, 1, 0);
                break;
            case MixKind.Crossfade:
                if (state.From is null || state.To is null)
                {
                    // A fade from or to black at the very start or end.
                    Show(_from, state.From ?? state.To, state.From is null ? state.ToProgress : state.FromProgress, 1, 0);
                    _black.Opacity = state.From is null ? 1 - Smooth(state.Mix) : Smooth(state.Mix);
                }
                else
                {
                    Show(_from, state.From, state.FromProgress, 1, 0);
                    Show(_to, state.To, state.ToProgress, Smooth(state.Mix), 0);
                }
                break;
            case MixKind.FadeBlack:
                if (state.Mix < 0.5)
                {
                    Show(_from, state.From, state.FromProgress, 1, 0);
                    _black.Opacity = Smooth(state.Mix * 2);
                }
                else
                {
                    Show(_from, state.To, state.ToProgress, 1, 0);
                    _black.Opacity = 1 - Smooth((state.Mix - 0.5) * 2);
                }
                break;
            case MixKind.SlideLeft:
                double shift = Smooth(state.Mix) * width;
                Show(_from, state.From, state.FromProgress, 1, -shift);
                Show(_to, state.To, state.ToProgress, 1, width - shift);
                break;
        }
        if (!_seeking)
        {
            _seek.Value = ms;
        }
        _time.Text = TimeText(ms);
        int current = state.To is int to && state.Mix >= 0.5 ? to : state.From ?? state.To ?? 0;
        PreviewItem item = _items[Math.Clamp(current, 0, _items.Count - 1)];
        string shortcut = _tracks.Count > 0
            ? "　｜　Space: 再生/停止 ・ ←/→: コマ送り ・ M: ミュート ・ Esc: 閉じる"
            : "　｜　Space: 再生/停止 ・ ←/→: コマ送り ・ Esc: 閉じる";
        _where.Text = (_waiting ? "写真を読み込み中…（そろい次第続きを再生します）　｜　" : "") + (item.Slide is not null
            ? item.Kind switch
            {
                "opening" => "いま：オープニングの文字スライド",
                "ending" => "いま：エンディングの文字スライド",
                _ => $"いま：{item.Position + 1} 枚目の前の区切り「{item.Slide.Title}」"
            }
            : $"いま：{item.Position + 1} 枚目 / 全 {_photoCount} 枚" + (item.Kind == "video" ? "（動画素材：書き出すと実際の動画が流れます）" : ""))
            + shortcut;
    }

    private void Show(Layer layer, int? index, double progress, double opacity, double shiftX)
    {
        if (index is not int i || i < 0 || i >= _items.Count)
        {
            return;
        }
        PreviewItem item = _items[i];
        layer.Root.Visibility = Visibility.Visible;
        layer.Root.Opacity = opacity;
        layer.Root.RenderTransform = new TranslateTransform(shiftX, 0);
        if (item.Slide is { } slide)
        {
            BitmapSource? backdrop = slide.Theme == "PhotoBlur"
                ? (_frames.GetValueOrDefault(i) ?? Poster(i))
                : null;
            layer.ShowSlide(slide, backdrop);
            return;
        }
        bool loaded = _frames.TryGetValue(i, out BitmapSource? frame);
        frame ??= Poster(i);
        Matrix zoom = Matrix.Identity;
        if (_settings.Motion == "KenBurns" && item.Kind != "video")
        {
            (double z, double cx, double cy) = KenBurns(item.Position, progress, _size);
            zoom = new Matrix(z, 0, 0, z, _size.Width / 2.0 - z * cx, _size.Height / 2.0 - z * cy);
        }
        layer.ShowPhoto(frame, zoom, item.Caption, item.DateLabel, loading: !loaded);
    }

    /// The same pattern as the export (crates/frames: KenBurns::for_position).
    private static (double Zoom, double Cx, double Cy) KenBurns(int position, double t, (int Width, int Height) size)
    {
        const double strong = 1.12;
        const double drift = 0.025;
        (double z0, double z1, double x0, double y0, double x1, double y1) = (position % 4) switch
        {
            0 => (1.0, strong, 0.5, 0.5, 0.5 + drift, 0.5 - drift),
            1 => (strong, 1.0, 0.5 - drift, 0.5, 0.5, 0.5),
            2 => (1.0, strong, 0.5, 0.5, 0.5 - drift, 0.5 + drift),
            _ => (strong, 1.0, 0.5 + drift, 0.5 + drift, 0.5, 0.5)
        };
        t = Math.Clamp(t, -0.25, 1.25);
        double zoom = Math.Clamp(z0 + (z1 - z0) * t, 1.0, Math.Max(z0, z1));
        double w = size.Width;
        double h = size.Height;
        double cx = Math.Clamp((x0 + (x1 - x0) * t) * w, w / (2 * zoom), w - w / (2 * zoom));
        double cy = Math.Clamp((y0 + (y1 - y0) * t) * h, h / (2 * zoom), h - h / (2 * zoom));
        return (zoom, cx, cy);
    }

    private static double Smooth(double t)
    {
        t = Math.Clamp(t, 0, 1);
        return t * t * (3 - 2 * t);
    }

    private async void Prefetch(int index)
    {
        if (index == _prefetchIndex || _closing.IsCancellationRequested)
        {
            return;
        }
        _prefetchIndex = index;
        foreach (int old in _frames.Keys.Where(i => i < index - 1 || i > index + Ahead).ToArray())
        {
            _frames.Remove(old);
        }
        foreach (int old in _posters.Keys.Where(i => i < index - 1 || i > index + 1).ToArray())
        {
            _posters.Remove(old);
        }
        if (_prefetching)
        {
            return;
        }
        _prefetching = true;
        try
        {
            while (!_closing.IsCancellationRequested)
            {
                // Read the two imminent posters only if neither a full frame
                // nor its thumbnail is available. Steady playback normally
                // reaches this position with the full frames already ready.
                int poster = _prefetchIndex;
                int posterEnd = Math.Min(_items.Count, poster + 2);
                while (poster < posterEnd && (_items[poster].Slide is not null || _frames.ContainsKey(poster) ||
                    _posters.ContainsKey(poster) || Poster(poster) is not null))
                {
                    poster++;
                }
                if (_loadThumbnail is not null && poster < posterEnd)
                {
                    BitmapSource? thumbnail = await _loadThumbnail(_items[poster], _closing.Token);
                    if (poster >= _prefetchIndex - 1 && poster <= _prefetchIndex + 1)
                    {
                        _posters[poster] = thumbnail;
                    }
                    if (!_clock.IsRunning && !_closing.IsCancellationRequested)
                    {
                        DrawAt(_offsetMs);
                    }
                    continue;
                }
                // Only one host request is in flight. After a seek the next
                // request always starts at the new position.
                int i = _prefetchIndex;
                int end = Math.Min(_items.Count, i + Ahead + 1);
                while (i < end && (_frames.ContainsKey(i) ||
                    (_items[i].Slide is not null && _items[i].BackdropSource is null)))
                {
                    i++;
                }
                if (i == end)
                {
                    return;
                }
                BitmapSource? frame = await _load(_items[i], _closing.Token);
                if (i >= _prefetchIndex - 1 && i <= _prefetchIndex + Ahead)
                {
                    _frames[i] = frame;
                }
                if (!_clock.IsRunning && !_closing.IsCancellationRequested)
                {
                    DrawAt(_offsetMs);
                }
            }
        }
        catch (OperationCanceledException) when (_closing.IsCancellationRequested) { }
        finally
        {
            _prefetching = false;
        }
    }

    // ---- Music: the tracks play one after another from the chosen start.

    internal static (int Track, double PositionMs)? MusicPositionAt(
        IReadOnlyList<PreviewTrack> tracks, MusicOptions options, double videoMs)
    {
        if (tracks.Count == 0)
        {
            return null;
        }
        // Adjacent tracks overlap by min(crossfade, a/2, b/2), matching frames::audio::join_pcm_tracks.
        double[] starts = new double[tracks.Count];
        double total = 0;
        for (int i = 0; i < tracks.Count; i++)
        {
            if (i > 0 && options.CrossfadeMs > 0)
            {
                double overlap = Math.Min(options.CrossfadeMs, Math.Min(tracks[i - 1].DurationMs, tracks[i].DurationMs) / 2.0);
                total = Math.Max(0, total - overlap);
            }
            starts[i] = total;
            total += tracks[i].DurationMs;
        }
        // The encoder trims the joined tracks before looping their remaining duration.
        double duration = total - options.StartMs;
        if (duration <= 0 || (!options.LoopMusic && videoMs >= duration))
        {
            return null;
        }
        double position = options.StartMs + videoMs % duration;
        for (int track = tracks.Count - 1; track >= 0; track--)
        {
            if (position >= starts[track])
            {
                double local = position - starts[track];
                if (local < tracks[track].DurationMs)
                {
                    return (track, local);
                }
            }
        }
        return null;
    }

    private void SyncMusic(double videoMs)
    {
        if (MusicPositionAt(_tracks, _music, videoMs) is { } position)
        {
            PlayTrack(position.Track, TimeSpan.FromMilliseconds(position.PositionMs));
        }
        else
        {
            _player.Pause();
        }
    }

    private void PlayTrack(int track, TimeSpan position)
    {
        if (_playerTrack != track)
        {
            _player.Open(new Uri(_tracks[track].Path, UriKind.Absolute));
            _playerTrack = track;
        }
        _player.Position = position;
        _player.IsMuted = _muted;
        _player.SpeedRatio = _playbackRate;
        FadeMusic(NowMs);
        _player.Play();
    }

    internal static (int Track, double PositionMs)? AfterMusicTrack(
        IReadOnlyList<PreviewTrack> tracks, MusicOptions options, int finishedTrack)
    {
        if (finishedTrack + 1 < tracks.Count)
        {
            return (finishedTrack + 1, 0);
        }
        return options.LoopMusic ? MusicPositionAt(tracks, options, 0) : null;
    }

    private void NextTrack()
    {
        if (_clock.IsRunning && AfterMusicTrack(_tracks, _music, _playerTrack) is { } position)
        {
            PlayTrack(position.Track, TimeSpan.FromMilliseconds(position.PositionMs));
        }
    }

    private void FadeMusic(double videoMs)
    {
        if (_tracks.Count == 0)
        {
            return;
        }
        double remaining = _timeline.TotalMs - videoMs;
        double level = Math.Clamp(remaining / 2000.0, 0, 1);
        _player.Volume = MusicBaseVolume * Math.Min(_music.VolumePercent, (ushort)125) / 100.0 * (_previewVolume.Value / 100.0) * level;
    }

    /// One picture layer: a photo (with zoom), its caption and date, or a title slide.
    private sealed class Layer
    {
        private readonly (int Width, int Height) _size;
        private readonly Image _image = new();
        private readonly Grid _picture = new();
        private readonly Border _caption;
        private readonly TextBlock _captionText;
        private readonly Border _date;
        private readonly TextBlock _dateText;
        private readonly TextBlock _loading;
        private readonly Border _slide;
        private readonly Image _slideBackdrop = new()
        {
            Stretch = Stretch.UniformToFill,
            Effect = new System.Windows.Media.Effects.BlurEffect { Radius = 36 }
        };
        private readonly Border _slideScrim = new() { Background = new SolidColorBrush(Color.FromArgb(148, 0, 0, 0)) };
        private readonly TextBlock _slideTitle;
        private readonly Border _slideBar;
        private readonly TextBlock _slideSubtitle;

        internal Grid Root { get; } = new() { ClipToBounds = true };

        internal Layer((int Width, int Height) size, string fit)
        {
            _size = size;
            _image.Stretch = fit == "Fill" ? Stretch.UniformToFill : Stretch.Uniform;
            bool portrait = size.Height > size.Width;
            _picture.Children.Add(_image);
            Root.Children.Add(_picture);

            _captionText = new TextBlock
            {
                Foreground = Brushes.White,
                FontSize = portrait ? 40 : 44,
                FontWeight = FontWeights.SemiBold,
                TextAlignment = TextAlignment.Center,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(size.Width * 0.08, 40, size.Width * 0.08, portrait ? 72 : 46),
                VerticalAlignment = VerticalAlignment.Bottom,
                Effect = new System.Windows.Media.Effects.DropShadowEffect { BlurRadius = 6, ShadowDepth = 2, Opacity = 0.75 }
            };
            _caption = new Border
            {
                VerticalAlignment = VerticalAlignment.Bottom,
                MinHeight = size.Height / 4.0,
                Background = new LinearGradientBrush(Color.FromArgb(0, 0, 0, 0), Color.FromArgb(165, 0, 0, 0), 90),
                Child = _captionText
            };
            Root.Children.Add(_caption);

            _dateText = new TextBlock
            {
                Foreground = new SolidColorBrush(Color.FromRgb(248, 250, 248)),
                FontSize = portrait ? 28 : 30,
                FontWeight = FontWeights.SemiBold
            };
            _date = new Border
            {
                Background = new SolidColorBrush(Color.FromArgb(150, 18, 22, 20)),
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(16, 8, 16, 8),
                HorizontalAlignment = HorizontalAlignment.Right,
                Margin = new Thickness(portrait ? 36 : 32),
                Child = _dateText
            };
            Root.Children.Add(_date);

            _loading = new TextBlock
            {
                Text = "写真を読み込み中…",
                Foreground = Brushes.White,
                FontSize = 40,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center
            };
            Root.Children.Add(_loading);

            _slideTitle = new TextBlock
            {
                FontSize = portrait ? 68 : 84,
                FontWeight = FontWeights.Bold,
                TextAlignment = TextAlignment.Center,
                TextWrapping = TextWrapping.Wrap,
                MaxWidth = size.Width * 0.8
            };
            _slideBar = new Border { Width = portrait ? 110 : 140, Height = 4, Margin = new Thickness(0, 28, 0, 28) };
            _slideSubtitle = new TextBlock
            {
                FontSize = portrait ? 36 : 42,
                TextAlignment = TextAlignment.Center,
                TextWrapping = TextWrapping.Wrap,
                MaxWidth = size.Width * 0.8
            };
            var slideText = new StackPanel { VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
            slideText.Children.Add(_slideTitle);
            slideText.Children.Add(_slideBar);
            slideText.Children.Add(_slideSubtitle);
            var slideHost = new Grid { ClipToBounds = true };
            slideHost.Children.Add(_slideBackdrop);
            slideHost.Children.Add(_slideScrim);
            slideHost.Children.Add(slideText);
            _slide = new Border { Child = slideHost };
            Root.Children.Add(_slide);
        }

        internal void ShowSlide(TitleSlide slide, BitmapSource? backdrop = null)
        {
            (Color top, Color bottom, Color title, Color subtitle, Color accent) = slide.Theme switch
            {
                "Warm" => (Color.FromRgb(246, 240, 228), Color.FromRgb(234, 224, 206), Color.FromRgb(38, 36, 32),
                    Color.FromRgb(98, 90, 80), Color.FromRgb(75, 122, 94)),
                "Forest" => (Color.FromRgb(32, 54, 42), Color.FromRgb(18, 34, 25), Color.FromRgb(247, 250, 248),
                    Color.FromRgb(184, 206, 192), Color.FromRgb(134, 184, 152)),
                "PhotoBlur" => (Color.FromRgb(30, 36, 40), Color.FromRgb(16, 19, 21), Color.FromRgb(255, 255, 255),
                    Color.FromRgb(228, 232, 230), Color.FromRgb(164, 214, 180)),
                _ => (Color.FromRgb(30, 36, 40), Color.FromRgb(16, 19, 21), Color.FromRgb(248, 246, 242),
                    Color.FromRgb(197, 204, 200), Color.FromRgb(127, 168, 140))
            };
            bool showPhoto = slide.Theme == "PhotoBlur" && backdrop is not null;
            _slideBackdrop.Source = showPhoto ? backdrop : null;
            _slideBackdrop.Visibility = showPhoto ? Visibility.Visible : Visibility.Collapsed;
            _slideScrim.Visibility = showPhoto ? Visibility.Visible : Visibility.Collapsed;
            _slide.Visibility = Visibility.Visible;
            _slide.Background = new LinearGradientBrush(top, bottom, 90);
            _slideTitle.Text = slide.Title;
            _slideTitle.Foreground = new SolidColorBrush(title);
            _slideBar.Background = new SolidColorBrush(accent);
            _slideSubtitle.Text = slide.Subtitle;
            _slideSubtitle.Foreground = new SolidColorBrush(subtitle);
            _slideSubtitle.Visibility = string.IsNullOrWhiteSpace(slide.Subtitle) ? Visibility.Collapsed : Visibility.Visible;
            _picture.Visibility = Visibility.Collapsed;
            _caption.Visibility = Visibility.Collapsed;
            _date.Visibility = Visibility.Collapsed;
            _loading.Visibility = Visibility.Collapsed;
        }

        internal void ShowPhoto(BitmapSource? frame, Matrix zoom, string? caption, string? date, bool loading)
        {
            _slide.Visibility = Visibility.Collapsed;
            _picture.Visibility = Visibility.Visible;
            _image.Source = frame;
            _picture.RenderTransform = new MatrixTransform(zoom);
            _loading.Text = loading ? "写真を読み込み中…" : "この写真はプレビューできません";
            _loading.Visibility = frame is null ? Visibility.Visible : Visibility.Collapsed;
            _caption.Visibility = string.IsNullOrWhiteSpace(caption) ? Visibility.Collapsed : Visibility.Visible;
            _captionText.Text = caption ?? "";
            _date.Visibility = string.IsNullOrWhiteSpace(date) ? Visibility.Collapsed : Visibility.Visible;
            _dateText.Text = date ?? "";
            _date.VerticalAlignment = string.IsNullOrWhiteSpace(caption) ? VerticalAlignment.Bottom : VerticalAlignment.Top;
        }
    }

    private Geometry Glyph(string key) => (Geometry)FindResource(key);
}

internal enum MixKind { None, Crossfade, FadeBlack, SlideLeft }

internal readonly record struct PreviewState(
    MixKind Kind, int? From, double FromProgress, int? To, double ToProgress, double Mix);

/// Where the movie is at a given moment. Transition lengths follow the
/// export exactly (crates/frames: Timeline), in 100 ms steps.
internal sealed class PreviewTimeline
{
    private readonly List<double> _durations;
    private readonly List<double> _starts = [];
    private readonly MixKind _kind;
    private readonly List<double> _pre = [];
    private readonly List<double> _post = [];
    private readonly double _fadeIn;
    private readonly double _fadeOut;

    internal double TotalMs { get; }

    internal int IndexAt(double ms)
    {
        if (_starts.Count == 0)
        {
            return 0;
        }
        ms = Math.Clamp(ms, 0, Math.Max(0, TotalMs - 0.001));
        int position = _starts.BinarySearch(ms);
        return position >= 0 ? position : Math.Max(0, ~position - 1);
    }

    internal double StartOf(int index) =>
        _starts.Count == 0 ? 0 : _starts[Math.Clamp(index, 0, _starts.Count - 1)];

    internal PreviewTimeline(List<double> durations, string transition, uint transitionMs, bool hasOpening, bool hasEnding)
    {
        _durations = durations;
        double start = 0;
        foreach (double duration in durations)
        {
            _starts.Add(start);
            start += duration;
        }
        TotalMs = start;
        _kind = transition switch
        {
            "Crossfade" => MixKind.Crossfade,
            "FadeBlack" => MixKind.FadeBlack,
            "SlideLeft" => MixKind.SlideLeft,
            _ => MixKind.None
        };
        if (_kind == MixKind.None || durations.Count == 0)
        {
            return;
        }
        // Whole 100 ms ticks of each length, as the export counts frames / 3.
        uint Ticks(double ms) => (uint)Math.Floor(ms / 100 + 1e-9);
        uint requested = transitionMs / 100;
        for (int i = 0; i + 1 < durations.Count; i++)
        {
            uint length = Math.Min(requested, Math.Min(Ticks(durations[i]) / 2, Ticks(durations[i + 1]) / 2));
            _pre.Add(length / 2 * 100);
            _post.Add((length - length / 2) * 100);
        }
        _fadeIn = hasOpening ? Math.Min(requested, Ticks(durations[0]) / 3) * 100 : 0;
        _fadeOut = hasEnding ? Math.Min(requested, Ticks(durations[^1]) / 3) * 100 : 0;
    }

    internal PreviewState At(double ms)
    {
        if (_durations.Count == 0)
        {
            return new PreviewState(MixKind.None, null, 0, null, 0, 0);
        }
        ms = Math.Clamp(ms, 0, Math.Max(0, TotalMs - 0.001));
        int i = IndexAt(ms);
        double Progress(int index) => (ms - _starts[index]) / _durations[index];
        if (_kind != MixKind.None)
        {
            if (i == 0 && ms < _fadeIn)
            {
                return new PreviewState(MixKind.Crossfade, null, 0, 0, Progress(0), ms / _fadeIn);
            }
            if (i == _durations.Count - 1 && _fadeOut > 0 && ms >= TotalMs - _fadeOut)
            {
                return new PreviewState(MixKind.Crossfade, i, Progress(i), null, 0, (ms - (TotalMs - _fadeOut)) / _fadeOut);
            }
            if (i > 0 && ms < _starts[i] + _post[i - 1])
            {
                double span = _pre[i - 1] + _post[i - 1];
                return new PreviewState(_kind, i - 1, Progress(i - 1), i, Progress(i), (ms - (_starts[i] - _pre[i - 1])) / span);
            }
            if (i + 1 < _durations.Count && ms >= _starts[i + 1] - _pre[i] && _pre[i] + _post[i] > 0)
            {
                double span = _pre[i] + _post[i];
                return new PreviewState(_kind, i, Progress(i), i + 1, (ms - _starts[i + 1]) / _durations[i + 1],
                    (ms - (_starts[i + 1] - _pre[i])) / span);
            }
        }
        return new PreviewState(MixKind.None, i, Progress(i), null, 0, 0);
    }
}
