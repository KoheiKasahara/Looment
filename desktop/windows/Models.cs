using System.Buffers.Binary;
using System.ComponentModel;
using System.Globalization;
using System.IO;
using System.Runtime.CompilerServices;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Windows.Media.Imaging;

namespace Looment.Desktop;

internal sealed record AssetKey(long MediaId, long RevisionId)
{
    internal string Label => $"写真 #{MediaId}";
}

// "day" is a wire field and an invalid date never enters an outbound edit.
internal sealed record WireDay(int Year, int Month, int Day)
{
    internal static WireDay From(DateTime value) => new(value.Year, value.Month, value.Day);
    internal static WireDay? From(DateTime? value) => value.HasValue ? From(value.Value) : null;
    internal DateTime ToDateTime() => new(Year, Month, Day);
    public override string ToString() => $"{Year}/{Month:00}/{Day:00}";
}

internal sealed record Capture(WireDay Day, int Millis, int? OffsetMinutes)
{
    internal string ShortLabel =>
        $"{Day} {TimeSpan.FromMilliseconds(Millis).ToString(@"hh\:mm", CultureInfo.InvariantCulture)}";

    internal string Label =>
        $"{Day}  {TimeSpan.FromMilliseconds(Millis).ToString(@"hh\:mm", CultureInfo.InvariantCulture)}"
        + (OffsetMinutes is int offset
            ? $"  UTC{(offset < 0 ? "−" : "+")}{Math.Abs(offset) / 60:00}:{Math.Abs(offset) % 60:00}"
            : "  時差不明");
}

internal sealed record TitleSlide(
    string Title, string Subtitle = "", uint DurationMs = 3000, string Theme = "Dark");

internal sealed record FocusPoint(ushort X, ushort Y);

internal sealed record MusicInfo(string Format, ulong DurationMs);

internal sealed record MusicWaveform(ulong DurationMs, List<byte> Peaks);

/// Divider slides between photos. `Mode` places them automatically by date;
/// dividers added on individual photos work in every mode.
internal sealed record ChapterSettings(string Mode = "None", uint DurationMs = 2000, string Theme = "Dark")
{
    internal const uint DefaultDurationMs = 2000;
}

/// The divider shown before a slot, as resolved by the host.
internal sealed record SlotChapter(string Title, string Subtitle = "", bool Auto = false);

/// Photo lengths (30 fps frames) with the cuts moved onto the BGM's beats.
internal sealed record BeatCuts(List<uint> PhotoFrames, uint? TempoBpm, uint OnBeat);

internal sealed record ProjectSettings(
    string Name, WireDay? First, WireDay? Last, uint Target, uint? PerMonth, uint? PerDay,
    uint? PerEvent, bool GroupBursts, string Output,
    uint PhotoDurationMs = 1000, string Transition = "None", uint TransitionDurationMs = 500,
    bool ShowCaptureDate = false, TitleSlide? OpeningSlide = null, TitleSlide? EndingSlide = null,
    string PhotoFit = "Letterbox", string Motion = "None",
    string SelectionStyle = "Balanced", bool PreferPeople = false,
    bool BeatSync = false, string ExportQuality = "Standard",
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] ChapterSettings? Chapters = null,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] List<string>? SourceIds = null,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)] bool SmartCrop = false,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)] bool VideoAudioMix = false,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)] bool PairPortraitPhotos = false)
{
    internal string PeriodLabel => (First, Last) switch
    {
        (null, null) => "全期間",
        (null, _) => $"{Last} まで",
        (_, null) => $"{First} から",
        _ => $"{First} 〜 {Last}"
    };
    internal uint OpeningMs => OpeningSlide?.DurationMs ?? 0;
    internal uint EndingMs => EndingSlide?.DurationMs ?? 0;
    internal uint ChapterMs => Chapters?.DurationMs ?? ChapterSettings.DefaultDurationMs;
    internal string ChapterMode => Chapters?.Mode ?? "None";
    internal ulong TotalDurationMs(int photoCount, int chapterCount = 0) =>
        OpeningMs + (ulong)Math.Max(0, photoCount) * PhotoDurationMs
        + (ulong)Math.Max(0, chapterCount) * ChapterMs + EndingMs;
}

