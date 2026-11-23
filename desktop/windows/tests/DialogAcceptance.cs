using System.IO;
using System.Windows;
using System.Windows.Controls;
using Momentia.Desktop;

namespace Momentia.Desktop.Tests;

internal static partial class Program
{
    private static int RunDialogAcceptance(string encoderDirectory)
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
            ExposeDialogsForTest = true,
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
                var export = Element<Button>(window, "ExportButton");
                var statusText = Element<TextBlock>(window, "StatusText");
                await WaitForInputAsync(window, "Space 候補からエンコーダフォルダーを選ぶ", Element<Button>(window, "EncoderButton"), () =>
                    export.IsEnabled && statusText.Text.StartsWith("エンコーダの検証結果", StringComparison.Ordinal));
                var title = Element<TextBlock>(window, "JobTitle");
                var outputLocation = Element<TextBox>(window, "JobOutputLocation");
                string lastJob = title.Text;
                await WaitForInputAsync(window, "Space 保存先を開いてEscで取り消す", export, () =>
                    export.IsEnabled && statusText.Text.Contains("選択を取り消しました", StringComparison.Ordinal));
                Check(title.Text == lastJob && !File.Exists(output), "cancelling the path picker has no job or output");
                await WaitForInputAsync(window, "Space 候補からMP4の保存先を選ぶ", export, () =>
                    title.Text.EndsWith("完了", StringComparison.Ordinal) && outputLocation.IsVisible && outputLocation.Text == output);
                byte[] original = CheckMp4(output);

                await GoToConnectedScreenAsync(window, 4, "ExportButton");
                await WaitForInputAsync(window, "Space 完成済みと同じ保存先を選ぶ", export, () =>
                    title.Text.EndsWith("失敗", StringComparison.Ordinal) &&
                    Element<TextBlock>(window, "JobDetail").Text.Contains("同名の出力", StringComparison.Ordinal));
                Check(original.AsSpan().SequenceEqual(CheckMp4(output)), "same-name job keeps original output");

                await GoToConnectedScreenAsync(window, 4, "ExportButton");
                await WaitForInputAsync(window, "Space 別の名前 Momentia-recovered.mp4 で保存", export, () =>
                    title.Text.EndsWith("完了", StringComparison.Ordinal) && outputLocation.IsVisible && outputLocation.Text == recovered);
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
    }

    private sealed class ModalModeObservation : IDisposable
    {
        private readonly uint _baseline = GetErrorMode();
        private readonly Timer _sampler;
        private int _samples;
        private int _changed;

        internal ModalModeObservation() => _sampler = new Timer(_ =>
        {
            Interlocked.Increment(ref _samples);
            if (GetErrorMode() != _baseline)
            {
                Interlocked.Exchange(ref _changed, 1);
            }
        }, null, 10, 10);

        internal void CheckUnchanged()
        {
            int samples = Volatile.Read(ref _samples);
            Check((_baseline & 3) == 3 && GetErrorMode() == _baseline &&
                Volatile.Read(ref _changed) == 0 && samples >= 10, "process error mode remains active throughout modal operations");
            Console.WriteLine($"managed_modal_mode=0x{_baseline:x} samples={samples}");
        }

        public void Dispose() => _sampler.Dispose();
    }
}
