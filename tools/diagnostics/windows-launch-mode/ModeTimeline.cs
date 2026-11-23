using System.Diagnostics;
using System.Runtime.InteropServices;

namespace Momentia.Diagnostics;

// A diagnostic-only sampler. It keeps bounded timestamps and mode bits, never paths or payloads.
internal sealed class ModeTimeline : IDisposable
{
    private const int Limit = 256;
    private static ModeTimeline? _current;
    private readonly long _origin = Stopwatch.GetTimestamp();
    private readonly uint _baseline = GetErrorMode();
    private readonly List<Window> _windows = [];
    private readonly List<Episode> _episodes = [];
    private readonly Thread _observer;
    private volatile bool _stop;
    private int _omittedWindows;
    private int _omittedEpisodes;
    private long _totalSamples;
    private long _missingSamples;

    private ModeTimeline()
    {
        _observer = new Thread(Observe) { IsBackground = true };
        _observer.Start();
    }

    internal static ModeTimeline Start()
    {
        if (_current is not null || (GetErrorMode() & 3) != 3)
            throw new InvalidOperationException("The diagnostic requires a verified initial error mode.");
        return _current = new ModeTimeline();
    }

    internal static Scope Begin(string label) => new(_current, label, Stopwatch.GetTimestamp());

    internal readonly struct Scope(ModeTimeline? owner, string label, long start) : IDisposable
    {
        public void Dispose()
        {
            if (owner is not { } active) return;
            long end = Stopwatch.GetTimestamp();
            lock (active._windows)
            {
                if (active._windows.Count < Limit) active._windows.Add(new Window(label, start, end));
                else active._omittedWindows++;
            }
        }
    }

    internal static uint Read() => GetErrorMode();

    private void Observe()
    {
        long previous = Stopwatch.GetTimestamp();
        Episode? active = null;
        while (!_stop)
        {
            uint mode = GetErrorMode();
            long tick = Stopwatch.GetTimestamp();
            _totalSamples++;
            if (mode != _baseline)
            {
                _missingSamples++;
                if (active is { } open && open.Mode == mode)
                    active = open with { Last = tick, Samples = open.Samples + 1 };
                else
                {
                    if (active is { } other) Save(other);
                    active = new Episode(mode, previous, tick, tick, null, 1);
                }
            }
            else if (active is { } finished)
            {
                Save(finished with { After = tick });
                active = null;
            }
            previous = tick;
        }
        if (active is { } partial) Save(partial);
    }

    private void Save(Episode episode)
    {
        if (_episodes.Count < Limit) _episodes.Add(episode);
        else _omittedEpisodes++;
    }

    public void Dispose()
    {
        _stop = true;
        if (!_observer.Join(TimeSpan.FromSeconds(5)))
            throw new InvalidOperationException("The local observer did not stop.");
        _current = null;
        double observation = Milliseconds(Stopwatch.GetTimestamp() - _origin);
        Console.WriteLine($"mode_baseline=0x{_baseline:x} samples={_totalSamples} changed_samples={_missingSamples} " +
            $"observed_episodes={_episodes.Count} omitted_episodes={_omittedEpisodes} omitted_windows={_omittedWindows} " +
            $"mean_sample_gap_us={observation * 1000 / Math.Max(1, _totalSamples):F3}");
        foreach (Window window in _windows.Where(w => w.Label.StartsWith("host-", StringComparison.Ordinal))
                     .OrderBy(w => w.Start))
            Console.WriteLine($"{window.Label} window_ms={Milliseconds(window.Start - _origin):F3}..{Milliseconds(window.End - _origin):F3}");
        foreach (Episode episode in _episodes)
        {
            var overlaps = _windows.Where(w => w.Start <= episode.Last && w.End >= episode.First)
                .OrderBy(w => w.Start).Select(w => w.Label).Distinct();
            string upper = episode.After is { } finish ? $"{Milliseconds(finish - episode.Before) * 1000:F2}" : "unbounded";
            Console.WriteLine($"mode=0x{episode.Mode:x} time_ms={Milliseconds(episode.First - _origin):F3} " +
                $"samples={episode.Samples} span_us={Milliseconds(episode.Last - episode.First) * 1000:F2} " +
                $"bracket_us={upper} overlaps={string.Join(",", overlaps)}");
        }
    }

    private static double Milliseconds(long ticks) => ticks * 1000d / Stopwatch.Frequency;
    private readonly record struct Window(string Label, long Start, long End);
    private readonly record struct Episode(uint Mode, long Before, long First, long Last, long? After, long Samples);

    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern uint GetErrorMode();
}
