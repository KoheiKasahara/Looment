# エンコーダー（FFmpeg）

Looment の MP4 書き出しは、このリポジトリのレシピでビルドした FFmpeg 9.1 の一式（`ffmpeg.exe`・`ffprobe.exe` と共有 DLL 6 本の計 8 ファイル）を使います。レシピと SHA-256 の台帳は [`tools/encoder/`](../tools/encoder/) にあります。

## 2 つの構成

| 構成 | レシピ | 台帳 | できること |
| --- | --- | --- | --- |
| BGM 構成（配布版・既定） | [`build-bgm.sh`](../tools/encoder/build-bgm.sh) | [`binary-sha256-bgm.json`](../tools/encoder/binary-sha256-bgm.json) | 静止画の H.264 MP4 に加えて、BGM（MP3・M4A・FLAC・WAV → AAC）、ゆっくりズーム、動画素材（H.264・HEVC） |
| 無音構成 | [`build.sh`](../tools/encoder/build.sh) | [`binary-sha256.json`](../tools/encoder/binary-sha256.json) | 静止画だけの無音の H.264 MP4（開発用のテストに使う） |

- どちらも `--disable-autodetect --disable-network --disable-everything` で始め、`--disable-gpl --disable-nonfree --disable-version3` を指定した LGPL-2.1-or-later の構成です。必要なデマルチプレクサ・デコーダー・エンコーダー・フィルターだけを個別に有効にしています。
- エンコードは Windows Media Foundation の MFT（`h264_mf`、BGM 構成では `aac_mf`）を使います。`libx264` などの GPL のエンコーダーは含めず、自動で切り替えることもありません。
- 有効なプロトコルは `file` だけ（BGM 構成では、フレームを標準入力から渡すための `pipe` も）です。
- 実行時に [`crates/renderer`](renderer.md) が 8 ファイルの SHA-256 を台帳と照合します。台帳にないファイルや、知らない DLL を含むフォルダーは使いません。台帳はビルド時にレンダラーへ埋め込まれます。

## アプリへの同梱

`tools/dev/Build.ps1` は FFmpeg 一式を必ず `app\encoder\` に同梱し、一式が見つからなければ失敗します。

- 既定では、リポジトリの `out/encoder/` に置いた **BGM 構成** を使います（BGM 構成でなければ失敗します）。
- 別のフォルダーの一式を使う場合は `-EncoderDirectory <フォルダー>` で指定します。無音構成で開発用のテストをする場合もこの方法です。
- 完成した `app\` フォルダーは、`encoder\` を含めて一式で扱います。`encoder\` のファイルを変えたり、消したり、増やしたりすると、書き出しはできなくなります。

利用者が FFmpeg を用意したり、フォルダーを指定したりする必要はありません。配布版のホストは、自分と同じフォルダーの `encoder\` を起動時に照合して使います。

## 再現ビルド

固定した入力から何度ビルドしても、8 ファイルの SHA-256 が台帳と一致します（`SOURCE_DATE_EPOCH=1795418968` で実行ファイルの PE タイムスタンプを固定しています）。

| 入力 | 固定値 |
| --- | --- |
| FFmpeg のソース | 9.1（タグ `n9.1`、コミット `74e4393595cf2b5857f0da925c4e0dd74ea306e5`）。[`ffmpeg-9.1.tar.xz`](https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz) の SHA-256 は `1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433`。[署名](https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz.asc)の鍵の指紋は `FCF986EA15E6E293A5644F10B4322F04D67658D8` |
| ツールチェーン | [w64devkit v2.11.0](https://github.com/skeeto/w64devkit/releases/tag/v2.11.0)（x64）。`w64devkit-x64-2.11.0.7z.exe` の SHA-256 は `54c2bb9962e8a30c8270e34c5efc3d5fee579f53087fa7d435b95fbba2af7b2b`。GCC 16.2.0、Binutils 2.47、MinGW-w64 14.0.0、GNU Make 4.4.1 |
| パッチ | なし |

2 つのアーカイブを用意し、Windows x64 の PowerShell 7.2 以降で実行します。スクリプトはアーカイブの SHA-256 を確かめてから新しい作業フォルダーに展開し、8 ファイルすべてが台帳と一致したときだけ出力フォルダーに置きます。出力フォルダーは存在しない新しいパスを指定します。ビルドのログと中間ファイルは作業フォルダー（出力フォルダーと同じ親の `.looment-ffmpeg-build-…`）に残ります。

```powershell
# BGM 構成（配布版）
pwsh -NoProfile -File tools/encoder/Build-VerifiedSuite.ps1 `
  -SourceArchive 'C:\path\to\ffmpeg-9.1.tar.xz' `
  -ToolchainArchive 'C:\path\to\w64devkit-x64-2.11.0.7z.exe' `
  -OutputDirectory 'C:\path\to\ffmpeg-bgm-verified' `
  -Profile BGM

