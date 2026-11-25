using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;
using Looment.NativePreview;

namespace Looment.Desktop;

internal sealed record UiPreferencesData(
    [property: JsonPropertyName("hide_welcome_guide")] bool HideWelcomeGuide = false);

internal sealed class UiPreferences
{
    private const long MaxFileBytes = 4096;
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
                if ((attributes & FileAttributes.Directory) != 0 || IsRedirected(attributes))
                {
                    return false;
                }
            }
            string json = JsonSerializer.Serialize(data, JsonOptions);
            string tempPath = Path.Combine(directory, $"ui-preferences.{Guid.NewGuid():N}.tmp");
            try
            {
                File.WriteAllText(tempPath, json);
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
