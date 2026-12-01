using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace Looment.Desktop;

/// Chapter dividers: title slides between photos, placed automatically by
/// date and editable on each photo of the play order.
public partial class MainWindow
{
    private static readonly string[] WeekdayNames = ["日", "月", "火", "水", "木", "金", "土"];

    private static string ChapterModeCodeFromIndex(int index) => index switch
    {
        1 => "Date",
        2 => "DayNumber",
        3 => "Month",
        _ => "None"
    };

    private static int ChapterModeIndexFromCode(string code) => code switch
    {
        "Date" => 1,
        "DayNumber" => 2,
        "Month" => 3,
        _ => 0
    };

    private static string ChapterModeHintFor(string mode) => mode switch
    {
        "Date" => "撮影日が 2 日以上にわたるとき、日付が変わる最初の写真の前に入ります。旅行や数日間のイベント向き。",
        "DayNumber" => "いちばん早い撮影日を「1日目」として数えます。旅のしおりのような見せ方に。",
        "Month" => "月が変わる最初の写真の前に入ります。1 年の振り返りなど、長い期間におすすめ。",
        _ => "自動では入れません。区切りは「再生順・写真文字」タブで、選んだ写真の前に入れられます。"
    };

    private static (string Title, string Subtitle) ChapterSampleFor(string mode) => mode switch
    {
        "DayNumber" => ("2日目", "8月13日（木）"),
        "Month" => ("8月", "2026年"),
        "Date" => ("8月12日", "2026年・水曜日"),
        _ => ("午後は海へ", "")
    };

    /// "8月12日" and "2026年・水曜日" for a capture day, matching the host's automatic text.
    private static (string Title, string Subtitle)? ChapterTextForDay(WireDay day)
    {
        try
        {
            var date = new DateTime(day.Year, day.Month, day.Day, 0, 0, 0, DateTimeKind.Unspecified);
            return ($"{day.Month}月{day.Day}日", $"{day.Year}年・{WeekdayNames[(int)date.DayOfWeek]}曜日");
        }
        catch (ArgumentOutOfRangeException)
        {
            return null;
        }
    }

    internal static string ChapterBandText(SlotChapter chapter) =>
        $"区切り「{chapter.Title}」" + (string.IsNullOrWhiteSpace(chapter.Subtitle) ? "" : $"　{chapter.Subtitle}")
        + (chapter.Auto ? "（自動）" : "");

    /// Start of the photo in the movie, after the opening, earlier photos and every divider up to its own.
    private static ulong SlotStartMs(ProjectSettings settings, SelectionSlot slot) =>
        settings.OpeningMs + (ulong)slot.Slot * settings.PhotoDurationMs + (ulong)slot.ChaptersThrough * settings.ChapterMs;

    private void FillChapterEditor(ProjectSettings settings)
    {
        ChapterSettings chapters = settings.Chapters ?? new ChapterSettings();
        ChapterModeCombo.SelectedIndex = ChapterModeIndexFromCode(chapters.Mode);
        ChapterDurationBox.Text = FormatSecondsInput(chapters.DurationMs);
        ChapterThemeCombo.SelectedIndex = ThemeIndexFromCode(chapters.Theme);
    }

    private void UpdateChapterEditorUi()
    {
        if (ChapterModeCombo is null || ChapterPreviewCard is null)
        {
            return;
        }
        string mode = ChapterModeCodeFromIndex(ChapterModeCombo.SelectedIndex);
        if (_view is { Plan: { } plan, Project.Settings: { } saved } && mode == saved.ChapterMode)
        {
            ChapterModeHint.Text = plan.ChapterCount > 0
                ? $"現在の再生順の区切り：{plan.ChapterCount} 枚（手動分を含む）"
                : "現在の再生順に区切りはありません";
            ChapterModeHint.Visibility = Visibility.Visible;
        }
        else
        {
            ChapterModeHint.Text = "";
            ChapterModeHint.Visibility = Visibility.Collapsed;
        }
        (string title, string subtitle) = FirstChapterOnPage(mode) ?? ChapterSampleFor(mode);
        ApplySlidePreviewStyle(ChapterPreviewCard, ChapterPreviewTitle, ChapterPreviewBar, ChapterPreviewSubtitle,
            title, subtitle, ThemeCodeFromIndex(ChapterThemeCombo.SelectedIndex));
        SizeSlidePreview(ChapterPreviewCard);
    }