internal sealed record ProjectInfo(long Project, long Revision, string Kind, ProjectSettings Settings,
    bool CanUndo, bool CanRedo)
{
    public string Name => Settings.Name;
    public string Range =>
        $"{Settings.PeriodLabel}　（目標 {Settings.Target} 枚・1枚 {DurationFormatting.Seconds(Settings.PhotoDurationMs)}・{DurationFormatting.Span(Settings.TotalDurationMs((int)Settings.Target))}）";
}

/// Length limits of the protocol's text fields. The host counts Unicode code
/// points; a UTF-16 length within the limit is always within it as well.
internal static class TextLimits
{
    internal const int ProjectName = 120;
    internal const int SlideTitle = 80;
    internal const int SlideSubtitle = 120;

    /// Shortens text to at most `maxLength` UTF-16 code units without
    /// splitting a surrogate pair (an emoji, for example).
    internal static string Clip(string text, int maxLength)
    {
        if (text.Length <= maxLength)
        {
            return text;
        }
        int end = Math.Max(0, maxLength);
        if (end > 0 && char.IsHighSurrogate(text[end - 1]))
        {
            end--;
        }
        return text[..end];
    }

    /// Appends `suffix`, shortening `text` so the result stays within `maxLength`.
    internal static string WithSuffix(string text, string suffix, int maxLength) =>
        Clip(text, maxLength - suffix.Length) + suffix;
}

internal static class DurationFormatting
{
    internal static string Seconds(uint ms) =>
        ms % 1000 == 0
            ? $"{ms / 1000}秒"
            : $"{ms / 1000.0:0.0}秒";

    internal static string Span(ulong ms)
    {
        if (ms < 60_000)
        {
            return ms % 1000 == 0
                ? $"約 {ms / 1000} 秒"
                : $"約 {ms / 1000.0:0.0} 秒";
        }
        ulong minutes = ms / 60_000;
        ulong remMs = ms % 60_000;
        if (remMs == 0)
        {
            return $"約 {minutes} 分";
        }
        return remMs % 1000 == 0
            ? $"約 {minutes} 分 {remMs / 1000} 秒"
            : $"約 {minutes} 分 {remMs / 1000.0:0.0} 秒";
    }

    internal static string Clock(ulong ms)
    {
        ulong totalSeconds = ms / 1000;
        ulong tenths = (ms % 1000) / 100;
        ulong minutes = totalSeconds / 60;
        ulong seconds = totalSeconds % 60;
        return tenths == 0
            ? $"{minutes}:{seconds:00}"
            : $"{minutes}:{seconds:00}.{tenths}";
    }

    // Playback position for the preview controls. Unlike Clock, the tenths digit is always
    // shown so the text keeps the same length while playing (no "0:04" -> "0:04.5" jumps).
    internal static string PlaybackClock(ulong ms)
    {
        ulong totalSeconds = ms / 1000;
        ulong tenths = (ms % 1000) / 100;
        return $"{totalSeconds / 60}:{totalSeconds % 60:00}.{tenths}";
    }

    internal static bool TryParseSecondsToMs(string text, uint minMs, uint maxMs, out uint ms)
    {
        ms = 0;
        string trimmed = text.Trim();
        if (!decimal.TryParse(trimmed, NumberStyles.Number, CultureInfo.InvariantCulture, out decimal seconds) &&
            !decimal.TryParse(trimmed, NumberStyles.Number, CultureInfo.CurrentCulture, out seconds))
        {
            return false;
        }
        if (seconds < minMs / 1000m || seconds > maxMs / 1000m)
        {
            return false;
        }
        decimal rawMs = seconds * 1000m;
        if (rawMs % 100m != 0)
        {
            return false;
        }
        ms = (uint)rawMs;
        return true;
    }
}

