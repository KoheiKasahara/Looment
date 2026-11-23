using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace Momentia.NativePreview;

internal static class Program
{
    private const string AppName = "Momentia.NativePreview.Poc.exe";
    private const string TrialConsent = "MOMENTIA_SYNTHETIC_CRASH_TRIAL";
    private const string Ready = "Momentia native preview ready";
    private const int PolicyUnavailable = 20;
    private const int InvalidTrial = 21;
    private const int WorkerFailed = 22;
    private const int ManagedException = unchecked((int)0xe0434352);

    [STAThread]
    private static int Main(string[] args)
    {
        string mode = args.Length == 1 ? args[0] : "";
        bool isWorker = mode is "--worker" or "--worker-crash";
        bool wantsCrash = mode is "--crash-ui" or "--crash-worker" or "--worker-crash";

        // Apply and verify the process policy before creating the bitmap or the WPF application.
        if (!ProcessPrivacy.TryApply(AppName, isWorker, testRejectRemoteDestination: mode == "--check-deny"))
        {
            return PolicyUnavailable;
        }
        if (args.Length > 1 || (args.Length == 1 &&
            mode is not ("--check" or "--check-deny" or "--worker" or "--worker-crash" or "--crash-ui" or "--crash-worker")))
        {
            return InvalidTrial;
        }
        if (wantsCrash && Environment.GetEnvironmentVariable(TrialConsent) != "1")
        {
            return InvalidTrial;
        }
        if (isWorker)
        {
            // Keeps only deterministic, generated pixels in the test process during a crash.
            byte[] pixels = GeneratePixels();
            int result = pixels.Length == 96 * 64 * 3 ? 0 : WorkerFailed;
            if (wantsCrash)
            {
                try
                {
                    throw new InvalidOperationException("Synthetic native preview worker exception");
                }
                finally
                {
                    GC.KeepAlive(pixels);
                }
            }
            return result;
        }

        bool crashWorker = mode == "--crash-worker";
        string workerArgument = crashWorker ? "--worker-crash" : "--worker";
        if (!TryRunWorker(workerArgument, crashWorker ? ManagedException : 0, out int workerPid))
        {
            return WorkerFailed;
        }

        BitmapSource image = BitmapSource.Create(
            96, 64, 96, 96, PixelFormats.Rgb24, null, GeneratePixels(), 96 * 3);
        image.Freeze();

        var window = new Window
        {
            Title = "Momentia WPF PoC",
            Width = 480,
            Height = 400,
            WindowStartupLocation = WindowStartupLocation.CenterScreen,
            Content = new StackPanel
            {
                Margin = new Thickness(24),
                Children =
                {
                    new TextBlock { Text = "合成画像プレビュー", FontSize = 20, Margin = new Thickness(0, 0, 0, 16) },
                    new Image {
                        Source = image,
                        Width = 288,
                        Height = 192,
                        HorizontalAlignment = HorizontalAlignment.Left,
                        Stretch = Stretch.Uniform,
                    },
                },
            },
        };
        if (mode is "--check" or "--crash-ui" or "--crash-worker")
        {
            window.ContentRendered += (_, _) =>
            {
                window.Title = $"{Ready}|worker={workerPid}";
                if (mode == "--crash-ui")
                {
                    var timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
                    timer.Tick += (_, _) =>
                    {
                        timer.Stop();
                        throw new InvalidOperationException("Synthetic native preview UI exception");
                    };
                    timer.Start();
                }
            };
        }
        return new Application().Run(window);
    }

    private static bool TryRunWorker(string argument, int expectedExitCode, out int workerPid)
    {
        workerPid = 0;
        string? executable = Environment.ProcessPath;
        if (executable is null || !Path.GetFileName(executable).Equals(AppName, StringComparison.OrdinalIgnoreCase))
        {
            return false;
        }

        var start = new ProcessStartInfo(executable) { UseShellExecute = false };
        start.ArgumentList.Add(argument);
        try
        {
            using var worker = Process.Start(start);
            if (worker is null)
            {
                return false;
            }
            workerPid = worker.Id;
            if (!worker.WaitForExit(10_000))
            {
                worker.Kill();
                return false;
            }
            return worker.ExitCode == expectedExitCode;
        }
        catch (Exception error) when (error is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            return false;
        }
    }

    private static byte[] GeneratePixels()
    {
        const int width = 96;
        const int height = 64;
        var pixels = new byte[width * height * 3];
        for (int y = 0; y < height; y++)
        {
            for (int x = 0; x < width; x++)
            {
                int i = (y * width + x) * 3;
                bool sun = (x - 65) * (x - 65) + (y - 20) * (y - 20) < 90;
                bool hill = y > 42 + Math.Abs(x - 33) / 4;
                (pixels[i], pixels[i + 1], pixels[i + 2]) = hill ? ((byte)29, (byte)87, (byte)68)
                    : sun ? ((byte)248, (byte)199, (byte)123) : ((byte)172, (byte)211, (byte)214);
            }
        }
        return pixels;
    }
}
