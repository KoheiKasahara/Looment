using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    private static async Task CheckPreviewSeekAsync(Window owner, ProjectSettings settings)
    {
        var items = Enumerable.Range(0, 16).Select(position =>
            new PreviewItem("photo", null, null, null, null, null, position)).ToList();
        var first = new TaskCompletionSource<BitmapSource?>(TaskCreationOptions.RunContinuationsAsynchronously);
        BitmapSource image = BitmapSource.Create(1, 1, 96, 96, PixelFormats.Gray8, null, new byte[] { 127 }, 1);
        var requests = new List<(string Kind, int Position)>();
        var preview = new PreviewWindow(owner, settings, items,
            (item, _) =>
            {
                requests.Add(("frame", item.Position));
                return item.Position == 0 ? first.Task : Task.FromResult<BitmapSource?>(image);
            },
            [], null, loadThumbnail: (item, _) =>
            {
                requests.Add(("poster", item.Position));
                return Task.FromResult<BitmapSource?>(image);
            });
        try
        {
            preview.Show();
            await UntilAsync(() => requests.Contains(("frame", 0)));
            Check(requests.SequenceEqual([("poster", 0), ("poster", 1), ("frame", 0)]),
                "cold playback prioritizes only the two imminent posters");
            for (int i = 0; i < 8; i++)
            {
                preview.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, PresentationSource.FromVisual(preview),
                    0, Key.Right) { RoutedEvent = Keyboard.PreviewKeyDownEvent });
            }
            Check(requests.Count == 3, "rapid seeking queues no additional frame while the first is loading");
            first.SetResult(image);
            await UntilAsync(() => requests.Contains(("frame", 14)));
            Check(requests.Skip(3).Take(3).SequenceEqual([("poster", 8), ("poster", 9), ("frame", 8)]) &&
                requests.Count == 12, "seek prioritizes the final position and caps prefetch at six frames ahead");

            // The time label must keep one width at whole and fractional positions, otherwise the
            // seek bar beside it resizes and the controls jitter during playback.
            Slider seek = GalleryChildren<Slider>(preview)
                .Single(s => System.Windows.Automation.AutomationProperties.GetName(s) == "再生位置");
            TextBlock time = GalleryChildren<TextBlock>(preview)
                .Single(t => System.Text.RegularExpressions.Regex.IsMatch(t.Text, @"^\d+:\d\d\.\d / \d+:\d\d\.\d$"));
            preview.UpdateLayout();
            (double timeWidth, double seekWidth, int length) = (time.ActualWidth, seek.ActualWidth, time.Text.Length);
            var seen = new List<string>();
            foreach (double ms in new[] { 0.0, 1_000, 1_500, 2_000, 2_500 }.Where(ms => ms < seek.Maximum))
            {
                seek.Value = ms;
                seek.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, 0, MouseButton.Left)
                    { RoutedEvent = UIElement.PreviewMouseLeftButtonUpEvent });
                await UntilAsync(() => time.Text.StartsWith(DurationFormatting.PlaybackClock((ulong)seek.Value), StringComparison.Ordinal));
                preview.UpdateLayout();
                seen.Add(time.Text);
                Check(time.Text.Length == length && time.ActualWidth == timeWidth && seek.ActualWidth == seekWidth,
                    $"preview time label keeps its width at {time.Text}");
            }
            Check(seen.Any(text => text.Split(" / ")[0].EndsWith(".0", StringComparison.Ordinal)) &&
                seen.Any(text => text.Split(" / ")[0].EndsWith(".5", StringComparison.Ordinal)),
                $"preview time label covers whole and half seconds: {string.Join(", ", seen)}");
        }
        finally
        {
            first.TrySetResult(image);
            preview.Close();
        }
    }

    private static void CheckPreviewMusicLoop()
    {
        PreviewTrack[] tracks = [new("first.wav", 3000), new("second.wav", 4500), new("third.wav", 2500)];
        var loop = new MusicOptions(4000, 100, true);
        // After joining the 10s soundtrack, its first 4s are trimmed. The 6s remainder repeats.
        Check(PreviewWindow.MusicPositionAt(tracks, loop, 0) == (1, 1000), "start within second track");
        Check(PreviewWindow.MusicPositionAt(tracks, loop, 3500) == (2, 0) &&
            PreviewWindow.AfterMusicTrack(tracks, loop, 1) == (2, 0), "seek and playback advance to third track");
        Check(PreviewWindow.MusicPositionAt(tracks, loop, 5999) == (2, 2499), "last millisecond of loop");
        Check(PreviewWindow.MusicPositionAt(tracks, loop, 6000) == (1, 1000) &&
            PreviewWindow.AfterMusicTrack(tracks, loop, 2) == (1, 1000), "seek and playback repeat the trimmed start");
        Check(PreviewWindow.MusicPositionAt(tracks, loop, 12001) == (1, 1001), "seek past multiple loops");
        var once = loop with { LoopMusic = false };
        Check(PreviewWindow.MusicPositionAt(tracks, once, 6000) is null &&
            PreviewWindow.AfterMusicTrack(tracks, once, 2) is null, "nonlooping music ends");
        Check(PreviewWindow.MusicPositionAt(tracks, loop with { StartMs = 10000 }, 0) is null &&
            PreviewWindow.MusicPositionAt([], loop, 0) is null, "empty trimmed soundtrack stays silent");
        Check(PreviewWindow.MusicPositionAt(tracks, loop with { StartMs = 0 }, 10001) == (0, 1),
            "untrimmed soundtrack loops from zero");
    }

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
                var host = new FixtureHost(fixtures, editableUnselected: true);
                string firstTrack = Path.Combine(tempDir, "first.mp3");
                string secondTrack = Path.Combine(tempDir, "second.mp3");
                File.WriteAllBytes(firstTrack, []);
                File.WriteAllBytes(secondTrack, []);
                prefs.SaveProjectMusic(1, new SavedProjectMusic([firstTrack, secondTrack], StartMs: 1234));
                string? chosenMusic = null;
                int musicChoices = 0;
                window = new MainWindow(host, syntheticTest: true, showWelcomeOnLaunch: true, preferences: prefs)
                {
                    Title = "Looment — かんたんモード試験",
                    ChooseMusicFile = () => { musicChoices++; return chosenMusic; }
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

                var playlist = Element<TextBlock>(window, "ExtraMusicText");
                await UntilAsync(() => playlist.Text.Contains("second.mp3", StringComparison.Ordinal));
                Check(Element<TextBox>(window, "MusicStartBox").Text == "1.234",
                    "restored music keeps the saved millisecond offset");
                Click(window, "SimpleMusicButton");
                Check(musicChoices == 1 && playlist.Visibility == Visibility.Visible &&
                    playlist.Text.Contains("second.mp3", StringComparison.Ordinal),
                    "cancelling the simple-mode picker retains the existing playlist");
                chosenMusic = firstTrack;
                Click(window, "SimpleMusicButton");
                Check(prefs.GetProjectMusic(1) is { StartMs: 1234, Tracks.Count: 1 } savedMusic &&
                    savedMusic.Tracks[0] == firstTrack && playlist.Visibility == Visibility.Collapsed,
                    "confirming the simple-mode picker replaces all tracks");
                Click(window, "SimpleClearMusicButton");

                var simpleCount = Element<TextBox>(window, "SimpleTargetCount");
                var simpleLayout = Element<ComboBox>(window, "SimpleLayout");
                Element<DatePicker>(window, "SimpleFirstDate").SelectedDate = null;
                Element<DatePicker>(window, "SimpleLastDate").SelectedDate = null;
                simpleCount.Text = "30";
                simpleLayout.SelectedIndex = 1; // Portrait1080p

                // 5. Auto-select and advance to Step 3 (Save & Photo Selection).
                Click(window, "SimpleCreateMovieButton");
                await UntilAsync(() =>
                    Element<FrameworkElement>(window, "SimpleSavePane").Visibility == Visibility.Visible &&
                    Element<ListBox>(window, "SimpleSlotsList").Items.Count == 2);
                Check(host.LastSettings?["settings"]?["output"]?.GetValue<string>() == "Portrait1080p",
                    "simple mode sends chosen orientation to host");
                Check(host.LastSettings!["settings"]!["first"] is null && host.LastSettings["settings"]!["last"] is null,
                    "open period survives auto-selection");
                Check(host.LastSettings?["settings"]?["target"]?.GetValue<uint>() == 30,
                    "simple mode sends chosen target photo count to host");
                Check(host.PeoplePages == 0, "default selection skips face detection");
                Check(Element<TextBlock>(window, "StepBadgeText").Text == "ステップ 3 / 3",
                    "step badge shows 3 / 3");
                Check(Element<Button>(window, "SimplePreviewButton").IsEnabled,
                    "preview button is enabled after auto-selection");

                // 6. Verify all-photos view distinguishes selected vs unselected and allows both exclude and re-include.
                var simpleList = Element<ListBox>(window, "SimpleSlotsList");
                await UntilAsync(() => ((PhotoCard)simpleList.Items[1]).Thumbnail is not null);
                simpleList.SelectedIndex = 0;
                var checkZoom = window.Dispatcher.InvokeAsync(() =>
                {
                    Window zoom = window.OwnedWindows.Cast<Window>().Single();
                    try
                    {
                        Image photo = GalleryChildren<Image>(zoom).Single();
                        photo.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, 0, MouseButton.Left)
                            { RoutedEvent = UIElement.MouseLeftButtonUpEvent });
                        Check(zoom.IsVisible, "releasing the opening double-click keeps the zoom visible");
                        photo.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, 0, MouseButton.Left)
                            { RoutedEvent = UIElement.MouseLeftButtonDownEvent });
                        photo.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, 0, MouseButton.Left)
                            { RoutedEvent = UIElement.MouseLeftButtonUpEvent });
                        Check(!zoom.IsVisible, "a new click on the enlarged photo closes the zoom");
                    }
                    finally
                    {
                        if (zoom.IsVisible) zoom.Close();
                    }
                }, System.Windows.Threading.DispatcherPriority.ApplicationIdle);
                simpleList.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, 0, MouseButton.Left)
                    { RoutedEvent = Control.MouseDoubleClickEvent });
                await checkZoom;
                var includeBtn = Element<Button>(window, "SimpleIncludePhotoButton");
                var excludeBtn = Element<Button>(window, "SimpleExcludePhotoButton");
                var resetBtn = Element<Button>(window, "SimpleResetPhotoButton");
                simpleList.SelectedIndex = 1;
                Check(((PhotoCard)simpleList.SelectedItem).Excluded && resetBtn.IsEnabled,
                    "a previously saved exclusion is visible and clearable on opening the project");
                Click(window, "SimpleResetPhotoButton");
                await UntilAsync(() => !((PhotoCard)simpleList.SelectedItem).Excluded && !resetBtn.IsEnabled);
                Check(host.LastEdits?["edits"]?[0]?["Media"]?["change"]?.GetValue<string>() == "Clear",
                    "reset clears the recovered edit");
                Click(window, "SimpleUndoButton");
                await UntilAsync(() => ((PhotoCard)simpleList.SelectedItem).Excluded && resetBtn.IsEnabled);
                var pageText = Element<TextBlock>(window, "SimplePhotosPageText");
                Click(window, "SimpleNextSlotsButton");
                await UntilAsync(() => Element<Button>(window, "SimplePrevSlotsButton").IsEnabled);
                Check(simpleList.Items.Count == 1 && pageText.Text == "3〜3件目",
                    "advancing the simple photo list shows the range of the new page");
                Click(window, "SimplePrevSlotsButton");
                await UntilAsync(() => Element<Button>(window, "SimpleNextSlotsButton").IsEnabled);
                Check(simpleList.Items.Count == 2 && pageText.Text == "1〜2件目（続きあり）",
                    "returning to the first page restores its range");
                // Item 0 is selected (slot 0) -> exclude enabled, include disabled.
                simpleList.SelectedIndex = 0;
                await UntilAsync(() => excludeBtn.IsEnabled && !includeBtn.IsEnabled);
                Click(window, "SimpleExcludePhotoButton");
                await UntilAsync(() =>
                    host.LastEdits?["edits"]?[0]?["Media"]?["change"]?["Decision"]?.GetValue<string>() == "Exclude" &&
                    Element<Button>(window, "SimpleReselectButton").IsEnabled);

                // Item 1 is unselected -> include enabled, exclude disabled; clicking re-includes with Pin.
                simpleList.SelectedIndex = 1;
                await UntilAsync(() => includeBtn.IsEnabled && !excludeBtn.IsEnabled);
                Click(window, "SimpleIncludePhotoButton");
                await UntilAsync(() =>
                    host.LastEdits?["edits"]?[0]?["Media"]?["change"]?["Decision"]?.GetValue<string>() == "Pin" &&
                    Element<Button>(window, "SimpleReselectButton").IsEnabled);

                // Filter switching: selected only (1 item), unselected only (1 item), back to all (2 items).
                Click(window, "SimpleFilterSelectedButton");
                await UntilAsync(() => simpleList.Items.Count == 1);
                Click(window, "SimpleFilterUnselectedButton");
                await UntilAsync(() => simpleList.Items.Count == 1);
                Click(window, "SimpleFilterAllButton");
                await UntilAsync(() => simpleList.Items.Count == 2);

                // 7. Verify PreviewWindow loads Theme.xaml so its buttons use the refreshed UI style.
                var previewSettings = new ProjectSettings("テスト", new WireDay(2026, 1, 1), new WireDay(2026, 1, 2),
                    1, null, 1, 1, true, "Landscape1080p");
                var previewWindow = new PreviewWindow(window, previewSettings,
                    [new PreviewItem("Slide", null, null, null, null, new TitleSlide("テスト"), 0)],
                    (_, _) => Task.FromResult<BitmapSource?>(null), [new PreviewTrack("fixture.wav", 3000)], null);
                var slider = (Slider)LogicalTreeHelper.FindLogicalNode(previewWindow, "PreviewVolume");
                slider.Value = 37;
                Check(((StackPanel)slider.Parent).Children.OfType<TextBlock>().Single().Text == "37%",
                    "preview volume updates immediately");
                Check(previewWindow.Resources.MergedDictionaries.Count > 0, "preview window loads Theme.xaml");
                Check(previewWindow.TryFindResource("Primary") is Style, "preview window resolves Primary button style");
                await CheckPreviewSeekAsync(window, previewSettings);

                // 8. Switch to Detailed Mode via sidebar toggle and confirm state carries over.
                Click(window, "DetailedModeButton");
                await UntilAsync(() => !window.IsSimpleMode && detailedNav.Visibility == Visibility.Visible);
                Check(simpleNav.Visibility == Visibility.Collapsed, "simple navigation collapses in detailed mode");
                Check(!prefs.Load().SimpleMode, "detailed mode choice is persisted");
                Check(Element<FrameworkElement>(window, "TimelinePane").Visibility == Visibility.Visible,
                    "switching from simple step 3 opens detailed timeline pane");
                detailedNav.SelectedIndex = 3;
                var catalog = Element<ListBox>(window, "CatalogList");
                await UntilAsync(() => catalog.Items.Count == 2 && Element<Button>(window, "UndoButton").IsEnabled);
                catalog.SelectedIndex = 1;
                await UntilAsync(() => Element<Button>(window, "ClearSelectedButton").IsEnabled && Element<Button>(window, "UndoButton").IsEnabled);
                Click(window, "UndoButton");
                await UntilAsync(() => Element<Button>(window, "RedoButton").IsEnabled);
                catalog.SelectedIndex = 1;
                Check(catalog.SelectedItem is PhotoCard { Excluded: true } &&
                    Element<Button>(window, "ClearSelectedButton").IsEnabled,
                    "undo restores the excluded candidate and its reset action");
                Click(window, "RedoButton");
                await UntilAsync(() => Element<Button>(window, "UndoButton").IsEnabled && !Element<Button>(window, "RedoButton").IsEnabled);
                Check(catalog.Items[1] is PhotoCard { Selected: true, Excluded: false } pinned &&
                    pinned.BadgeText.StartsWith("★", StringComparison.Ordinal),
                    "redo restores the adopted photo and its pin badge");

                // Save an advanced preference and then plan from simple mode.
                detailedNav.SelectedIndex = 2;
                await UntilAsync(() => Element<Button>(window, "SaveSettingsButton").IsEnabled);
                Element<Expander>(window, "AdvancedSettingsExpander").IsExpanded = true;
                var style = Element<ComboBox>(window, "SelectionStylePicker");
                var people = Element<CheckBox>(window, "PreferPeople");
                Check(style.SelectedValue as string == "Balanced" && people.IsChecked == false, "default selection controls");
                style.SelectedValue = "PhotoCount";
                people.IsChecked = true;
                Click(window, "SaveSettingsButton");
                await UntilAsync(() => host.LastSettings?["settings"]?["selection_style"]?.GetValue<string>() == "PhotoCount"
                    && Element<Button>(window, "SaveSettingsButton").IsEnabled);
                Check(host.PeoplePages == 0 && people.IsChecked == true, "saving the preference alone skips face detection");

                Click(window, "SimpleModeButton");
                await UntilAsync(() => window.IsSimpleMode && simpleNav.Visibility == Visibility.Visible);
                Check(prefs.Load().SimpleMode, "simple mode choice is persisted again");
                simpleNav.SelectedIndex = 1;
                await UntilAsync(() => Element<Button>(window, "SimpleCreateMovieButton").IsEnabled);
                Click(window, "SimpleCreateMovieButton");
                await UntilAsync(() => Element<FrameworkElement>(window, "SimpleSavePane").Visibility == Visibility.Visible);
                Check(host.PeoplePages == 2 && host.LastSettings?["settings"]?["prefer_people"]?.GetValue<bool>() == true
                    && host.LastSettings["settings"]?["selection_style"]?.GetValue<string>() == "PhotoCount",
                    "simple mode preserves the saved advanced choice and completes face preparation before selection");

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
