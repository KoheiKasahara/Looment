#requires -Version 7.2
param(
    [Parameter(Mandatory)] [string] $SourceArchive,
    [Parameter(Mandatory)] [string] $ToolchainArchive,
    [Parameter(Mandatory)] [string] $OutputDirectory,
    # P0-B is the silent suite. BGM adds local music decoding and aac_mf.
    [ValidateSet('P0B', 'BGM')] [string] $Profile = 'P0B',
    # BGM only, before its ledger is registered: write the observed hashes to
    # this new file instead of comparing them. Rebuild with the registered
    # ledger to confirm the build reproduces before using the suite.
    [string] $RecordLedger
)

. "$PSScriptRoot\..\..\tools\dev\LocalBuild.ps1"

if (!$IsWindows -or [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw 'The pinned FFmpeg build requires Windows x64.'
}

$script, $ledgerName = if ($Profile -eq 'BGM') { 'build-bgm.sh', 'binary-sha256-bgm.json' }
    else { 'build.sh', 'binary-sha256.json' }
$reference = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'binary-sha256.json') | ConvertFrom-Json -AsHashtable
$expected = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot $ledgerName) | ConvertFrom-Json -AsHashtable
$recording = [bool]$RecordLedger
if ($recording) {
    if ($Profile -ne 'BGM' -or $expected.Count -ne 0) {
        throw 'Only an unregistered BGM ledger can be recorded.'
    }
    $record = Assert-LocalPath $RecordLedger
    if (Test-Path -LiteralPath $record) { throw 'Record the ledger to a new file.' }
} elseif ($expected.Count -ne 8) {
    throw "Expected the registered eight-file $Profile manifest."
}

$output = Assert-LocalPath $OutputDirectory
$parent = [IO.Path]::GetDirectoryName($output)
if (!$parent -or !(Test-Path -LiteralPath $parent -PathType Container) -or (Test-Path -LiteralPath $output)) {
    throw 'Use a new output directory within an existing local folder.'
}

$source = Assert-LocalPath $SourceArchive
$toolchain = Assert-LocalPath $ToolchainArchive
$scratch = Join-Path $parent ('.momentia-ffmpeg-build-' + [Guid]::NewGuid().ToString('N'))
$temp = Join-Path $scratch 'tmp'
$stage = Join-Path $scratch 'verified-suite'
$tar = Join-Path $env:SystemRoot 'System32\tar.exe'
$sourceRead = $null
$toolchainRead = $null
try {
    # Keep the inputs open without write/delete sharing until extraction completes.
    $sourceRead = [IO.File]::Open($source, 'Open', 'Read', 'Read')
    $toolchainRead = [IO.File]::Open($toolchain, 'Open', 'Read', 'Read')
    if ((Get-FileHash -Algorithm SHA256 -InputStream $sourceRead).Hash -ine
        '1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433') {
        throw 'FFmpeg source archive SHA-256 mismatch.'
    }
    if ((Get-FileHash -Algorithm SHA256 -InputStream $toolchainRead).Hash -ine
        '54c2bb9962e8a30c8270e34c5efc3d5fee579f53087fa7d435b95fbba2af7b2b') {
        throw 'w64devkit archive SHA-256 mismatch.'
    }
    $null = New-Item -ItemType Directory $scratch, $temp, $stage
    Invoke-Tool $tar @('-xf', $source, '-C', $scratch)
    Invoke-Tool $tar @('-xf', $toolchain, '-C', $scratch)
} finally {
    if ($toolchainRead) { $toolchainRead.Dispose() }
    if ($sourceRead) { $sourceRead.Dispose() }
}

$src = Join-Path $scratch 'ffmpeg-9.1'
$kit = Join-Path $scratch 'w64devkit\bin'
$settings = [Diagnostics.ProcessStartInfo]::new((Join-Path $kit 'sh.exe'))
$settings.UseShellExecute = $false
$settings.WorkingDirectory = $src
$settings.RedirectStandardOutput = $true
$settings.RedirectStandardError = $true
$settings.ArgumentList.Add((Join-Path $PSScriptRoot $script).Replace('\', '/'))
$settings.Environment.Clear()
$settings.Environment['SystemRoot'] = $env:SystemRoot
$settings.Environment['WINDIR'] = $env:SystemRoot
$settings.Environment['SystemDrive'] = [IO.Path]::GetPathRoot($env:SystemRoot).TrimEnd('\')
$settings.Environment['PATH'] = "$kit;$env:SystemRoot\System32;$env:SystemRoot"
$settings.Environment['TEMP'] = $temp
$settings.Environment['TMP'] = $temp
$settings.Environment['TMPDIR'] = $temp.Replace('\', '/')
$settings.Environment['LC_ALL'] = 'C'
$settings.Environment['TZ'] = 'UTC'

Write-Host "Building the FFmpeg 9.1 $Profile suite in $scratch"
$task = [Diagnostics.Process]::Start($settings)
try {
    $stdout = $task.StandardOutput.ReadToEndAsync()
    $stderr = $task.StandardError.ReadToEndAsync()
    $task.WaitForExit()
    $stdout.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $scratch 'build.log')
    $stderr.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $scratch 'build.stderr.log')
    if ($task.ExitCode -ne 0) { throw "FFmpeg build failed. See the logs in $scratch." }
} finally {
    $task.Dispose()
}

$observed = [ordered]@{}
foreach ($name in $reference.Keys) {
    $folder = if ($name.EndsWith('.dll')) { Join-Path $src ('lib' + ($name -split '-', 2)[0]) } else { $src }
    $from = Assert-LocalPath (Join-Path $folder $name)
    $to = Join-Path $stage $name
    [IO.File]::Copy($from, $to, $false)
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $to).Hash.ToLowerInvariant()
    if (!$recording -and $hash -ine $expected[$name]) {
        throw "$name differs from the registered $Profile suite. Build logs remain in $scratch."
    }
    $observed[$name] = $hash
}
if ($recording) {
    # Same layout as binary-sha256.json, so the file can replace the empty ledger.
    $json = ($observed | ConvertTo-Json) -replace "`r`n", "`n"
    [IO.File]::WriteAllText($record, $json + "`n", [Text.UTF8Encoding]::new($false))
    Write-Host "Recorded the unconfirmed $Profile hashes to $record"
}
$stage = Assert-LocalPath $stage
$output = Assert-LocalPath $output
if ([IO.Path]::GetDirectoryName($stage) -ine $scratch -or [IO.Path]::GetDirectoryName($scratch) -ine $parent -or
    [IO.Path]::GetDirectoryName($output) -ine $parent) {
    throw 'The verified suite must move within the requested local parent directory.'
}
[IO.Directory]::Move($stage, $output)
if ($recording) {
    Write-Host "Unconfirmed $Profile suite: $output. Register the ledger and rebuild to confirm it."
} else {
    Write-Host "Verified FFmpeg $Profile suite: $output"
}
