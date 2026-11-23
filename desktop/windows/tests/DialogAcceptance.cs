using System.IO;
using System.Windows;
using System.Windows.Controls;
using Momentia.Desktop;

namespace Momentia.Desktop.Tests;

internal static partial class Program
{
    private static int RunDialogAcceptance(string encoderDirectory, bool automatic = false)
    {
        string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        Check(HostProcess.IsLocalAppDirectory(local) && HostProcess.IsLocalAppDirectory(encoderDirectory), "local native dialog fixtures");
        string directory = Path.Combine(local, $"MomentiaDesktopSmokeExport-{Guid.NewGuid():N}");
        Directory.CreateDirectory(directory);
        Check(HostProcess.IsLocalAppDirectory(directory), "local dialog output directory");
        string output = Path.Combine(directory, "Momentia.mp4");
        string recovered = Path.Combine(directory, "Momentia-recovered.mp4");
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var window = new MainWindow
        {
            Title = "Momentia 合成ダイアログ試験 — 準備中",
            ExposeDialogsForTest = !automatic,
            EncoderDialogDirectory = encoderDirectory,
            ExportDialogDirectory = directory
        };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            try
            {
                window.Show();
                await OpenSyntheticReviewAsync(window);
                await GoToConnectedScreenAsync(window, 4, "EncoderButton");
                using var modes = new ModalModeObservation();
                window.PathPhaseForTest = modes.SetPhase;
                var export = Element<Button>(window, "ExportButton");
                var statusText = Element<TextBlock>(window, "StatusText");
                modes.SetPhase("encoder-configuration");
                await Step("Space 候補からエンコーダフォルダーを選ぶ", "EncoderButton", () =>
                    export.IsEnabled && statusText.Text.StartsWith("エンコーダの検証結果", StringComparison.Ordinal),
                    () => UseTestDialogAsync("エンコーダのフォルダーを選択"));
                var title = Element<TextBlock>(window, "JobTitle");
                var outputLocation = Element<TextBox>(window, "JobOutputLocation");
                string lastJob = title.Text;
                modes.SetPhase("output-picker-cancel");
                await Step("Space 保存先を開いてEscで取り消す", "ExportButton", () =>
                    export.IsEnabled && statusText.Text.Contains("選択を取り消しました", StringComparison.Ordinal),
                    () => UseTestDialogAsync("書き出すMP4の保存先を選択", cancel: true));
                Check(title.Text == lastJob && !File.Exists(output), "cancelling the path picker has no job or output");
                modes.SetPhase("first-export");
                await Step("Space 候補からMP4の保存先を選ぶ", "ExportButton", () =>
                    title.Text.EndsWith("完了", StringComparison.Ordinal) && outputLocation.IsVisible && outputLocation.Text == output,
                    () => SelectAndConfirmOutputAsync());
                modes.SetPhase("verify-first-mp4");
                byte[] original = CheckMp4(output);

                await GoToConnectedScreenAsync(window, 4, "ExportButton");
                modes.SetPhase("collision");
                await Step("Space 完成済みと同じ保存先を選ぶ", "ExportButton", () =>
                    title.Text.EndsWith("失敗", StringComparison.Ordinal) &&
                    Element<TextBlock>(window, "JobDetail").Text.Contains("同名の出力", StringComparison.Ordinal),
                    () => SelectAndConfirmOutputAsync());
                modes.SetPhase("verify-protected-mp4");
                Check(original.AsSpan().SequenceEqual(CheckMp4(output)), "same-name job keeps original output");

                await GoToConnectedScreenAsync(window, 4, "ExportButton");
                modes.SetPhase("new-name");
                await Step("Space 別の名前 Momentia-recovered.mp4 で保存", "ExportButton", () =>
                    title.Text.EndsWith("完了", StringComparison.Ordinal) && outputLocation.IsVisible && outputLocation.Text == recovered,
                    () => SelectAndConfirmOutputAsync(recovered));
                modes.SetPhase("verify-second-mp4");
                CheckMp4(recovered);
                modes.CheckUnchanged();
                Console.WriteLine("managed_folder_dialog=verified managed_save_dialog=completed picker_cancel=true collision_preserved=true new_name_completed=true");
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

        async Task Step(string prompt, string button, Func<bool> done, Func<Task> interact)
        {
            if (!automatic)
            {
                await WaitForInputAsync(window, prompt, Element<Button>(window, button), done);
                return;
            }
            Task action = interact();
            Click(window, button);
            await action;
            await UntilAsync(done);
        }
    }

    private static async Task SelectAndConfirmOutputAsync(string? path = null)
    {
        await UseTestDialogAsync("書き出すMP4の保存先を選択", path);
        await UseTestDialogAsync("書き出し先の確認", confirmation: true);
    }

    private static async Task UseTestDialogAsync(string title, string? path = null, bool cancel = false, bool confirmation = false)
    {
        LocalPathDialog? dialog = null;
        await UntilAsync(() => (dialog = Application.Current.Windows.OfType<LocalPathDialog>()
            .FirstOrDefault(window => window.IsVisible && window.Title == title)) is not null);
        await Task.Delay(250);
        if (cancel)
        {
            dialog!.DialogResult = false;
            return;
        }
        if (!confirmation)
        {
            if (path is null)
            {
                Element<ComboBox>(dialog!, "SuggestedPaths").SelectedIndex = 0;
            }
            else
            {
                Element<TextBox>(dialog!, "PathText").Text = path;
            }
        }
        Click(dialog!, "AcceptPath");
    }

    private sealed class ModalModeObservation : IDisposable
    {
        private readonly uint _baseline = GetErrorMode();
        private readonly Timer _sampler;
        private int _samples;
        private int _changed;
        private string _phase = "setup";

        internal ModalModeObservation() => _sampler = new Timer(_ =>
        {
            Interlocked.Increment(ref _samples);
            uint actual = GetErrorMode();
            if (actual != _baseline && Interlocked.CompareExchange(ref _changed, 1, 0) == 0)
            {
                Console.Error.WriteLine($"mode_change_phase={Volatile.Read(ref _phase)} expected=0x{_baseline:x} actual=0x{actual:x}");
            }
        }, null, 10, 10);

        internal void CheckUnchanged()
        {
            int samples = Volatile.Read(ref _samples);
            Console.WriteLine($"managed_modal_mode=0x{_baseline:x} samples={samples} final=0x{GetErrorMode():x}");
            Check((_baseline & 3) == 3 && GetErrorMode() == _baseline &&
                Volatile.Read(ref _changed) == 0 && samples >= 10, "process error mode remains active throughout modal operations");
        }

        internal void SetPhase(string phase) => Volatile.Write(ref _phase, phase);
        public void Dispose() => _sampler.Dispose();
    }

    private static int RunManagedDialogModeProbe(bool keyboard = false)
    {
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        int status = 1;
        app.Startup += (_, _) =>
        {
            try
            {
                using var modes = new ModalModeObservation();
                modes.SetPhase("videos-known-folder");
                for (int i = 0; i < 400; i++)
                {
                    _ = Environment.GetFolderPath(Environment.SpecialFolder.MyVideos, Environment.SpecialFolderOption.DoNotVerify);
                }
                modes.SetPhase("fixed-volume-free-space");
                string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
                DriveInfo systemDrive = new(Path.GetPathRoot(local)!);
                if (systemDrive.DriveType == DriveType.Fixed)
                {
                    for (int i = 0; i < 400; i++)
                    {
                        _ = systemDrive.AvailableFreeSpace;
                    }
                }
                modes.SetPhase("managed-modal");
                var dialog = new LocalPathDialog("合成モーダル診断", "診断専用", output: true,
                    [new KnownFolderChoice("合成パス", @"Z:\存在しない場所")])
                {
                    ShowInTaskbar = keyboard,
                    WindowStartupLocation = WindowStartupLocation.CenterScreen
                };
                if (!keyboard)
                {
                    dialog.Loaded += async (_, _) =>
                    {
                        await Task.Delay(350);
                        Element<ComboBox>(dialog, "SuggestedPaths").SelectedIndex = 0;
                        await Task.Delay(350);
                        Click(dialog, "AcceptPath");
                    };
                }
                ObserveDialogMode("managed", dialog.ShowDialog);
                Check(dialog.ChosenPath == @"Z:\存在しない場所\Momentia.mp4", "modal does not check the selected drive");
                modes.CheckUnchanged();
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error.Message);
            }
            finally
            {
                app.Shutdown(status);
            }
        };
        return app.Run();
    }
}
