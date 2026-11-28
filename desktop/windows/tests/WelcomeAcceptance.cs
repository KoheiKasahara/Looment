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

            // Oversized file falls back safely.
            File.WriteAllText(prefPath, new string(' ', 8192));
            Check(prefs.ShouldShowWelcomeGuide(), "oversized preferences file falls back to showing guide");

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
