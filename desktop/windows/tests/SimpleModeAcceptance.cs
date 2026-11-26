using System.IO;
using System.Windows;
using System.Windows.Controls;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    private static int RunSimpleModeAcceptance(Fixtures fixtures)
    {
        string tempDir = Path.Combine(Path.GetTempPath(), $"LoomentSimpleModeTest-{Guid.NewGuid():N}");
        Directory.CreateDirectory(tempDir);
        string prefPath = Path.Combine(tempDir, "Looment", "ui-preferences.json");
        UiPreferences prefs = UiPreferences.ForPath(prefPath);

        // 1. Verify preference round-trip for SimpleMode.
        Check(!prefs.Load().SimpleMode, "simple_mode defaults to false");
        Check(prefs.Save(new UiPreferencesData(SimpleMode: true)), "save simple_mode=true succeeds");
        Check(prefs.Load().SimpleMode, "loaded simple_mode is true");
        Check(prefs.Save(new UiPreferencesData(SimpleMode: false)), "reset simple_mode=false succeeds");

        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            MainWindow? window = null;
            try
            {
                var host = new FixtureHost(fixtures);
                window = new MainWindow(host, showWelcomeOnLaunch: true, preferences: prefs)
                {
                    Title = "Looment — かんたんモード試験"
                };
                WelcomeDialog? modal = null;
                window.Show();
                await UntilAsync(() =>
                {
                    modal = Application.Current.Windows.OfType<WelcomeDialog>().FirstOrDefault();
                    return modal is not null && modal.IsVisible;
                });

                // 2. WelcomeDialog recommends Simple Mode by default on startup.
                var simpleRadio = Element<RadioButton>(modal!, "SimpleModeRadio");
                var detailedRadio = Element<RadioButton>(modal!, "DetailedModeRadio");
                Check(simpleRadio.IsChecked == true, "welcome dialog selects simple mode by default on startup");
                Check(detailedRadio.IsChecked == false, "detailed mode radio is unchecked initially");
                Click(modal!, "StartButton");
                await UntilAsync(() => prefs.Load().SimpleMode && window.IsSimpleMode);

                // 3. Simple Mode 3-step sidebar and Step 1 pane are visible; Detailed sidebar is collapsed.
                var simpleNav = Element<ListBox>(window, "SimpleNavigation");
                var detailedNav = Element<ListBox>(window, "Navigation");
                Check(simpleNav.Visibility == Visibility.Visible, "simple 3-step navigation is visible");
                Check(detailedNav.Visibility == Visibility.Collapsed, "detailed 5-step navigation is collapsed");
                Check(simpleNav.Items.Count == 3, "simple navigation has exactly 3 steps");
                Check(Element<FrameworkElement>(window, "SimpleFolderPane").Visibility == Visibility.Visible,
                    "step 1 folder pane is visible");
                Check(Element<TextBlock>(window, "StepBadgeText").Text == "ステップ 1 / 3",
                    "step badge shows 1 / 3");

                // 4. Advance to Step 2 (period, count, orientation, single BGM).
                await UntilAsync(() => Element<Button>(window, "SimpleFolderPrimaryButton").IsEnabled);
                simpleNav.SelectedIndex = 1;
                await UntilAsync(() => Element<FrameworkElement>(window, "SimpleSettingsPane").Visibility == Visibility.Visible);
                Check(Element<TextBlock>(window, "StepBadgeText").Text == "ステップ 2 / 3",
                    "step badge shows 2 / 3");

                var simpleCount = Element<TextBox>(window, "SimpleTargetCount");
                var simpleLayout = Element<ComboBox>(window, "SimpleLayout");
                simpleCount.Text = "30";
                simpleLayout.SelectedIndex = 1; // Portrait1080p

                // 5. Auto-select and advance to Step 3 (Save & Quick Check).
                Click(window, "SimpleCreateMovieButton");
                await UntilAsync(() =>
                    Element<FrameworkElement>(window, "SimpleSavePane").Visibility == Visibility.Visible &&
                    Element<ListBox>(window, "SimpleSlotsList").Items.Count > 0);
                Check(host.LastSettings?["settings"]?["output"]?.GetValue<string>() == "Portrait1080p",
                    "simple mode sends chosen orientation to host");
                Check(host.LastSettings?["settings"]?["target"]?.GetValue<uint>() == 30,
                    "simple mode sends chosen target photo count to host");
                Check(Element<TextBlock>(window, "StepBadgeText").Text == "ステップ 3 / 3",
                    "step badge shows 3 / 3");
                Check(Element<Button>(window, "SimplePreviewButton").IsEnabled,
                    "preview button is enabled after auto-selection");
                Check(Element<Button>(window, "SimpleExcludePhotoButton").IsEnabled,
                    "exclude photo button is enabled when a slot is selected");

                // 6. Exclude selected photo from Step 3 and verify plan stays valid.
                Click(window, "SimpleExcludePhotoButton");
                await UntilAsync(() =>
                    Element<Button>(window, "SimpleReselectButton").IsEnabled &&
                    Element<ListBox>(window, "SimpleSlotsList").Items.Count > 0);

                // 7. Switch to Detailed Mode via sidebar toggle and confirm state carries over.
                Click(window, "DetailedModeButton");
                await UntilAsync(() => !window.IsSimpleMode && detailedNav.Visibility == Visibility.Visible);
                Check(simpleNav.Visibility == Visibility.Collapsed, "simple navigation collapses in detailed mode");
                Check(!prefs.Load().SimpleMode, "detailed mode choice is persisted");
                Check(Element<FrameworkElement>(window, "TimelinePane").Visibility == Visibility.Visible,
                    "switching from simple step 3 opens detailed timeline pane");

                // 8. Switch back to Simple Mode via sidebar toggle.
                Click(window, "SimpleModeButton");
                await UntilAsync(() => window.IsSimpleMode && simpleNav.Visibility == Visibility.Visible);
                Check(prefs.Load().SimpleMode, "simple mode choice is persisted again");

                Console.WriteLine("simple_mode=verified");
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error);
            }
            finally
            {
                if (window is not null)
                {
                    window.Close();
                    await window.CloseHostAsync();
                }
                if (Directory.Exists(tempDir))
                {
                    try { Directory.Delete(tempDir, recursive: true); } catch (IOException) { }
                }
                app.Shutdown(status);
            }
        };
        app.Run();
        return status;
    }
}
