using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;
using Looment.NativePreview;

namespace Looment.Desktop;

internal sealed record SavedProjectMusic(
    [property: JsonPropertyName("tracks")] List<string>? Tracks = null,
    [property: JsonPropertyName("start_ms")] uint StartMs = 0,
    [property: JsonPropertyName("volume_percent")] ushort VolumePercent = 100,
    [property: JsonPropertyName("loop_music")] bool LoopMusic = false,
    [property: JsonPropertyName("crossfade_ms")] uint CrossfadeMs = 0);

internal sealed record SavedProjectTemplate(
    [property: JsonPropertyName("target")] uint Target = 30,
    [property: JsonPropertyName("output")] string Output = "Landscape1080p",
    [property: JsonPropertyName("photo_duration_ms")] uint PhotoDurationMs = 1000,
    [property: JsonPropertyName("group_bursts")] bool GroupBursts = true,
    [property: JsonPropertyName("selection_style")] string SelectionStyle = "Balanced",
    [property: JsonPropertyName("prefer_people")] bool PreferPeople = false,
    [property: JsonPropertyName("transition")] string Transition = "None",
    [property: JsonPropertyName("transition_duration_ms")] uint TransitionDurationMs = 500,
    [property: JsonPropertyName("show_capture_date")] bool ShowCaptureDate = false,
    [property: JsonPropertyName("photo_fit")] string PhotoFit = "Letterbox",
    [property: JsonPropertyName("motion")] string Motion = "None",
    [property: JsonPropertyName("chapters")] ChapterSettings? Chapters = null,
    [property: JsonPropertyName("beat_sync")] bool BeatSync = false,
    [property: JsonPropertyName("export_quality")] string ExportQuality = "Standard",
    [property: JsonPropertyName("smart_crop")] bool SmartCrop = false,
    [property: JsonPropertyName("video_audio_mix")] bool VideoAudioMix = false,
    [property: JsonPropertyName("pair_portrait_photos")] bool PairPortraitPhotos = false,
    [property: JsonPropertyName("opening_slide")] TitleSlide? OpeningSlide = null,
    [property: JsonPropertyName("ending_slide")] TitleSlide? EndingSlide = null,
    [property: JsonPropertyName("music")] SavedProjectMusic? Music = null)
{
    internal static SavedProjectTemplate From(ProjectSettings settings, SavedProjectMusic? music) =>
        new(
            Target: settings.Target,
            Output: settings.Output,
            PhotoDurationMs: settings.PhotoDurationMs,
            GroupBursts: settings.GroupBursts,
            SelectionStyle: settings.SelectionStyle,
            PreferPeople: settings.PreferPeople,
            Transition: settings.Transition,
            TransitionDurationMs: settings.TransitionDurationMs,
            ShowCaptureDate: settings.ShowCaptureDate,
            PhotoFit: settings.PhotoFit,
            Motion: settings.Motion,
            Chapters: settings.Chapters,
            BeatSync: settings.BeatSync,
            ExportQuality: settings.ExportQuality,
            SmartCrop: settings.SmartCrop,
            VideoAudioMix: settings.VideoAudioMix,
            PairPortraitPhotos: settings.PairPortraitPhotos,
            OpeningSlide: settings.OpeningSlide,
            EndingSlide: settings.EndingSlide,
            Music: music is { Tracks.Count: > 0 } ? music with { Tracks = [.. music.Tracks] } : null);

    internal ProjectSettings ApplyTo(ProjectSettings target)
    {
        uint photoMs = Math.Clamp(PhotoDurationMs, BgmPlanner.MinPhotoDurationMs, BgmPlanner.MaxPhotoDurationMs);
        photoMs = photoMs / 100u * 100u;
        uint transitionMs = Math.Clamp(TransitionDurationMs, 200u, 1500u);
        transitionMs = transitionMs / 100u * 100u;
        return target with
        {
            Target = Math.Max(1u, Target),
            Output = Output is "Landscape1080p" or "Portrait1080p" or "Square1080p" ? Output : target.Output,
            PhotoDurationMs = photoMs,
            GroupBursts = GroupBursts,
            SelectionStyle = SelectionStyle is "Balanced" or "Variety" or "PhotoCount" ? SelectionStyle : "Balanced",
            PreferPeople = PreferPeople,
            Transition = Transition is "None" or "Crossfade" or "FadeBlack" or "SlideLeft" ? Transition : "None",
            TransitionDurationMs = transitionMs,
            ShowCaptureDate = ShowCaptureDate,
            PhotoFit = PhotoFit is "Letterbox" or "BlurredBackground" or "Fill" ? PhotoFit : "Letterbox",
            Motion = Motion is "None" or "KenBurns" ? Motion : "None",
            Chapters = Chapters,
            BeatSync = BeatSync,
            ExportQuality = ExportQuality is "Light" or "Standard" or "High" ? ExportQuality : "Standard",
            SmartCrop = SmartCrop,
            VideoAudioMix = VideoAudioMix,
            PairPortraitPhotos = PairPortraitPhotos,
            OpeningSlide = OpeningSlide,
            EndingSlide = EndingSlide
        };
    }

    internal string Summary()
    {
        var parts = new List<string>
        {
            Labels.OutputWithRatio(Output),
            $"1枚 {DurationFormatting.Seconds(PhotoDurationMs)}",
            Labels.PhotoFit(PhotoFit),
            Labels.ExportQuality(ExportQuality)
        };
        if (Transition != "None")
        {
            parts.Add(Labels.Transition(Transition));
        }
        if (ShowCaptureDate)
        {
            parts.Add("撮影日ON");
        }
        if (Motion == "KenBurns")
        {
            parts.Add("ズームON");
        }
        if (Music is { Tracks.Count: > 0 })
        {
            parts.Add($"BGM {Music.Tracks.Count}曲");
        }
        return string.Join(" ・ ", parts);
    }
}

