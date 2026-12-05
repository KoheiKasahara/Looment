using System.Globalization;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace Looment.Desktop;

public partial class MainWindow
{
    private MusicInfo? _musicInfo;
    private bool _syncingTiming;
    private bool _fillingEditor;

    private static string TransitionCodeFromIndex(int index) => index switch
    {
        1 => "Crossfade",
        2 => "FadeBlack",
        3 => "SlideLeft",
        _ => "None"
    };

    private static int TransitionIndexFromCode(string code) => code switch
    {
        "Crossfade" => 1,
        "FadeBlack" => 2,
        "SlideLeft" => 3,
        _ => 0
    };

    private static string ThemeCodeFromIndex(int index) => index switch
    {
        1 => "Warm",
        2 => "Forest",
        3 => "PhotoBlur",
        _ => "Dark"
    };

    private static int ThemeIndexFromCode(string code) => code switch
    {
        "Warm" => 1,
        "Forest" => 2,
        "PhotoBlur" => 3,
        _ => 0
    };

    private static string PhotoFitCodeFromIndex(int index) => index switch
    {
        1 => "BlurredBackground",
        2 => "Fill",
        _ => "Letterbox"
    };

    private static int PhotoFitIndexFromCode(string code) => code switch
    {
        "BlurredBackground" => 1,
        "Fill" => 2,
        _ => 0
    };

    private static string QualityCodeFromIndex(int index) => index switch
    {
        0 => "Light",
        2 => "High",
        _ => "Standard"
    };

    private static int QualityIndexFromCode(string code) => code switch
    {
        "Light" => 0,
        "High" => 2,
        _ => 1
    };

    private static string PhotoFitHintFor(int index) => index switch
    {
        1 => "写真をぼかして広げたものを背景にします。写真は切れず、すき間も目立ちません。",
        2 => "画面のすみずみまで写真で埋めます。写真の上下や左右が少し切れることがあります。",
        _ => "写真のまわりのすき間を黒くします。写真は切れません。"
    };

    private static string FormatSecondsInput(uint ms) =>
        (ms / 1000.0).ToString("0.0", CultureInfo.InvariantCulture);

    private uint CurrentPhotoDurationMsOrDefault()
    {
        if (PhotoDurationBox is not null &&
            DurationFormatting.TryParseSecondsToMs(PhotoDurationBox.Text, BgmPlanner.MinPhotoDurationMs, BgmPlanner.MaxPhotoDurationMs, out uint ms))
        {
            return ms;
        }
        return _view?.Project.Settings.PhotoDurationMs ?? 1000;
    }

    private void FillVideoEditor(ProjectSettings settings)
    {
        if (TransitionCombo is null)
        {
            return;
        }
        _fillingEditor = true;
        try
        {
            PhotoDurationBox.Text = FormatSecondsInput(settings.PhotoDurationMs);
            EditorPhotoDurationBox.Text = FormatSecondsInput(settings.PhotoDurationMs);
            TransitionCombo.SelectedIndex = TransitionIndexFromCode(settings.Transition);
            TransitionDurationBox.Text = FormatSecondsInput(settings.TransitionDurationMs);
            ShowCaptureDateCheck.IsChecked = settings.ShowCaptureDate;
            PhotoFitCombo.SelectedIndex = PhotoFitIndexFromCode(settings.PhotoFit);
            if (SmartCropCheck is not null) SmartCropCheck.IsChecked = settings.SmartCrop;
            if (PairPortraitCheck is not null) PairPortraitCheck.IsChecked = settings.PairPortraitPhotos;
            if (VideoAudioMixCheck is not null) VideoAudioMixCheck.IsChecked = settings.VideoAudioMix;
            KenBurnsCheck.IsChecked = settings.Motion == "KenBurns";
            BeatSyncCheck.IsChecked = settings.BeatSync;
            ExportQualityCombo.SelectedIndex = QualityIndexFromCode(settings.ExportQuality);

            OpeningSlideCheck.IsChecked = settings.OpeningSlide is not null;
            OpeningTitleBox.Text = settings.OpeningSlide?.Title ?? settings.Name;
            OpeningSubtitleBox.Text = settings.OpeningSlide?.Subtitle ?? settings.PeriodLabel;
            OpeningDurationBox.Text = FormatSecondsInput(settings.OpeningSlide?.DurationMs ?? 3000);
            OpeningThemeCombo.SelectedIndex = ThemeIndexFromCode(settings.OpeningSlide?.Theme ?? "Dark");

            EndingSlideCheck.IsChecked = settings.EndingSlide is not null;
            EndingTitleBox.Text = settings.EndingSlide?.Title ?? "Thank you!";
            EndingSubtitleBox.Text = settings.EndingSlide?.Subtitle ?? "";
            EndingDurationBox.Text = FormatSecondsInput(settings.EndingSlide?.DurationMs ?? 3000);
            EndingThemeCombo.SelectedIndex = ThemeIndexFromCode(settings.EndingSlide?.Theme ?? "Dark");

            FillChapterEditor(settings);
        }
        finally
        {
            _fillingEditor = false;
        }
        UpdateVideoEditorUi();
        UpdateSlideSummaryBanner(settings);
    }

