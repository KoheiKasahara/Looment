using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using Looment.NativePreview;

namespace Looment.Desktop;

internal sealed class HostProcess : IHostSession
{
    internal const string Executable = "looment-desktop-host.exe";
    private static readonly TimeSpan RequestTimeout = TimeSpan.FromSeconds(15);
    // These run synchronously in the host: hashing the encoder suite or replanning a
    // large catalog can pass 15 s on a slow disk, and a timeout restarts the host.
    private static readonly TimeSpan LongRequestTimeout = TimeSpan.FromSeconds(60);
    // Copying many full-size photos/videos to a local or removable folder can exceed 60 s.
    private static readonly TimeSpan BatchExportTimeout = TimeSpan.FromSeconds(300);
    private readonly Process _process;
    private readonly Stream _requests;
    private readonly FramedReader _replies;
    private readonly SemaphoreSlim _oneCommand = new(1);
    private readonly CancellationTokenSource _shutdown = new();
    private readonly Task _drainErrors;
    private uint _requestId;
    private bool _failed;
    private int _disposed;

    private HostProcess(Process process)
    {
        _process = process;
        _requests = process.StandardInput.BaseStream;
        _replies = new FramedReader(process.StandardOutput.BaseStream, Protocol.ReplyBytes);
        _drainErrors = process.StandardError.BaseStream.CopyToAsync(Stream.Null);
    }

    internal static HostProcess Launch() => Launch(Process.Start);

