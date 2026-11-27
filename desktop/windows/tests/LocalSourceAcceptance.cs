using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using Looment.Desktop;
using Looment.NativePreview;
using Microsoft.Win32;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern uint GetErrorMode();
    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern uint SetErrorMode(uint mode);

    private static void CheckNativeDialogPolicy()
    {
        const string testExe = "Looment.Desktop.Tests.exe";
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
            Check(ProcessPrivacy.TryRunNativeDialog(testExe, ProcessPrivacy.HasRequiredErrorMode, out bool ready) && ready,
                "dialog restores required diagnostics before asking for confirmation");
            SetErrorMode(original & ~2u);
            Check(!ProcessPrivacy.TryRunNativeDialog(testExe, () => invoked = true, out _, testRejectRemoteDestination: true) && !invoked,
                "repairing the process mode still rejects a remote dump destination before confirmation");

            SetErrorMode(original);
            Check(!ProcessPrivacy.TryRunNativeDialog(testExe, () =>
            {
                // Process-local fixture, covering whichever user-local dump destination is configured.
                Environment.SetEnvironmentVariable("OneDrive",
                    Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData));
                return true;
            }, out bool untrustedResult) && !untrustedResult, "changed dump destination fails readback");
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
        var owner = new Window { Title = "Looment 合成ダイアログ診断", Height = 520, Width = 780, Topmost = true };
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
        Check(ProcessPrivacy.TryRunNativeDialog("Looment.Desktop.Tests.exe", () =>
        {
            timer.Change(10, 10);
            T result = action();
            timer.Change(Timeout.Infinite, Timeout.Infinite);
            Console.WriteLine($"{kind}_after_native=0x{GetErrorMode():x}");
            return result;
        }, out _), "native dialog diagnostic restoration");
        Console.WriteLine($"{kind}_before=0x{baseline:x} {kind}_restored=0x{GetErrorMode():x}");
    }

    private static int RunLocalSourceAcceptance(string? fixture)
    {
        if (fixture is not null)
        {
            fixture = Path.TrimEndingDirectorySeparator(fixture);
            Check(Path.GetFileName(fixture) == "external-fixture" &&
                HostProcess.IsLocalAppDirectory(fixture), "dedicated local generated fixture container");
        }
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var window = new MainWindow(syntheticTest: true) { Title = "Looment 合成保存元試験", SourceDialogDirectory = fixture };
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
                    await CheckSourceDialogsAsync(window, fixture);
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
            }, "host_restart_required");
            Check(GetErrorMode() == (mode & ~2u), "rejected launch does not restore missing mode bits");
        }
        finally
        {
            SetErrorMode(mode);
        }
        Console.WriteLine("native_local_gate=closed native_demo_scan=available");
    }

    private static async Task CheckSourceDialogsAsync(MainWindow window, string fixture)
    {
        var sources = Element<ListBox>(window, "SourcesList");
        var entries = Element<ListBox>(window, "SourceEntriesList");
        var add = Element<Button>(window, "AddLocalSourceButton");
        var rebind = Element<Button>(window, "ReconnectLocalSourceButton");
        var scan = Element<Button>(window, "ScanButton");
        var status = Element<TextBlock>(window, "StatusText");
        await UntilAsync(() => add.IsEnabled);
        CheckReachable(window, "AddLocalSourceButton");
        Check(sources.Items.Count == 1 && sources.SelectedItem is SourceRow { MetadataOnly: false } && !rebind.IsEnabled,
            "built-in demo stays distinct from the unregistered source");
        await WaitForInputAsync(window, "Space 合成フォルダーを選び登録確認を取り消す", add, () =>
            add.IsEnabled && status.Text == "フォルダーの登録を取り消しました。");
        Check(sources.Items.Count == 1 && !rebind.IsEnabled, "cancelling confirmation did not enroll");

        await WaitForInputAsync(window, "Space 同じフォルダーを選び登録を確定", add, () =>
            rebind.IsEnabled && status.Text.StartsWith("写真フォルダーを登録", StringComparison.Ordinal));
        var enrolled = (SourceRow)sources.SelectedItem;
        Check(sources.Items.Count == 2 && enrolled is { MetadataOnly: true, Available: false, Observed: 0 } &&
            entries.Items.Count == 0 && !add.IsEnabled && (string)scan.Content == "写真一覧を読み取る",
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
        Directory.Move(oldPath, newPath);
        await ScanSourceAndReturnAsync(window, "確認待ち");
        Check(sources.SelectedItem is SourceRow { Available: false, Observed: 72 } offline &&
            offline.SourceId == enrolled.SourceId, "history kept metadata when moved source became unavailable");

        Check(!Element<Button>(window, "Reconnect").IsVisible, "host retry is hidden while connected");
        await UntilAsync(() => rebind.IsEnabled && sources.SelectedItem is SourceRow { MetadataOnly: true, Available: false } row &&
            row.SourceId == enrolled.SourceId);
        CheckReachable(window, "ReconnectLocalSourceButton");
        await WaitForInputAsync(window, "Space 移動後の合成フォルダーを選び再接続を確定", rebind, () =>
            rebind.IsEnabled && status.Text.StartsWith("フォルダーを再指定", StringComparison.Ordinal));
        Check(sources.SelectedItem is SourceRow { Available: false, Observed: 72 } rebound &&
            rebound.SourceId == enrolled.SourceId, "reconnect preserves the source key and waits for explicit metadata scan");
        await ScanSourceAndReturnAsync(window, "完了");
        await CheckMetadataPagesAsync(window, enrolled.SourceId);
        Console.WriteLine("native_source_cancel=true native_source_enrolled=true native_source_metadata=72 native_source_reconnected=true");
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
        Check(list.SelectedItem is SourceRow { MetadataOnly: true, Available: true, Observed: 72, Pending: 70, Unsupported: 2 } selected &&
            selected.SourceId == source, "metadata scan counts and original source key");
        Check(entries.Items.Count == 40 && next.IsEnabled, "first metadata page is bounded");
        var previous = Element<Button>(window, "PreviousEntriesButton");
        Check(!previous.IsEnabled, "first page has no previous page");
        var rows = entries.Items.Cast<SourceEntry>().ToList();
        Click(window, "NextEntriesButton");
        await UntilAsync(() => Element<Button>(window, "ScanButton").IsEnabled && !next.IsEnabled);
        rows.AddRange(entries.Items.Cast<SourceEntry>());
        Check(previous.IsEnabled, "last page has a previous page");
        Click(window, "PreviousEntriesButton");
        await UntilAsync(() => next.IsEnabled && !previous.IsEnabled);
        Check(entries.Items.Cast<SourceEntry>().SequenceEqual(rows.Take(40)), "previous restores the first metadata page");
        Check(rows.Count == 72 && rows.Select(row => row.LocationId).Distinct().Count() == 72 &&
            rows.All(row => row.SourceId == source && row.MediaId is null && row.RevisionId is null) &&
            rows.Count(row => row.Status == "unsupported") == 2, "metadata pages expose zero payload keys");
    }
}