    private void UpdateSlideSummaryBanner(ProjectSettings settings)
    {
        if (SlideSummaryBanner is null)
        {
            return;
        }
        var parts = new List<string>();
        if (settings.OpeningSlide is { } opening)
        {
            parts.Add($"冒頭「{opening.Title}」({DurationFormatting.Seconds(opening.DurationMs)})");
        }
        if (settings.EndingSlide is { } ending)
        {
            parts.Add($"末尾「{ending.Title}」({DurationFormatting.Seconds(ending.DurationMs)})");
        }
        if (ChapterSummary(settings, _view?.Plan) is { Length: > 0 } chapters)
        {
            parts.Add(chapters);
        }
        if (settings.Transition != "None")
        {
            parts.Add($"切替：{Labels.Transition(settings.Transition)}({DurationFormatting.Seconds(settings.TransitionDurationMs)})");
        }
        if (settings.ShowCaptureDate)
        {
            parts.Add("撮影日表示ON");
        }
        if (settings.PhotoFit != "Letterbox")
        {
            parts.Add($"収め方：{Labels.PhotoFit(settings.PhotoFit)}");
        }
        if (settings.SmartCrop && settings.PhotoFit == "Fill")
        {
            parts.Add("顔スマートクロップON");
        }
        if (settings.PairPortraitPhotos && settings.Output == "Landscape1080p")
        {
            parts.Add("縦写真2枚並べON");
        }
        if (settings.VideoAudioMix)
        {
            parts.Add("動画元音声ON");
        }
        if (settings.Motion == "KenBurns")
        {
            parts.Add("ゆっくりズームON");
        }
        if (settings.BeatSync)
        {
            parts.Add("ビートに合わせて切替");
        }
        if (settings.ExportQuality != "Standard")
        {
            parts.Add($"画質：{Labels.ExportQuality(settings.ExportQuality)}");
        }
        if (parts.Count > 0)
        {
            SlideSummaryText.Text = string.Join("　／　", parts);
            SlideSummaryBanner.Visibility = Visibility.Visible;
        }
        else
        {
            SlideSummaryBanner.Visibility = Visibility.Collapsed;
        }
    }

    private void UpdateVideoEditorUi()
    {
        if (TransitionCombo is null || TransitionDurationPanel is null || OpeningSlideCheck is null ||
            EndingSlideCheck is null || OpeningPreviewCard is null || EndingPreviewCard is null)
        {
            return;
        }
        TransitionDurationPanel.Visibility = TransitionCombo.SelectedIndex > 0 ? Visibility.Visible : Visibility.Collapsed;
        if (PhotoFitHint is not null && PhotoFitCombo is not null)
        {
            PhotoFitHint.Text = PhotoFitHintFor(PhotoFitCombo.SelectedIndex);
        }
        if (KenBurnsHint is not null && KenBurnsCheck is not null)
        {
            bool extended = _encoder is { State: "verified", Extended: true };
            bool warn = KenBurnsCheck.IsChecked == true && !extended;
            KenBurnsHint.Text = warn
                ? "※ いまの動画作成ツールでは書き出せません（プレビューでは動きを確認できます）。"
                : "";
            KenBurnsHint.Visibility = warn ? Visibility.Visible : Visibility.Collapsed;
            KenBurnsHint.Foreground = (Brush)FindResource(warn ? "WarningInk" : "Muted");
        }
        OpeningSlideFields.Visibility = OpeningSlideCheck.IsChecked == true ? Visibility.Visible : Visibility.Collapsed;
        EndingSlideFields.Visibility = EndingSlideCheck.IsChecked == true ? Visibility.Visible : Visibility.Collapsed;

        ApplySlidePreviewStyle(
            OpeningPreviewCard, OpeningPreviewTitle, OpeningPreviewBar, OpeningPreviewSubtitle,
            OpeningTitleBox.Text, OpeningSubtitleBox.Text, ThemeCodeFromIndex(OpeningThemeCombo.SelectedIndex));
        ApplySlidePreviewStyle(
            EndingPreviewCard, EndingPreviewTitle, EndingPreviewBar, EndingPreviewSubtitle,
            EndingTitleBox.Text, EndingSubtitleBox.Text, ThemeCodeFromIndex(EndingThemeCombo.SelectedIndex));

        SizeSlidePreview(OpeningPreviewCard);
        SizeSlidePreview(EndingPreviewCard);
        UpdateChapterEditorUi();

        UpdateEditorDurationSummary();
        UpdateVideoEditorDirtyUi();
    }

    /// The slide preview takes the movie's real shape (16:9, 9:16 or 1:1) so the
    /// title wraps the way it will in the exported video.
    private void SizeSlidePreview(Border card)
    {
        (double width, double height) = _view?.Project.Settings.Output switch
        {
            "Portrait1080p" => (68.0, 120.0),
            "Square1080p" => (110.0, 110.0),
            _ => (152.0, 86.0)
        };
        card.Width = width;
        card.Height = height;
        card.Padding = new Thickness(width < 100 ? 6 : 10);
    }

