Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$Repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$LocalOut = Join-Path $Repo 'out\local-demo'
$Artifacts = @(
    'Looment.Desktop.exe', 'Looment.Desktop.dll',
    'Looment.Desktop.deps.json', 'Looment.Desktop.runtimeconfig.json',
    'looment-desktop-host.exe', 'looment-media-worker.exe'
)
$PackagePurpose = 'looment-windows-package'
$EncoderDirectoryName = 'encoder'
$EncoderFiles = @(
    'ffmpeg.exe', 'ffprobe.exe', 'avcodec-63.dll', 'avfilter-12.dll',
    'avformat-63.dll', 'avutil-61.dll', 'swresample-7.dll', 'swscale-10.dll'
)

function Get-VerifiedEncoderPackage([string] $Path, [switch] $ExactContents) {
    $directory = Assert-LocalPath $Path
    if (!(Test-Path -LiteralPath $directory -PathType Container)) {
        throw 'Verified FFmpeg is required. Supply -EncoderDirectory (see docs/encoder.md).'
    }
    if ($ExactContents -and @(Get-ChildItem -LiteralPath $directory -Force |
            Where-Object { $_.PSIsContainer -or $_.Name -cnotin $EncoderFiles }).Count) {
        throw 'Unexpected file in the bundled FFmpeg directory.'
    }
    $sha = [ordered]@{}
    foreach ($name in $EncoderFiles) {
        $file = Assert-LocalPath (Join-Path $directory $name)
        if (!(Test-Path -LiteralPath $file -PathType Leaf)) { throw "Missing FFmpeg file: $name" }
        $sha[$name] = (Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash.ToLowerInvariant()
    }
    foreach ($ledgerPath in @('binary-sha256-bgm.json', 'binary-sha256.json')) {
        $ledger = Get-Content -Raw -LiteralPath (Join-Path $Repo "tools/encoder/$ledgerPath") | ConvertFrom-Json -AsHashtable
        if ($ledger.Keys.Count -ne $EncoderFiles.Count) { continue }
        $mismatches = @($EncoderFiles | Where-Object { $sha[$_] -cne $ledger[$_] })
        if ($mismatches.Count -eq 0) {
            return @{ Directory = $directory; Ledger = $ledgerPath; Sha256 = $sha }
        }
    }
    throw 'FFmpeg files do not match a registered suite. No unverified binaries will be packaged or launched.'
}

$StageName = '^[a-f0-9]{12}-[0-9]{8}T[0-9]{6}Z-[a-f0-9]{8}$'

function Read-StageMetadata([string] $Directory) {
    $stagePath = Assert-LocalPath $Directory
    $marker = Assert-LocalPath (Join-Path $stagePath 'build.json')
    $record = Get-Content -Raw -LiteralPath $marker | ConvertFrom-Json -AsHashtable
    if ($record -isnot [Collections.IDictionary] -or $record['purpose'] -isnot [string] -or
        $record['purpose'] -cne $PackagePurpose) {
        throw 'Unexpected build metadata.'
    }
    return $record
}

# The stage named by -Build, or without it the newest out/local-demo stage that holds a
# Looment package build. Returns @{ Directory; Metadata }.
function Select-PackageStage([string] $Build, [bool] $Named, [switch] $AllowMissing) {
    if ($Named) {
        if ($Build -notmatch $StageName) { throw 'Name a build directory from out/local-demo with -Build.' }
        $stage = Assert-LocalPath (Join-Path $LocalOut $Build)
        return @{ Directory = $stage; Metadata = (Read-StageMetadata $stage) }
    }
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
            if ($record['purpose'] -ceq $PackagePurpose) {
                return @{ Directory = $candidate.FullName; Metadata = $record }
            }
        }
    }
    if (!$AllowMissing) {
        throw "No $PackagePurpose build found. Run tools/Build.bat first."
    }
}

function Assert-LocalPath([string] $Path) {
    $full = [IO.Path]::GetFullPath($Path)
    $root = [IO.Path]::GetPathRoot($full)
    if ($root.Length -ne 3 -or [IO.DriveInfo]::new($root).DriveType -ne 'Fixed') {
        throw 'Use a fixed local Windows drive.'
    }
    $current = $full
    while ($current) {
        $item = Get-Item -LiteralPath $current -Force -ErrorAction SilentlyContinue
        if ($item -and ([int] $item.Attributes -band 0x441400)) {
            throw 'Use a local path without reparse points or offline files.'
        }
        $current = [IO.Path]::GetDirectoryName($current)
    }
    return $full
}

function Invoke-Tool([string] $Tool, [string[]] $Arguments) {
    & $Tool @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$(Split-Path -Leaf $Tool) exited with code $LASTEXITCODE."
    }
}

function Set-ProcessEnvironment([hashtable] $Values, [hashtable] $Saved) {
    foreach ($name in $Values.Keys) {
        if (!$Saved.ContainsKey($name)) {
            $Saved[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
        }
        if ($null -eq $Values[$name]) {
            [Environment]::SetEnvironmentVariable($name, [NullString]::Value, 'Process')
        } else {
            [Environment]::SetEnvironmentVariable($name, $Values[$name], 'Process')
        }
    }
}

function Find-Runtime([string] $RuntimeRoot) {
    if (!$RuntimeRoot) {
        $RuntimeRoot = Join-Path $env:ProgramFiles 'dotnet'
    }
    $RuntimeRoot = Assert-LocalPath $RuntimeRoot
    $dotnet = Assert-LocalPath (Join-Path $RuntimeRoot 'dotnet.exe')
    if (!(Test-Path -LiteralPath $dotnet -PathType Leaf)) {
        throw 'Install the official Windows x64 .NET 10 Desktop Runtime, or supply -RuntimeRoot.'
    }
    $versions = @(Invoke-Tool $dotnet @('--list-runtimes'))
    $core = @($versions | ForEach-Object {
        if ($_ -match '^Microsoft\.NETCore\.App (10\.0\.\d+) \[') { [version] $Matches[1] }
    })
    $desktop = @($versions | ForEach-Object {
        if ($_ -match '^Microsoft\.WindowsDesktop\.App (10\.0\.\d+) \[') { [version] $Matches[1] }
    })
    $runtimeVersion = $desktop | Where-Object { $_ -ge [version]'10.0.15' -and $_ -in $core } |
        Sort-Object -Descending | Select-Object -First 1
    if (!$runtimeVersion) {
        throw 'Use matching x64 .NET Core and Desktop Runtime patches, at least 10.0.15.'
    }
    return @{ Root = $RuntimeRoot; Version = $runtimeVersion.ToString() }
}
