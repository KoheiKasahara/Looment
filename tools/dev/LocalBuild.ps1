Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$Repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$LocalOut = Join-Path $Repo 'out\local-demo'
$Artifacts = @(
    'Momentia.Desktop.exe', 'Momentia.Desktop.dll',
    'Momentia.Desktop.deps.json', 'Momentia.Desktop.runtimeconfig.json',
    'momentia-desktop-host.exe', 'momentia-media-worker.exe'
)
$StageName = '^[a-f0-9]{12}-[0-9]{8}T[0-9]{6}Z-[a-f0-9]{8}$'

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