    internal bool HasUnsavedVideoEdits()
    {
        if (_view?.Project.Settings is not { } s || TransitionCombo is null)
        {
            return false;
        }
        if (EditorPhotoDurationBox.Text.Trim() != FormatSecondsInput(s.PhotoDurationMs))
        {
            return true;
        }
        if (TransitionCodeFromIndex(TransitionCombo.SelectedIndex) != s.Transition)
        {
            return true;
        }
        if (TransitionCombo.SelectedIndex > 0 &&
            TransitionDurationBox.Text.Trim() != FormatSecondsInput(s.TransitionDurationMs))
        {
            return true;
        }
        if ((ShowCaptureDateCheck.IsChecked == true) != s.ShowCaptureDate)
        {
            return true;
        }
        if (PhotoFitCodeFromIndex(PhotoFitCombo.SelectedIndex) != s.PhotoFit)
        {
            return true;
        }
        if ((KenBurnsCheck.IsChecked == true ? "KenBurns" : "None") != s.Motion)
        {
            return true;
        }
        if ((BeatSyncCheck.IsChecked == true) != s.BeatSync ||
            QualityCodeFromIndex(ExportQualityCombo.SelectedIndex) != s.ExportQuality ||
            (SmartCropCheck?.IsChecked == true) != s.SmartCrop ||
            (PairPortraitCheck?.IsChecked == true) != s.PairPortraitPhotos ||
            (VideoAudioMixCheck?.IsChecked == true) != s.VideoAudioMix)
        {
            return true;
        }
        bool openOn = OpeningSlideCheck.IsChecked == true;
        if (openOn != (s.OpeningSlide is not null))
        {
            return true;
        }
        if (openOn && s.OpeningSlide is { } open)
        {
            if (OpeningTitleBox.Text.Trim() != open.Title ||
                OpeningSubtitleBox.Text.Trim() != open.Subtitle ||
                OpeningDurationBox.Text.Trim() != FormatSecondsInput(open.DurationMs) ||
                ThemeCodeFromIndex(OpeningThemeCombo.SelectedIndex) != open.Theme)
            {
                return true;
            }
        }
        bool endOn = EndingSlideCheck.IsChecked == true;
        if (endOn != (s.EndingSlide is not null))
        {
            return true;
        }
        if (endOn && s.EndingSlide is { } end)
        {
            if (EndingTitleBox.Text.Trim() != end.Title ||
                EndingSubtitleBox.Text.Trim() != end.Subtitle ||
                EndingDurationBox.Text.Trim() != FormatSecondsInput(end.DurationMs) ||
                ThemeCodeFromIndex(EndingThemeCombo.SelectedIndex) != end.Theme)
            {
                return true;
            }
        }
        return HasUnsavedChapterEdits(s);
    }

    private void UpdateVideoEditorDirtyUi()
    {
        if (VideoEditorTab is null || EditorDirtyBadge is null || SaveVideoEditButton is null)
        {
            return;
        }
        bool dirty = HasUnsavedVideoEdits();
        VideoEditorTab.Header = dirty ? "見せ方・タイトル・切替 ●" : "見せ方・タイトル・切替";
        EditorDirtyBadge.Visibility = dirty ? Visibility.Visible : Visibility.Collapsed;
        SaveVideoEditButton.Content = dirty ? "編集内容を動画に反映する（未反映）" : "編集内容を動画に反映する";
    }

    /// Prompts the user if there are unapplied edits in the Video Editor tab.
    /// Returns false if the user cancelled or saving failed validation.
    private async Task<bool> ConfirmApplyUnsavedVideoEditsAsync(string actionLabel)
    {
        if (!HasUnsavedVideoEdits())
        {
            return true;
        }
        MessageBoxResult answer = RunNativeDialog(() => ThemedDialog.Ask(this, "未反映の編集内容があります",
            "「見せ方・タイトル・切替」タブに未反映の変更があります。",
            [$"「反映して続ける」：変更を反映してから{actionLabel}します。",
             $"「反映せずに続ける」：反映済みの内容のまま{actionLabel}します。"],
            "question",
            [new("キャンセル", MessageBoxResult.Cancel, "GhostButton"),
             new("反映せずに続ける", MessageBoxResult.No, "Button"),
             new("反映して続ける", MessageBoxResult.Yes, "Primary")],
            cancelResult: MessageBoxResult.Cancel, focusResult: MessageBoxResult.Yes));
        if (answer == MessageBoxResult.Cancel)
        {
            return false;
        }
        if (answer == MessageBoxResult.No)
        {
            return true;
        }
        return await SaveVideoEditSettingsCoreAsync();
    }

