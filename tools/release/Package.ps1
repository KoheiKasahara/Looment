#requires -Version 7.2
# Builds the public Windows x64 ZIP from a verified developer build and its release
# evidence, then writes the ZIP, the FFmpeg source and SHA256SUMS.txt to out/release/.
# Run it from the clean commit used by tools/dev/Build.ps1 -LinkMaps and
# tools/release/collect.py (docs/release-offline.md). Nothing is uploaded.
param(
    # A build folder under out/local-demo. Without it, the newest Looment package build.
    [string] $Build,
    # The collect.py report for the same build: tools/release/out/<report>.
    [Parameter(Mandatory)] [string] $NoticesReport,
    # The upstream ffmpeg-9.1.tar.xz the bundled encoder was built from.
    [Parameter(Mandatory)] [string] $FfmpegSourceArchive
)

. "$PSScriptRoot\..\dev\LocalBuild.ps1"

if (!$IsWindows -or ![Environment]::Is64BitProcess) {
    throw 'Use x64 PowerShell on Windows.'
}
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.ZipFile

$RepositoryUrl = 'https://github.com/KoheiKasahara/Looment'
$NoticesName = 'THIRD_PARTY_NOTICES.txt'
$ReadmeName = 'はじめにお読みください.txt'
$FfmpegArchiveName = 'ffmpeg-9.1.tar.xz'
# The authenticated upstream archive, as in tools/encoder/Build-VerifiedSuite.ps1.
$FfmpegArchiveSha256 = '1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433'
$FfmpegNotices = @('COPYING.LGPLv2.1', 'LICENSE.md', 'CREDITS')
# Runtime code that w64devkit 2.11.0 links statically into the registered BGM suite.
# Extracted from gcc-16.2.0.tar.xz (SHA-256 e6738e29597f733270731aa90600f37ffdc045079dfc27ec7e8192cc81085c3e)
# and mingw-w64-v14.0.0.tar.bz2 (6eaf921d9eb987d3820b364ea9775bc19b965ec81490b6fdd716526c28e1995c).
$RuntimeNotices = [ordered]@{
    'GCC-16.2.0-COPYING3' = '8ceb4b9ee5adedde47b31e975c1d90c73ad27b6b165a1dcd80c7c545eb65b903'
    'GCC-16.2.0-COPYING.RUNTIME' = '9d6b43ce4d8de0c878bf16b54d8e7a10d9bd42b75178153e3af6a815bdc90f74'
    'MinGW-w64-v14.0.0-COPYING.MinGW-w64-runtime.txt' = '1db8da07b436c68833c0673ffee3d9fcb2526047f3820b81661865dfedc79a1f'
    'winpthreads-v14.0.0-COPYING' = '63263614cdd29f2f93cba85e992f041b31f9fc7b4033692f31269489a8a1b177'
}
$StrictUtf8 = [Text.UTF8Encoding]::new($false, $true)

function Resolve-UserPath([string] $Path) {
    if ([IO.Path]::IsPathRooted($Path)) { return $Path }
    return Join-Path (Get-Location -PSProvider FileSystem).ProviderPath $Path
}

function Get-Sha256([string] $Path) {
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
}

function Read-Utf8([string] $Path) {
    return $StrictUtf8.GetString([IO.File]::ReadAllBytes($Path)).TrimStart([char] 0xFEFF)
}

function Get-CargoPackageVersion([string] $Path) {
    $section = ''
    foreach ($line in [IO.File]::ReadAllLines($Path)) {
        if ($line -match '^\s*\[([^\]]+)\]\s*$') {
            $section = $Matches[1].Trim()
        } elseif ($section -ceq 'package' -and $line -match '^\s*version\s*=\s*"([^"]+)"') {
            return $Matches[1]
        }
    }
    return $null
}

