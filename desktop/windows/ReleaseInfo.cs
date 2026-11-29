using System.IO;
using System.Reflection;

namespace Looment.Desktop;

/// Release facts for the About dialog, kept in one place. Looment never contacts the
/// network itself: checking for a newer version only hands the releases page to the
/// default browser, and the user decides what to download.
internal static class ReleaseInfo
{
    internal const string ReleasesUrl = "https://github.com/KoheiKasahara/Looment/releases/latest";
    internal const string NoticesFileName = "THIRD_PARTY_NOTICES.txt";

    /// The project's &lt;Version&gt; as built into the app, without "+commit" build metadata.
    /// This reads the assembly that defines ReleaseInfo, which is the entry assembly
    /// (Looment.Desktop.exe) when the app runs, and stays the app's version under the
    /// acceptance tests, whose entry assembly is the test executable.
    internal static string Version { get; } = DisplayVersion(typeof(ReleaseInfo).Assembly);

    internal static string DisplayVersion(Assembly assembly)
    {
        string? informational = assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion;
        string version = string.IsNullOrWhiteSpace(informational)
            ? assembly.GetName().Version?.ToString(3) ?? "0.0.0"
            : informational;
        int metadata = version.IndexOf('+', StringComparison.Ordinal);
        return metadata >= 0 ? version[..metadata] : version;
    }

    /// The notices file sits next to Looment.Desktop.exe in the distributed ZIP.
    internal static string NoticesPath(string appDirectory) => Path.Combine(appDirectory, NoticesFileName);
}
