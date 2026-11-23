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
        if (args.Length != 0 ||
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
        var window = new MainWindow();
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
