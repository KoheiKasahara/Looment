# ライセンスと第三者ソフトウェア

Looment 本体は [MIT ライセンス](../LICENSE)（Copyright (c) 2026 kasa）です。配布 ZIP には、Looment 本体のほかに第三者のソフトウェアが含まれ、それぞれ元のライセンスに従います。配布 ZIP の `THIRD_PARTY_NOTICES.txt` と `licenses/` フォルダーが、配布物に実際に含まれるものの正式な一覧です。この文書は、その構成と考え方の要約です。

## 配布 ZIP に含まれるもの

| 部品 | ライセンス | 入り方 |
| --- | --- | --- |
| Looment（WPF の exe・dll、ホスト、ワーカー） | MIT | このリポジトリのソースからビルド |
| Rust のクレート（下表） | 各クレートのライセンス（主に MIT OR Apache-2.0） | ホストとワーカーに静的リンク |
| SQLite 3.54.1 | Public Domain | `rusqlite`（`bundled`）経由でホストとワーカーに静的リンク |
| Rust 標準ライブラリ | MIT OR Apache-2.0 | 静的リンク |
| Rust 1.100.0 の GNU 向けランタイム（GCC 14.2.0 の libgcc、MinGW-w64 RT v12） | GCC は GPL-3.0 と GCC Runtime Library Exception、MinGW-w64 は各ファイルの許諾 | ホストとワーカーに静的リンク（リンクマップで確認） |
| FFmpeg 9.1（`encoder/` の 8 ファイル） | LGPL-2.1-or-later | 別プロセスとして起動。対応ソースは同じ Release の `ffmpeg-9.1.tar.xz` |
| w64devkit 2.11.0 の GCC 16.2.0・MinGW-w64 14.0.0・winpthreads | GCC Runtime Library Exception 付きの GPL-3.0、MinGW-w64 と winpthreads の許諾 | FFmpeg の DLL と実行ファイルに静的リンク。通知は `licenses/ffmpeg-runtime/` |

主な Rust の直接依存は次のとおりです。推移的な依存（`zune-jpeg`、`png`、`flate2`、`rustdct`、`rustfft` など）を含む全体は、`collect.py` が作る SBOM と通知に記録します（[配布前監査](release-audit.md)）。

| クレート | 版 | ライセンス | 用途 |
| --- | --- | --- | --- |
| `image` | 0.25.10 | MIT OR Apache-2.0 | JPEG・PNG のデコード（この 2 形式だけを有効化） |
| `image_hasher` | 3.1.1 | MIT OR Apache-2.0 | dHash・pHash |
| `kamadak-exif` | 0.6.2 | BSD-2-Clause | EXIF の読み取り |
| `moxcms` | 0.8.1 | BSD-3-Clause OR Apache-2.0 | ICC プロファイルの色変換 |
| `crc32fast` | 1.5.0 | MIT OR Apache-2.0 | PNG のチャンクの CRC |
| `sha2` | 0.11.1 | MIT OR Apache-2.0 | SHA-256 |
| `rusqlite` ／ `libsqlite3-sys` | 0.43.0 ／ 0.40.0 | MIT | SQLite |
| `serde` ／ `serde_json` | 1.0.229 ／ 1.0.154 | MIT OR Apache-2.0 | 通信と保存の JSON |
| `windows-sys` | 0.61.2 | MIT OR Apache-2.0 | Windows API |
| `windows` | 0.62.2 | MIT OR Apache-2.0 | Windows Runtime の顔検出を Rust ホストから呼び出す |
| `base64` | 0.22.1 | MIT OR Apache-2.0 | サムネイルの転送 |
| `tempfile` | 3.27.0 | MIT OR Apache-2.0 | レンダラーの作業フォルダー |

WPF のアプリは NuGet パッケージを使っていません。

## 同梱しないもの

| 部品 | 扱い |
| --- | --- |
| .NET 10 Desktop Runtime | Microsoft が配布するランタイム。利用者が Microsoft から入手し、Looment は再配布しない |
| HEIF 画像拡張機能・HEVC ビデオ拡張機能 | Microsoft Store で配布される Windows の部品。HEIC の写真の解析に使う。HEVC で記録した動画の読み込みにも HEVC デコーダーが必要 |
| Windows Media Foundation、WIC、GDI | Windows の部品。H.264・AAC のエンコード、HEIC と動画フレームのデコード、文字の描画に使う |
| Windows.Media.FaceAnalysis | Windows の顔検出機能。「一緒に写った写真を優先」の選出用スコアを計算する |

## FFmpeg の扱い

- FFmpeg は GPL・nonfree・version3 の機能を無効にした LGPL-2.1-or-later の構成で、このリポジトリのレシピ（[`tools/encoder/`](../tools/encoder/)）から再現ビルドできます。ソースへのパッチはありません。
- Looment は FFmpeg を別のプロセスとして起動し、ライブラリとしてはリンクしていません。
- 配布 ZIP に FFmpeg のライセンス文書と静的ランタイムの通知を含め、対応するソースを同じ GitHub Release に添付します。ビルドの来歴は [エンコーダー](encoder.md) にあります。
- `libx264` などの GPL のエンコーダーは含めず、別の FFmpeg に自動で切り替えることもありません。

## コーデックと素材

- H.264・HEVC・AAC にはコーデックの特許があり、著作権のライセンスとは別に扱われます。Looment は H.264・AAC のエンコードに Windows の Media Foundation を使い、FFmpeg のソフトウェアエンコーダーは含めていません。動画素材（H.264・HEVC）の書き出し時のデコードには、FFmpeg のソフトウェアデコーダーを使います。
- Looment 本体（配布 ZIP）は音楽・写真・フォントを同梱しません。BGM は利用者が選んだローカルのファイルだけを使い、文字は Windows のフォントで描きます。
- GitHub Pages で公開する紹介ページ（[`site/`](../site/)、配布 ZIP には含めない）には、外部サーバーへの通信を避けるため SIL Open Font License 1.1 のサブセット Web フォント（Shippori Mincho・Zen Kaku Gothic New・JetBrains Mono、許諾文は `site/fonts/OFL-*.txt`）と CC0（Public Domain）の縮小サンプル画像、および 30 秒の紹介動画（`site/images/promo-movie.mp4`）を収録しています。紹介動画の BGM には Kevin MacLeod 演奏の *"Gymnopedie No. 1"*（`incompetech.com`、Creative Commons Attribution 4.0 / CC BY 4.0）を使用し、紹介ページ下部にクレジットを表示しています（[紹介ページ](site.md)）。
- テスト用の画像・動画・音声はすべて合成データです。ほとんどはテストの中で生成し、リポジトリに置いている 2 枚の小さな画像も計算で作ったものです。

## 第三者のコードの取り込み

開発の初期に既存のスライドショー・重複検出のプロジェクトを調べましたが、第三者の実装コードは取り込んでいません（[開発の経緯](history.md#5-oss-の調査)）。第三者のコードを取り込む場合は、元のリポジトリ・コミット・パス・著作権表示・ライセンスを記録し、SBOM と第三者表示に反映してください。