    private static void ApplySlidePreviewStyle(
        Border card, TextBlock titleBlock, Border bar, TextBlock subtitleBlock,
        string title, string subtitle, string theme)
    {
        (Color bg, Color titleColor, Color subColor, Color barColor) = theme switch
        {
            "Warm" => (Color.FromRgb(0xF5, 0xEF, 0xE3), Color.FromRgb(0x26, 0x24, 0x20),
                Color.FromRgb(0x62, 0x5A, 0x50), Color.FromRgb(0x4B, 0x7A, 0x5E)),
            "Forest" => (Color.FromRgb(0x1E, 0x33, 0x27), Color.FromRgb(0xF7, 0xFA, 0xF8),
                Color.FromRgb(0xB8, 0xCE, 0xC0), Color.FromRgb(0x86, 0xB8, 0x98)),
            "PhotoBlur" => (Color.FromRgb(0x2B, 0x36, 0x3F), Color.FromRgb(0xFF, 0xFF, 0xFF),
                Color.FromRgb(0xE0, 0xE6, 0xE3), Color.FromRgb(0xA4, 0xD6, 0xB4)),
            _ => (Color.FromRgb(0x18, 0x1D, 0x20), Color.FromRgb(0xF8, 0xF6, 0xF2),
                Color.FromRgb(0xC5, 0xCC, 0xC8), Color.FromRgb(0x7F, 0xA8, 0x8C))
        };
        card.Background = new SolidColorBrush(bg);
        titleBlock.Foreground = new SolidColorBrush(titleColor);
        subtitleBlock.Foreground = new SolidColorBrush(subColor);
        bar.Background = new SolidColorBrush(barColor);
        titleBlock.Text = string.IsNullOrWhiteSpace(title) ? "タイトルを入力" : title.Trim();
        subtitleBlock.Text = subtitle.Trim();
        subtitleBlock.Visibility = string.IsNullOrWhiteSpace(subtitle) ? Visibility.Collapsed : Visibility.Visible;
    }

    private void UpdateEditorDurationSummary()
    {
        if (EditorTotalDurationText is null || EditorPhotoDurationBox is null ||
            OpeningSlideCheck is null || OpeningDurationBox is null ||
            EndingSlideCheck is null || EndingDurationBox is null)
        {
            return;
        }
        int slots = _view?.Plan?.SlotCount ?? (int)(_view?.Project.Settings.Target ?? 0);
        if (!DurationFormatting.TryParseSecondsToMs(EditorPhotoDurationBox.Text, BgmPlanner.MinPhotoDurationMs, BgmPlanner.MaxPhotoDurationMs, out uint photoMs))
        {
            EditorTotalDurationText.Text = "1枚の表示秒数は 0.5〜10.0 秒（0.1秒刻み）で入力してください";
            EditorTotalDurationText.Foreground = (Brush)FindResource("WarningInk");
            return;
        }
        uint openingMs = 0;
        if (OpeningSlideCheck.IsChecked == true)
        {
            if (!DurationFormatting.TryParseSecondsToMs(OpeningDurationBox.Text, 1000, 10_000, out openingMs))
            {
                EditorTotalDurationText.Text = "オープニング秒数は 1.0〜10.0 秒で入力してください";
                EditorTotalDurationText.Foreground = (Brush)FindResource("WarningInk");
                return;
            }
        }
        uint endingMs = 0;
        if (EndingSlideCheck.IsChecked == true)
        {
            if (!DurationFormatting.TryParseSecondsToMs(EndingDurationBox.Text, 1000, 10_000, out endingMs))
            {
                EditorTotalDurationText.Text = "エンディング秒数は 1.0〜10.0 秒で入力してください";
                EditorTotalDurationText.Foreground = (Brush)FindResource("WarningInk");
                return;
            }
        }
        if (!DurationFormatting.TryParseSecondsToMs(ChapterDurationBox.Text, 1000, 10_000, out uint chapterMs))
        {
            EditorTotalDurationText.Text = "区切りの表示秒数は 1.0〜10.0 秒で入力してください";
            EditorTotalDurationText.Foreground = (Brush)FindResource("WarningInk");
            return;
        }
        // The number of dividers is known only for the saved mode; a new mode is counted after saving.
        bool chapterModeSaved = ChapterModeCodeFromIndex(ChapterModeCombo.SelectedIndex) == _view?.Project.Settings.ChapterMode;
        int chapters = chapterModeSaved ? _view?.Plan?.ChapterCount ?? 0 : 0;
        ulong totalMs = (ulong)openingMs + (ulong)Math.Max(0, slots) * photoMs + (ulong)chapters * chapterMs + endingMs;
        string summary = $"合計：{DurationFormatting.Span(totalMs)}（写真 {slots} 枚 × {DurationFormatting.Seconds(photoMs)}";
        if (openingMs > 0 || endingMs > 0)
        {
            summary += $" ＋ スライド {DurationFormatting.Seconds(openingMs + endingMs)}";
        }
        if (chapters > 0)
        {
            summary += $" ＋ 区切り {chapters} 枚 × {DurationFormatting.Seconds(chapterMs)}";
        }
        summary += "）";
        if (!chapterModeSaved && ChapterModeCombo.SelectedIndex > 0)
        {
            summary += " ※ 区切りの枚数は反映後に計算します";
        }
        if (totalMs > BgmPlanner.MaxExportDurationMs)
        {
            EditorTotalDurationText.Text = summary + " ※ 上限10分超過";
            EditorTotalDurationText.Foreground = (Brush)FindResource("WarningInk");
        }
        else
        {
            EditorTotalDurationText.Text = summary;
            EditorTotalDurationText.Foreground = (Brush)FindResource("Moss");
        }
    }

    private void VideoEditorFieldChanged(object sender, RoutedEventArgs args)
    {
        if (_loaded && !_fillingEditor)
        {
            UpdateVideoEditorUi();
        }
    }

    private void VideoEditorTextChanged(object sender, TextChangedEventArgs args)
    {
        if (_loaded && !_fillingEditor)
        {
            UpdateVideoEditorUi();
        }
    }

