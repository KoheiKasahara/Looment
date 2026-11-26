using System.Windows;
using System.Windows.Controls;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    private static int RunModeBoundaryAcceptance()
    {
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            try
            {
                await RefusesAsync("synthetic_only", "personal_local", "personal_local", "unsupported_scope");
                await RefusesAsync("personal_local", "synthetic_only", "privacy_gate_pending", "unsupported_scope");
                await RefusesAsync("personal_local", "personal_local", "privacy_gate_pending", "protocol_error");
                await RefusesAsync("synthetic_only", "synthetic_only", "personal_local", "protocol_error");
                Console.WriteLine("desktop_modes=mismatch_refused source_gate=checked_before_projects");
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

    private static async Task RefusesAsync(string expected, string returned, string gate, string error)
    {
        var host = new ModeProbeHost(returned, gate);
        var window = new MainWindow(host, expectedMode: expected, launchHost: () => throw new HostFault(error)) { Title = "Looment 合成モード境界試験" };
        try
        {
            window.Show();
            await UntilAsync(() => Element<TextBlock>(window, "StatusText").Text == Labels.Error(error) && host.Closed);
            Check(!Element<Button>(window, "DemoButton").IsEnabled &&
                !Element<Button>(window, "AddLocalSourceButton").IsEnabled &&
                Element<TextBlock>(window, "PrivacyPreviewNotice").IsVisible == (expected == "personal_local"),
                "mode refusal does not enable project or source actions");
            string[] allowed = expected == returned ? ["hello", "local_sources_get"] : ["hello"];
            Check(host.Operations.SequenceEqual(allowed), "mode refusal occurs before reading saved projects or assets");
        }
        finally
        {
            window.Close();
            await window.CloseHostAsync();
        }
    }

    private sealed class ModeProbeHost(string mode, string gate) : IHostSession
    {
        internal List<string> Operations { get; } = [];
        internal bool Closed { get; private set; }

        public Task<T> CallAsync<T>(string operation, object arguments, CancellationToken cancellation = default)
        {
            Operations.Add(operation);
            object response = operation switch
            {
                "hello" => new Hello(mode, true),
                "local_sources_get" => new LocalSourcesState(gate, null),
                _ => throw new InvalidOperationException("unexpected read after mode mismatch")
            };
            return Task.FromResult((T)response);
        }

        public ValueTask DisposeAsync()
        {
            Closed = true;
            return ValueTask.CompletedTask;
        }
    }
}
