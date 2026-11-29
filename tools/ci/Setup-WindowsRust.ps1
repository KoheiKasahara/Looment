#requires -Version 7.2
$ErrorActionPreference = 'Stop'
$cache = Join-Path $env:USERPROFILE '.cache\looment'
$archive = Join-Path $cache 'w64devkit-x64-2.11.0.7z.exe'
$work = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'LoomentCI'
$volume = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($work))
if ($volume.DriveType -ne 'Fixed' -or $volume.DriveFormat -ne 'NTFS') {
    throw 'Host, worker and catalog tests require fixed NTFS LocalAppData.'
}
$temp = Join-Path $work 'tmp'
$null = New-Item -ItemType Directory -Force $cache, $temp
if (!(Test-Path -LiteralPath $archive)) {
    Invoke-WebRequest -Uri "https://github.com/skeeto/w64devkit/releases/download/v2.11.0/w64devkit-x64-2.11.0.7z.exe" -OutFile $archive
}
if ((Get-FileHash -LiteralPath $archive).Hash -ine '54c2bb9962e8a30c8270e34c5efc3d5fee579f53087fa7d435b95fbba2af7b2b') {
    throw 'w64devkit SHA-256 mismatch.'
}
& "$env:SystemRoot\System32\tar.exe" -xf $archive -C $work
if ($LASTEXITCODE -ne 0) { throw 'w64devkit extraction failed.' }
$kit = Join-Path $work 'w64devkit\bin'
$kit >> $env:GITHUB_PATH
$flags = @('-C', 'link-self-contained=yes', '-C', "dlltool=$kit\dlltool.exe") -join [char]31
@(
    "CARGO_ENCODED_RUSTFLAGS=$flags"
    "CC_x86_64_pc_windows_gnu=$kit\gcc.exe"
    "AR_x86_64_pc_windows_gnu=$kit\ar.exe"
    "CARGO_TARGET_DIR=$work\target"
    "LOOMENT_CI_KIT_ARCHIVE=$archive"
    "TMP=$temp"
    "TEMP=$temp"
) >> $env:GITHUB_ENV