internal sealed record BgmCountPlan(
    uint RecommendedCount,
    bool ClampedToMax,
    bool TooShortForSlides);

internal static class BgmPlanner
{
    internal const uint MaxExportDurationMs = 600_000;
    internal const uint MinPhotoDurationMs = 500;
    internal const uint MaxPhotoDurationMs = 10_000;

    internal static BgmCountPlan Calculate(
        ulong bgmDurationMs, uint photoDurationMs, uint openingMs, uint endingMs)
    {
        photoDurationMs = Math.Clamp(photoDurationMs, MinPhotoDurationMs, MaxPhotoDurationMs);
        ulong slidesMs = (ulong)openingMs + endingMs;
        if (bgmDurationMs <= slidesMs)
        {
            return new(1, false, true);
        }
        ulong availableMs = Math.Min(bgmDurationMs, MaxExportDurationMs) - slidesMs;
        ulong rounded = Math.Max(1UL, (availableMs + photoDurationMs / 2) / photoDurationMs);
        ulong maxCount = (MaxExportDurationMs - slidesMs) / photoDurationMs;
        return new((uint)Math.Min(rounded, maxCount), bgmDurationMs > MaxExportDurationMs || rounded > maxCount, false);
    }
}

internal sealed record PlanInfo(long Project, long Revision, string Output, int SlotCount, int NoticeCount,
    int BlockingNotices, int UnresolvedDates, int Unavailable, int PendingFeatures, int Unfilled,
    ulong Comparisons, uint MaxComparisonsPerItem, ulong OmittedAnchors, int CappedItems, int ChapterCount = 0);

internal sealed record ProjectView(ProjectInfo Project, PlanInfo? Plan);
internal sealed record PeoplePreparation(int Processed, long? NextAfter, bool Available);
internal sealed record Hello(string Mode, bool CanExport);
internal sealed record Page<T>(List<T> Items, long? NextAfter);

internal sealed class PhotoPager
{
    private readonly Stack<(long? After, int FirstRow)> _back = new();
    private int _count;
    internal long? After { get; private set; }
    internal long? Next { get; private set; }
    private int _firstRow = 1;
    internal bool CanGoBack => _back.Count > 0;
    internal long? Previous => _back.Peek().After;
    internal string RangeLabel => _count == 0 ? ""
        : $"{_firstRow}〜{_firstRow + _count - 1}件目" + (Next is null ? "" : "（続きあり）");

    internal void Reset() => SetPage(null, null, 0);

    internal void SetPage(long? after, long? next, int count)
    {
        if (after is null)
        {
            _back.Clear();
            _firstRow = 1;
        }
        else if (_back.TryPeek(out var previous) && previous.After == after)
        {
            _firstRow = _back.Pop().FirstRow;
        }
        else if (After != after)
        {
            _back.Push((After, _firstRow));
            _firstRow += _count;
        }
        After = after;
        Next = next;
        _count = count;
    }
}

internal sealed record SourcePage(List<SourceRow> Items, string? NextAfter);
internal sealed record Quality(int Sharpness, int Exposure, int Resolution, int HighFrequency, int Motion = 0)
{
    public string Label => $"画質：鮮明さ {Sharpness / 10}% ・ 明るさ {Exposure / 10}% ・ 解像度 {Resolution / 10}%";
}

internal sealed record ManualProvenance(
    string? Decision, int? Order, bool CaptureOverridden, bool EventOverridden,
    bool BurstSeparated = false, bool CaptionOverridden = false, bool ChapterOverridden = false,
    bool DurationOverridden = false, bool FocusOverridden = false,
    bool VideoStartOverridden = false, bool VideoAudioOverridden = false);

