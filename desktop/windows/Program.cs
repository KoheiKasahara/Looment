using System.Globalization;
using System.IO;
using System.Windows;
using Looment.NativePreview;

namespace Looment.Desktop;

internal static class Program
{
    [STAThread]
    private static int Main(string[] args)
    {
        const string Executable = "Looment.Desktop.exe";
        if (args.Length != 0 ||
            !string.Equals(Path.GetFileName(Environment.ProcessPath), Executable, StringComparison.OrdinalIgnoreCase))
        {
            return 64;
        }
        if (!ProcessPrivacy.TryApply(Executable, requireInherited: false, testRejectRemoteDestination: false))
        {
            string reason = Labels.Error(ProcessPrivacy.HasRequiredErrorMode() ? "privacy_policy" : "host_restart_required");
            MessageBox.Show(reason, "Looment",
                MessageBoxButton.OK, MessageBoxImage.Warning);
            return 2;
        }
        CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("ja-JP");
        CultureInfo.CurrentUICulture = CultureInfo.CurrentCulture;
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var window = new MainWindow(showWelcomeOnLaunch: true, preferences: UiPreferences.Default());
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