    private void SettingsTimingChanged(object sender, TextChangedEventArgs args)
    {
        if (!_loaded || _fillingEditor || _syncingTiming)
        {
            return;
        }
        if (AutoMatchBgmCheck?.IsChecked == true && _musicInfo is not null)
        {
            ApplyBgmAutoCount();
        }
        UpdateDurationPreview();
    }

    private void PresetPhotoDur05(object sender, RoutedEventArgs args) => SetPhotoDurationText("0.5");
    private void PresetPhotoDur10(object sender, RoutedEventArgs args) => SetPhotoDurationText("1.0");
    private void PresetPhotoDur15(object sender, RoutedEventArgs args) => SetPhotoDurationText("1.5");
    private void PresetPhotoDur20(object sender, RoutedEventArgs args) => SetPhotoDurationText("2.0");
    private void PresetPhotoDur30(object sender, RoutedEventArgs args) => SetPhotoDurationText("3.0");

    private void SetPhotoDurationText(string value)
    {
        PhotoDurationBox.Text = value;
        if (AutoMatchBgmCheck.IsChecked == true && _musicInfo is not null)
        {
            ApplyBgmAutoCount();
        }
        UpdateDurationPreview();
    }

    private void PresetTrans03(object sender, RoutedEventArgs args) => TransitionDurationBox.Text = "0.3";
    private void PresetTrans05(object sender, RoutedEventArgs args) => TransitionDurationBox.Text = "0.5";
    private void PresetTrans08(object sender, RoutedEventArgs args) => TransitionDurationBox.Text = "0.8";
    private void PresetTrans10(object sender, RoutedEventArgs args) => TransitionDurationBox.Text = "1.0";

    private void ApplyStylePresetStandard(object sender, RoutedEventArgs args) => ApplyEditorStylePreset("Standard");
    private void ApplyStylePresetTravel(object sender, RoutedEventArgs args) => ApplyEditorStylePreset("Travel");
    private void ApplyStylePresetWarm(object sender, RoutedEventArgs args) => ApplyEditorStylePreset("WarmFamily");
    private void ApplyStylePresetSns(object sender, RoutedEventArgs args) => ApplyEditorStylePreset("SnsVertical");
    private void ApplyStylePresetAlbum(object sender, RoutedEventArgs args) => ApplyEditorStylePreset("AlbumPair");

    private void ApplyEditorStylePreset(string presetId)
    {
        if (_view?.Project.Settings is not { } current)
        {
            return;
        }
        ProjectSettings preview = StylePresets.Apply(current, presetId, includeOutput: false);
        FillVideoEditor(preview);
        string name = StylePresets.All.FirstOrDefault(p => p.Id == presetId)?.Name ?? presetId;
        ShowStatus($"雰囲気プリセット「{name}」をセットしました。必要に応じて微調整し、「編集内容を動画に反映する」で保存してください。");
    }

    private void FillOpeningWithProjectName(object sender, RoutedEventArgs args)
    {
        if (_view?.Project.Settings is { } settings)
        {
            OpeningTitleBox.Text = settings.Name;
        }
    }

    private void FillOpeningWithPeriod(object sender, RoutedEventArgs args)
    {
        if (_view?.Project.Settings is { } settings)
        {
            OpeningSubtitleBox.Text = settings.PeriodLabel;
        }
    }

    private void FillEndingThankYou(object sender, RoutedEventArgs args) => EndingTitleBox.Text = "Thank you!";
    private void FillEndingSeeYou(object sender, RoutedEventArgs args) => EndingTitleBox.Text = "また来年も行こうね";

    private void OpenVideoEditorTab(object sender, RoutedEventArgs args)
    {
        if (TimelineTabs is not null)
        {
            TimelineTabs.SelectedIndex = 1;
        }
    }

    private void AutoMatchBgmToggled(object sender, RoutedEventArgs args)
    {
        if (!_loaded || _fillingEditor)
        {
            return;
        }
        if (AutoMatchBgmCheck.IsChecked == true && _musicInfo is not null)
        {
            ApplyBgmAutoCount();
        }
        else
        {
            UpdateBgmMatchHint();
        }
        UpdateDurationPreview();
    }

    private void ApplyBgmAutoCount()
    {
        if (_musicInfo is null)
        {
            return;
        }
        uint photoMs = CurrentPhotoDurationMsOrDefault();
        uint openingMs = _view?.Project.Settings.OpeningMs ?? 0;
        uint endingMs = _view?.Project.Settings.EndingMs ?? 0;
        BgmCountPlan plan = BgmPlanner.Calculate(_musicInfo.DurationMs, photoMs, openingMs, endingMs);
        if (AutoMatchBgmCheck.IsChecked == true)
        {
            _syncingTiming = true;
            try
            {
                TargetCount.Text = plan.RecommendedCount.ToString(CultureInfo.InvariantCulture);
            }
            finally
            {
                _syncingTiming = false;
            }
        }
        UpdateBgmMatchHint(plan, photoMs);
    }

