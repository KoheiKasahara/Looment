using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using Looment.Desktop;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    private static int RunHostRecoveryAcceptance(Fixtures fixtures)
    {
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        int result = 1;
        app.Startup += async (_, _) =>
        {
            try
            {
                await CheckRecoveryAsync(fixtures, null, poll: false);
                await CheckRecoveryAsync(fixtures, null, poll: true);
                await CheckRecoveryAsync(fixtures, "host_timeout", poll: false);
                await CheckRecoveryAsync(fixtures, "host_restart_required", poll: false);
                await CheckImportGalleryAsync(fixtures);
                Console.WriteLine("host_recovery=one_attempt original_operation=not_replayed poll=restored fallback=visible_only_on_error privacy=app_restart");
                result = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error);
            }
            finally
            {
                app.Shutdown(result);
            }
        };
        return app.Run();
    }

    private static async Task CheckRecoveryAsync(Fixtures fixtures, string? firstLaunchError, bool poll)
    {
        var initial = new RecoveryFixtureHost(fixtures, first: true, poll);
        var replacement = new RecoveryFixtureHost(fixtures, first: false, poll);
        int attempts = 0;
        var window = new MainWindow(initial, syntheticTest: true, launchHost: () =>
        {
            if (Interlocked.Increment(ref attempts) == 1 && firstLaunchError is not null)
            {
                throw new HostFault(firstLaunchError);
            }
            return replacement;
        });
        try
        {
            window.Show();
            var retry = Element<Button>(window, "Reconnect");
            var demo = Element<Button>(window, "DemoButton");
            await UntilAsync(() => demo.IsEnabled);
            Check(!retry.IsVisible && attempts == 0, "normal screen does not show restart controls");
            if (poll)
            {
                var nav = Element<ListBox>(window, "Navigation");
                nav.SelectedIndex = 1;
                await UntilAsync(() => Element<Button>(window, "ScanButton").IsEnabled);
                Click(window, "ScanButton");
            }
            else
            {
                Click(window, "DemoButton");
            }
            if (firstLaunchError is not null)
            {
                var status = Element<TextBlock>(window, "StatusText");
                await UntilAsync(() => initial.Closed && status.Text == Labels.Error(firstLaunchError));
                if (firstLaunchError == "host_restart_required")
                {
                    Check(!retry.IsVisible && !demo.IsEnabled && attempts == 1, "privacy error requires a full app restart");
                    return;
                }
                await UntilAsync(() => retry.IsVisible && retry.IsEnabled);
                Check(attempts == 1 && !demo.IsEnabled, "one automatic attempt before manual retry");
                Click(window, "Reconnect");
            }
            await UntilAsync(() => initial.Closed && demo.IsEnabled);
            Check(!retry.IsVisible && attempts == (firstLaunchError is null ? 1 : 2), "recovery does not loop");
            Check(initial.Requests.Count(x => x == (poll ? "scan_start" : "demo_create")) == 1, "original mutation sent once");
            Check(!replacement.Requests.Any(x => x is "demo_create" or "scan_start" or "export_start" or "job_retry"), "no operation replay");
            if (poll)
            {
                Check(replacement.Requests.Contains("job_get") &&
                    Element<TextBlock>(window, "JobDetail").Text.Contains("前回の処理は中断", StringComparison.Ordinal),
                    "poll recovery reloads the interrupted job");
            }
        }
        finally
        {
            window.Close();
            await window.CloseHostAsync();
        }
    }

    private sealed class RecoveryFixtureHost(Fixtures fixtures, bool first, bool poll) : IHostSession
    {
        private readonly FixtureHost _fixture = new(fixtures);
        internal List<string> Requests { get; } = [];
        internal bool Closed { get; private set; }

        public Task<T> CallAsync<T>(string operation, object arguments, CancellationToken cancellation = default)
        {
            Requests.Add(operation);
            if (first && (operation == "job_get" || operation == "demo_create" && !poll))
            {
                return Task.FromException<T>(new HostFault("host_disconnected"));
            }
            if (operation == "scan_start" || operation == "job_get")
            {
                var data = fixtures.Data("scan_start");
                data["state"] = operation == "scan_start" ? "running" : "interrupted";
                data["code"] = operation == "scan_start" ? null : "host_restarted";
                return Task.FromResult(data.Deserialize<T>(Protocol.Json)!);
            }
            return _fixture.CallAsync<T>(operation, arguments, cancellation);
        }

        public ValueTask DisposeAsync()
        {
            Closed = true;
            return ValueTask.CompletedTask;
        }
    }
}
