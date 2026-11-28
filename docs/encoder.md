# エンコーダー（FFmpeg）の準備

Looment の MP4 書き出しでは、検証済みの FFmpeg 9.1 バイナリ一式（`ffmpeg.exe`, `ffprobe.exe`, 共有 DLL 6 本の計 8 ファイル）を使用します。
ビルドレシピと SHA-256 ハッシュ台帳は [`tools/encoder/`](../tools/encoder/) に配置しています。

## アプリへの同梱

ビルドは一種類で、検証済みの一式がなければ失敗します。ビルド担当者が
`tools/dev/Build.ps1 -EncoderDirectory <フォルダー>` で入力を渡すか、
リポジトリの `out/encoder` に置きます。アプリを使う人の設定は不要です。
完成した `app/` フォルダーは、`encoder/` を含む一式で扱ってください。
改変や欠落があれば書き出しは無効になり、外部の FFmpeg へは自動で切り替えません。
配布版と既定のビルドには拡張構成を使います。BGMを選ぶとH.264映像とAAC音声を含むMP4を書き出せます。無音構成での開発テストには、そのフォルダーを `-EncoderDirectory` で明示します。

生成されたローカルパッケージを外部へ配布する前には、
[配布前チェック](release-offline.md) の再配布条件を別途満たす必要があります。

## 構成プロファイル

| プロファイル | レシピ | ハッシュ台帳 | 用途 |
| --- | --- | --- | --- |
| 標準（P0-B / 無音） | [`tools/encoder/build.sh`](../tools/encoder/build.sh) | [`tools/encoder/binary-sha256.json`](../tools/encoder/binary-sha256.json) | 静止画の無音 H.264 MP4 書き出し |
| 拡張（BGM・動画素材対応） | [`tools/encoder/build-bgm.sh`](../tools/encoder/build-bgm.sh) | [`tools/encoder/binary-sha256-bgm.json`](../tools/encoder/binary-sha256-bgm.json) | BGM（MP3/M4A/FLAC/WAV → AAC）、ゆっくりズーム・パン、動画素材書き出し |

- 両構成とも `--disable-autodetect --disable-network --disable-everything` と `--disable-gpl --disable-nonfree --disable-version3` を指定した LGPL 2.1-or-later 最小構成です。
- 実行時に `crates/renderer` が全 8 ファイルの SHA-256 を台帳と照合し、未登録のバイナリや不明な同梱 DLL を含むフォルダーは拒否します。

## Windows x64 での再現ビルド手順

公式ソースアーカイブ（`ffmpeg-9.1.tar.xz`）と `w64devkit v2.11.0` を用意し、PowerShell 7.2 以降から実行します。

```powershell
# 標準構成（無音）
pwsh -NoProfile -File tools/encoder/Build-VerifiedSuite.ps1 `
  -SourceArchive 'C:\path\to\ffmpeg-9.1.tar.xz' `
  -ToolchainArchive 'C:\path\to\w64devkit-x64-2.11.0.7z.exe' `
  -OutputDirectory 'C:\path\to\ffmpeg-verified' `
  -Profile P0B

# 拡張構成（BGM・動画素材対応）
pwsh -NoProfile -File tools/encoder/Build-VerifiedSuite.ps1 `
  -SourceArchive 'C:\path\to\ffmpeg-9.1.tar.xz' `
  -ToolchainArchive 'C:\path\to\w64devkit-x64-2.11.0.7z.exe' `
  -OutputDirectory 'C:\path\to\ffmpeg-bgm-verified' `
  -Profile BGM
```

詳細な検証履歴・ライセンス・静的ランタイム監査記録は [archive/poc-encoder.md](archive/poc-encoder.md) および [archive/poc-encoder-native.md](archive/poc-encoder-native.md) を参照してください。