/// Why an automatic choice stood out; absent in plans saved by earlier versions.
internal sealed record SlotDetail(
    uint GroupSize, int SimilarScenes, uint SceneChoices, bool AvoidedShake, bool People, bool NewPlace);

internal sealed record SelectionSlot(
    int Slot, AssetKey Selected, AssetKey Source, string Reason, ManualProvenance? Manual, Capture? Capture,
    JsonElement Event, AssetKey? BurstAnchor, Quality Quality, string? Caption = null, string? Format = null,
    SlotDetail? Detail = null, SlotChapter? Chapter = null, int ChaptersBefore = 0,
    uint? DurationMs = null, FocusPoint? Focus = null, uint? VideoStartMs = null, bool? VideoAudio = null,
    bool IsPortrait = false)
{
    internal bool IsVideo => Format == "video";
    internal bool ChapterOverridden => Manual?.ChapterOverridden == true;
    /// The user removed the automatic divider before this photo.
    internal bool ChapterHidden => ChapterOverridden && Chapter is null;
    /// Dividers that play before this photo starts, including its own.
    internal int ChaptersThrough => ChaptersBefore + (Chapter is null ? 0 : 1);
    public string Number => (Slot + 1).ToString("00", CultureInfo.InvariantCulture);
    public string Label => $"{Number}　{(IsVideo ? "動画 ・ " : "")}{Capture?.ShortLabel ?? Selected.Label}";
    public string Description => $"{Labels.Reason(Reason)} ・ {Capture?.ShortLabel ?? "撮影日時不明"}";
    /// Short, plain reasons for the choice ("連写 5 枚から1枚" ...), or "" when there is nothing to add.
    public string Insight => Labels.Insight(Reason, Detail);
}

internal sealed record BurstMember(int Index, AssetKey Asset, AssetKey Source, bool Selected, Quality Quality);

internal sealed record CatalogRow(
    long MediaId, long? RevisionId, bool Available, bool PendingAnalysis,
    bool ThumbnailReady, string Format, Capture? Capture, string? Reason,
    bool? Selected = null, int? Slot = null, string? ManualDecision = null, bool? HasManualEdit = null)
{
    internal AssetKey? Asset => RevisionId is long revision && revision > 0 ? new(MediaId, revision) : null;
    internal string Status => Available && ThumbnailReady ? "準備OK" : PendingAnalysis ? "読み込み待ち" : "利用できません";
}

internal sealed record SourceRow(string SourceId, string Kind, bool Available, string Guidance, ulong Observed,
    ulong Pending, ulong? Unsupported, ulong? Skipped, bool MetadataOnly = false, string? DisplayName = null,
    bool HasAnalyzedPhotos = false)
{
    public bool CanChooseForMovie { get; init; }
    public bool UsedByMovie { get; init; }
    public string Label => MetadataOnly
        ? (string.IsNullOrWhiteSpace(DisplayName) ? "登録した写真フォルダー" : DisplayName)
        : Labels.Source(Kind);
    public string Status =>
        $"{(Available ? "利用OK" : "接続待ち")} ・ {Observed:N0} 件" +
        (Pending > 0 ? $"（読み込み待ち {Pending:N0} 件）" : Observed > 0 ? "（準備完了）" : "（未読み込み）");
    public string Counts =>
        (Unsupported is > 0 || Skipped is > 0)
            ? $"非対応 {Labels.Count(Unsupported)} ・ 対象外 {Labels.Count(Skipped)}"
            : "写真（JPEG・PNG・HEIC）と動画（MP4・MOV）を読み取れます";
    public bool HasIssueCounts => Unsupported is > 0 || Skipped is > 0;
}