    /// Show a real divider from the loaded page when its mode is the saved one.
    private (string, string)? FirstChapterOnPage(string mode)
    {
        if (_view?.Project.Settings.ChapterMode != mode)
        {
            return null;
        }
        return _slots.FirstOrDefault(slot => slot.Chapter is not null)?.Chapter is { } chapter
            ? (chapter.Title, chapter.Subtitle)
            : null;
    }

    private bool HasUnsavedChapterEdits(ProjectSettings settings)
    {
        ChapterSettings saved = settings.Chapters ?? new ChapterSettings();
        return ChapterModeCodeFromIndex(ChapterModeCombo.SelectedIndex) != saved.Mode ||
            ChapterDurationBox.Text.Trim() != FormatSecondsInput(saved.DurationMs) ||
            ThemeCodeFromIndex(ChapterThemeCombo.SelectedIndex) != saved.Theme;
    }

    /// Reads the chapter card. Null means the input is invalid (already reported).
    private ChapterSettings? ReadChapterSettings(out bool valid)
    {
        valid = false;
        if (!DurationFormatting.TryParseSecondsToMs(ChapterDurationBox.Text, 1000, 10_000, out uint ms))
        {
            ShowStatus("区切りの表示秒数は 1.0〜10.0 秒（0.1秒刻み）で入力してください。", warning: true);
            return null;
        }
        valid = true;
        var chapters = new ChapterSettings(
            ChapterModeCodeFromIndex(ChapterModeCombo.SelectedIndex), ms, ThemeCodeFromIndex(ChapterThemeCombo.SelectedIndex));
        // The host omits default chapter settings, so keep the stored form identical.
        return chapters == new ChapterSettings() ? null : chapters;
    }

    private void SyncSelectedSlotChapter()
    {
        if (ChapterTitleBox is null)
        {
            return;
        }
        SelectionSlot? slot = CurrentSlot();
        _fillingChapter = true;
        try
        {
            ChapterTitleBox.Text = slot?.Chapter?.Title ?? "";
            ChapterSubtitleBox.Text = slot?.Chapter?.Subtitle ?? "";
        }
        finally
        {
            _fillingChapter = false;
        }
        UpdateChapterControls();
    }

    private bool _fillingChapter;

    private void ChapterTextChanged(object sender, TextChangedEventArgs args)
    {
        if (_loaded && !_fillingChapter)
        {
            UpdateChapterControls();
        }
    }

