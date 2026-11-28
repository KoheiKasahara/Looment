#requires -Version 7.2
param(
    [string] $EncoderDirectory,
    [string] $GnuBin,
    [string] $CargoHome,
    [string] $RustupHome,
    [string] $RustToolchain = '1.100.0-x86_64-pc-windows-gnu',
    [string] $DotnetSdk,
    [string] $RuntimeRoot,
    [ValidateRange(1, 8)] [int] $Jobs = 2,
    [switch] $LinkMaps
)

. "$PSScriptRoot\LocalBuild.ps1"

if (!$IsWindows -or ![Environment]::Is64BitProcess) {
    throw 'Run the build from x64 PowerShell on Windows.'
}

$envSaved = @{}
$buildLock = $null
Push-Location -LiteralPath $Repo
try {
    $null = Assert-LocalPath $LocalOut
    $useDefaultEncoder = !$EncoderDirectory
    if ($useDefaultEncoder) { $EncoderDirectory = Join-Path $Repo 'out/encoder' }
    $encoder = Get-VerifiedEncoderPackage $EncoderDirectory
    if ($useDefaultEncoder -and $encoder.Ledger -ne 'binary-sha256-bgm.json') {
        throw 'The default package requires the verified BGM suite in out/encoder (see docs/encoder.md).'
    }
    $hostManifest = Join-Path $Repo 'crates\desktop-host\Cargo.toml'
    $workerManifest = Join-Path $Repo 'crates\catalog\Cargo.toml'
    $wpfProject = Join-Path $Repo 'desktop\windows\Looment.Desktop.csproj'
    foreach ($sourceFile in @($hostManifest, $workerManifest, $wpfProject)) {
        if (!(Test-Path -LiteralPath $sourceFile -PathType Leaf)) {
            throw "Required source is missing from the checkout: $sourceFile"
        }
    }
    $environment = @{
        DOTNET_CLI_TELEMETRY_OPTOUT = '1'
        DOTNET_CLI_WORKLOAD_UPDATE_NOTIFY_DISABLE = 'true'
        LIBSQLITE3_SYS_USE_PKG_CONFIG = '0'
        LIBSQLITE3_FLAGS = $null
        SQLITE_MAX_VARIABLE_NUMBER = $null
        SQLITE_MAX_EXPR_DEPTH = $null
        SQLITE_MAX_COLUMN = $null
        LOOMENT_SYNTHETIC_TEST_NAMESPACE = $null
        LOOMENT_PERSONAL_TEST_NAMESPACE = $null
        LOOMENT_SYNTHETIC_TEST_WIDE = $null
        LOOMENT_LOCAL_SOURCE_TEST_SCOPE_JSON = $null
    }
    if ($CargoHome) {
        $environment.CARGO_HOME = Assert-LocalPath $CargoHome
        $environment.PATH = (Join-Path $environment.CARGO_HOME 'bin') + ';' + $env:Path
    }
    if ($RustupHome) { $environment.RUSTUP_HOME = Assert-LocalPath $RustupHome }
    if (!$GnuBin) {
        $GnuBin = Split-Path -Parent (Get-Command gcc.exe -CommandType Application -TotalCount 1).Source
    }
    $GnuBin = Assert-LocalPath $GnuBin
    foreach ($tool in @('gcc.exe', 'ar.exe', 'dlltool.exe')) {
        if (!(Test-Path -LiteralPath (Assert-LocalPath (Join-Path $GnuBin $tool)) -PathType Leaf)) {
            throw "Expected $tool in -GnuBin."
        }
    }
    $inheritedPath = if ($environment.ContainsKey('PATH')) { $environment.PATH } else { $env:Path }
    $environment.PATH = $GnuBin + ';' + $inheritedPath
    $environment.CC_x86_64_pc_windows_gnu = Join-Path $GnuBin 'gcc.exe'
    $environment.AR_x86_64_pc_windows_gnu = Join-Path $GnuBin 'ar.exe'
    $environment.CARGO_ENCODED_RUSTFLAGS = @('-C', 'link-self-contained=yes', '-C',
        "dlltool=$(Join-Path $GnuBin 'dlltool.exe')") -join [char] 0x1f
    Set-ProcessEnvironment $environment $envSaved

    $cargo = (Get-Command cargo.exe -CommandType Application -TotalCount 1).Source
    $rustc = (Get-Command rustc.exe -CommandType Application -TotalCount 1).Source
    $git = (Get-Command git.exe -CommandType Application -TotalCount 1).Source
    if (!$DotnetSdk) {
        $DotnetSdk = (Get-Command dotnet.exe -CommandType Application -TotalCount 1).Source
    }
    $DotnetSdk = Assert-LocalPath $DotnetSdk
    $rustVersion = @(Invoke-Tool $rustc @("+$RustToolchain", '-vV'))
    if ('host: x86_64-pc-windows-gnu' -notin $rustVersion) {
        throw 'Select a native x86_64-pc-windows-gnu Rust toolchain.'
    }
    $sdkVersion = Invoke-Tool $DotnetSdk @('--version')
    if ($sdkVersion -notmatch '^10\.0\.') { throw 'Use a .NET 10 SDK to build the WPF app.' }
    $runtime = if ($RuntimeRoot) { Find-Runtime $RuntimeRoot } else { $null }
    $revision = Invoke-Tool $git @('rev-parse', 'HEAD')
    $changes = @(Invoke-Tool $git @('status', '--porcelain', '--untracked-files=normal'))
    $id = $revision.Substring(0, 12) + '-' +
        [DateTime]::UtcNow.ToString('yyyyMMddTHHmmssZ') + '-' + [Guid]::NewGuid().ToString('N').Substring(0, 8)
    $stage = Join-Path $LocalOut $id
    $app = Join-Path $stage 'app'
    $wpfBuild = Join-Path $stage 'wpf'
    $cache = Join-Path $LocalOut '.build'
    $cargoBuild = Join-Path $cache 'cargo'
    $null = Assert-LocalPath $cargoBuild
    $null = New-Item -ItemType Directory -Force -Path $cache
    $lockFile = Assert-LocalPath (Join-Path $cache 'build.lock')
    $buildLock = [IO.File]::Open($lockFile, 'OpenOrCreate', 'ReadWrite', 'None')
    if (Test-Path -LiteralPath $stage) { throw 'Build folder already exists.' }
    $null = New-Item -ItemType Directory -Path $app
    $restore = @('restore', $wpfProject, '--locked-mode', '--configfile',
        (Join-Path $PSScriptRoot 'NuGet.offline.config'), '-p:NuGetAudit=false')
    Invoke-Tool $DotnetSdk $restore
    Invoke-Tool $DotnetSdk @('build', $wpfProject, '-c', 'Release', '--no-restore',
        '--self-contained', 'false', '--output', $wpfBuild, "-maxcpucount:$Jobs")

    foreach ($binary in @(
        @{ Name = 'looment-desktop-host'; Manifest = $hostManifest },
        @{ Name = 'looment-media-worker'; Manifest = $workerManifest }
    )) {
        $name = $binary.Name
        $command = if ($LinkMaps) { 'rustc' } else { 'build' }
        $cargoArgs = @("+$RustToolchain", $command, '--manifest-path', $binary.Manifest,
            '--bin', $name, '--release', '--locked', '--offline', '--jobs', $Jobs, '--target-dir', $cargoBuild)
        if ($LinkMaps) {
            $map = (Join-Path $stage "$name.map").Replace('\', '/')
            $cargoArgs += @('--', '-C', "link-arg=-Wl,-Map,$map")
        }
        Invoke-Tool $cargo $cargoArgs
    }

    $hashes = [ordered]@{}
    foreach ($name in $Artifacts) {
        $source = if ($name.StartsWith('Looment.Desktop.')) { $wpfBuild } else { Join-Path $cargoBuild 'release' }
        $from = Assert-LocalPath (Join-Path $source $name)
        $to = Join-Path $app $name
        [IO.File]::Copy($from, $to, $false)
        $hashes[$name] = (Get-FileHash -Algorithm SHA256 -LiteralPath $to).Hash.ToLowerInvariant()
    }
    if ($revision -ne (Invoke-Tool $git @('rev-parse', 'HEAD'))) { throw 'Checkout changed during the build.' }

    $bundledEncoder = Join-Path $app $EncoderDirectoryName
    $null = New-Item -ItemType Directory -Path $bundledEncoder
    foreach ($name in $EncoderFiles) {
        $from = Assert-LocalPath (Join-Path $encoder.Directory $name)
        [IO.File]::Copy($from, (Join-Path $bundledEncoder $name), $false)
    }
    $copy = Get-VerifiedEncoderPackage $bundledEncoder -ExactContents
    if ($copy.Ledger -cne $encoder.Ledger) { throw 'FFmpeg suite changed while packaging.' }

    $cc = Invoke-Tool $environment.CC_x86_64_pc_windows_gnu @('-dumpfullversion')
    $origin = [ordered]@{
        purpose = $PackagePurpose
        encoderLedger = $copy.Ledger
        revision = $revision
        workingTreeChanges = $changes.Count -gt 0
        target = 'x86_64-pc-windows-gnu'
        profile = 'Release'
        rust = $rustVersion[0]
        gcc = $cc
        sdk = $sdkVersion
    }
    if ($LinkMaps) {
        $origin.gnuMapSha256 = [ordered]@{}
        foreach ($name in @('looment-desktop-host.map', 'looment-media-worker.map')) {
            $map = Join-Path $stage $name
            $origin.gnuMapSha256[$name] = (Get-FileHash -Algorithm SHA256 -LiteralPath $map).Hash.ToLowerInvariant()
        }
    }
    $files = foreach ($name in $Artifacts) {
        $role = if ($name.EndsWith('.json')) { 'configuration' } else { 'looment' }
        @{ path = $name; role = $role; provenance = "Developer Release build from commit $revision";
            sha256 = $hashes[$name] }
    }
    $files = @($files) + @(foreach ($name in $EncoderFiles) {
        @{ path = "$EncoderDirectoryName/$name"; role = 'third-party'; provenance = $copy.Ledger;
            sha256 = $copy.Sha256[$name] }
    })
    @{ build = $origin; files = @($files) } | ConvertTo-Json -Depth 4 |
        Set-Content -LiteralPath (Join-Path $stage 'artifact-manifest.json') -Encoding utf8
    $origin + [ordered]@{
        runtimeRoot = if ($runtime) { $runtime.Root } else { $null }
        runtimeVersion = if ($runtime) { $runtime.Version } else { $null }
        sha256 = $hashes
    } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $stage 'build.json') -Encoding utf8
    Write-Host "Built $($origin.purpose) at $app"
    Write-Host "Launch from this checkout using tools/dev/Launch.ps1 -Build $id"
} finally {
    if ($buildLock) { $buildLock.Dispose() }
    Pop-Location
    Set-ProcessEnvironment $envSaved @{}
}