    private void UpdateBgmMatchHint(BgmCountPlan? calculated = null, uint? photoMsOverride = null)
    {
        if (BgmMatchHintText is null)
        {
            return;
        }
        if (_musicInfo is null)
        {
            BgmAutoPanel.Visibility = Visibility.Collapsed;
            return;
        }
        BgmAutoPanel.Visibility = Visibility.Visible;
        uint photoMs = photoMsOverride ?? CurrentPhotoDurationMsOrDefault();
        uint openingMs = _view?.Project.Settings.OpeningMs ?? 0;
        uint endingMs = _view?.Project.Settings.EndingMs ?? 0;
        BgmCountPlan plan = calculated ?? BgmPlanner.Calculate(_musicInfo.DurationMs, photoMs, openingMs, endingMs);

        if (plan.TooShortForSlides)
        {
            BgmMatchHintText.Text = $"前後スライドの合計が BGM（{DurationFormatting.Span(_musicInfo.DurationMs)}）以上のため、1 枚をおすすめします。";
            BgmMatchHintText.Foreground = (Brush)FindResource("WarningInk");
        }
        else if (plan.ClampedToMax)
        {
            BgmMatchHintText.Text = $"前後スライドを含めて10分以内に収まる目標は {plan.RecommendedCount} 枚です。";
            BgmMatchHintText.Foreground = (Brush)FindResource("WarningInk");
        }
        else if (AutoMatchBgmCheck.IsChecked == true)
        {
            string slideNote = (openingMs + endingMs) > 0
                ? $"（前後スライド {DurationFormatting.Seconds(openingMs + endingMs)} を除く）"
                : "";
            BgmMatchHintText.Text = $"BGM（{DurationFormatting.Span(_musicInfo.DurationMs)}）{slideNote} ÷ 1枚 {DurationFormatting.Seconds(photoMs)} → {plan.RecommendedCount} 枚に自動設定しました。";
            BgmMatchHintText.Foreground = (Brush)FindResource("Moss");
        }
        else
        {
            BgmMatchHintText.Text = $"BGM（{DurationFormatting.Span(_musicInfo.DurationMs)}）に合わせる場合の目安：{plan.RecommendedCount} 枚（手動指定中）";
            BgmMatchHintText.Foreground = (Brush)FindResource("Muted");
        }
    }

    private async Task InspectSelectedMusicAsync(string path)
    {
        MusicInfo info = await CallAsync<MusicInfo>("music_inspect", new { music_path = path });
        _music = path;
        _firstMusicInfo = info;
        _extraMusic.Clear();
        RecomputeMusicInfo();
        if (AutoMatchBgmCheck.IsChecked == true)
        {
            ApplyBgmAutoCount();
        }
        else
        {
            UpdateBgmMatchHint();
        }
        UpdateDurationPreview();
        _ = LoadBgmWaveformAsync();
        string fileName = Path.GetFileName(path);
        uint photoMs = CurrentPhotoDurationMsOrDefault();
        uint openingMs = _view?.Project.Settings.OpeningMs ?? 0;
        uint endingMs = _view?.Project.Settings.EndingMs ?? 0;
        BgmCountPlan plan = BgmPlanner.Calculate(info.DurationMs, photoMs, openingMs, endingMs);
        ShowStatus($"BGM「{fileName}」（{DurationFormatting.Span(info.DurationMs)}）を読み込みました。1枚 {DurationFormatting.Seconds(photoMs)} の目安は {plan.RecommendedCount} 枚です。");
        PersistCurrentProjectMusic();
    }

    private async void FitCountToBgmFromTimeline(object sender, RoutedEventArgs args)
    {
        if (_view?.Project is not { } project || _musicInfo is null)
        {
            return;
        }
        ProjectSettings current = project.Settings;
        BgmCountPlan plan = BgmPlanner.Calculate(
            _musicInfo.DurationMs, current.PhotoDurationMs, current.OpeningMs, current.EndingMs);
        ProjectSettings updated = current with { Target = plan.RecommendedCount };
        await RunAsync(async () =>
        {
            await PreparePeopleAsync(project);
            SetProject(await CallAsync<ProjectView>("project_settings", new
            {
                project_id = project.Project,
                expected_revision = project.Revision,
                settings = updated,
                reselect = true
            }));
            await LoadSlotsAsync(null, resetPager: true);
            ShowStatus($"BGM（{DurationFormatting.Span(_musicInfo.DurationMs)}）に合わせて目標枚数を {plan.RecommendedCount} 枚に更新し、写真を選び直しました。");
        });
    }

    private void SyncSelectedSlotCaption()
    {
        if (SlotCaptionBox is null)
        {
            return;
        }
        SelectionSlot? slot = CurrentSlot();
        SlotCaptionBox.Text = slot?.Caption ?? "";
        UpdateSlotEditorDrawerHeaders();
    }