    private void UpdateChapterControls()
    {
        if (ChapterStatusText is null || SaveChapterButton is null)
        {
            return;
        }
        SelectionSlot? slot = CurrentSlot();
        bool project = _view?.Project is not null && !_busy;
        if (slot is null)
        {
            ChapterStatusText.Text = "写真を選ぶと直前に区切りを入れられます";
            ChapterStatusText.Foreground = (Brush)FindResource("Muted");
        }
        else if (slot.Chapter is { Auto: true } auto)
        {
            ChapterStatusText.Text = $"自動区切り「{auto.Title}」（編集して上書き可）";
            ChapterStatusText.Foreground = (Brush)FindResource("Moss");
        }
        else if (slot.Chapter is { } manual)
        {
            ChapterStatusText.Text = $"手動区切り「{manual.Title}」";
            ChapterStatusText.Foreground = (Brush)FindResource("Moss");
        }
        else if (slot.ChapterHidden)
        {
            ChapterStatusText.Text = "自動の区切りを非表示中";
            ChapterStatusText.Foreground = (Brush)FindResource("Muted");
        }
        else
        {
            ChapterStatusText.Text = "区切りなし";
            ChapterStatusText.Foreground = (Brush)FindResource("Muted");
        }

        string title = ChapterTitleBox.Text.Trim();
        string subtitle = ChapterSubtitleBox.Text.Trim();
        bool changed = slot is not null &&
            (slot.Chapter is null || slot.Chapter.Auto || title != slot.Chapter.Title || subtitle != slot.Chapter.Subtitle);
        SaveChapterButton.Content = slot?.Chapter is null ? "前に区切りを入れる" : "区切りの文字を保存";
        ChapterTitleBox.IsEnabled = ChapterSubtitleBox.IsEnabled = project && slot is not null;
        FillChapterDateButton.IsEnabled = project && slot?.Capture is not null;
        SaveChapterButton.IsEnabled = project && changed && title.Length is > 0 and <= 80 && subtitle.Length <= 120;
        RemoveChapterButton.IsEnabled = project && slot?.Chapter is not null;
        AutoChapterButton.IsEnabled = project && slot?.ChapterOverridden == true;
        UpdateSlotEditorDrawerHeaders();
    }

    private void FillChapterWithDate(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot()?.Capture?.Day is { } day && ChapterTextForDay(day) is { } text)
        {
            ChapterTitleBox.Text = text.Title;
            ChapterSubtitleBox.Text = text.Subtitle;
            ChapterTitleBox.Focus();
            ChapterTitleBox.SelectAll();
        }
    }

    private async void SaveSlotChapter(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot() is not { } slot)
        {
            return;
        }
        string title = ChapterTitleBox.Text.Trim();
        string subtitle = ChapterSubtitleBox.Text.Trim();
        if (title.Length is 0 or > 80)
        {
            ShowStatus("区切りのタイトルを 1〜80 文字で入力してください。", warning: true);
            return;
        }
        if (subtitle.Length > 120)
        {
            ShowStatus("区切りのサブタイトルは 120 文字以内で入力してください。", warning: true);
            return;
        }
        await RunAsync(() => ApplyCoreAsync([Edits.Chapter(slot.Selected, title, subtitle)], slot.Selected, slot.Slot));
    }

    private async void RemoveSlotChapter(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot() is not { Chapter: { } chapter } slot)
        {
            return;
        }
        // A manual divider where no automatic one could appear is simply cleared;
        // otherwise mark the spot so the automatic rule does not bring it back.
        bool automaticPossible = chapter.Auto || _view?.Project.Settings.ChapterMode != "None";
        object edit = automaticPossible ? Edits.HideChapter(slot.Selected) : Edits.AutoChapter(slot.Selected);
        await RunAsync(() => ApplyCoreAsync([edit], slot.Selected, slot.Slot));
    }

    private async void ResetSlotChapter(object sender, RoutedEventArgs args)
    {
        if (CurrentSlot() is not { ChapterOverridden: true } slot)
        {
            return;
        }
        await RunAsync(() => ApplyCoreAsync([Edits.AutoChapter(slot.Selected)], slot.Selected, slot.Slot));
    }

    private string ChapterSummary(ProjectSettings settings, PlanInfo? plan)
    {
        string mode = settings.ChapterMode switch
        {
            "Date" => "日付ごと",
            "DayNumber" => "何日目",
            "Month" => "月ごと",
            _ => ""
        };
        int count = plan?.ChapterCount ?? 0;
        if (mode.Length == 0 && count == 0)
        {
            return "";
        }
        string label = mode.Length > 0 ? $"区切り：{mode}" : "区切り";
        return count > 0
            ? $"{label} {count} 枚 ({DurationFormatting.Seconds(settings.ChapterMs)})"
            : label;
    }
}