internal sealed record LocalSourcesState(string State, string? SourceId, List<string>? SourceIds = null, int MaxSources = 1)
{
    /// Every registered folder; older hosts only report one.
    internal IReadOnlyList<string> All => SourceIds ?? (SourceId is null ? [] : [SourceId]);
    internal bool CanAddMore => All.Count < Math.Max(1, MaxSources);
}
internal sealed record LocalSourceProposal(string ConfirmationId, string DisplayName, string Intent);
internal sealed record LocalSourceResult(string SourceId);
internal sealed record LocalSourceRemoved(bool Removed);
internal sealed record ProjectDeleted(bool Deleted);
internal sealed record PhotosExportReply(uint Copied);
internal sealed record CoverExportReply(int Width, int Height, string Format, ulong Bytes);
internal sealed record LocalSourceAnalysisProposal(string ConfirmationId, string SourceId, uint EligibleCount);

internal sealed record CaptureMetadata(
    string Provenance, Capture? WallTime, string? OffsetStatus,
    [property: JsonPropertyName("source_mtime_100ns")] ulong? SourceMtime);

internal sealed record SourceEntry(long LocationId, string SourceId, long? MediaId, long? RevisionId,
    string Format, string Status, string? Reason, CaptureMetadata Capture)
{
    public string Label => $"{Labels.Format(Format)} ・ {Labels.Entry(Status)}";
    public string Detail => $"{Capture.WallTime?.ShortLabel ?? "撮影日時不明"}（{Labels.TimeSource(Capture.Provenance)}）"
        + (Reason is null ? "" : $" ・ {Labels.Error(Reason)}");
}

internal sealed record NoticeEntry(int Index, Notice Notice)
{
    public string Label => $"{Notice.Target.Label}　{Notice.Label}";
}

internal sealed record Notice(AssetKey Target, JsonElement Kind, bool BlocksExport)
{
    internal string Name => Kind.ValueKind switch
    {
        JsonValueKind.String => Kind.GetString() ?? "",
        JsonValueKind.Object => Kind.EnumerateObject().Select(property => property.Name).FirstOrDefault() ?? "",
        _ => ""
    };
    internal string Label => Labels.Notice(Name);
}

internal sealed record EncoderInfo(string State, string? Code, bool Soundtrack, bool Extended = false);

// Start, volume, repeat and track crossfade of the BGM, sent with export_start.
internal sealed record MusicOptions(
    uint StartMs, ushort VolumePercent, bool LoopMusic,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)] uint CrossfadeMs = 0);
internal sealed record JobPage(List<JobInfo> Items, long? NextBefore);
internal sealed record ImportPreviewItem(int Position, long LocationId, string Bytes);
internal sealed record ImportPreviewPage(int Offset, int Total, List<ImportPreviewItem> Items);
internal sealed record JobInfo(string Kind, long JobId, string State, ulong Completed, ulong? Total, string? Code,
    string? Action = null, ImportPreviewPage? Preview = null)
{
    internal bool Valid => JobId > 0 && Kind is "scan" or "export" &&
        State is "queued" or "running" or "cancelling" or "succeeded" or "blocked" or "cancelled" or "failed" or "interrupted" &&
        (Action is null || (Kind == "scan" && Action == "image_analysis")) &&
        (Total is null || Completed <= Total);
    internal bool Running => State is "queued" or "running" or "cancelling";
    internal bool Retryable => Action is null && State is "blocked" or "cancelled" or "failed" or "interrupted";
    internal string Label => $"{(Action == "image_analysis" ? "画像解析" : Kind == "scan" ? "写真一覧の読み込み" : "MP4 書き出し")} #{JobId}";
    public string HistoryLabel => $"{Label}　{Labels.Job(State)}";
}

internal sealed record PreviewFrameRequest(
    AssetKey Asset, string Output, string PhotoFit, string View,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] FocusPoint? Focus = null,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)] bool SmartCrop = false);