# 無音構成（-Profile の値 P0B はこの構成の名前）
pwsh -NoProfile -File tools/encoder/Build-VerifiedSuite.ps1 `
  -SourceArchive 'C:\path\to\ffmpeg-9.1.tar.xz' `
  -ToolchainArchive 'C:\path\to\w64devkit-x64-2.11.0.7z.exe' `
  -OutputDirectory 'C:\path\to\ffmpeg-verified' `
  -Profile P0B
```

BGM 構成の出力を `out/encoder/` に置けば、`tools/dev/Build.ps1` を引数なしで実行できます。

## 構成を変えるとき

レシピを変えると SHA-256 が変わるため、台帳とレンダラーの更新が必要です。

1. 新しい構成でビルドし、8 ファイルの SHA-256 を記録する（`Build-VerifiedSuite.ps1 -RecordLedger <新しい JSON>` は、台帳が空のときだけ使えます）。
2. 記録した値を台帳に置き、別の空のフォルダーにもう一度ビルドして、8 ファイルが一致する（再現できる）ことを確かめる。
3. `ffmpeg -version`・`-buildconf`・`-L`・`-encoders`・`-decoders`・`-filters`・`-protocols` の結果を確認し、レンダラーとホストのテストを実行する（[テストと検証](testing.md)）。
4. レンダラーとホストをビルドし直す（台帳はビルド時に埋め込まれます）。
5. 配布前監査で、同梱物の通知と対応ソースを確かめる（[配布前監査](release-audit.md)）。

## ライセンスと対応ソース

FFmpeg 9.1 は LGPL-2.1-or-later です。Looment は FFmpeg を別のプロセスとして起動するだけで、ライブラリとしてはリンクしていません。

- 配布 ZIP には、FFmpeg の `COPYING.LGPLv2.1`・`LICENSE.md`・`CREDITS` を `licenses/ffmpeg/` に収録します。
- DLL と実行ファイルには、w64devkit の GCC 16.2.0（`libgcc` など、GCC Runtime Library Exception 付き）、MinGW-w64 14.0.0 の CRT、winpthreads（`avutil-61.dll`）のコードが静的に入ります。これらの通知の原文を [`tools/encoder/notices/`](../tools/encoder/notices/) に置き、配布 ZIP の `licenses/ffmpeg-runtime/` に収録します。原文は `gcc-16.2.0.tar.xz`（SHA-256 `e6738e29597f733270731aa90600f37ffdc045079dfc27ec7e8192cc81085c3e`）と `mingw-w64-v14.0.0.tar.bz2`（SHA-256 `6eaf921d9eb987d3820b364ea9775bc19b965ec81490b6fdd716526c28e1995c`）から取り出したもので、`Package.ps1` が SHA-256 を照合します。
- 対応するソース（`ffmpeg-9.1.tar.xz`）は、配布 ZIP と同じ GitHub Release に添付します。ビルドの手順と設定はこの文書とレシピのとおりです。

H.264・AAC のエンコードは Windows の Media Foundation（OS の部品）が行います。HEVC のデコードは FFmpeg のソフトウェアデコーダーが行います。コーデックの特許の扱いは著作権のライセンスとは別の問題です。詳しくは [ライセンスと第三者ソフトウェア](licenses.md) を参照してください。