internal sealed record UiPreferencesData(
    [property: JsonPropertyName("hide_welcome_guide")] bool HideWelcomeGuide = false,
    [property: JsonPropertyName("catalog_grid_view")] bool CatalogGridView = false,
    [property: JsonPropertyName("project_music")] Dictionary<long, SavedProjectMusic>? ProjectMusic = null,
    [property: JsonPropertyName("simple_mode")] bool SimpleMode = false,
    [property: JsonPropertyName("timeline_grid_view")] bool TimelineGridView = true,
    [property: JsonPropertyName("notify_on_export_complete")] bool NotifyOnExportComplete = true,
    [property: JsonPropertyName("default_template")] SavedProjectTemplate? DefaultTemplate = null);

internal sealed class UiPreferences
{
    // The same file also contains the track paths and options for each project.
    internal const int MaxFileBytes = 4 * 1024 * 1024;
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = true,
        PropertyNameCaseInsensitive = true
    };

    private readonly string? _path;

    private UiPreferences(string? path)
    {
        _path = path;
    }

    internal static UiPreferences Default() => new(ResolveDefaultPath());

    internal static UiPreferences ForPath(string? path) => new(path);

    internal bool ShouldShowWelcomeGuide() => !Load().HideWelcomeGuide;

    internal SavedProjectMusic? GetProjectMusic(long projectId)
    {
        UiPreferencesData data = Load();
        return data.ProjectMusic is not null && data.ProjectMusic.TryGetValue(projectId, out SavedProjectMusic? music)
            ? music : null;
    }

    internal bool SaveProjectMusic(long projectId, SavedProjectMusic? music)
    {
        UiPreferencesData current = Load();
        var map = current.ProjectMusic is null
            ? new Dictionary<long, SavedProjectMusic>()
            : new Dictionary<long, SavedProjectMusic>(current.ProjectMusic);
        if (music is null || music.Tracks is null || music.Tracks.Count == 0)
        {
            if (!map.Remove(projectId))
            {
                return true;
            }
        }
        else
        {
            map[projectId] = music;
        }
        return Save(current with { ProjectMusic = map.Count == 0 ? null : map });
    }

    internal bool CopyProjectMusic(long fromProjectId, long toProjectId)
    {
        if (GetProjectMusic(fromProjectId) is { } music)
        {
            return SaveProjectMusic(toProjectId, music with { Tracks = music.Tracks is null ? null : [.. music.Tracks] });
        }
        return true;
    }

    internal bool RemoveProjectMusic(long projectId) => SaveProjectMusic(projectId, null);

    internal SavedProjectTemplate? GetDefaultTemplate() => Load().DefaultTemplate;

    internal bool SaveDefaultTemplate(SavedProjectTemplate? template)
    {
        UiPreferencesData current = Load();
        return Save(current with { DefaultTemplate = template });
    }

    internal bool ShouldNotifyOnExportComplete() => Load().NotifyOnExportComplete;

    internal bool SaveNotifyOnExportComplete(bool enabled)
    {
        UiPreferencesData current = Load();
        return Save(current with { NotifyOnExportComplete = enabled });
    }

    internal UiPreferencesData Load()
    {
        if (string.IsNullOrWhiteSpace(_path))
        {
            return new UiPreferencesData();
        }
        try
        {
            string? directory = Path.GetDirectoryName(_path);
            if (directory is null || !Directory.Exists(directory) || !HostProcess.IsLocalAppDirectory(directory) || !File.Exists(_path))
            {
                return new UiPreferencesData();
            }
            FileAttributes attributes = File.GetAttributes(_path);
            if ((attributes & FileAttributes.Directory) != 0 || IsRedirected(attributes))
            {
                return new UiPreferencesData();
            }
            var info = new FileInfo(_path);
            if (info.Length == 0 || info.Length > MaxFileBytes)
            {
                return new UiPreferencesData();
            }
            string json = File.ReadAllText(_path);
            return JsonSerializer.Deserialize<UiPreferencesData>(json, JsonOptions) ?? new UiPreferencesData();
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or JsonException or ArgumentException)
        {
            return new UiPreferencesData();
        }
    }

    internal bool Save(UiPreferencesData data)
    {
        if (string.IsNullOrWhiteSpace(_path))
        {
            return false;
        }
        try
        {
            string? directory = Path.GetDirectoryName(_path);
            if (directory is null)
            {
                return false;
            }
            Directory.CreateDirectory(directory);
            if (!HostProcess.IsLocalAppDirectory(directory))
            {
                return false;
            }
            if (File.Exists(_path))
            {
                FileAttributes attributes = File.GetAttributes(_path);
                if ((attributes & FileAttributes.Directory) != 0 || IsRedirected(attributes) ||
                    new FileInfo(_path).Length > MaxFileBytes)
                {
                    return false;
                }
            }
            byte[] json = JsonSerializer.SerializeToUtf8Bytes(data, JsonOptions);
            if (json.Length > MaxFileBytes)
            {
                return false;
            }
            string tempPath = Path.Combine(directory, $"ui-preferences.{Guid.NewGuid():N}.tmp");
            try
            {
                File.WriteAllBytes(tempPath, json);
                File.Move(tempPath, _path, overwrite: true);
            }
            finally
            {
                if (File.Exists(tempPath))
                {
                    try
                    {
                        File.Delete(tempPath);
                    }
                    catch (IOException)
                    {
                    }
                    catch (UnauthorizedAccessException)
                    {
                    }
                }
            }
            return true;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or ArgumentException)
        {
            return false;
        }
    }

    private static string? ResolveDefaultPath()
    {
        try
        {
            string? local = ProcessPrivacy.ReadOrdinaryKnownFolder(Environment.SpecialFolder.LocalApplicationData);
            if (local is null || !HostProcess.IsLocalAppDirectory(local))
            {
                return null;
            }
            return Path.Combine(local, "Looment", "ui-preferences.json");
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or ArgumentException)
        {
            return null;
        }
    }

    private static bool IsRedirected(FileAttributes attributes)
    {
        const FileAttributes recall = (FileAttributes)(0x40000 | 0x400000);
        return (attributes & (FileAttributes.ReparsePoint | FileAttributes.Offline | recall)) != 0;
    }
}