function Get-ReleaseVersion {
    $project = Assert-LocalPath (Join-Path $Repo 'desktop\windows\Looment.Desktop.csproj')
    $nodes = @(Select-Xml -LiteralPath $project -XPath '/Project/PropertyGroup/Version')
    if ($nodes.Count -ne 1 -or $nodes[0].Node.InnerText -cnotmatch '^\d+\.\d+\.\d+$') {
        throw 'Looment.Desktop.csproj needs one <Version> such as 1.2.3.'
    }
    $version = $nodes[0].Node.InnerText
    foreach ($manifest in Get-ChildItem -Path (Join-Path $Repo 'crates\*\Cargo.toml') -File) {
        if ((Get-CargoPackageVersion $manifest.FullName) -cne $version) {
            throw "Set version = `"$version`" in crates/$($manifest.Directory.Name)/Cargo.toml to match Looment.Desktop.csproj."
        }
    }
    return $version
}

# The readme is opened in Notepad by people who download the ZIP.
function Assert-Readme([string] $Path) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -lt 4 -or $bytes[0] -ne 0xEF -or $bytes[1] -ne 0xBB -or $bytes[2] -ne 0xBF) {
        throw "packaging/$ReadmeName must be UTF-8 with a BOM."
    }
    $null = $StrictUtf8.GetString($bytes)
    for ($index = 0; $index -lt $bytes.Length; $index++) {
        if ($bytes[$index] -eq 10 -and ($index -eq 0 -or $bytes[$index - 1] -ne 13)) {
            throw "packaging/$ReadmeName must use CRLF line endings."
        }
    }
}

# collect.py evidence must describe exactly this build. Returns the notice texts and license files.
function Read-NoticesReport([string] $Report, [Collections.IDictionary] $Metadata, [hashtable] $Encoder) {
    $evidence = Get-Content -Raw -LiteralPath (Assert-LocalPath (Join-Path $Report 'evidence.json')) | ConvertFrom-Json -AsHashtable
    if ($evidence['revision'] -cne $Metadata['revision'] -or $evidence['working_tree_changes'] -ne $false) {
        throw 'The notices report comes from another or a modified commit. Run collect.py for this build.'
    }
    $ffmpeg = $evidence['ffmpeg']
    if ($ffmpeg -isnot [Collections.IDictionary] -or $ffmpeg['profile'] -cne 'BGM' -or
        $ffmpeg['status'] -cne 'local_external_suite_verified' -or $ffmpeg['source_archive_verified_locally'] -ne $true -or
        $ffmpeg['source_archive_sha256'] -cne $FfmpegArchiveSha256) {
        throw 'Collect the notices with --encoder-dir <build>\app\encoder and --ffmpeg-source-archive.'
    }
    if ($evidence['candidate_dotnet'] -isnot [Collections.IDictionary] -or
        $evidence['candidate_dotnet']['status'] -cne 'lock_and_runtime_observation') {
        throw 'Collect the notices with --dotnet-project desktop/windows/Looment.Desktop.csproj.'
    }
    $artifact = $evidence['artifact']
    if ($artifact -isnot [Collections.IDictionary] -or $artifact['status'] -cne 'inventory_only') {
        throw 'Collect the notices with --artifact-dir and --artifact-manifest of this build.'
    }
    $expected = @{}
    foreach ($name in $Artifacts) { $expected[$name] = $Metadata.sha256[$name] }
    foreach ($name in $EncoderFiles) { $expected["$EncoderDirectoryName/$name"] = $Encoder.Sha256[$name] }
    $listed = $artifact['files']
    if ($listed -isnot [Collections.IDictionary] -or $listed.Count -ne $expected.Count -or
        @($expected.Keys | Where-Object { !$listed.Contains($_) -or $listed[$_]['sha256'] -ine $expected[$_] }).Count) {
        throw 'The notices report describes other files than this build.'
    }
    $maps = $artifact['gnu_link_maps']
    $recorded = $Metadata['gnuMapSha256']
    foreach ($executable in @('looment-desktop-host.exe', 'looment-media-worker.exe')) {
        $map = [IO.Path]::ChangeExtension($executable, '.map')
        if ($maps -isnot [Collections.IDictionary] -or $recorded -isnot [Collections.IDictionary] -or
            !$maps.Contains($executable) -or $maps[$executable]['map_sha256'] -cne $recorded[$map]) {
            throw 'Build with -LinkMaps and collect the notices with --gnu-link-map for both executables.'
        }
    }

    $texts = @(Get-ChildItem -LiteralPath $Report -Filter 'THIRD_PARTY_NOTICES.*.txt' -File | Sort-Object Name)
    $indexes = @(Get-ChildItem -LiteralPath $Report -Filter '*.notice-index.json' -File | Sort-Object Name)
    if (!$texts.Count -or $texts.Count -ne $indexes.Count) {
        throw 'The notices report lacks its THIRD_PARTY_NOTICES text.'
    }
    $ffmpegNotices = @{}
    $open = foreach ($index in $indexes) {
        $record = Get-Content -Raw -LiteralPath $index.FullName | ConvertFrom-Json -AsHashtable
        foreach ($component in $record['components']) {
            if ($component['ref'] -ceq 'pkg:generic/ffmpeg@9.1') {
                foreach ($notice in $component['notices']) { $ffmpegNotices[$notice['source_name']] = $notice['sha256'] }
            }
        }
        # Only the .NET runtime, which the ZIP does not include, may stay open for review.
        $record['review'] | Where-Object {
            !($_['reason'] -ceq 'runtime_distribution_notice_requires_exact_package_review' -and
              $_['ref'] -clike 'pkg:generic/Microsoft.*')
        } | ForEach-Object { "$($_['ref']) ($($_['reason']))" }
    }
    if (@($open).Count) {
        throw "Resolve these notices before packaging (collect again with --gnu-notice-dir if a runtime is listed): $(@($open) -join ', ')"
    }

    $licenses = foreach ($folder in Get-ChildItem -LiteralPath (Assert-LocalPath (Join-Path $Report 'licenses')) -Force) {
        $notice = Join-Path $folder.FullName 'notice.txt'
        if (!$folder.PSIsContainer -or $folder.Name -cnotmatch '^[0-9a-f]{64}$' -or
            @(Get-ChildItem -LiteralPath $folder.FullName -Force).Count -ne 1 -or
            !(Test-Path -LiteralPath $notice -PathType Leaf) -or (Get-Sha256 (Assert-LocalPath $notice)) -cne $folder.Name) {
            throw 'The notices report has an unexpected file in licenses/.'
        }
        $folder.Name
    }
    return @{ Texts = $texts; Licenses = @($licenses); Ffmpeg = $ffmpegNotices }
}

function Get-Notices([string] $Version, [string] $Revision, [IO.FileInfo[]] $CollectedTexts, [string] $FfmpegDirectory) {
    $tree = "$RepositoryUrl/tree/$Revision"
    $rule = '=' * 78
    $text = [Text.StringBuilder]::new()
    # Each piece ends with exactly one line break; blank lines between pieces are explicit.
    $add = { param([string] $value) $null = $text.Append($value.Replace("`r`n", "`n").TrimEnd([char] 10)).Append("`n") }
    $blank = { $null = $text.Append("`n") }
    $embed = { param([string] $label, [string] $path)
        & $add "---- $label ----"
        & $add (Read-Utf8 $path)
        & $add "---- end of $label ----"
        & $blank
    }

    & $add @"
Looment v$Version — ライセンスと第三者表示 / License and third-party notices
$rule

このファイルの内容
  1. FFmpeg 9.1（encoder フォルダー）
  2. Looment 本体（MIT License）
  3. Looment のホストとワーカーに含まれる第三者ソフトウェア（Rust・SQLite ほか）

ライセンスの本文は licenses フォルダーにもあります。
この版のソースコード: $tree

$rule
1. FFmpeg 9.1
$rule

encoder フォルダーの 8 ファイル（ffmpeg.exe、ffprobe.exe と 6 つの DLL）は
FFmpeg 9.1 です。ライセンスは LGPL-2.1-or-later（GNU Lesser General Public
License バージョン 2.1 またはそれ以降）です。

This software uses code of FFmpeg (https://ffmpeg.org/) licensed under the
LGPL-2.1-or-later. Its corresponding source, ffmpeg-9.1.tar.xz, is attached to
the same GitHub release as this ZIP.

- 版とライセンス: FFmpeg 9.1、LGPL-2.1-or-later
- 対応するソース:
    同じ Release に添付した ffmpeg-9.1.tar.xz（公式配布物と同一）
      SHA-256 $FfmpegArchiveSha256
      https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz
    このリポジトリの tools/encoder/（ビルド手順とハッシュ台帳）
      $tree/tools/encoder
- configure の内容: tools/encoder/build-bgm.sh（全文を下に掲載）
  --disable-gpl --disable-nonfree --disable-version3 の LGPL 構成です。
- ツールチェーン: w64devkit 2.11.0（GCC 16.2.0、MinGW-w64 14.0.0）
    https://github.com/skeeto/w64devkit/releases/tag/v2.11.0
- 8 ファイルの SHA-256: tools/encoder/binary-sha256-bgm.json（全文を下に掲載）

Looment（Looment.Desktop.exe、looment-desktop-host.exe、looment-media-worker.exe）は
FFmpeg のライブラリにリンクしていません。動画を書き出すときに、encoder フォルダーの
ffmpeg.exe と ffprobe.exe を別のプロセスとして起動するだけです。

Looment は書き出しの前に encoder フォルダーの 8 ファイルを SHA-256 で照合し、
上の台帳と一致しない FFmpeg は使いません。改変した FFmpeg に差し替えても Looment
からは使われませんが、これは Looment 側の安全確認です。FFmpeg を改変・再配布する
権利は、LGPL-2.1-or-later に定めるとおりです。

FFmpeg の DLL と exe には、ビルドに使った w64devkit の次のランタイムが静的に
含まれています。それぞれの通知を下に掲載します（licenses/ffmpeg-runtime/ にも収録）。
  - GCC 16.2.0 の libgcc と開始・終了コード
    GPL-3.0-or-later と GCC Runtime Library Exception 3.1
  - MinGW-w64 14.0.0 の CRT（libmingw32、libmingwex など）
  - MinGW-w64 14.0.0 の winpthreads（avutil-61.dll）

FFmpeg のライセンス文書 COPYING.LGPLv2.1、LICENSE.md、CREDITS は
licenses/ffmpeg/ に収録しています。LICENSE.md は下にも掲載します。
"@
    & $blank
    & $embed 'tools/encoder/build-bgm.sh' (Join-Path $Repo 'tools\encoder\build-bgm.sh')
    & $embed 'tools/encoder/binary-sha256-bgm.json' (Join-Path $Repo 'tools\encoder\binary-sha256-bgm.json')
    & $embed 'licenses/ffmpeg/LICENSE.md' (Join-Path $FfmpegDirectory 'LICENSE.md')
    foreach ($name in $RuntimeNotices.Keys) {
        & $embed "licenses/ffmpeg-runtime/$name" (Join-Path $Repo "tools\encoder\notices\$name")
    }

    & $add @"
$rule
2. Looment（MIT License）
$rule

Looment.Desktop.exe、Looment.Desktop.dll、looment-desktop-host.exe、
looment-media-worker.exe とその設定ファイルは Looment 本体です。
LICENSE.txt と同じ内容を掲載します。
"@
    & $blank
    & $add (Read-Utf8 (Join-Path $Repo 'LICENSE'))
    & $blank

    & $add @"
$rule
3. Looment のホストとワーカーに含まれる第三者ソフトウェア
$rule

looment-desktop-host.exe と looment-media-worker.exe（Rust 製）には、Rust の
標準ライブラリ、GCC のランタイム（GCC Runtime Library Exception 付き）、MinGW-w64
の CRT、SQLite（パブリックドメイン）と、次の各 crate が含まれます。

以下は、ビルドに使ったソースパッケージからリリース監査スクリプト
（tools/release/collect.py）が集めた記録です。各項目の「Declared」は配布元が
宣言したライセンス、その下はパッケージに含まれていたライセンス文書です。
項目の下の行は、その部品の使われ方です。
  target-code、target-build、statically-linked-runtime
      … 配布物の実行ファイルに含まれる部品
  build … ビルドのときだけ使う部品（proc macro や build script）
  test … テストだけで使う部品（配布物には含まれません）
  installed-host … 同梱していない .NET ランタイム（参考として記録）
"@
    & $blank
    foreach ($collected in $CollectedTexts) {
        & $embed "tools/release/collect.py: $($collected.Name)" $collected.FullName
    }
    return $text.ToString().Replace("`n", "`r`n")
}

$null = Assert-LocalPath $LocalOut
$releaseOut = Assert-LocalPath (Join-Path $Repo 'out\release')
$git = (Get-Command git.exe -CommandType Application -TotalCount 1).Source
$tar = Join-Path $env:SystemRoot 'System32\tar.exe'

# The build: its own record, unchanged files and the registered BGM encoder.
$selected = Select-PackageStage $Build $PSBoundParameters.ContainsKey('Build')
$stage = $selected.Directory
$metadata = $selected.Metadata
if ($metadata['workingTreeChanges'] -isnot [bool] -or $metadata['workingTreeChanges']) {
    throw 'The build was made with uncommitted changes. Commit them and run tools/dev/Build.ps1 -LinkMaps again.'
}
$revision = [string] $metadata['revision']
$head = Invoke-Tool $git @('-C', $Repo, 'rev-parse', 'HEAD')
$changes = @(Invoke-Tool $git @('-C', $Repo, 'status', '--porcelain', '--untracked-files=normal'))
if ($revision -cnotmatch '^[0-9a-f]{40}$' -or $head -cne $revision -or $changes.Count) {
    throw "Package from a clean checkout of the build's commit ($revision)."
}
$app = Assert-LocalPath (Join-Path $stage 'app')
if (@(Get-ChildItem -LiteralPath $app -Force | Where-Object {
        if ($_.PSIsContainer) { $_.Name -cne $EncoderDirectoryName } else { $_.Name -cnotin $Artifacts } }).Count) {
    throw 'The app folder contains files outside the Looment package.'
}
foreach ($name in $Artifacts) {
    if ((Get-Sha256 (Assert-LocalPath (Join-Path $app $name))) -ine $metadata.sha256[$name]) {
        throw 'The staged files differ from the developer build. Build again into a new folder.'
    }
}
$encoder = Get-VerifiedEncoderPackage (Join-Path $app $EncoderDirectoryName) -ExactContents
if ($encoder.Ledger -cne 'binary-sha256-bgm.json' -or $encoder.Ledger -cne $metadata['encoderLedger']) {
    throw 'The public package needs the verified BGM FFmpeg suite recorded in build.json.'
}

# The version comes from the project file and must be what the build compiled.
$version = Get-ReleaseVersion
$built = (Get-Item -LiteralPath (Join-Path $app 'Looment.Desktop.dll')).VersionInfo.ProductVersion
if (($built -split '\+', 2)[0] -cne $version) {
    throw "Looment.Desktop.dll reports $built, not $version."
}
if ((Get-Content -Raw -LiteralPath (Join-Path $Repo 'desktop\windows\ReleaseInfo.cs')) -cnotmatch
        ('NoticesFileName = "' + [regex]::Escape($NoticesName) + '"')) {
    throw "ReleaseInfo.NoticesFileName must name $NoticesName."
}
$readme = Assert-LocalPath (Join-Path $Repo "packaging\$ReadmeName")
Assert-Readme $readme
foreach ($name in $RuntimeNotices.Keys) {
    if ((Get-Sha256 (Assert-LocalPath (Join-Path $Repo "tools\encoder\notices\$name"))) -cne $RuntimeNotices[$name]) {
        throw "tools/encoder/notices/$name differs from its upstream text."
    }
}
$report = Assert-LocalPath (Resolve-UserPath $NoticesReport)
if (!(Test-Path -LiteralPath $report -PathType Container)) {
    throw 'Supply the collect.py report folder with -NoticesReport.'
}
$evidence = Read-NoticesReport $report $metadata $encoder

$folder = "Looment-v$version-win-x64"
$zipPath = Join-Path $releaseOut "$folder.zip"
$sumsPath = Join-Path $releaseOut 'SHA256SUMS.txt'
$sourcePath = Join-Path $releaseOut $FfmpegArchiveName
foreach ($output in @($zipPath, $sumsPath, $sourcePath)) {
    if (Test-Path -LiteralPath $output) {
        throw "Remove the previous out/release/$(Split-Path -Leaf $output) first."
    }
}

$archive = Assert-LocalPath (Resolve-UserPath $FfmpegSourceArchive)
$null = New-Item -ItemType Directory -Force -Path $releaseOut
$scratch = Join-Path $releaseOut ('.package-' + [Guid]::NewGuid().ToString('N'))
$sourceRead = $null
try {
    $root = Join-Path $scratch $folder
    $licenses = Join-Path $root 'licenses'
    $null = New-Item -ItemType Directory -Path $scratch, $root, (Join-Path $root $EncoderDirectoryName),
        (Join-Path $licenses 'ffmpeg'), (Join-Path $licenses 'ffmpeg-runtime')

    # Hold the source archive without write or delete sharing until it is copied.
    $sourceRead = [IO.File]::Open($archive, 'Open', 'Read', 'Read')
    if ((Get-FileHash -Algorithm SHA256 -InputStream $sourceRead).Hash -ine $FfmpegArchiveSha256) {
        throw 'FFmpeg source archive SHA-256 mismatch.'
    }
    $sourceCopy = Join-Path $scratch $FfmpegArchiveName
    $sourceRead.Position = 0
    $copyStream = [IO.File]::Open($sourceCopy, 'CreateNew', 'Write', 'None')
    try { $sourceRead.CopyTo($copyStream) } finally { $copyStream.Dispose() }
    if ((Get-Sha256 $sourceCopy) -cne $FfmpegArchiveSha256) { throw 'The FFmpeg source copy differs from the archive.' }
    $extracted = Join-Path $scratch 'ffmpeg-source'
    $null = New-Item -ItemType Directory -Path $extracted
    Invoke-Tool $tar (@('-xf', $sourceCopy, '-C', $extracted) + @($FfmpegNotices | ForEach-Object { "ffmpeg-9.1/$_" }))
    $ffmpegDirectory = Join-Path $extracted 'ffmpeg-9.1'
    foreach ($name in $FfmpegNotices) {
        $from = Assert-LocalPath (Join-Path $ffmpegDirectory $name)
        if ((Get-Sha256 $from) -cne $evidence.Ffmpeg[$name]) { throw "FFmpeg $name differs from the notices report." }
        [IO.File]::Copy($from, (Join-Path $licenses "ffmpeg\$name"), $false)
    }

    foreach ($name in $Artifacts) {
        [IO.File]::Copy((Join-Path $app $name), (Join-Path $root $name), $false)
        if ((Get-Sha256 (Join-Path $root $name)) -ine $metadata.sha256[$name]) { throw "$name changed while packaging." }
    }
    foreach ($name in $EncoderFiles) {
        [IO.File]::Copy((Join-Path $app "$EncoderDirectoryName\$name"), (Join-Path $root "$EncoderDirectoryName\$name"), $false)
    }
    # Nothing else may go into encoder/: the renderer accepts only the registered suite.
    $copied = Get-VerifiedEncoderPackage (Join-Path $root $EncoderDirectoryName) -ExactContents
    if ($copied.Ledger -cne $encoder.Ledger) { throw 'FFmpeg suite changed while packaging.' }

    [IO.File]::Copy((Join-Path $Repo 'LICENSE'), (Join-Path $root 'LICENSE.txt'), $false)
    [IO.File]::Copy($readme, (Join-Path $root $ReadmeName), $false)
    foreach ($name in $RuntimeNotices.Keys) {
        [IO.File]::Copy((Join-Path $Repo "tools\encoder\notices\$name"), (Join-Path $licenses "ffmpeg-runtime\$name"), $false)
    }
    foreach ($digest in $evidence.Licenses) {
        $null = New-Item -ItemType Directory -Path (Join-Path $licenses $digest)
        [IO.File]::Copy((Join-Path $report "licenses\$digest\notice.txt"), (Join-Path $licenses "$digest\notice.txt"), $false)
    }
    $notices = Get-Notices $version $revision $evidence.Texts $ffmpegDirectory
    [IO.File]::WriteAllText((Join-Path $root $NoticesName), $notices, [Text.UTF8Encoding]::new($true))

    # Entry names are UTF-8 and flagged as such, so Explorer shows the Japanese readme name.
    $zipStaging = Join-Path $scratch "$folder.zip"
    [IO.Compression.ZipFile]::CreateFromDirectory($root, $zipStaging, [IO.Compression.CompressionLevel]::Optimal,
        $true, [Text.UTF8Encoding]::new($false))
    $expected = @{}
    foreach ($file in Get-ChildItem -LiteralPath $root -Recurse -File -Force) {
        $expected["$folder/" + [IO.Path]::GetRelativePath($root, $file.FullName).Replace('\', '/')] = Get-Sha256 $file.FullName
    }
    $zip = [IO.Compression.ZipFile]::OpenRead($zipStaging)
    try {
        $entries = @($zip.Entries | Where-Object { !$_.FullName.EndsWith('/') })
        if ($entries.Count -ne $expected.Count) { throw 'The ZIP does not hold exactly the staged files.' }
        foreach ($entry in $entries) {
            $stream = $entry.Open()
            try { $digest = (Get-FileHash -Algorithm SHA256 -InputStream $stream).Hash.ToLowerInvariant() } finally { $stream.Dispose() }
            if (!$expected.ContainsKey($entry.FullName) -or $expected[$entry.FullName] -cne $digest) {
                throw "The ZIP entry $($entry.FullName) differs from the staged file."
            }
        }
    } finally {
        $zip.Dispose()
    }

    $sums = "$(Get-Sha256 $zipStaging)  $folder.zip`n$FfmpegArchiveSha256  $FfmpegArchiveName`n"
    $sumsStaging = Join-Path $scratch 'SHA256SUMS.txt'
    [IO.File]::WriteAllText($sumsStaging, $sums, [Text.UTF8Encoding]::new($false))
    [IO.File]::Move($zipStaging, $zipPath)
    [IO.File]::Move($sourceCopy, $sourcePath)
    [IO.File]::Move($sumsStaging, $sumsPath)
} finally {
    if ($sourceRead) { $sourceRead.Dispose() }
    if (Test-Path -LiteralPath $scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
}

Write-Host "Packaged Looment v$version from $(Split-Path -Leaf $stage) ($revision)"
Get-Content -LiteralPath $sumsPath | ForEach-Object { Write-Host "  $_" }
Write-Host "Attach these files from out/release to the v$version release: $folder.zip, $FfmpegArchiveName, SHA256SUMS.txt"
