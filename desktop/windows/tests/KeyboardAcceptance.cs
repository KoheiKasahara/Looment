using System.Globalization;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Threading;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    private static int RunKeyboardAcceptance()
    {
        CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("ja-JP");
        CultureInfo.CurrentUICulture = CultureInfo.CurrentCulture;
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var window = new MainWindow(syntheticTest: true) { Title = "Looment 合成キー試験 — 準備中" };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            try
            {
                window.Show();
                await OpenSyntheticReviewAsync(window);
                await CheckReviewKeysAsync(window);
                await CheckOrderAndBurstKeysAsync(window);
                Console.WriteLine("physical_keys=pin,exclude,date,event,order,burst,undo");
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error.Message);
                Console.Error.WriteLine(Element<TextBlock>(window, "StatusText").Text);
            }
            finally
            {
                window.Close();
                await window.CloseHostAsync();
                app.Shutdown(status);
            }
        };
        return app.Run();
    }

    private static async Task CheckReviewKeysAsync(MainWindow window)
    {
        var ready = Element<Button>(window, "SelectAgainButton");
        var catalog = Element<ListBox>(window, "CatalogList");
        var slots = Element<ComboBox>(window, "BurstSlotPicker");
        await UntilAsync(() => ready.IsEnabled);
        SelectionSlot original = slots.Items.Cast<SelectionSlot>().Last(slot => slot.Capture is not null && slot.Manual is null);
        AssetKey key = original.Selected;
        SelectionSlot? Current() => slots.Items.Cast<SelectionSlot>().FirstOrDefault(slot => slot.Selected == key);
        ListBoxItem Item() => FocusPhoto(window, catalog, key);

        await WaitForInputAsync(window, "F 固定", Item(), () => ready.IsEnabled && Current()?.Manual?.Decision == "Pin");
        await WaitForInputAsync(window, "Ctrl+Z 固定を解除", Item(), () => ready.IsEnabled && Current() is { Manual: null });
        await WaitForInputAsync(window, "E 除外", Item(), () => ready.IsEnabled && Current() is null);
        await WaitForInputAsync(window, "Ctrl+Z 除外を解除", Item(), () => ready.IsEnabled && Current() is { Manual: null });

        FocusPhoto(window, catalog, key);
        var time = Element<TextBox>(window, "CorrectionTime");
        var eventField = Element<TextBox>(window, "CorrectionEvent");
        Element<Expander>(window, "CorrectionPanel").IsExpanded = true;
        time.Clear();
        await WaitForInputAsync(window, "時刻欄へ 12:47 を入力", time, () => time.Text == "12:47");
        await WaitForInputAsync(window, "Space 日時を保存", Element<Button>(window, "SaveCorrectionButton"), () =>
            ready.IsEnabled && Current() is { Manual.CaptureOverridden: true, Capture.Millis: 46_020_000 });
        await WaitForInputAsync(window, "Ctrl+Z 日時を戻す", Item(), () => ready.IsEnabled && Current()?.Capture == original.Capture);

        eventField.Clear();
        await WaitForInputAsync(window, "イベント欄へ 204 を入力", eventField, () => eventField.Text == "204");
        await WaitForInputAsync(window, "Space イベントを保存", Element<Button>(window, "SaveEventButton"), () =>
            ready.IsEnabled && Current() is { Manual.EventOverridden: true, Event: { ValueKind: JsonValueKind.Object } value } &&
            value.TryGetProperty("Manual", out var manual) && manual.GetInt64() == 204);
        await WaitForInputAsync(window, "Ctrl+Z イベントを戻す", Item(), () => ready.IsEnabled && Current() is { Manual: null });
    }

    private static async Task CheckOrderAndBurstKeysAsync(MainWindow window)
    {
        var nav = Element<ListBox>(window, "Navigation");
        var timeline = Element<ListBox>(window, "TimelineList");
        nav.SelectedIndex = 4;
        await UntilAsync(() => timeline.Items.Count > 1 && Element<Button>(window, "LaterButton").IsEnabled);
        AssetKey first = ((PhotoCard)timeline.Items[0]).Asset!;
        await WaitForInputAsync(window, "Ctrl+↓ 採用順を変更", FocusPhoto(window, timeline, first), () =>
            timeline.Items.Count > 1 && ((PhotoCard)timeline.Items[1]).Asset == first && Element<Button>(window, "EarlierButton").IsEnabled);
        await WaitForInputAsync(window, "Ctrl+Z 採用順を戻す", FocusPhoto(window, timeline, first), () =>
            timeline.Items.Count > 1 && ((PhotoCard)timeline.Items[0]).Asset == first && Element<Button>(window, "LaterButton").IsEnabled);

        nav.SelectedIndex = 3;
        var picker = Element<ComboBox>(window, "BurstSlotPicker");
        var list = Element<ListBox>(window, "BurstList");
        var ready = Element<Button>(window, "SelectAgainButton");
        await UntilAsync(() => ready.IsEnabled);
        Element<TabControl>(window, "ReviewTabs").SelectedIndex = 1;
        await UntilAsync(() => ready.IsEnabled);
        foreach (SelectionSlot slot in picker.Items.Cast<SelectionSlot>().Where(item => item.BurstAnchor is not null).ToArray())
        {
            picker.SelectedItem = slot;
            await UntilAsync(() => ready.IsEnabled);
            if (!Element<Button>(window, "SwapButton").IsEnabled || list.SelectedItem is not PhotoCard { Asset: { } replacement })
            {
                continue;
            }
            await WaitForInputAsync(window, "Enter 連写の写真を入れ替える", FocusPhoto(window, list, replacement), () =>
                ready.IsEnabled && SavedInSlot(picker, replacement, slot.Slot));
            await WaitForInputAsync(window, "Ctrl+Z 連写の入れ替えを戻す", Element<Button>(window, "UndoButton"), () =>
                ready.IsEnabled && SavedInSlot(picker, slot.Selected, slot.Slot));
            return;
        }
        throw new InvalidOperationException("keyboard acceptance burst missing");
    }

    private static bool SavedInSlot(ComboBox picker, AssetKey key, int slot) =>
        picker.Items.Cast<SelectionSlot>().Any(item => item.Selected == key && item.Slot == slot);

    private static ListBoxItem FocusPhoto(MainWindow window, ListBox list, AssetKey key)
    {
        PhotoCard photo = list.Items.Cast<PhotoCard>().First(item => item.Asset == key);
        list.SelectedItem = photo;
        list.ScrollIntoView(photo);
        window.UpdateLayout();
        return (ListBoxItem)list.ItemContainerGenerator.ContainerFromItem(photo);
    }

    private static async Task WaitForInputAsync(MainWindow window, string prompt, Control control, Func<bool> done)
    {
        window.UpdateLayout();
        window.Activate();
        await Dispatcher.Yield(DispatcherPriority.Input);
        Check(control.Focus() && control.IsKeyboardFocusWithin, "keyboard acceptance focus");
        window.Title = "Looment 合成キー試験 — " + prompt;
        Console.WriteLine($"keyboard_waiting={prompt}");
        using var deadline = new CancellationTokenSource(TimeSpan.FromMinutes(2));
        while (!done())
        {
            await Task.Delay(20, deadline.Token);
        }
        Console.WriteLine($"keyboard_ok={prompt}");
    }
}
