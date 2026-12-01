using System.Globalization;

namespace Looment.Desktop;

/// Progress line for a running job with a known total: the count, the
/// percentage and, once the pace is known, the time left. The estimate uses the
/// rate seen since this job was first shown, so it settles as photos finish.
internal sealed class JobProgressText
{
    // Too few items or seconds give a wildly wrong first estimate.
    private const ulong MinimumItems = 3;
    private static readonly TimeSpan MinimumElapsed = TimeSpan.FromSeconds(5);

    private (string Kind, long JobId)? _job;
    private DateTime _firstSeen;
    private ulong _firstCompleted;

    internal static string DescribeCount(JobInfo job)
    {
        if (job.Total is not ulong total)
        {
            return $"処理済み：{Format(job.Completed)} 件";
        }
        string count = $"進み具合：{Format(job.Completed)} / {Format(total)} 件";
        return job.Kind == "export" && total > 0
            ? $"{count}（{decimal.Truncate(100m * job.Completed / total)}%）"
            : count;
    }

    /// The line to show, or null when this job gets the plain count instead:
    /// it is not a running scan with a total. An export stages and then
    /// encodes at different speeds, so one rate would mislead there.
    internal string? Describe(JobInfo job, DateTime now)
    {
        if (!job.Running || job.Kind != "scan" || job.Total is not ulong total || total == 0)
        {
            _job = null;
            return null;
        }
        if (_job != (job.Kind, job.JobId) || job.Completed < _firstCompleted)
        {
            _job = (job.Kind, job.JobId);
            _firstSeen = now;
            _firstCompleted = job.Completed;
        }
        string count = $"{Format(job.Completed)} / {Format(total)} 件";
        if (job.Completed == 0)
        {
            return $"進み具合：{count}（1 件目を処理しています…）";
        }
        int percent = (int)(100 * job.Completed / total);
        return $"進み具合：{count}（{percent}%）・{Remaining(job.Completed, total, now)}";
    }

    private string Remaining(ulong completed, ulong total, DateTime now)
    {
        ulong done = completed - _firstCompleted;
        TimeSpan elapsed = now - _firstSeen;
        if (done < MinimumItems || elapsed < MinimumElapsed)
        {
            return "残り時間を計算しています";
        }
        double seconds = elapsed.TotalSeconds * (total - completed) / done;
        return Left(TimeSpan.FromSeconds(seconds));
    }

    internal static string Left(TimeSpan left)
    {
        if (left < TimeSpan.FromMinutes(1))
        {
            return "残り 1 分未満";
        }
        int minutes = (int)Math.Ceiling(left.TotalMinutes);
        return minutes < 60
            ? $"残り約 {minutes} 分"
            : $"残り約 {minutes / 60} 時間 {minutes % 60} 分";
    }

    private static string Format(ulong value) => value.ToString("N0", CultureInfo.CurrentCulture);
}
