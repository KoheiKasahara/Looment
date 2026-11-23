using System.Diagnostics;
using Momentia.Desktop;
using Momentia.NativePreview;

namespace Momentia.Desktop.Tests;

internal static partial class Program
{
    private static async Task CheckHostLaunchPolicyAsync()
    {
        uint original = GetErrorMode();
        uint missing = original & ~2u;
        Check((original & 3) == 3, "test process initialized its error mode");
        bool reachedFinalCheck = false;
        bool calledStart = false;
        Process? NeverStart(ProcessStartInfo _)
        {
            calledStart = true;
            return null;
        }

        try
        {
            SetErrorMode(missing);
            Check(!ProcessPrivacy.TryApply(HostProcess.Executable, requireInherited: true, testRejectRemoteDestination: false) &&
                GetErrorMode() == missing, "inherited-policy refusal preserves caller's mode");
            for (int attempt = 0; attempt < 2; attempt++)
            {
                ExpectFault(() => HostProcess.Launch(NeverStart, () => reachedFinalCheck = true), "host_restart_required");
                Check(!reachedFinalCheck && !calledStart && GetErrorMode() == missing,
                    "refused reconnect leaves a deficient parent unchanged and launches no child");
            }

            SetErrorMode(original);
            ExpectFault(() => HostProcess.Launch(NeverStart, () =>
            {
                reachedFinalCheck = true;
                SetErrorMode(missing);
            }), "host_restart_required");
            Check(reachedFinalCheck && !calledStart && GetErrorMode() == missing,
                "loss after launch preparation prevents child creation without repairing the parent");
        }
        finally
        {
            SetErrorMode(original);
        }

        await using var host = HostProcess.Launch();
        Hello hello = await host.CallAsync<Hello>("hello", new { });
        Check(hello.Mode == "synthetic_only" && GetErrorMode() == original, "fixed host starts with intact policy");
        Console.WriteLine("launch_refusal=read_only late_loss=no_spawn real_host=connected");
    }
}
