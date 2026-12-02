#requires -Version 7.2

. "$PSScriptRoot\LocalBuild.ps1"

if (!$IsWindows -or ![Environment]::Is64BitProcess) {
    throw 'Build with x64 PowerShell on Windows.'
}

$debugOut = Assert-LocalPath (Join-Path $Repo 'out/vscode-debug')
$app = Assert-LocalPath (Join-Path $debugOut 'app')
$buildOut = Assert-LocalPath (Join-Path $debugOut 'build')
$project = Join-Path $Repo 'desktop/windows/Looment.Desktop.csproj'
$nugetConfig = Join-Path $PSScriptRoot 'NuGet.offline.config'
$dotnet = (Get-Command dotnet.exe -CommandType Application -TotalCount 1).Source

$stage = Select-PackageStage -AllowMissing
if (!$stage) {
    Write-Host 'No local development build found. Building Looment and its native components.'
    & (Join-Path $PSScriptRoot 'Build.ps1')
    $stage = Select-PackageStage
}
$package = Assert-LocalPath (Join-Path $stage.Directory 'app')
$nativeFiles = $Artifacts | Where-Object { $_ -clike 'looment-*.exe' }
foreach ($name in $nativeFiles) {
    $source = Assert-LocalPath (Join-Path $package $name)
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $source).Hash -ine $stage.Metadata.sha256[$name]) {
        throw "The staged $name differs from its build metadata. Run tools/dev/Build.ps1 again."
    }
}
$encoder = Get-VerifiedEncoderPackage (Join-Path $package $EncoderDirectoryName) -ExactContents
if ($encoder.Ledger -cne $stage.Metadata.encoderLedger) {
    throw 'The bundled FFmpeg suite differs from build metadata. Run tools/dev/Build.ps1 again.'
}

Invoke-Tool $dotnet @('restore', $project, '--locked-mode', '--configfile', $nugetConfig,
    '--artifacts-path', $buildOut, '-p:NuGetAudit=false')
Invoke-Tool $dotnet @('build', $project, '--configuration', 'Debug', '--no-restore',
    '--artifacts-path', $buildOut, '--output', $app, '--self-contained', 'false')

foreach ($name in $nativeFiles) {
    $destination = Assert-LocalPath (Join-Path $app $name)
    [IO.File]::Copy((Join-Path $package $name), $destination, $true)
}
$encoderOut = Assert-LocalPath (Join-Path $app $EncoderDirectoryName)
$null = [IO.Directory]::CreateDirectory($encoderOut)
foreach ($name in $EncoderFiles) {
    $destination = Assert-LocalPath (Join-Path $encoderOut $name)
    [IO.File]::Copy((Join-Path $encoder.Directory $name), $destination, $true)
}
Write-Host "Prepared $app with Rust and FFmpeg from $(Split-Path -Leaf $stage.Directory)."
