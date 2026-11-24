#requires -Version 7.2
param(
    [string] $Build,
    [string] $RuntimeRoot,
    [switch] $Wait,
    [switch] $PassThru,
    [switch] $PersonalLocal
)

. "$PSScriptRoot\LocalBuild.ps1"

function Read-StageMetadata([string] $Directory) {
    $stagePath = Assert-LocalPath $Directory
    $marker = Assert-LocalPath (Join-Path $stagePath 'build.json')
    $record = Get-Content -Raw -LiteralPath $marker | ConvertFrom-Json -AsHashtable
    if ($record -isnot [Collections.IDictionary] -or $record['purpose'] -isnot [string] -or
        $record['purpose'] -cnotin @('synthetic-developer-demo', 'personal-local-preview')) {
        throw 'Unexpected build metadata.'
    }
    return $record
}

if (!$IsWindows -or ![Environment]::Is64BitProcess) {
    throw 'Use x64 PowerShell on Windows.'
}
$null = Assert-LocalPath $LocalOut
$purpose = if ($PersonalLocal) { 'personal-local-preview' } else { 'synthetic-developer-demo' }
if ($PSBoundParameters.ContainsKey('Build')) {
    if ($Build -notmatch $StageName) { throw 'Name a build directory from out/local-demo with -Build.' }
    $stage = Assert-LocalPath (Join-Path $LocalOut $Build)
    $metadata = Read-StageMetadata $stage
} else {
    $metadata = $null
    if (Test-Path -LiteralPath $LocalOut -PathType Container) {
        $newestFirst = Get-ChildItem -LiteralPath $LocalOut -Directory |
            Where-Object { $_.Name -match $StageName } |
            Sort-Object LastWriteTimeUtc -Descending
        foreach ($candidate in $newestFirst) {
            try {
                $record = Read-StageMetadata $candidate.FullName
            } catch {
                continue
            }
            if ($record['purpose'] -ceq $purpose) {
                $stage = $candidate.FullName
                $metadata = $record
                break
            }
        }
    }
    if ($null -eq $metadata) {
        $buildCommand = if ($PersonalLocal) { 'tools/dev/Build.ps1 -PersonalLocal' } else { 'tools/dev/Build.ps1' }
        throw "No $purpose build found. Run $buildCommand first."
    }
}
if ($metadata['purpose'] -cne $purpose) {
    throw "The selected build has purpose '$($metadata['purpose'])'. This launch requires '$purpose'."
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
$settings.Environment['MOMENTIA_DESKTOP_EXPECTED_MODE'] = if ($PersonalLocal) { 'personal_local' } else { 'synthetic_only' }
$process = [Diagnostics.Process]::Start($settings)
if ($PassThru) { Write-Output $process }
if ($Wait) {
    $process.WaitForExit()
    if ($process.ExitCode -ne 0) { throw "Momentia exited with code $($process.ExitCode)." }
}