internal sealed record PreviewFrameReply(AssetKey Asset, string Mime, int Width, int Height, string Bytes)
{
    internal BitmapSource Decode(AssetKey expected, bool detail = false)
    {
        int edge = detail ? 3200 : 1600;
        if (Asset != expected || Mime != "image/jpeg" || Width < 1 || Width > edge || Height < 1 || Height > edge ||
            Bytes.Length > (detail ? 6_000_000 : 1_000_000))
        {
            throw new HostFault("preview_invalid");
        }
        try
        {
            byte[] jpeg = Convert.FromBase64String(Bytes);
            if (jpeg.Length < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8)
            {
                throw new HostFault("preview_invalid");
            }
            using var stream = new MemoryStream(jpeg, writable: false);
            var decoder = new JpegBitmapDecoder(stream, BitmapCreateOptions.IgnoreColorProfile, BitmapCacheOption.OnLoad);
            BitmapSource image = decoder.Frames[0];
            if (image.PixelWidth != Width || image.PixelHeight != Height)
            {
                throw new HostFault("preview_invalid");
            }
            image.Freeze();
            return image;
        }
        catch (Exception error) when (error is FormatException or FileFormatException or NotSupportedException or ArgumentException)
        {
            throw new HostFault("preview_invalid");
        }
    }
}

internal sealed record ThumbnailReply(AssetKey Asset, string Mime, int Width, int Height, string Bytes)
{
    internal BitmapSource Decode(AssetKey expected)
    {
        if (Asset != expected || Mime != "image/png")
        {
            throw new HostFault("thumbnail_invalid");
        }
        return DecodePng(Bytes, Protocol.ThumbnailBytes, 256, Width, Height);
    }

    internal static BitmapSource DecodePng(string bytes, int maxBytes, int maxSide,
        int? expectedWidth = null, int? expectedHeight = null)
    {
        if (bytes.Length > ((maxBytes + 2) / 3) * 4)
            throw new HostFault("thumbnail_invalid");
        try
        {
            byte[] png = Convert.FromBase64String(bytes);
            ReadOnlySpan<byte> signature = [137, 80, 78, 71, 13, 10, 26, 10];
            if (png.Length < 33 || png.Length > maxBytes || !png.AsSpan().StartsWith(signature) ||
                !png.AsSpan(12, 4).SequenceEqual("IHDR"u8))
                throw new HostFault("thumbnail_invalid");
            int width = BinaryPrimitives.ReadInt32BigEndian(png.AsSpan(16, 4));
            int height = BinaryPrimitives.ReadInt32BigEndian(png.AsSpan(20, 4));
            if (width < 1 || width > maxSide || height < 1 || height > maxSide ||
                (expectedWidth.HasValue && expectedWidth != width) || (expectedHeight.HasValue && expectedHeight != height))
            {
                throw new HostFault("thumbnail_invalid");
            }
            using var stream = new MemoryStream(png, writable: false);
            var decoder = new PngBitmapDecoder(stream, BitmapCreateOptions.IgnoreColorProfile, BitmapCacheOption.OnLoad);
            BitmapSource image = decoder.Frames[0];
            if (image.PixelWidth != width || image.PixelHeight != height)
            {
                throw new HostFault("thumbnail_invalid");
            }
            image.Freeze();
            return image;
        }
        catch (Exception error) when (error is FormatException or FileFormatException or NotSupportedException or ArgumentException)
        {
            throw new HostFault("thumbnail_invalid");
        }
    }
}