    private async void SaveSlotCaption(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot() is not { } slot)
        {
            return;
        }
        string text = SlotCaptionBox.Text.Trim();
        if (text.Length > 80)
        {
            ShowStatus("写真の文字は80文字以内で入力してください。", warning: true);
            return;
        }
        await RunAsync(() => ApplyCoreAsync([Edits.Caption(slot.Selected, string.IsNullOrEmpty(text) ? null : text)], slot.Selected, slot.Slot));
    }

    private async void ClearSlotCaption(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot() is not { } slot || string.IsNullOrEmpty(slot.Caption))
        {
            return;
        }
        await RunAsync(() => ApplyCoreAsync([Edits.Caption(slot.Selected, null)], slot.Selected, slot.Slot));
    }

    private void SyncSelectedSlotAdjust()
    {
        if (SlotDurationBox is null)
        {
            return;
        }
        SelectionSlot? slot = CurrentSlot();
        SlotDurationBox.Text = slot?.DurationMs is uint ms ? FormatSecondsInput(ms) : "";
        if (SlotFocusLabel is not null)
        {
            SlotFocusLabel.Text = slot?.Focus is { } f
                ? $"X {f.X / 10}% ・ Y {f.Y / 10}%"
                : "自動";
        }
        if (SlotVideoAdjustPanel is not null)
        {
            SlotVideoAdjustPanel.Visibility = slot?.IsVideo == true ? Visibility.Visible : Visibility.Collapsed;
        }
        if (SlotVideoStartBox is not null)
        {
            SlotVideoStartBox.Text = slot?.VideoStartMs is uint vs
                ? (vs / 1000.0).ToString("0.#", CultureInfo.InvariantCulture)
                : "";
        }
        if (SlotVideoAudioCombo is not null)
        {
            SlotVideoAudioCombo.SelectedIndex = slot?.VideoAudio switch
            {
                true => 1,
                false => 2,
                null => 0
            };
        }
        UpdateSlotEditorDrawerHeaders();
    }

    private void PresetSlotDur10(object sender, RoutedEventArgs args) { if (SlotDurationBox is not null) SlotDurationBox.Text = "1.0"; }
    private void PresetSlotDur20(object sender, RoutedEventArgs args) { if (SlotDurationBox is not null) SlotDurationBox.Text = "2.0"; }
    private void PresetSlotDur30(object sender, RoutedEventArgs args) { if (SlotDurationBox is not null) SlotDurationBox.Text = "3.0"; }
    private void PresetSlotDur50(object sender, RoutedEventArgs args) { if (SlotDurationBox is not null) SlotDurationBox.Text = "5.0"; }

    private async void SaveSlotDuration(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot() is not { } slot)
        {
            return;
        }
        string raw = SlotDurationBox.Text.Trim();
        if (string.IsNullOrEmpty(raw))
        {
            await RunAsync(() => ApplyCoreAsync([Edits.DurationMs(slot.Selected, null)], slot.Selected, slot.Slot));
            return;
        }
        if (!DurationFormatting.TryParseSecondsToMs(raw, BgmPlanner.MinPhotoDurationMs, BgmPlanner.MaxPhotoDurationMs, out uint ms))
        {
            ShowStatus("個別の表示秒数は 0.5〜10.0 秒（0.1秒刻み）で入力してください。", warning: true);
            return;
        }
        await RunAsync(() => ApplyCoreAsync([Edits.DurationMs(slot.Selected, ms)], slot.Selected, slot.Slot));
    }

    private async void ResetSlotDuration(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot() is not { DurationMs: not null } slot)
        {
            return;
        }
        await RunAsync(() => ApplyCoreAsync([Edits.DurationMs(slot.Selected, null)], slot.Selected, slot.Slot));
    }

    private async void PresetSlotFocusTop(object sender, RoutedEventArgs args) => await ApplySlotFocusAsync(new FocusPoint(500, 200));
    private async void PresetSlotFocusCenter(object sender, RoutedEventArgs args) => await ApplySlotFocusAsync(new FocusPoint(500, 500));
    private async void PresetSlotFocusBottom(object sender, RoutedEventArgs args) => await ApplySlotFocusAsync(new FocusPoint(500, 800));
    private async void PresetSlotFocusLeft(object sender, RoutedEventArgs args) => await ApplySlotFocusAsync(new FocusPoint(200, 500));
    private async void PresetSlotFocusRight(object sender, RoutedEventArgs args) => await ApplySlotFocusAsync(new FocusPoint(800, 500));

    private async Task ApplySlotFocusAsync(FocusPoint point)
    {
        if (CurrentSlot() is not { } slot)
        {
            return;
        }
        await RunAsync(() => ApplyCoreAsync([Edits.Focus(slot.Selected, point)], slot.Selected, slot.Slot));
    }

    private async void ResetSlotFocus(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot() is not { Focus: not null } slot)
        {
            return;
        }
        await RunAsync(() => ApplyCoreAsync([Edits.Focus(slot.Selected, null)], slot.Selected, slot.Slot));
    }

    private async void SaveSlotVideo(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot() is not { IsVideo: true } slot)
        {
            return;
        }
        string raw = SlotVideoStartBox.Text.Trim();
        uint? startMs = null;
        if (!string.IsNullOrEmpty(raw))
        {
            if (!decimal.TryParse(raw, NumberStyles.Number, CultureInfo.InvariantCulture, out decimal sec)
                || sec < 0 || sec > 86400)
            {
                ShowStatus("動画の切り出し開始位置は 0 以上の秒数で入力してください。", warning: true);
                return;
            }
            startMs = (uint)Math.Round(sec * 1000m);
        }
        bool? audio = SlotVideoAudioCombo.SelectedIndex switch
        {
            1 => true,
            2 => false,
            _ => null
        };
        await RunAsync(() => ApplyCoreAsync(
            [Edits.VideoStartMs(slot.Selected, startMs), Edits.VideoAudio(slot.Selected, audio)],
            slot.Selected, slot.Slot));
    }

    private async void ResetSlotVideo(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot() is not { IsVideo: true } slot)
        {
            return;
        }
        await RunAsync(() => ApplyCoreAsync(
            [Edits.VideoStartMs(slot.Selected, null), Edits.VideoAudio(slot.Selected, null)],
            slot.Selected, slot.Slot));
    }

    private async void SaveVideoEditSettings(object sender, RoutedEventArgs args) =>
        await SaveVideoEditSettingsCoreAsync();

    private async Task<bool> SaveVideoEditSettingsCoreAsync()
    {
        if (_view?.Project is not { } project)
        {
            return false;
        }
        if (!DurationFormatting.TryParseSecondsToMs(EditorPhotoDurationBox.Text, BgmPlanner.MinPhotoDurationMs, BgmPlanner.MaxPhotoDurationMs, out uint photoMs))
        {
            ShowStatus("1枚の表示秒数は 0.5〜10.0 秒（0.1秒刻み）で入力してください。", warning: true);
            return false;
        }
        string transition = TransitionCodeFromIndex(TransitionCombo.SelectedIndex);
        if (!DurationFormatting.TryParseSecondsToMs(TransitionDurationBox.Text, 200, 1500, out uint transitionMs))
        {
            ShowStatus("切替の長さは 0.2〜1.5 秒（0.1秒刻み）で入力してください。", warning: true);
            return false;
        }

        TitleSlide? opening = null;
        if (OpeningSlideCheck.IsChecked == true)
        {
            string title = OpeningTitleBox.Text.Trim();
            string subtitle = OpeningSubtitleBox.Text.Trim();
            if (string.IsNullOrEmpty(title) || title.Length > 80)
            {
                ShowStatus("オープニングのタイトルを 1〜80 文字で入力してください。", warning: true);
                return false;
            }
            if (subtitle.Length > 120)
            {
                ShowStatus("オープニングのサブタイトルは 120 文字以内で入力してください。", warning: true);
                return false;
            }
            if (!DurationFormatting.TryParseSecondsToMs(OpeningDurationBox.Text, 1000, 10_000, out uint dur))
            {
                ShowStatus("オープニングの表示秒数は 1.0〜10.0 秒（0.1秒刻み）で入力してください。", warning: true);
                return false;
            }
            opening = new TitleSlide(title, subtitle, dur, ThemeCodeFromIndex(OpeningThemeCombo.SelectedIndex));
        }

        TitleSlide? ending = null;
        if (EndingSlideCheck.IsChecked == true)
        {
            string title = EndingTitleBox.Text.Trim();
            string subtitle = EndingSubtitleBox.Text.Trim();
            if (string.IsNullOrEmpty(title) || title.Length > 80)
            {
                ShowStatus("エンディングのタイトルを 1〜80 文字で入力してください。", warning: true);
                return false;
            }
            if (subtitle.Length > 120)
            {
                ShowStatus("エンディングのサブタイトルは 120 文字以内で入力してください。", warning: true);
                return false;
            }
            if (!DurationFormatting.TryParseSecondsToMs(EndingDurationBox.Text, 1000, 10_000, out uint dur))
            {
                ShowStatus("エンディングの表示秒数は 1.0〜10.0 秒（0.1秒刻み）で入力してください。", warning: true);
                return false;
            }
            ending = new TitleSlide(title, subtitle, dur, ThemeCodeFromIndex(EndingThemeCombo.SelectedIndex));
        }

        ChapterSettings? chapters = ReadChapterSettings(out bool chaptersValid);
        if (!chaptersValid)
        {
            return false;
        }

        ProjectSettings updated = project.Settings with
        {
            Chapters = chapters,
            PhotoDurationMs = photoMs,
            Transition = transition,
            TransitionDurationMs = transitionMs,
            ShowCaptureDate = ShowCaptureDateCheck.IsChecked == true,
            OpeningSlide = opening,
            EndingSlide = ending,
            PhotoFit = PhotoFitCodeFromIndex(PhotoFitCombo.SelectedIndex),
            Motion = KenBurnsCheck.IsChecked == true ? "KenBurns" : "None",
            BeatSync = BeatSyncCheck.IsChecked == true,
            ExportQuality = QualityCodeFromIndex(ExportQualityCombo.SelectedIndex),
            SmartCrop = SmartCropCheck?.IsChecked == true,
            VideoAudioMix = VideoAudioMixCheck?.IsChecked == true,
            PairPortraitPhotos = PairPortraitCheck?.IsChecked == true
        };
        bool hadPlan = _view.Plan is not null;
        bool saved = false;
        await RunAsync(async () =>
        {
            if (hadPlan)
            {
                await PreparePeopleAsync(project);
            }
            SetProject(await CallAsync<ProjectView>("project_settings", new
            {
                project_id = project.Project,
                expected_revision = project.Revision,
                settings = updated,
                reselect = hadPlan
            }));
            if (hadPlan)
            {
                await LoadSlotsAsync(null, resetPager: true);
            }
            saved = true;
            ShowStatus("動画の編集内容（写真の見せ方・表示秒数・切替・タイトル・区切りスライド）を反映しました！");
        });
        return saved;
    }
}
