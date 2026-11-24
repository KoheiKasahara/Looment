# P0-B Windows H.264エンコード検証

2026-11-23 / [Issue #2](https://github.com/KoheiKasahara/Momentia/issues/2) / [ADR-005](architecture-decision.md#6-adr-005-ffmpegによるmp4生成)

## Windows実測

Windows 11 Home x64 26H2（26300.9974）、AMD Ryzen AI 5 340、AMD Radeon 840M（32.0.22064.7）、ローカルNTFSで実行した。Windowsの `LongPathsEnabled` は `0`。日本語と空白・`&` を含む入力283文字と出力294文字のパスを、`\\?\` 接頭辞を除いて測定した。[試験結果とMP4のSHA-256](../pocs/encoder/windows-results.json)

| `h264_mf` | 実際に選ばれたMFT | 解像度 | 時間・フレーム数 | 確定まで |
|---|---|---|---|---:|
| ソフトウェア | `H264 Encoder MFT` | 1920×1080 | 30.000秒・900 | 16.35秒 |
| ソフトウェア | `H264 Encoder MFT` | 1080×1920 | 30.000秒・900 | 17.33秒 |
| ハードウェア | `AMDh264Encoder` | 1920×1080 | 30.000秒・900 | 14.42秒 |
| ハードウェア | `AMDh264Encoder` | 1080×1920 | 30.000秒・900 | 11.86秒 |

4件とも30fps、正方画素、H.264 `avc1` / `yuv420p`、映像1ストリーム、メタデータ検査、全編デコードに合格した。EXIF Orientation 1〜8の画素配置、余白、PNGの透明部分、1枚目と2枚目の切り替わりもデコードした画素で確認した。所要時間は正規化・エンコード・検証・ファイル確定を含む1回の観測値。ソフトウェアではffprobeに色タグが出ず、AMD MFTは BT.709 を出力した。色管理と別端末の互換性は引き続き確認が必要になる。

FFmpeg が一時MP4を作成し、実行を続けている間にキャンセルを発生させ、子プロセスを終了できた。既存出力への事前拒否、確定直前に別の出力が作られた場合の rename 拒否、部分コピー後の `ENOSPC` 注入も合格。合成原本30枚のSHA-256と `mtime_ns`、既存・競合出力のSHA-256が変わらず、失敗時の作業ファイルと一時出力を清掃できた。

## 検証方法

[PoC](../pocs/encoder/run.py) は合成 JPEG/PNG 30枚を生成し、Windows の `h264_mf` を使って縦横の MP4 を作る。画像正規化の製品実装は [#3](https://github.com/KoheiKasahara/Momentia/issues/3) の Rust 側で検証する。

合成素材の生成・検査には Windows 上の Python 3.14.7（PSF License 2）と Pillow 13.0.0（MIT-CMU）を使用する。初期試走で使った Pillow 12.3.0 には CVE-2026-128066 などの既知の問題があり、修正版 13.0.0 を隔離した venv に導入した。検証用の Python、Pillow と wheel 内依存を製品の FFmpeg ビルドに含めない。[Python ライセンス](https://docs.python.org/3.14/license.html)・[Pillow の配布メタデータ](https://pypi.org/project/pillow/13.0.0/)・[Pillow の EXIF advisory](https://github.com/python-pillow/Pillow/security/advisories/GHSA-wqgw-9xfh-qf2g)

原本は読み取り専用で開き、EXIF Orientation 1〜8 を画素へ反映し、縦横比を維持して黒で余白と透明部分を埋める。正規化後は短い作業フォルダの `000001.ppm` から連番で保存する。PPM はライセンス監査対象を増やさず RGB の画素を渡せる。1080p の RGB 30枚で作業領域は約178 MiBを使う。デコードは1枚ずつ行い、埋め込みICCのある画像は PoC の対象外とした。入力・出力は日本語を含む260文字超のローカルパスで、Python 側が Windows の拡張パス構文を使う。FFmpeg の子プロセスには短いASCIIの相対名だけを渡す。[Microsoftのパス制限](https://learn.microsoft.com/en-us/windows/win32/fileio/maximum-file-path-limitation)

同じディレクトリにある既知の `ffmpeg.exe` と `ffprobe.exe` を絶対パスと定形引数配列で実行する。FFmpeg の `file` プロトコルと H.264 Media Foundation エンコーダーを明示し、写真のメタデータと音声・字幕・チャプターを除外する。FFmpeg の `fps=30` で1枚を1秒表示し、ffprobe が全フレームの時刻、寸法、ピクセル形式、ストリーム数、メタデータ、再生時間を照合する。別途 `-xerror -err_detect explode` で全編デコードした後、検証済みMP4を出力先と同じボリュームに一時コピーし、flush、SHA-256照合、Windows の上書きなし rename を行う。[FFmpeg Media Foundation](https://ffmpeg.org/ffmpeg-codecs.html#MediaFoundation)・[Python の os.rename](https://docs.python.org/3.14/library/os.html#os.rename)

## ビルドの来歴

| 項目 | 固定値 |
|---|---|
| FFmpeg安定版 | 9.1、2026-11-20公開。`n9.1` の commit `74e4393595cf2b5857f0da925c4e0dd74ea306e5`。[公式ダウンロード](https://ffmpeg.org/download.html)・[固定ソース](https://github.com/FFmpeg/FFmpeg/tree/74e4393595cf2b5857f0da925c4e0dd74ea306e5) |
| ソースのSHA-256 | `1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433`。[公式tarball](https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz) |
| ソースの署名 | `ffmpeg-9.1.tar.xz.asc` を GnuPG で検証。署名鍵の指紋を上流記載の `FCF986EA15E6E293A5644F10B4322F04D67658D8` と照合。[公式署名](https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz.asc)・[公開鍵](https://ffmpeg.org/ffmpeg-devel.asc) |
| コンパイラとツール | x64 w64devkit v2.11.0、commit `b00934e5a47f4cb9c096d47c9eee488730994c67`。GCC 16.2.0、Binutils 2.47、MinGW-w64 14.0.0、GNU Make 4.4.1。[配布元](https://github.com/skeeto/w64devkit/releases/tag/v2.11.0)・[ビルド定義](https://github.com/skeeto/w64devkit/blob/b00934e5a47f4cb9c096d47c9eee488730994c67/Dockerfile) |
| ツールアーカイブのSHA-256 | `w64devkit-x64-2.11.0.7z.exe` の `54c2bb9962e8a30c8270e34c5efc3d5fee579f53087fa7d435b95fbba2af7b2b`。GitHub Release API が返すアセットのダイジェストと照合 |
| 構成とパッチ | [build.sh](../pocs/encoder/build.sh) を使用。FFmpeg のソースパッチなし。`--disable-autodetect --disable-network --disable-everything` と `--disable-gpl --disable-nonfree --disable-version3`、共有DLL構成 |

デコーダは PPM/H.264、エンコーダは `h264_mf` とテスト用 PPM/`wrapped_avframe`、デマルチプレクサは `image2`/`mov`。MP4の多重化、画素確認用 `image2` と全編デコード用 `null` を有効にした。色変換の `scale`/`format` と30fps化の `fps` に加えて、FFmpeg自身が要求するフィルターや `mov` の依存パーサー・BSFが入る。ネットワーク処理を無効化した構成で、OS側の通信観測は別の確認項目となる。

実バイナリの `-version` は両exeとも FFmpeg 9.1 / GCC 16.2.0、`-L` は LGPL 2.1-or-later。`-buildconf` は上表のスクリプトに対応し、`-encoders` は `h264_mf`、`ppm`、`wrapped_avframe` の3つ、`-protocols` は入出力共に `file` のみだった。[実行ファイルとDLLのSHA-256](../pocs/encoder/binary-sha256.json)

元の8ファイルに対する再リンクで、GCC と MinGW-w64 の実際の静的入力を追跡した。avutil には winpthreads の実装も入る。[静的ランタイム・通知とソース](poc-encoder-native.md)

PE の直接 import は FFmpeg の共有DLL 6個と、Windows 提供の `KERNEL32.dll`、`msvcrt.dll`、`SHELL32.dll`、`ole32.dll`、`bcrypt.dll` だった。`mfplat.dll` は `h264_mf` が実行時にロードする。D3D11 用の `d3d11.dll`、`dxgi.dll` と実際の OS/ドライバーのMFTは Windows 側の実行条件として扱う。[FFmpegの Media Foundation 実装](https://github.com/FFmpeg/FFmpeg/blob/74e4393595cf2b5857f0da925c4e0dd74ea306e5/libavcodec/mfenc.c)・[D3D11 実装](https://github.com/FFmpeg/FFmpeg/blob/74e4393595cf2b5857f0da925c4e0dd74ea306e5/libavutil/hwcontext_d3d11va.c)

2026-11-23 時点の公式 Security ページの `git master` と `9.0` の欄にある11件のCVEについて、各修正コミットまたは上流が示す別ブランチの同等修正が `n9.1` の祖先に含まれることを GitHub の commit compare で確認した。対象には CVE-2026-8461、CVE-2026-66038、CVE-2026-70629、CVE-2026-70631 が含まれる。公式ページは掲載内容をコミュニティが維持している。出荷時点で FFmpeg、ツールチェーン由来の実行時コード、対象Windowsとドライバーの更新状況を実配布物に照合する。[FFmpeg Security](https://ffmpeg.org/security.html)・[GitHub のコミット比較](https://docs.github.com/en/rest/commits/commits#compare-two-commits)

## 再現コマンド

公式 FFmpeg 9.1 アーカイブを異なる空ディレクトリに展開し、固定した w64devkit で2回ビルドした。それぞれ8ファイルの SHA-256 が既存台帳と完全に一致した。`build.sh` の `SOURCE_DATE_EPOCH=1795418968` は、もとの2つの exe に入っていた PE の時刻を GNU ld で再現する。6 DLL の PE 時刻は0で、確認したファイルの同一性は SHA-256 で判定する。[GNU ld のタイムスタンプ設定](https://sourceware.org/binutils/docs/ld/Environment.html)・[P0-B のハッシュ台帳](../pocs/encoder/binary-sha256.json)

再構築した一式で、同じ Windows x64 端末のソフトウェア・ハードウェア MFT の横／縦4条件が通った。各出力は1080p、30fps、30秒、900フレームで、全編デコードと失敗時のキャンセル・競合・容量不足注入も確認した。別端末で使う場合は対象 Windows とコーデックの条件を確認する。[Windows の実測条件](#windows実測)

上表のソース・署名・ツールを取得してハッシュと署名鍵を確認する。PowerShell 7.2 以降で [Build-VerifiedSuite.ps1](../pocs/encoder/Build-VerifiedSuite.ps1) を使うと、固定 SHA-256 に一致したアーカイブを新規のローカル作業ディレクトリに展開し、8ファイルすべてが既存台帳の SHA-256 に一致したときだけ新規出力フォルダーに確定する。このスクリプトでも新規ビルドから8件の一致を確認した。w64devkit の自己解凍 exe はアーカイブとして展開する。既存フォルダーへの出力はエラーとなる。ビルドのログと中間ファイルは作業ディレクトリに残る。

`$scratch` には短い既存のローカルディレクトリを指定する。合成検証も行う場合は、同じディレクトリに PyPI の `pillow-13.0.0-cp314-cp314-win_amd64.whl` を取得する。wheel の SHA-256 は `f7cbb7a64e7ec664775195e4f81923bc8a93d9451b963f844e59118f63147a7a`。[PyPI の配布ファイル](https://pypi.org/project/pillow/13.0.0/#files)

```powershell
$scratch = Join-Path $env:LOCALAPPDATA 'MomentiaEncoderPoc'
$bin = Join-Path $scratch 'ffmpeg-rebuilt'
pwsh -NoProfile -File pocs/encoder/Build-VerifiedSuite.ps1 `
    -SourceArchive (Join-Path $scratch 'ffmpeg-9.1.tar.xz') `
    -ToolchainArchive (Join-Path $scratch 'w64devkit-x64-2.11.0.7z.exe') `
    -OutputDirectory $bin
if ($LASTEXITCODE) { throw 'Verified FFmpeg build failed' }

$venv = Join-Path $scratch 'harness-rebuilt-venv'
$wheel = Join-Path $scratch 'pillow-13.0.0-cp314-cp314-win_amd64.whl'
$pillowSha = 'f7cbb7a64e7ec664775195e4f81923bc8a93d9451b963f844e59118f63147a7a'
if ((Get-FileHash -LiteralPath $wheel).Hash -ne $pillowSha) { throw 'Wheel hash mismatch' }
py -3.14 -m venv $venv
if ($LASTEXITCODE) { throw 'venv setup failed' }
$python = Join-Path $venv 'Scripts\python.exe'
& $python -m pip --isolated --disable-pip-version-check install --no-index --no-deps $wheel
if ($LASTEXITCODE) { throw 'Pillow install failed' }
& $python -B pocs/encoder/run.py --bin-dir $bin --scratch $scratch --try-hardware
```

`run-*` に合成素材、MP4、`results.json`、ffprobeの検査結果、実行ファイルと依存DLLのハッシュ、両exeの `-version`、`-buildconf`、`-L`、`-encoders`、`-protocols` が残る。`--try-hardware` を付けるとソフトウェア検証に加えて明示的にハードウェアの縦横を試し、ハードウェアのいずれかが失敗した場合は終了コード1を返す。製品化時にビルドが変わる場合は実バイナリで証拠を取り直す。

## BGM 用の構成

BGM は P0-B と別の一式にする。[build-bgm.sh](../pocs/encoder/build-bgm.sh) は P0-B の構成に、利用者の音楽を読むデマルチプレクサ（`mp3`、`flac`、`wav`）とデコーダ（`mp3float`、`aac`、`alac`、`flac`、PCM 各種）、生 PCM の入出力（`pcm_s16le`）、Windows Media Foundation の `aac_mf`、音声フィルタ（`aresample`、`afade`、`apad`）を加える。`mov` は P0-B から有効。GPL・nonfree・version3 は無効のままで、追加部品も LGPL 2.1-or-later に含まれる。H.264 と同じく AAC のエンコードは OS の MFT を使う。`aac` デコーダは書き出した MP4 の音声を全編デコードする検証にも使う。

ハッシュ台帳 [binary-sha256-bgm.json](../pocs/encoder/binary-sha256-bgm.json) は空のまま登録していない。空の台帳ではレンダラーが BGM 一式を受け付けない。Windows x64 で次の手順で登録する。

1. `Build-VerifiedSuite.ps1 -Profile BGM -RecordLedger <新しいJSON>` で初回ビルドし、8ファイルの SHA-256 を記録する。この一式は未確認として扱う。
2. 記録した JSON を `binary-sha256-bgm.json` に置き、`-Profile BGM` だけを付けて別の空ディレクトリに再ビルドする。8件の一致で再現性を確認する。
3. 再現した一式で `-version`、`-buildconf`、`-L`、`-encoders`（`h264_mf`、`aac_mf`、`ppm`、`pcm_s16le`、`wrapped_avframe`）、`-protocols` を記録し、レンダラーの BGM 試験と実ホストの試験を実行する。
4. レンダラーとホストを再ビルドする。台帳はビルド時に埋め込まれる。

2026-11-24 に、固定ソース（SHA-256 一致）を Linux x64 で同じ構成からビルドして確認した。Media Foundation は Windows 専用のため、`aac_mf` と `h264_mf` の代わりに FFmpeg の `aac` と `mpeg4` を試験用だけに有効にした。configure は追加部品の名前をすべて受け付け、`aformat`・`atrim`・`anull` は CLI の依存として入った。合成したサイン波の MP3（ID3・カバー画像付きを含む）、AAC と ALAC の M4A、96kHz FLAC、24bit 5.1ch と 8bit モノラルの WAV、音声付き MP4 から、5秒の動画でそれぞれちょうど 960,000 バイト（48kHz・ステレオ・5秒）の PCM ができた。3秒の曲は残りが無音になり、最後の2秒でフェードアウトした。音声のない MP4、音声でないファイル、未知の WAV コーデックはエラー終了した。PCM と画像の多重化、`ffprobe` の出力、映像と音声の全編デコードも通り、その出力でレンダラーの検査を試験した。Windows の `aac_mf` での出力長、プライミング、再生互換と所要時間は未測定。

## 拡張版（bgm-2）の構成

2026-11-24 に BGM 用の一式を拡張版（ビルド名 `…-bgm-2`）に置き換えた。BGM 一式はまだ台帳に登録していなかったため、同じ台帳ファイル [binary-sha256-bgm.json](../pocs/encoder/binary-sha256-bgm.json) と `-Profile BGM` の手順をそのまま使う。BGM に加えて、次の機能をこの一式で書き出す。

| 機能 | 追加した部品 | 使い方 |
|---|---|---|
| ゆっくりズーム・パン、動画素材 | `pipe` プロトコル、`rawvideo` のデマルチプレクサ・デコーダ | レンダラーが 30fps の RGB24 フレームを1枚ずつ合成し、標準入力から `h264_mf` に渡す。フレームはディスクに保存しない |
| 動画素材の切り出し | `hevc` デコーダ、`h264`/`hevc` パーサ、`rawvideo` のマルチプレクサ・エンコーダ、`transpose`・`hflip`・`vflip` | `-ss` で動画の中央へ移動し、表示秒数ぶんを縮小した RGB24 にする。スマホ動画の回転は FFmpeg が自動で適用する。音声は使わない |
| BGM の開始位置・音量・くり返し・複数曲 | `aformat`、`atrim`、`asetpts`、`aloop`、`volume`、`concat` | 既定（1曲・最初から・元の音量・くり返しなし）は従来と同じフィルタ文字列で、既存のジョブの PCM はそのまま再利用できる |

追加部品も LGPL 2.1-or-later に含まれ、GPL・nonfree・version3 は無効のまま。HEVC のソフトウェアデコードは特許の扱いを配布前に [ライセンス表](oss-license-matrix.md) で判定する（個人利用の範囲では、利用者が用意した一式を使う）。台帳の登録と確認の手順は前節と同じで、`-encoders` に加えて `-decoders`（`hevc`、`rawvideo`）、`-filters`（`aloop`、`volume`、`concat`、`transpose`）、`-protocols`（`pipe`）の結果も記録する。

この一式がない場合、無音・静止画だけの書き出しは P0-B 一式のまま動く。ズームや動画素材を含む計画は `encoder_extended_required` を返し、画面で拡張版の指定を案内する。Windows 上での実ビルド、ハッシュ登録、`h264_mf` へのパイプ入力の速度と所要時間、HEVC 切り出しの再生互換は未確認。

## 家族への配布条件

将来の家族向け配布で FFmpeg を同梱する場合、受領者に対する FFmpeg とランタイムのライセンス、著作権表示、免責、対応ソース提供を配布物に含める。FFmpeg 9.1 は主に LGPL-2.1-or-later で、一部の MIT/X11/BSD 系ファイルは各表示も確認する。共有DLLの差し替えを妨げず、対応ソース一式に正確なソース、変更点、ビルド手順・ツールチェーン情報を添える。FFmpeg CLIとDLLの配布義務、Momentia本体のライセンス、Windowsの Media Foundation 利用条件と H.264 の特許条件はそれぞれ判定する。家族への提供も Q08 の配布ゲートで扱う。[FFmpegの固定版ライセンス](https://github.com/FFmpeg/FFmpeg/blob/74e4393595cf2b5857f0da925c4e0dd74ea306e5/LICENSE.md)・[FFmpeg公式チェックリスト](https://ffmpeg.org/legal.html)・[既存ライセンス表](oss-license-matrix.md#6-ffmpegのビルド使用配布)

個人 PoC では、実行者が別途用意したローカルの FFmpeg ビルドを明示指定する。検証用Python環境は製品配布の候補から外し、検証用のツールチェーンと実行時のFFmpeg DLL/Windows依存を分ける。MinGW-w64 のスタティックランタイムを使用する場合は w64devkit の `COPYING.MinGW-w64-runtime.txt` と該当ソースを確認し、GCC サポートコードは適用される runtime exception を記録する。`libx264` の自動フォールバックは実装していない。同梱は実際に配る一式の対応ソース・表示・ライセンス・脆弱性と対象Windowsでの検証が揃ってから判断する。[MinGW-w64 ランタイム通知](https://github.com/mingw-w64/mingw-w64/blob/v14.0.0/COPYING.MinGW-w64-runtime/COPYING.MinGW-w64-runtime.txt)・[GCC runtime exception](https://www.gnu.org/licenses/gcc-exception.html)

## 残る検証

- Windows 11 Nの Media Feature Pack 有無、Windows 11 の別ビルド、Intel/NVIDIA などの別CPU/GPU、および実際の家族のPCで同じテストを実行する。Microsoft が Windows N に対して示す Media Feature Pack 導入手順も該当端末で確認する。[MicrosoftのMedia Feature Pack案内](https://support.microsoft.com/en-us/windows/experience/platform-variants/media-feature-pack-for-windows-n)
- 空き容量を制限した専用ボリュームで、ステージングとFFmpeg書込を含む実ディスクフルを試験する。このPoCは一時出力コピー中の `ENOSPC` を注入する。製品のキャンセルには Windows Job Object 等によるプロセスツリー管理、コピー中のキャンセルと異常終了後の復旧が必要となる。
- Windows の標準プレーヤーでの再生、色管理、Drive等の仮想ファイルシステム、実運用の入出力ポリシーを確認する。PoC の実行先はローカルNTFS。家族向け同梱の前に出荷ファイル単位のSBOM・対応ソース・第三者表示・OS/codec 条件を確定する。
