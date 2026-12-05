namespace Looment.Desktop;

/// One-click curated presentation presets usable from both Simple and Detailed modes.
internal static class StylePresets
{
    internal sealed record PresetInfo(string Id, string Name, string Summary);

    internal static readonly IReadOnlyList<PresetInfo> All =
    [
        new("Standard", "標準（バランス）", "1.5秒 ・ クロスフェード ・ ぼかし背景"),
        new("Travel", "旅のダイジェスト", "1.0秒 ・ スライド ・ 顔スマートクロップ ・ ズーム ・ ビート同期 ・ 何日目区切り"),
        new("WarmFamily", "しっとり家族記録", "2.5秒 ・ 黒フェード ・ ぼかし背景 ・ ズーム ・ 撮影日 ・ 動画音声ミックス"),
        new("SnsVertical", "SNS 縦動画", "縦長 9:16 ・ 0.8秒 ・ 画面いっぱい＋顔寄せ ・ ズーム ・ ビート同期"),
        new("AlbumPair", "アルバム風（2枚並べ）", "横長 16:9 ・ 2.0秒 ・ 縦写真2枚並べ ・ 撮影日 ・ 日付区切り")
    ];

    internal static ProjectSettings Apply(ProjectSettings current, string presetId, bool includeOutput = true)
    {
        return presetId switch
        {
            "Travel" => current with
            {
                PhotoDurationMs = 1000,
                Transition = "SlideLeft",
                TransitionDurationMs = 300,
                ShowCaptureDate = false,
                PhotoFit = "Fill",
                SmartCrop = true,
                Motion = "KenBurns",
                BeatSync = true,
                VideoAudioMix = false,
                PairPortraitPhotos = false,
                Chapters = new ChapterSettings("DayNumber", 2000, "PhotoBlur"),
                OpeningSlide = current.OpeningSlide is { } o
                    ? o with { Theme = "PhotoBlur" }
                    : new TitleSlide(current.Name, current.PeriodLabel, 3000, "PhotoBlur"),
                EndingSlide = current.EndingSlide is { } e
                    ? e with { Theme = "PhotoBlur" }
                    : current.EndingSlide
            },
            "WarmFamily" => current with
            {
                PhotoDurationMs = 2500,
                Transition = "FadeBlack",
                TransitionDurationMs = 800,
                ShowCaptureDate = true,
                PhotoFit = "BlurredBackground",
                SmartCrop = false,
                Motion = "KenBurns",
                BeatSync = false,
                VideoAudioMix = true,
                PairPortraitPhotos = false,
                Chapters = new ChapterSettings("Date", 2000, "Warm"),
                OpeningSlide = current.OpeningSlide is { } o
                    ? o with { Theme = "Warm" }
                    : new TitleSlide(current.Name, current.PeriodLabel, 3000, "Warm"),
                EndingSlide = current.EndingSlide is { } e
                    ? e with { Theme = "Warm" }
                    : new TitleSlide("Thank you!", "", 3000, "Warm")
            },
            "SnsVertical" => current with
            {
                Output = includeOutput ? "Portrait1080p" : current.Output,
                PhotoDurationMs = 800,
                Transition = "Crossfade",
                TransitionDurationMs = 200,
                ShowCaptureDate = false,
                PhotoFit = "Fill",
                SmartCrop = true,
                Motion = "KenBurns",
                BeatSync = true,
                VideoAudioMix = false,
                PairPortraitPhotos = false,
                Chapters = null,
                OpeningSlide = current.OpeningSlide is { } o
                    ? o with { Theme = "PhotoBlur" }
                    : current.OpeningSlide,
                EndingSlide = current.EndingSlide is { } e
                    ? e with { Theme = "PhotoBlur" }
                    : current.EndingSlide
            },
            "AlbumPair" => current with
            {
                Output = includeOutput ? "Landscape1080p" : current.Output,
                PhotoDurationMs = 2000,
                Transition = "Crossfade",
                TransitionDurationMs = 500,
                ShowCaptureDate = true,
                PhotoFit = "BlurredBackground",
                SmartCrop = false,
                Motion = "None",
                BeatSync = false,
                VideoAudioMix = false,
                PairPortraitPhotos = true,
                Chapters = new ChapterSettings("Date", 2000, "Forest"),
                OpeningSlide = current.OpeningSlide is { } o
                    ? o with { Theme = "Forest" }
                    : new TitleSlide(current.Name, current.PeriodLabel, 3000, "Forest"),
                EndingSlide = current.EndingSlide is { } e
                    ? e with { Theme = "Forest" }
                    : current.EndingSlide
            },
            _ => current with
            {
                PhotoDurationMs = 1500,
                Transition = "Crossfade",
                TransitionDurationMs = 500,
                ShowCaptureDate = false,
                PhotoFit = "BlurredBackground",
                SmartCrop = false,
                Motion = "None",
                BeatSync = false,
                VideoAudioMix = false,
                PairPortraitPhotos = false,
                Chapters = null,
                OpeningSlide = current.OpeningSlide is { } o
                    ? o with { Theme = "Dark" }
                    : current.OpeningSlide,
                EndingSlide = current.EndingSlide is { } e
                    ? e with { Theme = "Dark" }
                    : current.EndingSlide
            }
        };
    }
}
