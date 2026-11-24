using System.Globalization;
using System.IO;
using System.Windows;
using Momentia.NativePreview;

namespace Momentia.Desktop;

internal static class Program
{
    [STAThread]
    private static int Main(string[] args)
    {
        const string Executable = "Momentia.Desktop.exe";
        string expectedMode = Environment.GetEnvironmentVariable("MOMENTIA_DESKTOP_EXPECTED_MODE") ?? "synthetic_only";
        if (args.Length != 0 || expectedMode is not ("synthetic_only" or "personal_local") ||
            !string.Equals(Path.GetFileName(Environment.ProcessPath), Executable, StringComparison.OrdinalIgnoreCase))
        {
            return 64;
        }
        if (!ProcessPrivacy.TryApply(Executable, requireInherited: false, testRejectRemoteDestination: false))
        {
            MessageBox.Show("ローカル診断の設定を確認できません。アプリを終了します。", "Momentia",
                MessageBoxButton.OK, MessageBoxImage.Warning);
            return 2;
        }
        CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("ja-JP");
        CultureInfo.CurrentUICulture = CultureInfo.CurrentCulture;
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var window = new MainWindow(expectedMode: expectedMode);
        var recent = new Queue<long>();
        app.DispatcherUnhandledException += (_, args) =>
        {
            // Keep a stray UI exception from closing the app, but stop on a repeating
            // failure so a broken layout or render loop does not spin forever.
            long now = Environment.TickCount64;
            while (recent.Count > 0 && now - recent.Peek() > 10_000)
            {
                recent.Dequeue();
            }
            recent.Enqueue(now);
            if (recent.Count <= 3 && args.Exception is not (OutOfMemoryException or InsufficientExecutionStackException))
            {
                args.Handled = window.ReportUnexpected();
            }
        };
        window.Closed += async (_, _) =>
        {
            try
            {
                await window.CloseHostAsync();
            }
            finally
            {
                app.Shutdown();
            }
        };
        return app.Run(window);
    }
}
