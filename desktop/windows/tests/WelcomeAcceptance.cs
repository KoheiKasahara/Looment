using System.IO;
using System.Windows;
using System.Windows.Controls;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    private static void CheckWelcomePreferences()
    {
        string tempDir = Path.Combine(Path.GetTempPath(), $"LoomentWelcomePrefTest-{Guid.NewGuid():N}");
        Directory.CreateDirectory(tempDir);
        try
        {
            string prefPath = Path.Combine(tempDir, "Looment", "ui-preferences.json");
            UiPreferences prefs = UiPreferences.ForPath(prefPath);

            // Default when file does not exist: should show welcome guide.
            Check(prefs.ShouldShowWelcomeGuide(), "welcome guide shows by default");
            Check(!prefs.Load().HideWelcomeGuide, "default hide flag is false");

            // Save HideWelcomeGuide = true.
            Check(prefs.Save(new UiPreferencesData(HideWelcomeGuide: true)), "save hide=true succeeds");
            Check(!prefs.ShouldShowWelcomeGuide(), "welcome guide hidden after opt-out");
            Check(prefs.Load().HideWelcomeGuide, "loaded hide flag is true");

            // Save HideWelcomeGuide = false again.
            Check(prefs.Save(new UiPreferencesData(HideWelcomeGuide: false)), "save hide=false succeeds");
            Check(prefs.ShouldShowWelcomeGuide(), "welcome guide shown again after re-enable");

            // Corrupt JSON falls back safely to showing the guide.
            File.WriteAllText(prefPath, "{ invalid json");
            Check(prefs.ShouldShowWelcomeGuide(), "corrupt preferences file falls back to showing guide");

            const string hidden = """{"hide_welcome_guide":true}""";
            foreach (int size in new[] { 65536, 65537, UiPreferences.MaxFileBytes })
            {
                File.WriteAllText(prefPath, hidden.PadRight(size));
                Check(!prefs.ShouldShowWelcomeGuide(), $"valid {size}-byte preferences retain the opt-out");
            }
            string oversized = hidden.PadRight(UiPreferences.MaxFileBytes + 1);
            File.WriteAllText(prefPath, oversized);
            Check(prefs.ShouldShowWelcomeGuide(), "oversized valid preferences use defaults");
            Check(!prefs.Save(new UiPreferencesData()) && File.ReadAllText(prefPath) == oversized,
                "saving defaults cannot overwrite an oversized file");

            File.WriteAllText(prefPath, hidden);
            var tracks = Enumerable.Range(1, 5)
                .Select(index => Path.Combine(tempDir, new string('a', 200) + index + ".wav")).ToList();
            var music = new SavedProjectMusic(tracks, StartMs: 4000, VolumePercent: 75, LoopMusic: true);
            var projects = Enumerable.Range(1, 63).ToDictionary(id => (long)id, _ => music);
            Check(prefs.Save(prefs.Load() with { ProjectMusic = projects }), "save a large project music library");
            Check(prefs.SaveProjectMusic(64, music), "add music without losing older projects");
            Check(new FileInfo(prefPath).Length > 65536, "project music crosses the previous byte limit");
            UiPreferencesData reloaded = UiPreferences.ForPath(prefPath).Load();
            Check(reloaded.HideWelcomeGuide && reloaded.ProjectMusic?.Count == 64 &&
                Enumerable.Range(1, 64).All(id => reloaded.ProjectMusic.TryGetValue(id, out var stored) &&
                    stored.StartMs == 4000 && stored.VolumePercent == 75 && stored.LoopMusic &&
                    stored.Tracks!.SequenceEqual(tracks)), "large preferences round trip every project and option");

            byte[] before = File.ReadAllBytes(prefPath);
            var tooMany = Enumerable.Range(1, 4096).ToDictionary(id => (long)id, id => music);
            Check(!prefs.Save(reloaded with { ProjectMusic = tooMany }) && before.SequenceEqual(File.ReadAllBytes(prefPath)),
                "oversized update leaves the previous preferences intact");

            // Export completion notification toggle and default project template roundtrip.
            Check(prefs.ShouldNotifyOnExportComplete(), "export notification defaults to enabled");
            Check(prefs.SaveNotifyOnExportComplete(false) && !prefs.ShouldNotifyOnExportComplete(),
                "export notification opt-out persists");
            Check(prefs.SaveNotifyOnExportComplete(true) && prefs.ShouldNotifyOnExportComplete(),
                "export notification re-enable persists");
            var tpl = new SavedProjectTemplate(
                Target: 60,
                Output: "Portrait1080p",
                PhotoDurationMs: 1500,
                Transition: "Crossfade",
                ShowCaptureDate: true,
                PhotoFit: "BlurredBackground",
                Motion: "KenBurns",
                ExportQuality: "High",
                Music: music);
            Check(prefs.GetDefaultTemplate() is null, "no default template initially");
            Check(prefs.SaveDefaultTemplate(tpl), "save default template succeeds");
            SavedProjectTemplate? loadedTpl = UiPreferences.ForPath(prefPath).GetDefaultTemplate();
            Check(loadedTpl is { Target: 60, Output: "Portrait1080p", PhotoDurationMs: 1500, Transition: "Crossfade",
                ShowCaptureDate: true, PhotoFit: "BlurredBackground", Motion: "KenBurns", ExportQuality: "High" } &&
                loadedTpl.Music?.Tracks?.SequenceEqual(tracks) == true,
                "default template and favorite BGM roundtrip cleanly");
            Check(prefs.SaveDefaultTemplate(null) && UiPreferences.ForPath(prefPath).GetDefaultTemplate() is null,
                "clearing default template resets to null");

            // Null path never throws and refuses save.
            UiPreferences emptyPrefs = UiPreferences.ForPath(null);
            Check(emptyPrefs.ShouldShowWelcomeGuide(), "null path defaults to showing guide");
            Check(!emptyPrefs.Save(new UiPreferencesData(HideWelcomeGuide: true)), "null path save returns false");
        }
        finally
        {
            if (Directory.Exists(tempDir))
            {
                Directory.Delete(tempDir, recursive: true);
            }
        }
    }

    private static int RunWelcomeGuideAcceptance(Fixtures fixtures)
    {
        string tempDir = Path.Combine(Path.GetTempPath(), $"LoomentWelcomeUiTest-{Guid.NewGuid():N}");
        Directory.CreateDirectory(tempDir);
        string prefPath = Path.Combine(tempDir, "ui-preferences.json");
        UiPreferences prefs = UiPreferences.ForPath(prefPath);

        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            MainWindow? first = null;
            MainWindow? second = null;
            try
            {
                // First launch: modal opens automatically; check "Don't show again" and close.
                var host1 = new FixtureHost(fixtures);
                first = new MainWindow(host1, syntheticTest: true, showWelcomeOnLaunch: true, preferences: prefs)
                {
                    Title = "Looment — 初回ガイド試験（1回目）"
                };
                WelcomeDialog? modal = null;
                first.Show();
                await UntilAsync(() =>
                {
                    modal = Application.Current.Windows.OfType<WelcomeDialog>().FirstOrDefault();
                    return modal is not null && modal.IsVisible;
                });
                Check(modal is not null, "welcome modal opened on first launch");
                var scroller = Element<ScrollViewer>(modal!, "ContentScrollViewer");
                modal!.UpdateLayout();
                if (SystemParameters.WorkArea.Width >= 900 && SystemParameters.WorkArea.Height >= 720)
                {
                    Check(scroller.ScrollableHeight <= 0.5,
                        $"welcome dialog should fit without vertical scroll (size={modal.ActualWidth:F0}x{modal.ActualHeight:F0}, scrollable={scroller.ScrollableHeight:F1})");
                }
                Check(Element<TextBlock>(modal!, "AuthorCreditText").Text.Contains("kasa", StringComparison.Ordinal),
                    "welcome dialog displays author credit");
                Check(Element<TextBlock>(first, "AuthorCreditText").Text.Contains("kasa", StringComparison.Ordinal),
                    "main window sidebar displays author credit");
                var dontShow = Element<CheckBox>(modal!, "DontShowAgainCheck");
                var startButton = Element<Button>(modal!, "StartButton");
                Check(dontShow.IsChecked == false, "checkbox starts unchecked on first launch");
                Check((string)startButton.Content == "はじめる", "startup button says はじめる");
                dontShow.IsChecked = true;
                Click(modal!, "StartButton");
                await UntilAsync(() => !prefs.ShouldShowWelcomeGuide());
                first.Close();
                await first.CloseHostAsync();
                first = null;

                // Second launch: modal should NOT open automatically, but GuideButton re-opens it.
                var host2 = new FixtureHost(fixtures);
                second = new MainWindow(host2, syntheticTest: true, showWelcomeOnLaunch: true, preferences: prefs)
                {
                    Title = "Looment — 初回ガイド試験（2回目）"
                };
                second.Show();
                await UntilAsync(() => Element<Button>(second, "DemoButton").IsEnabled);
                await Task.Delay(150);
                Check(Application.Current.Windows.OfType<WelcomeDialog>().FirstOrDefault() is null,
                    "welcome modal does not auto-open after opt-out");

                // Click GuideButton manually -> opens with checkbox checked and button "閉じる".
                _ = second.Dispatcher.BeginInvoke(() => Click(second, "GuideButton"));
                WelcomeDialog? manualModal = null;
                await UntilAsync(() =>
                {
                    manualModal = Application.Current.Windows.OfType<WelcomeDialog>().FirstOrDefault();
                    return manualModal is not null && manualModal.IsVisible;
                });
                var manualCheck = Element<CheckBox>(manualModal!, "DontShowAgainCheck");
                var closeButton = Element<Button>(manualModal!, "StartButton");
                Check(manualCheck.IsChecked == true, "manual open reflects saved opt-out");
                Check((string)closeButton.Content == "閉じる", "manual open button says 閉じる");
                manualCheck.IsChecked = false;
                Click(manualModal!, "StartButton");
                await UntilAsync(() => prefs.ShouldShowWelcomeGuide());
                Console.WriteLine("welcome_guide=verified");
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error.Message);
            }
            finally
            {
                if (first is not null)
                {
                    first.Close();
                    await first.CloseHostAsync();
                }
                if (second is not null)
                {
                    second.Close();
                    await second.CloseHostAsync();
                }
                if (Directory.Exists(tempDir))
                {
                    Directory.Delete(tempDir, recursive: true);
                }
                app.Shutdown(status);
            }
        };
        return app.Run();
    }
}
