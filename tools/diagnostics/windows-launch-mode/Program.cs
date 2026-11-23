using System.Diagnostics;
using System.Runtime.InteropServices;
using Momentia.Diagnostics;
using Momentia.NativePreview;

internal static class Program
{
    [MTAThread]
    private static int Main(string[] args)
    {
        if (args.Length == 0 || args[0] is not ("policy" or "idle" or "managed" or "native") ||
            (args[0] is "managed" or "native") != (args.Length > 1))
            return 64;

        var children = args.Skip(1).Select(ChildSettings).ToArray();
        uint previous = SetErrorMode(0x8003);
        try
        {
            Console.WriteLine($"probe={args[0]} os={Environment.OSVersion.Version} runtime={Environment.Version}");
            using var timeline = ModeTimeline.Start();
            if (args[0] == "policy")
            {
                using var read = ModeTimeline.Begin("dump-validation");
                int accepted = Enumerable.Range(0, 600)
                    .Count(_ => ProcessPrivacy.ValidateDumpDestination("momentia-desktop-host.exe"));
                Console.WriteLine($"policy_reads=600 accepted={accepted}");
                return accepted == 600 ? 0 : 1;
            }

            var timer = Stopwatch.StartNew();
            using (ModeTimeline.Begin("idle-before")) Thread.Sleep(600);
            for (int i = 0; i < children.Length; i++)
            {
                if (i == 1) Thread.Sleep(750);
                var child = children[i];
                if (args[0] == "native")
                {
                    NativeLaunch.Run(child, i + 1);
                }
                else
                {
                    Process process;
                    using (ModeTimeline.Begin($"host-Process.Start-{i + 1}"))
                        process = Process.Start(child) ?? throw new InvalidOperationException("No synthetic child.");
                    using (ModeTimeline.Begin($"child-wait-close-{i + 1}"))
                    using (process)
                    {
                        if (!process.WaitForExit(4000) || process.ExitCode != 0)
                            throw new InvalidOperationException("The synthetic child did not close normally.");
                    }
                }
                if (ModeTimeline.Read() != 0x8003)
                    throw new InvalidOperationException("The initial mode did not return after the launch.");
            }
            using (ModeTimeline.Begin("idle-after"))
            {
                if (timer.ElapsedMilliseconds < 1700) Thread.Sleep(1700 - (int)timer.ElapsedMilliseconds);
            }
            return 0;
        }
        finally
        {
            SetErrorMode(previous);
        }
    }

    private static ProcessStartInfo ChildSettings(string directory)
    {
        string root = Path.GetFullPath(directory);
        var settings = new ProcessStartInfo(Path.Combine(root, "Momentia.EmptyChild.exe"))
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            WorkingDirectory = root,
        };
        string system = Environment.SystemDirectory;
        string windows = Path.GetDirectoryName(system)!;
        settings.Environment.Clear();
        settings.Environment["PATH"] = system;
        settings.Environment["SystemRoot"] = windows;
        settings.Environment["WINDIR"] = windows;
        settings.Environment["TEMP"] = root;
        settings.Environment["TMP"] = root;
        return settings;
    }

    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern uint SetErrorMode(uint value);
}
