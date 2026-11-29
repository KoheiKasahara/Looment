using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Reflection.Emit;
using System.Windows;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Input;
using System.Xml.Linq;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    /// Release facts that need no window. Runs before every mode, like the preference checks.
    private static void CheckReleaseInfo()
    {
        using Stream project = typeof(Program).Assembly.GetManifestResourceStream("Looment.Desktop.Tests.Desktop.csproj")
            ?? throw new InvalidOperationException("missing desktop project resource");
        string? declared = XDocument.Load(project).Descendants("Version").SingleOrDefault()?.Value.Trim();
        Check(!string.IsNullOrEmpty(declared) && ReleaseInfo.Version == declared,
            $"displayed version {ReleaseInfo.Version} matches the project Version {declared}");

        var withCommit = AssemblyBuilder.DefineDynamicAssembly(new AssemblyName("LoomentVersionProbe"), AssemblyBuilderAccess.Run,
            [new CustomAttributeBuilder(typeof(AssemblyInformationalVersionAttribute).GetConstructor([typeof(string)])!, ["2.3.4+0123abcd"])]);
        var plain = AssemblyBuilder.DefineDynamicAssembly(new AssemblyName("LoomentVersionFallback") { Version = new Version(3, 4, 5, 6) },
            AssemblyBuilderAccess.Run);
        Check(ReleaseInfo.DisplayVersion(withCommit) == "2.3.4" && ReleaseInfo.DisplayVersion(plain) == "3.4.5",
            "build metadata after + is not displayed and the assembly version is the fallback");

        Check(ReleaseInfo.ReleasesUrl == "https://github.com/KoheiKasahara/Looment/releases/latest", "releases page address");
        Check(Uri.TryCreate(ReleaseInfo.ReleasesUrl, UriKind.Absolute, out Uri? releases) && releases.Scheme == Uri.UriSchemeHttps &&
            releases.Host == "github.com" && releases.Query.Length == 0 && releases.Fragment.Length == 0,
            "releases page is a plain https address for the browser");
        Check(ReleaseInfo.NoticesFileName == "THIRD_PARTY_NOTICES.txt" &&
            ReleaseInfo.NoticesPath(@"C:\Looment") == @"C:\Looment\THIRD_PARTY_NOTICES.txt", "notices file sits next to the app");

        // The About dialog only hands addresses to Windows; the app itself must not gain a network stack.
        string[] network = typeof(ReleaseInfo).Assembly.GetReferencedAssemblies()
            .Select(reference => reference.Name ?? "")
            .Where(name => name.StartsWith("System.Net", StringComparison.Ordinal))
            .ToArray();
        Check(network.Length == 0, "the desktop app references no networking assembly: " + string.Join(", ", network));
    }

    private sealed class ShellRecorder
    {
        internal List<ProcessStartInfo> Started { get; } = [];
        internal Exception? Failure { get; set; }

        internal Process? Start(ProcessStartInfo info)
        {
            Started.Add(info);
            return Failure is null ? null : throw Failure;
        }
    }

    private static (MainWindow Window, ShellRecorder Shell, string Directory) AboutWindow(Fixtures fixtures, string title)
    {
        string directory = Path.Combine(Path.GetTempPath(), $"LoomentAboutTest-{Guid.NewGuid():N}");
        Directory.CreateDirectory(directory);
        var shell = new ShellRecorder();
        var window = new MainWindow(new FixtureHost(fixtures), syntheticTest: true, preferences: UiPreferences.ForPath(null))
        {
            Title = title,
            AboutDirectory = directory,
            StartShell = shell.Start
        };
        return (window, shell, directory);
    }

    private static int RunAboutAcceptance(Fixtures fixtures)
    {
        var (window, shell, directory) = AboutWindow(fixtures, "Looment — バージョン情報試験");
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            try
            {
                window.Show();
                await UntilAsync(() => Element<Button>(window, "DemoButton").IsEnabled);
                var about = Element<Button>(window, "AboutButton");
                Check(about.IsVisible && about.Focusable && KeyboardNavigation.GetIsTabStop(about),
                    "the rail shows a focusable バージョン情報 button");
                Check(Element<TextBlock>(window, "AuthorCreditText").Text.Contains("kasa", StringComparison.Ordinal),
                    "the author credit stays beside the About button");

                _ = window.Dispatcher.BeginInvoke(() => Click(window, "AboutButton"));
                AboutDialog dialog = await VisibleAboutAsync();
                var latest = Element<Button>(dialog, "CheckLatestButton");
                var notices = Element<Button>(dialog, "NoticesButton");
                var close = Element<Button>(dialog, "CloseButton");
                var statusText = Element<TextBlock>(dialog, "StatusText");
                var banner = Element<Border>(dialog, "StatusBanner");
                Check(dialog.Owner == window && !dialog.ShowInTaskbar, "the About dialog is owned by the main window");
                Check(Element<TextBlock>(dialog, "VersionText").Text == $"Looment v{ReleaseInfo.Version}", "dialog shows Looment v<version>");
                Check(Element<TextBlock>(dialog, "AuthorText").Text == "制作: kasa", "dialog shows the author");
                Check(Element<TextBlock>(dialog, "LicenseText").Text == "MIT ライセンス", "dialog shows the licence");
                Check(Element<TextBlock>(dialog, "PrivacyText").Text.Contains("写真は外部送信せずこのPC内だけで処理します", StringComparison.Ordinal),
                    "dialog shows the privacy promise");
                Check(banner.Visibility == Visibility.Collapsed, "no status before a button is used");

                // Keyboard: focus starts on 閉じる, Tab cycles in reading order, Enter and Esc close.
                dialog.Activate();
                await UntilAsync(() => close.IsKeyboardFocused);
                Check(close.IsDefault && close.IsCancel, "閉じる answers both Enter and Esc");
                Check(TabTo(close) == latest && TabTo(latest) == notices && TabTo(notices) == close,
                    "Tab moves 最新版を確認 → ライセンス・第三者表示 → 閉じる and wraps");

                // A development build has no notices file: explain it and start nothing.
                Click(dialog, "NoticesButton");
                Check(shell.Started.Count == 0 && UiHints.GetTone(banner) == "warning" && banner.Visibility == Visibility.Visible &&
                    statusText.Text.Contains($"{ReleaseInfo.NoticesFileName} が見つかりません", StringComparison.Ordinal),
                    "missing notices are explained without starting a process");

                string noticesPath = ReleaseInfo.NoticesPath(directory);
                File.WriteAllText(noticesPath, "notices");
                Click(dialog, "NoticesButton");
                Check(shell.Started.Count == 1 && shell.Started[0] is { UseShellExecute: true, Arguments: "" } opened &&
                    opened.FileName == noticesPath && opened.ArgumentList.Count == 0, "the notices file opens in its default app");

                Click(dialog, "CheckLatestButton");
                Check(shell.Started.Count == 2 && shell.Started[1] is { UseShellExecute: true, Arguments: "" } browser &&
                    browser.FileName == ReleaseInfo.ReleasesUrl && UiHints.GetTone(banner) == "success" &&
                    statusText.Text.Contains($"v{ReleaseInfo.Version}", StringComparison.Ordinal),
                    "最新版を確認 hands only the releases page to the browser and names the installed version");

                shell.Failure = new Win32Exception(2);
                Click(dialog, "CheckLatestButton");
                Check(UiHints.GetTone(banner) == "warning" && statusText.Text.Contains(ReleaseInfo.ReleasesUrl, StringComparison.Ordinal),
                    "a missing browser is reported with the address to open by hand");
                shell.Failure = new InvalidOperationException();
                Click(dialog, "NoticesButton");
                Check(UiHints.GetTone(banner) == "warning" && statusText.Text.Contains("開けませんでした", StringComparison.Ordinal),
                    "a notices file that cannot be opened is reported");
                shell.Failure = null;

                // The real button path, as a click or screen reader would invoke it.
                var invoke = (IInvokeProvider)new ButtonAutomationPeer(close).GetPattern(PatternInterface.Invoke)!;
                invoke.Invoke();
                await UntilAsync(() => !dialog.IsVisible);
                Check(Application.Current.Windows.OfType<AboutDialog>().All(open => !open.IsVisible), "閉じる closes the dialog");
                Console.WriteLine("about_dialog=verified");
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error.Message);
            }
            finally
            {
                foreach (AboutDialog open in Application.Current.Windows.OfType<AboutDialog>().ToArray())
                {
                    open.Close();
                }
                window.Close();
                await window.CloseHostAsync();
                Directory.Delete(directory, recursive: true);
                app.Shutdown(status);
            }
        };
        return app.Run();
    }

    /// Real Windows key presses, like --keyboard: the title names the next key to press.
    private static int RunAboutKeyboardAcceptance(Fixtures fixtures)
    {
        var (window, shell, directory) = AboutWindow(fixtures, "Looment 合成キー試験 — 準備中");
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            try
            {
                window.Show();
                await UntilAsync(() => Element<Button>(window, "DemoButton").IsEnabled);
                var about = Element<Button>(window, "AboutButton");
                AboutDialog? dialog = null;
                await WaitForInputAsync(window, "Space バージョン情報を開く", about, () =>
                    (dialog = Application.Current.Windows.OfType<AboutDialog>().FirstOrDefault(open => open.IsVisible)) is not null);
                var latest = Element<Button>(dialog!, "CheckLatestButton");
                var notices = Element<Button>(dialog!, "NoticesButton");
                var close = Element<Button>(dialog!, "CloseButton");
                var statusText = Element<TextBlock>(dialog!, "StatusText");
                await UntilAsync(() => close.IsKeyboardFocused);
                await WaitForInputAsync(dialog!, "Tab 最新版を確認へ移動", close, () => latest.IsKeyboardFocused);
                await WaitForInputAsync(dialog!, "Enter 最新版を確認", latest, () =>
                    shell.Started.Count == 1 && shell.Started[0].FileName == ReleaseInfo.ReleasesUrl);
                await WaitForInputAsync(dialog!, "Tab ライセンス・第三者表示へ移動", latest, () => notices.IsKeyboardFocused);
                await WaitForInputAsync(dialog!, "Space ライセンス・第三者表示", notices, () =>
                    statusText.Text.Contains("見つかりません", StringComparison.Ordinal));
                Check(shell.Started.Count == 1, "the missing notices file starts nothing");
                await WaitForInputAsync(dialog!, "Esc 閉じる", notices, () => !dialog!.IsVisible);
                await UntilAsync(() => about.IsKeyboardFocused);
                Console.WriteLine("about_keys=open,tab,enter,space,escape focus_returned=AboutButton");
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error.Message);
            }
            finally
            {
                foreach (AboutDialog open in Application.Current.Windows.OfType<AboutDialog>().ToArray())
                {
                    open.Close();
                }
                window.Close();
                await window.CloseHostAsync();
                Directory.Delete(directory, recursive: true);
                app.Shutdown(status);
            }
        };
        return app.Run();
    }

    private static async Task<AboutDialog> VisibleAboutAsync()
    {
        AboutDialog? dialog = null;
        await UntilAsync(() => (dialog = Application.Current.Windows.OfType<AboutDialog>().FirstOrDefault(open => open.IsVisible)) is not null);
        return dialog!;
    }

    /// The control that keyboard Tab navigation reaches next from the given one.
    private static IInputElement? TabTo(Control from)
    {
        Check(from.Focus(), "keyboard focus for Tab order");
        from.MoveFocus(new TraversalRequest(FocusNavigationDirection.Next));
        return Keyboard.FocusedElement;
    }
}