    internal static HostProcess Launch(Func<ProcessStartInfo, Process?> start, Action? beforeFinalModeCheck = null)
    {
        string directory = AppContext.BaseDirectory;
        string path = Path.Combine(directory, Executable);
        try
        {
            RequireInheritedDiagnostics();
            if (!IsLocalAppDirectory(directory))
            {
                throw new HostFault("app_location_unsafe");
            }
            if (!File.Exists(path))
            {
                throw new HostFault("host_missing");
            }
            if (IsRedirected(File.GetAttributes(path)))
            {
                throw new HostFault("app_location_unsafe");
            }
            if (!ProcessPrivacy.ValidateDumpDestination(Executable))
            {
                throw new HostFault("privacy_policy");
            }
            var settings = new ProcessStartInfo(path)
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardInput = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                WorkingDirectory = directory
            };
            SetLocalEnvironment(settings);
            beforeFinalModeCheck?.Invoke();
            RequireInheritedDiagnostics();
            return new HostProcess(start(settings) ?? throw new HostFault("host_unavailable"));
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or Win32Exception or ArgumentException)
        {
            throw new HostFault("host_unavailable");
        }
    }

    private static void RequireInheritedDiagnostics()
    {
        if (!ProcessPrivacy.HasRequiredErrorMode())
        {
            throw new HostFault("host_restart_required");
        }
    }

    private static void SetLocalEnvironment(ProcessStartInfo settings)
    {
        string? local = ProcessPrivacy.ReadOrdinaryKnownFolder(Environment.SpecialFolder.LocalApplicationData);
        string? profile = ProcessPrivacy.ReadOrdinaryKnownFolder(Environment.SpecialFolder.UserProfile);
        if (local is null || profile is null || !IsLocalAppDirectory(local) || !IsLocalAppDirectory(profile))
        {
            throw new HostFault("local_profile_unsafe");
        }
        string scratch = Path.Combine(local, "LoomentDesktopScratch");
        try
        {
            Directory.CreateDirectory(scratch);
            if (!IsLocalAppDirectory(scratch))
            {
                throw new HostFault("local_scratch_unavailable");
            }
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            throw new HostFault("local_scratch_unavailable");
        }
        string system = Environment.SystemDirectory;
        string windows = Directory.GetParent(system)?.FullName ?? throw new HostFault("host_unavailable");
        var environment = settings.Environment;
        environment.Clear();
        environment["SystemRoot"] = windows;
        environment["WINDIR"] = windows;
        environment["SystemDrive"] = Path.GetPathRoot(windows)?.TrimEnd('\\') ?? throw new HostFault("host_unavailable");
        environment["PATH"] = system;
        environment["LOCALAPPDATA"] = local;
        environment["USERPROFILE"] = profile;
        foreach (string name in ProcessPrivacy.SynchronizationRoots)
        {
            if (Environment.GetEnvironmentVariable(name) is { Length: > 0 } synchronized)
            {
                environment[name] = synchronized;
            }
        }
        environment["TEMP"] = scratch;
        environment["TMP"] = scratch;
    }

    internal static bool IsLocalAppDirectory(string directory)
    {
        if (Path.GetPathRoot(directory) is not { Length: 3 } root || root[1] != ':' ||
            new DriveInfo(root).DriveType != DriveType.Fixed)
        {
            return false;
        }
        var ancestors = new Stack<DirectoryInfo>();
        for (DirectoryInfo? current = new(directory); current is not null; current = current.Parent)
        {
            ancestors.Push(current);
        }
        foreach (DirectoryInfo current in ancestors)
        {
            FileAttributes attributes = current.Attributes;
            if ((attributes & FileAttributes.Directory) == 0 || IsRedirected(attributes))
            {
                return false;
            }
        }
        return true;
    }

    private static bool IsRedirected(FileAttributes attributes)
    {
        // Recall on open/data access may not be named in FileAttributes.
        const FileAttributes recall = (FileAttributes)(0x40000 | 0x400000);
        return (attributes & (FileAttributes.ReparsePoint | FileAttributes.Offline | recall)) != 0;
    }

    public async Task<T> CallAsync<T>(string operation, object arguments, CancellationToken cancellation = default)
    {
        await _oneCommand.WaitAsync(cancellation).ConfigureAwait(false);
        try
        {
            cancellation.ThrowIfCancellationRequested();
            if (_failed || _shutdown.IsCancellationRequested)
            {
                throw new HostFault("host_disconnected");
            }
            if (_requestId == uint.MaxValue)
            {
                throw new HostFault("host_reconnect");
            }

            uint id = ++_requestId;
            byte[] request = Protocol.Encode(id, operation, arguments);
            using var deadline = CancellationTokenSource.CreateLinkedTokenSource(_shutdown.Token);
            deadline.CancelAfter(TimeoutFor(operation));
            try
            {
                // After write, finish this record even if its view changes. Cancelling a
                // caller mid-record would desynchronize the following response ID.
                await _requests.WriteAsync(request, deadline.Token).ConfigureAwait(false);
                await _requests.FlushAsync(deadline.Token).ConfigureAwait(false);
                byte[] reply = await _replies.ReadAsync(deadline.Token,
                    operation == "preview_frame" && arguments is PreviewFrameRequest { View: "detail" } ? Protocol.DetailReplyBytes : null).ConfigureAwait(false);
                T result = Protocol.Decode<T>(reply, id);
                cancellation.ThrowIfCancellationRequested();
                return result;
            }
            catch (HostFault fault) when (fault.Code is "protocol_error" or "host_disconnected")
            {
                _failed = true;
                throw;
            }
            catch (OperationCanceledException) when (deadline.IsCancellationRequested)
            {
                _failed = true;
                throw new HostFault("host_timeout");
            }
            catch (IOException)
            {
                _failed = true;
                throw new HostFault("host_disconnected");
            }
        }
        finally
        {
            _oneCommand.Release();
        }
    }

    internal static TimeSpan TimeoutFor(string operation) => operation switch
    {
        "export_photos" => BatchExportTimeout,
        // export_start hashes the chosen music file; music_inspect scans local audio duration;
        // music_waveform and beat_cuts copy and decode the music; preview_frame and export_cover decode full-size photos.
        "encoder_configure" or "demo_create" or "project_settings" or "people_prepare" or "reselect" or "apply_edits" or "undo" or "redo" or "export_start" or "export_cover" or "music_inspect" or "music_waveform" or "beat_cuts" or "preview_frame" => LongRequestTimeout,
        _ => RequestTimeout
    };

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0)
        {
            return;
        }
        _shutdown.Cancel();
        try
        {
            await _oneCommand.WaitAsync().ConfigureAwait(false);
            try
            {
                await _requests.DisposeAsync().ConfigureAwait(false);
            }
            finally
            {
                _oneCommand.Release();
            }
            await _process.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(2)).ConfigureAwait(false);
        }
        catch (Exception error) when (error is IOException or InvalidOperationException or TimeoutException)
        {
            try
            {
                if (!_process.HasExited)
                {
                    _process.Kill(entireProcessTree: true);
                }
            }
            catch (Exception stop) when (stop is Win32Exception or InvalidOperationException)
            {
                // The owned process may already have stopped.
            }
        }
        finally
        {
            _process.Dispose();
            _shutdown.Dispose();
            _ = _drainErrors.Exception;
        }
    }
}
