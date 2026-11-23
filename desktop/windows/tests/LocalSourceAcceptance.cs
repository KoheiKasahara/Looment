using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using Momentia.Desktop;
using Momentia.NativePreview;
using Microsoft.Win32;

namespace Momentia.Desktop.Tests;

internal static partial class Program
{
    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern uint GetErrorMode();
    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern uint SetErrorMode(uint mode);

    private static void CheckNativeDialogPolicy()
    {
        const string testExe = "Momentia.Desktop.Tests.exe";
        uint original = GetErrorMode();
        string? originalOneDrive = Environment.GetEnvironmentVariable("OneDrive");
        try
        {
            uint additionalMode = original | 0x8000;
            SetErrorMode(additionalMode);
            Check(ProcessPrivacy.TryRunNativeDialog(testExe, () =>
            {
                SetErrorMode(1);
                return 27;
            }, out int answer) && answer == 27 && (GetErrorMode() & additionalMode) == additionalMode,
                "native-dialog guard restores prior mode bits");

            bool invoked = false;
            SetErrorMode(original & ~2u);
            Check(!ProcessPrivacy.TryRunNativeDialog(testExe, () => invoked = true, out _) && !invoked,
                "missing diagnostics control fails closed before showing a dialog");

            Check(!ProcessPrivacy.CheckPreservedErrorMode(testExe, original) && GetErrorMode() == (original & ~2u),
                "in-window preflight rejects lost protection without silently repairing it");

            SetErrorMode(original);
            Check(!ProcessPrivacy.TryRunNativeDialog(testExe, () =>
            {
                // Process-local fixture, covering whichever user-local dump destination is configured.
                Environment.SetEnvironmentVariable("OneDrive",
                    Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData));
                return true;
            }, out bool untrustedResult) && !untrustedResult, "changed dump destination fails readback");
            Check(!ProcessPrivacy.CheckPreservedErrorMode(testExe, original),
                "in-window readback rejects a dump destination under a synchronization root");
        }
        finally
        {
            Environment.SetEnvironmentVariable("OneDrive", originalOneDrive);
            SetErrorMode(original);
        }
    }

    private static int RunSourceDialogModeProbe(string fixture)
    {
        Check(Path.GetFileName(fixture) == "external-fixture" && HostProcess.IsLocalAppDirectory(fixture), "probe fixture");
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var owner = new Window { Title = "Momentia 合成ダイアログ診断", Height = 520, Width = 780, Topmost = true };
        int status = 1;
        app.Startup += (_, _) =>
        {
            try
            {
                owner.Show();
                var picker = new OpenFolderDialog { Title = "合成ダイアログ診断用フォルダー", InitialDirectory = fixture };
                ObserveDialogMode("folder", () => picker.ShowDialog(owner));
                var save = new SaveFileDialog
                {
                    Title = "合成ダイアログ診断用の保存先",
                    InitialDirectory = fixture,
                    FileName = "diagnostics-selection-only.mp4"
                };
                ObserveDialogMode("save", () => save.ShowDialog(owner));
                ObserveDialogMode("confirm", () =>
                    MessageBox.Show(owner, "合成試験の診断のみ", "合成診断の終了", MessageBoxButton.OKCancel));
                Check(ProcessPrivacy.TryApply(HostProcess.Executable, requireInherited: true, testRejectRemoteDestination: false),
                    "normal child launch diagnostics inheritance still verifies");
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error.Message);
            }
            finally
            {
                owner.Close();
                app.Shutdown(status);
            }
        };
        return app.Run();
    }

    private static void ObserveDialogMode<T>(string kind, Func<T> action)
    {
        uint baseline = GetErrorMode();
        int last = (int)baseline;
        using var timer = new Timer(_ =>
        {
            int current = (int)GetErrorMode();
            if (Interlocked.Exchange(ref last, current) != current)
            {
                Console.WriteLine($"{kind}_modal_sample=0x{current:x}");
            }
        }, null, Timeout.Infinite, Timeout.Infinite);
        Check(ProcessPrivacy.TryRunNativeDialog("Momentia.Desktop.Tests.exe", () =>
        {
            timer.Change(10, 10);
            T result = action();
            timer.Change(Timeout.Infinite, Timeout.Infinite);
            Console.WriteLine($"{kind}_after_native=0x{GetErrorMode():x}");
            return result;
        }, out _), "native dialog diagnostic restoration");
        Console.WriteLine($"{kind}_before=0x{baseline:x} {kind}_restored=0x{GetErrorMode():x}");
    }

    private static int RunLocalSourceAcceptance(string? fixture, bool automatic = false)
    {
        if (fixture is not null)
        {
            fixture = Path.TrimEndingDirectorySeparator(fixture);
            Check(Path.GetFileName(fixture) == "external-fixture" &&
                HostProcess.IsLocalAppDirectory(fixture), "dedicated local generated fixture container");
        }
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var window = new MainWindow
        {
            Title = "Momentia 合成保存元試験",
            SourceDialogDirectory = fixture is null ? null : Path.Combine(fixture, "生成した選択元")
        };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            try
            {
                window.Width = window.MinWidth;
                window.Height = window.MinHeight;
                window.Show();
                await UntilAsync(() => Element<Button>(window, "DemoButton").IsEnabled);
                Click(window, "DemoButton");
                await UntilAsync(() => Element<Button>(window, "ScanButton").IsEnabled);
                if (fixture is null)
                {
                    CheckLockedSourceControls(window);
                }
                else
                {
                    using var modes = new ModalModeObservation();
                    window.ObserveModalForTest = modes.MarkModal;
                    await CheckSourceDialogsAsync(window, fixture, modes, automatic);
                    modes.CheckModal();
                }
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

    private static void CheckLockedSourceControls(MainWindow window)
    {
        var local = Element<TextBlock>(window, "LocalSourceGuidance");
        Check(local.Text.Contains("個人フォルダーの登録は無効", StringComparison.Ordinal), "normal build gate visible");
        Check(!Element<Button>(window, "AddLocalSourceButton").IsEnabled &&
            !Element<Button>(window, "ReconnectLocalSourceButton").IsEnabled &&
            Element<ListBox>(window, "SourcesList").SelectedItem is SourceRow { MetadataOnly: false } &&
            Element<Button>(window, "ScanButton").IsEnabled, "normal build does not offer a folder picker");
        uint mode = GetErrorMode();
        try
        {
            SetErrorMode(mode & ~2u);
            ExpectFault(() =>
            {
                HostProcess unexpected = HostProcess.Launch();
                unexpected.DisposeAsync().AsTask().GetAwaiter().GetResult();
            }, "privacy_policy");
        }
        finally
        {
            SetErrorMode(mode);
        }
        Console.WriteLine("native_local_gate=closed native_demo_scan=available");
    }

    private static async Task CheckSourceDialogsAsync(MainWindow window, string fixture, ModalModeObservation modes, bool automatic)
    {
        var sources = Element<ListBox>(window, "SourcesList");
        var entries = Element<ListBox>(window, "SourceEntriesList");
        var add = Element<Button>(window, "AddLocalSourceButton");
        var rebind = Element<Button>(window, "ReconnectLocalSourceButton");
        var scan = Element<Button>(window, "ScanButton");
        var status = Element<TextBlock>(window, "StatusText");
        var statusBar = Element<Border>(window, "StatusBar");
        await UntilAsync(() => add.IsEnabled);
        CheckReachable(window, "AddLocalSourceButton");
        Check(sources.Items.Count == 1 && sources.SelectedItem is SourceRow { MetadataOnly: false } && !rebind.IsEnabled,
            "built-in demo stays distinct from the unregistered source");
        modes.SetPhase("enrollment-cancel");
        await Step("Space 合成フォルダーを選び登録確認を取り消す", add, () =>
            add.IsEnabled && status.Text == "保存元の操作を取り消しました。",
            "登録する合成フォルダーを選択", "合成フォルダーの登録", cancel: true);
        Check(sources.Items.Count == 1 && !rebind.IsEnabled, "cancelling confirmation did not enroll");

        modes.SetPhase("enrollment");
        await Step("Space 同じフォルダーを選び登録を確定", add, () =>
            rebind.IsEnabled && status.Text.StartsWith("保存元を登録", StringComparison.Ordinal),
            "登録する合成フォルダーを選択", "合成フォルダーの登録");
        var enrolled = (SourceRow)sources.SelectedItem;
        Check(sources.Items.Count == 2 && enrolled is { MetadataOnly: true, Available: false, Observed: 0 } &&
            entries.Items.Count == 0 && !add.IsEnabled && (string)scan.Content == "メタデータを走査",
            "new enrollment is metadata-only and has not automatically scanned");

        CheckReachable(window, "ScanButton");
        await ScanSourceAndReturnAsync(window, "完了");
        await CheckMetadataPagesAsync(window, enrolled.SourceId);

        // The grant supplied to this test covers the generated fixture only.
        string oldPath = Path.Combine(fixture, "生成した選択元");
        string newPath = Path.Combine(fixture, "移動後の選択元");
        Check(Path.GetDirectoryName(oldPath) == fixture && Path.GetDirectoryName(newPath) == fixture &&
            HostProcess.IsLocalAppDirectory(oldPath) && !Directory.Exists(newPath) && !File.Exists(newPath),
            "rename stays within the verified fixture container");
        Console.WriteLine($"fixture_move_before_mode=0x{GetErrorMode():x}");
        modes.SetPhase("fixture-move");
        Directory.Move(oldPath, newPath);
        Console.WriteLine($"fixture_move_after_mode=0x{GetErrorMode():x}");
        modes.SetPhase("offline-scan");
        await ScanSourceAndReturnAsync(window, "確認待ち");
        await UntilAsync(() => sources.SelectedItem is SourceRow { Available: false, Observed: 72 } offline &&
            offline.SourceId == enrolled.SourceId);

        Console.WriteLine($"before_reconnect_mode=0x{GetErrorMode():x}");
        modes.SetPhase("host-reconnect");
        var reconnect = Element<Button>(window, "Reconnect");
        int denied = 0;
        bool Reconnected() => rebind.IsEnabled && sources.SelectedItem is SourceRow
        {
            MetadataOnly: true, Available: false
        } row && row.SourceId == enrolled.SourceId;
        for (int attempt = 0; attempt < 3 && (attempt == 0 || !Reconnected()); attempt++)
        {
            if (attempt > 0)
            {
                await Task.Delay(700);
                Console.WriteLine("source_host_reconnect_user_retry=true");
            }
            Click(window, "Reconnect");
            await UntilAsync(() => reconnect.IsEnabled && (Reconnected() ||
                (statusBar.IsVisible && status.Text == Labels.Error("privacy_policy"))));
            if (!Reconnected())
            {
                denied++;
            }
        }
        Console.WriteLine($"source_host_reconnect_denied={denied} source_host_reconnect_succeeded={Reconnected()}");
        Check(Reconnected(), "explicit host reconnect with the unchanged policy");
        CheckReachable(window, "ReconnectLocalSourceButton");
        modes.SetPhase("enrollment-rebind");
        await Step("Space 移動後の合成フォルダーを選び再接続を確定", rebind, () =>
            rebind.IsEnabled && status.Text.StartsWith("保存元を再接続", StringComparison.Ordinal),
            "再接続する合成フォルダーを選択", "合成フォルダーの再接続", newPath);
        Check(sources.SelectedItem is SourceRow { Available: false, Observed: 72 } rebound &&
            rebound.SourceId == enrolled.SourceId, "reconnect preserves the source key and waits for explicit metadata scan");
        await ScanSourceAndReturnAsync(window, "完了");
        await CheckMetadataPagesAsync(window, enrolled.SourceId);
        Console.WriteLine("native_source_cancel=true native_source_enrolled=true native_source_metadata=72 native_source_reconnected=true");

        async Task Step(string prompt, Button button, Func<bool> done, string chooser, string confirmation,
            string? directory = null, bool cancel = false)
        {
            if (!automatic)
            {
                await WaitForInputAsync(window, prompt, button, done);
                return;
            }
            button.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            await UseTestDialogAsync(chooser, path: directory);
            await UseTestDialogAsync(confirmation, cancel: cancel, confirmation: true);
            await UntilAsync(done);
        }
    }

    private static async Task ScanSourceAndReturnAsync(MainWindow window, string terminal)
    {
        var navigation = Element<ListBox>(window, "Navigation");
        var title = Element<TextBlock>(window, "JobTitle");
        var scan = Element<Button>(window, "ScanButton");
        string previous = title.Text;
        await UntilAsync(() => scan.IsEnabled);
        Click(window, "ScanButton");
        await UntilAsync(() => navigation.SelectedIndex == 5 && title.Text != previous &&
            title.Text.EndsWith(terminal, StringComparison.Ordinal));
        navigation.SelectedIndex = 1;
        await UntilAsync(() => scan.IsEnabled && Element<Button>(window, "ReconnectLocalSourceButton").IsEnabled);
    }

    private static async Task CheckMetadataPagesAsync(MainWindow window, string source)
    {
        var list = Element<ListBox>(window, "SourcesList");
        var entries = Element<ListBox>(window, "SourceEntriesList");
        var next = Element<Button>(window, "NextEntriesButton");
        await UntilAsync(() => list.SelectedItem is SourceRow
        {
            MetadataOnly: true, Available: true, Observed: 72, Pending: 70, Unsupported: 2
        } selected && selected.SourceId == source && entries.Items.Count == 40 && next.IsEnabled);
        var rows = entries.Items.Cast<SourceEntry>().ToList();
        Click(window, "NextEntriesButton");
        await UntilAsync(() => Element<Button>(window, "ScanButton").IsEnabled && !next.IsEnabled);
        rows.AddRange(entries.Items.Cast<SourceEntry>());
        Check(rows.Count == 72 && rows.Select(row => row.LocationId).Distinct().Count() == 72 &&
            rows.All(row => row.SourceId == source && row.MediaId is null && row.RevisionId is null) &&
            rows.Count(row => row.Status == "unsupported") == 2, "metadata pages expose zero payload keys");
    }
}
