using System.IO;
using System.Windows;
using System.Windows.Controls;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    private static void CheckExportFileNames()
    {
        DirectoryInfo directory = Directory.CreateTempSubdirectory("LoomentExportNames-");
        try
        {
            string requested = Path.Combine(directory.FullName, "運動会.秋.MP4");
            string second = Path.Combine(directory.FullName, "運動会.秋 (2).MP4");
            string third = Path.Combine(directory.FullName, "運動会.秋 (3).MP4");
            Check(MainWindow.AvailableExportPath(requested) == requested, "unused export name");
            File.WriteAllText(requested, "existing video");
            File.WriteAllText(Path.Combine(directory.FullName, "運動会.秋 (4).MP4"), "");
            Check(MainWindow.AvailableExportPath(requested) == second, "first available export number");
            Directory.CreateDirectory(second);
            Check(MainWindow.AvailableExportPath(requested) == third, "skip occupied export names");
            Check(File.ReadAllText(requested) == "existing video" && !Path.Exists(third), "choosing a name leaves files untouched");
        }
        finally
        {
            directory.Delete(recursive: true);
        }
    }

    private static int RunDialogAcceptance(string encoderDirectory)
    {
        string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        Check(HostProcess.IsLocalAppDirectory(local) && HostProcess.IsLocalAppDirectory(encoderDirectory), "local native dialog fixtures");
        string directory = Path.Combine(local, $"LoomentDesktopSmokeExport-{Guid.NewGuid():N}");
        Directory.CreateDirectory(directory);
        Check(HostProcess.IsLocalAppDirectory(directory), "local dialog output directory");
        string output = Path.Combine(directory, "Looment.mp4");
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var window = new MainWindow(syntheticTest: true)
        {
            Title = "Looment 合成ダイアログ試験 — 準備中",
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
                var export = Element<Button>(window, "ExportButton");
                var statusText = Element<TextBlock>(window, "StatusText");
                await WaitForInputAsync(window, "Space エンコーダフォルダーを選ぶ", Element<Button>(window, "EncoderButton"), () =>
                    export.IsEnabled && statusText.Text.StartsWith("動画作成ツール（FFmpeg）の設定が完了", StringComparison.Ordinal));
                var title = Element<TextBlock>(window, "JobTitle");
                var outputLocation = Element<TextBox>(window, "JobOutputLocation");
                await WaitForInputAsync(window, "Space MP4の保存先を選ぶ", export, () =>
                    title.Text.EndsWith("完了", StringComparison.Ordinal) && outputLocation.IsVisible && outputLocation.Text == output);
                CheckMp4(output);
                Console.WriteLine("standard_folder_dialog=verified standard_save_dialog=completed output_confirmation=accepted");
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
}