internal sealed class PhotoCard(
    AssetKey? asset, AssetKey? thumbnailKey, string label, string description,
    bool selected = false, Quality? quality = null, int? selectionSlot = null,
    string? cardTitle = null, string? cardSubtitle = null, string? badgeText = null,
    bool excluded = false, bool hasSelectionState = false, bool? hasManualEdit = null, bool isVideo = false,
    string? insight = null, string? chapterText = null, string? captionText = null) : INotifyPropertyChanged
{
    private BitmapSource? _thumbnail;
    internal AssetKey? Asset { get; } = asset;
    internal AssetKey? ThumbnailKey { get; } = thumbnailKey;
    internal Quality? Quality { get; } = quality;
    internal bool Selected { get; } = selected;
    internal bool Excluded { get; } = excluded;
    internal bool HasSelectionState { get; } = hasSelectionState;
    internal bool? HasManualEdit { get; } = hasManualEdit;
    internal int? SelectionSlot { get; } = selectionSlot;
    public string Label { get; } = label;
    public string Description { get; } = description;
    public string CardTitle { get; } = cardTitle ?? label;
    public string CardSubtitle { get; } = cardSubtitle ?? description;
    public bool HasSubtitle => !string.IsNullOrEmpty(CardSubtitle);
    public string BadgeText { get; } = badgeText ?? "";
    public bool HasBadge => !string.IsNullOrEmpty(BadgeText);
    public string Insight { get; } = insight ?? "";
    public bool HasInsight => !string.IsNullOrEmpty(Insight);
    public bool IsSelectedBadge => Selected;
    public bool IsExcludedBadge => Excluded;
    public bool IsUnselectedDim => HasSelectionState && !Selected;
    public bool IsVideo { get; } = isVideo;
    /// A divider shown before this photo in the play order.
    public string ChapterText { get; } = chapterText ?? "";
    public bool HasChapter => !string.IsNullOrEmpty(ChapterText);
    public string CaptionText { get; } = captionText ?? "";
    public bool HasCaption => !string.IsNullOrEmpty(CaptionText);
    public BitmapSource? Thumbnail
    {
        get => _thumbnail;
        set
        {
            if (_thumbnail != value)
            {
                _thumbnail = value;
                Changed();
            }
        }
    }

    public event PropertyChangedEventHandler? PropertyChanged;
    private void Changed([CallerMemberName] string? name = null) =>
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}

internal static class Edits
{
    internal static object Media(AssetKey asset, string action, object? value) =>
        new Dictionary<string, object> { ["Media"] = new { @base = asset, change = new Dictionary<string, object?> { [action] = value } } };

    internal static object Clear(AssetKey asset) => new Dictionary<string, object> { ["Media"] = new { @base = asset, change = "Clear" } };

    internal static object SplitBurst(AssetKey anchor, AssetKey member) =>
        new Dictionary<string, object> { ["SplitBurst"] = new { anchor, member } };

    internal static object[] Replace(SelectionSlot oldSlot, AssetKey replacement) =>
        [Media(oldSlot.Selected, "Decision", "Exclude"), Media(replacement, "Decision", "Include"),
            Media(replacement, "Order", oldSlot.Slot)];

    internal static object[] Move(SelectionSlot slot, SelectionSlot other) =>
        [Media(slot.Selected, "Order", other.Slot), Media(other.Selected, "Order", slot.Slot)];

    internal static object Caption(AssetKey asset, string? caption) =>
        Media(asset, "Caption", string.IsNullOrWhiteSpace(caption) ? null : caption.Trim());

    /// A divider with this text before the photo, replacing any automatic one.
    internal static object Chapter(AssetKey asset, string title, string subtitle) =>
        Media(asset, "Chapter", new Dictionary<string, object>
        {
            ["Title"] = new { title = title.Trim(), subtitle = subtitle.Trim() }
        });

    /// No divider before the photo, even where the automatic rule would add one.
    internal static object HideChapter(AssetKey asset) => Media(asset, "Chapter", "Hidden");

    /// Follow the automatic rule again.
    internal static object AutoChapter(AssetKey asset) => Media(asset, "Chapter", null);

    internal static object DurationMs(AssetKey asset, uint? durationMs) => Media(asset, "DurationMs", durationMs);

    internal static object Focus(AssetKey asset, FocusPoint? focus) => Media(asset, "Focus", focus);

    internal static object VideoStartMs(AssetKey asset, uint? startMs) => Media(asset, "VideoStartMs", startMs);

    internal static object VideoAudio(AssetKey asset, bool? enabled) => Media(asset, "VideoAudio", enabled);
}
