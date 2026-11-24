#requires -Version 7.2
param(
    [string] $Build,
    [string] $RuntimeRoot,
    [switch] $Wait,
    [switch] $PassThru
)

. "$PSScriptRoot\LocalBuild.ps1"

if (!$IsWindows -or ![Environment]::Is64BitProcess) {
    throw 'Use x64 PowerShell on Windows.'
}
$null = Assert-LocalPath $LocalOut
if (!$Build) {
    $Build = Get-ChildItem -LiteralPath $LocalOut -Directory |
        Where-Object { $_.Name -match $StageName -and
            (Test-Path -LiteralPath (Join-Path $_.FullName 'build.json') -PathType Leaf) } |
        Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1 -ExpandProperty Name
}
if ($Build -notmatch $StageName) { throw 'Run tools/dev/Build.ps1 first, or name its build directory with -Build.' }
$stage = Assert-LocalPath (Join-Path $LocalOut $Build)
$marker = Assert-LocalPath (Join-Path $stage 'build.json')
$metadata = Get-Content -Raw -LiteralPath $marker | ConvertFrom-Json -AsHashtable
if ($metadata.purpose -notin @('synthetic-developer-demo', 'personal-local-preview')) {
    throw 'Unexpected build metadata.'
}
if (!$RuntimeRoot) { $RuntimeRoot = $metadata.runtimeRoot }
$runtime = Find-Runtime $RuntimeRoot
$app = Assert-LocalPath (Join-Path $stage 'app')
if (@(Get-ChildItem -LiteralPath $app -Force | Where-Object Name -notin $Artifacts).Count) {
    throw 'The app folder contains files outside the developer build.'
}
foreach ($name in $Artifacts) {
    $item = Assert-LocalPath (Join-Path $app $name)
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $item).Hash -ine $metadata.sha256[$name]) {
        throw 'The staged files differ from the developer build. Build again into a new folder.'
    }
}

$settings = [Diagnostics.ProcessStartInfo]::new((Join-Path $app 'Momentia.Desktop.exe'))
$settings.UseShellExecute = $false
$settings.WorkingDirectory = $app
$settings.Environment.Clear()
# The WPF WER preflight uses these provider roots to reject synced dump folders.
foreach ($name in @('SystemRoot', 'WINDIR', 'SystemDrive', 'USERPROFILE',
                    'APPDATA', 'LOCALAPPDATA', 'TEMP', 'TMP',
                    'OneDrive', 'OneDriveCommercial', 'OneDriveConsumer')) {
    $value = [Environment]::GetEnvironmentVariable($name, 'Process')
    if ($value) { $settings.Environment[$name] = $value }
}
$settings.Environment['PATH'] = [Environment]::SystemDirectory
$settings.Environment['DOTNET_ROOT_X64'] = $runtime.Root
$settings.Environment['DOTNET_EnableDiagnostics'] = '0'
$settings.Environment['DOTNET_DbgEnableMiniDump'] = '0'
$settings.Environment['COMPlus_DbgEnableMiniDump'] = '0'
$process = [Diagnostics.Process]::Start($settings)
if ($PassThru) { Write-Output $process }
if ($Wait) {
    $process.WaitForExit()
    if ($process.ExitCode -ne 0) { throw "Momentia exited with code $($process.ExitCode)." }
}
