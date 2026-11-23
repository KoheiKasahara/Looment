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
                window.ObserveModalForTest = modes.MarkModal;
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
                modes.CheckModal();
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
        await UntilAsync(() => (dialog = FindInWindowDialog(title)) is not null);
        try
        {
            await Task.Delay(250);
            if (title == "書き出し先の確認")
            {
                string text = Element<TextBlock>(dialog!, "DialogGuidance").Text;
                Check(text.Contains("空き容量", StringComparison.Ordinal) &&
                    text.Contains("同期", StringComparison.Ordinal) &&
                    text.Contains(".mp4", StringComparison.OrdinalIgnoreCase), "selected output name, capacity, and sync notice");
            }
            if (cancel)
            {
                dialog!.Cancel();
                return;
            }
            if (!confirmation)
            {
                if (path is null)
                {
                    Element<ListBox>(dialog!, "SuggestedPaths").SelectedIndex = 0;
                }
                else
                {
                    Element<TextBox>(dialog!, "PathText").Text = path;
                }
            }
            Check(Element<Button>(dialog!, "AcceptPath").IsEnabled, "synthetic path dialog confirmation");
            Click(dialog!, "AcceptPath");
        }
        catch
        {
            if (dialog?.IsVisible == true)
            {
                dialog.Cancel();
            }
            throw;
        }
    }

    private static LocalPathDialog? FindInWindowDialog(string title) => Application.Current.Windows.OfType<MainWindow>()
        .Select(window => Element<ContentControl>(window, "PathModalContent").Content)
        .OfType<LocalPathDialog>().FirstOrDefault(panel => panel.IsVisible && panel.Title == title);

    private sealed class ModalModeObservation : IDisposable
    {
        private readonly uint _baseline = GetErrorMode();
        private readonly Timer _sampler;
        private int _modal;
        private int _modalSamples;
        private int _modalChanged;
        private int _outsideChanged;
        private string _phase = "setup";

        internal ModalModeObservation() => _sampler = new Timer(_ =>
        {
            bool modal = Volatile.Read(ref _modal) != 0;
            if (modal)
            {
                Interlocked.Increment(ref _modalSamples);
            }
            uint actual = GetErrorMode();
            if (actual != _baseline)
            {
                ref int changed = ref (modal ? ref _modalChanged : ref _outsideChanged);
                if (Interlocked.Increment(ref changed) == 1)
                {
                    Console.WriteLine($"mode_change_modal={modal} phase={Volatile.Read(ref _phase)}");
                }
            }
        }, null, 10, 10);

        private bool Preserved => (_baseline & 3) == 3 && GetErrorMode() == _baseline;
        private int Samples => Volatile.Read(ref _modalSamples);
        private int ModalChanges => Volatile.Read(ref _modalChanged);
        private int OutsideChanges => Volatile.Read(ref _outsideChanged);

        internal void CheckModal() =>
            Check(Preserved && ModalChanges == 0 && OutsideChanges == 0 && Samples >= 10,
                "process error mode throughout the managed modal acceptance flow");

        internal void MarkModal(bool active) => Volatile.Write(ref _modal, active ? 1 : 0);
        internal void SetPhase(string phase) => Volatile.Write(ref _phase, phase);
        public void Dispose()
        {
            _sampler.Dispose();
            Console.WriteLine($"managed_mode_preserved={Preserved} samples={Samples} " +
                $"modal_change_samples={ModalChanges} outside_change_samples={OutsideChanges}");
        }
    }
}
