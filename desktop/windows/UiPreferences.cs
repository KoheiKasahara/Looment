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

internal sealed record UiPreferencesData(
    [property: JsonPropertyName("hide_welcome_guide")] bool HideWelcomeGuide = false,
    [property: JsonPropertyName("catalog_grid_view")] bool CatalogGridView = false,
    [property: JsonPropertyName("project_music")] Dictionary<long, SavedProjectMusic>? ProjectMusic = null,
    [property: JsonPropertyName("simple_mode")] bool SimpleMode = false,
    [property: JsonPropertyName("timeline_grid_view")] bool TimelineGridView = true);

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
