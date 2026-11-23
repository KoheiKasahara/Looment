param(
    [ValidateSet('Normal', 'Deny', 'CrashUi', 'CrashWorker')]
    [string] $Mode = 'Normal',
    [switch] $RequireOffline,
    [switch] $IsolatedSyntheticGuest,
    [ValidateRange(0, 300)]
    [int] $DwellSeconds = 0,
    [string] $Executable = (Join-Path $PSScriptRoot 'bin\Release\net10.0-windows\Momentia.NativePreview.Poc.exe')
)

$ErrorActionPreference = 'Stop'
if ($Mode -in @('CrashUi', 'CrashWorker') -and !$IsolatedSyntheticGuest) {
    throw 'Crash trials require an isolated, synthetic-only Windows guest.'
}

$connected = @([Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces() | Where-Object {
    $_.NetworkInterfaceType -ne 'Loopback' -and $_.OperationalStatus -eq 'Up'
})
if ($RequireOffline -and $connected.Count -gt 0) {
    throw 'Offline trial rejected because a non-loopback network interface is up.'
}

$file = Get-Item -LiteralPath $Executable
if ($file.Name -ne 'Momentia.NativePreview.Poc.exe' -or $file.PSIsContainer) {
    throw 'The executable must be the built native preview PoC.'
}

$trial = [IO.Directory]::CreateTempSubdirectory('momentia-native-preview-')
$start = [Diagnostics.ProcessStartInfo]::new($file.FullName)
$start.UseShellExecute = $false
$start.WorkingDirectory = $trial.FullName
$start.Environment['TEMP'] = $trial.FullName
$start.Environment['TMP'] = $trial.FullName
$start.Environment['DOTNET_EnableDiagnostics'] = '0'
$start.Environment['DOTNET_DbgEnableMiniDump'] = '0'
$start.Environment['COMPlus_DbgEnableMiniDump'] = '0'
[void] $start.Environment.Remove('MOMENTIA_SYNTHETIC_GUEST_TRIAL')
if ($IsolatedSyntheticGuest) {
    $start.Environment['MOMENTIA_SYNTHETIC_GUEST_TRIAL'] = '1'
}
$argument = @{
    Normal = '--check'
    Deny = '--check-deny'
    CrashUi = '--crash-ui'
    CrashWorker = '--crash-worker'
}[$Mode]
$start.ArgumentList.Add($argument)

$timer = [Diagnostics.Stopwatch]::StartNew()
$app = [Diagnostics.Process]::Start($start)
$workerPid = $null
$readyMs = $null
try {
    while ($timer.Elapsed.TotalSeconds -lt 20) {
        $app.Refresh()
        if ($app.HasExited) { break }
        if ($app.MainWindowTitle -match '^Momentia native preview ready\|worker=(\d+)$') {
            $workerPid = [int] $Matches[1]
            $readyMs = [int] $timer.ElapsedMilliseconds
            break
        }
        Start-Sleep -Milliseconds 50
    }

    switch ($Mode) {
        Deny {
            if ($workerPid -or !$app.HasExited -or $app.ExitCode -ne 20) {
                throw 'The denied startup did not exit with the expected policy code.'
            }
        }
        CrashUi {
            if (!$workerPid -or !$app.WaitForExit(10000) -or $app.ExitCode -ne -532462766) {
                throw 'The UI crash did not occur with the expected managed-exception code after rendering.'
            }
        }
        default {
            if ($app.HasExited) {
                throw "The preview process exited before rendering with code $($app.ExitCode)."
            }
            if (!$workerPid) {
                throw 'The preview window did not report rendering the synthetic image.'
            }
            if ($DwellSeconds -gt 0) {
                Start-Sleep -Seconds $DwellSeconds
            }
            if (!$app.CloseMainWindow() -or !$app.WaitForExit(5000) -or $app.ExitCode -ne 0) {
                throw 'The preview did not render and exit normally.'
            }
        }
    }

    [pscustomobject]@{
        mode = $Mode
        ui_pid = $app.Id
        worker_pid = $workerPid
        ready_ms = $readyMs
        exit_code = $app.ExitCode
        non_loopback_interfaces_up = $connected.Count
    } | ConvertTo-Json
} finally {
    if (!$app.HasExited) {
        $app.Kill()
        $app.WaitForExit()
    }
    $app.Dispose()

    # Only remove an empty, test-owned directory. Preserve unexpected trial artifacts for the lab.
    if (@($trial.EnumerateFileSystemInfos()).Count -eq 0) {
        $trial.Delete()
    }
}
