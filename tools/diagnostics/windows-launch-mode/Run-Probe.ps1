#requires -Version 7.2
param(
    [Parameter(Mandatory)][string] $WorkRoot,
    [Parameter(Mandatory)][string] $Gcc,
    [Parameter(Mandatory)][string] $DotnetSdk,
    [Parameter(Mandatory)][string] $RuntimeRoot
)

. "$PSScriptRoot\..\..\dev\LocalBuild.ps1"
if (!$IsWindows -or ![Environment]::Is64BitProcess) { throw 'Use Windows x64.' }
$root = Assert-LocalPath $WorkRoot
$gccExe = Assert-LocalPath $Gcc
$sdk = Assert-LocalPath $DotnetSdk
$runtime = Find-Runtime $RuntimeRoot
$run = New-Item -ItemType Directory -Path (Join-Path $root ('momentia-mode-' + [Guid]::NewGuid().ToString('N')))
$intermediate = "-p:BaseIntermediateOutputPath=$($run.FullName)/obj/"
$project = Join-Path $PSScriptRoot 'LaunchMode.csproj'
$output = Join-Path $run.FullName 'app'
$seed = Join-Path $run.FullName 'Momentia.EmptyChild.exe'
$saved = @{}
try {
    Set-ProcessEnvironment @{
        DOTNET_ROOT_X64 = $runtime.Root
        DOTNET_CLI_TELEMETRY_OPTOUT = '1'
        DOTNET_CLI_WORKLOAD_UPDATE_NOTIFY_DISABLE = 'true'
        DOTNET_EnableDiagnostics = '0'
        DOTNET_DbgEnableMiniDump = '0'
        COMPlus_DbgEnableMiniDump = '0'
    } $saved
    Invoke-Tool $sdk @('restore', $project, '--configfile', (Join-Path $Repo 'tools/dev/NuGet.offline.config'),
        '-p:NuGetAudit=false', $intermediate)
    Invoke-Tool $sdk @('build', $project, '--no-restore', '-c', 'Release', '--output', $output, $intermediate)
    Invoke-Tool $gccExe @('-O2', '-o', $seed, (Join-Path $PSScriptRoot 'empty.c'))
    $probe = Join-Path $output 'LaunchMode.exe'

    function New-ChildFolder([string] $Name) {
        $folder = New-Item -ItemType Directory -Path (Join-Path $run.FullName $Name)
        [IO.File]::Copy($seed, (Join-Path $folder.FullName 'Momentia.EmptyChild.exe'), $false)
        return $folder.FullName
    }
    Invoke-Tool $probe @('policy')
    foreach ($trial in 1..3) {
        Invoke-Tool $probe @('idle')
        Invoke-Tool $probe @('managed', (New-ChildFolder "managed-$trial"))
        Invoke-Tool $probe @('native', (New-ChildFolder "native-$trial"))
    }
    $a = New-ChildFolder 'path-A'
    $b = New-ChildFolder 'path-B'
    Invoke-Tool $probe @('managed', $a, $b, $a, $b)
    foreach ($trial in 1..3) {
        Invoke-Tool $probe @('managed', $b)
    }
} finally {
    Set-ProcessEnvironment $saved @{}
}
