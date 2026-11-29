# Looment

**Looment** は、PC に保存された写真や動画から思い出の振り返りムービー（MP4）をローカル完結で作る Windows 向けの無料デスクトップアプリです。

## ダウンロード

**[最新版のダウンロード（GitHub Releases）](https://github.com/KoheiKasahara/Looment/releases/latest)**

`Looment-v<版>-win-x64.zip` をダウンロードし、PC 本体のフォルダー（「ダウンロード」や `C:\Looment` など）に展開して `Looment.Desktop.exe` を起動します。導入・更新・アンインストールの手順は ZIP 内の `はじめにお読みください.txt` に書いています。

- 電子署名をしていないため、初回起動時に「Windows によって PC が保護されました」と表示されることがあります。「詳細情報」→「実行」で起動できます。
- 更新はアプリの「バージョン情報」→「最新版を確認（ブラウザで開く）」から配布ページを開き、新しい ZIP に置き換えます。アプリが自動で更新を確認・ダウンロードすることはありません。
- 同じ Release に、同梱している FFmpeg の対応ソース（`ffmpeg-9.1.tar.xz`）と `SHA256SUMS.txt` を置いています。

## 動作環境

- **OS**：Windows 11（64 ビット）。Windows 10 はサポートが終了しており、動作を確認していません。
- **.NET 10 デスクトップ ランタイム（x64）10.0.15 以降**：[.NET 10.0 のダウンロード](https://dotnet.microsoft.com/ja-jp/download/dotnet/10.0) の「.NET デスクトップ ランタイム」Windows x64 インストーラー、または `winget install Microsoft.DotNet.DesktopRuntime.10` で入れます。未導入のまま起動すると英語の案内（`You must install .NET Desktop Runtime to run this application.`）が表示され、「Download it now」から入手できます。
- **HEIC・動画素材（任意）**：Microsoft Store の「HEIF 画像拡張機能」と「HEVC ビデオ拡張機能」（有料の場合あり）。
- **MP4 書き出し**：BGM 対応の検証済み FFmpeg 9.1 を同梱しています。追加の設定は不要です。
- **保存場所**：アプリは PC 本体のドライブに展開します。OneDrive で同期しているフォルダー、USB メモリ、ネットワークドライブに置くと「アプリの保存場所を確認できません」と表示され、使えません。

## プライバシー

- 写真・動画・BGM をクラウドや外部 AI API に送信しません。解析・選別・プレビュー・書き出しまで PC 内で完結します。
- アプリはインターネットに接続しません。「最新版を確認」は配布ページを既定のブラウザで開くだけです。
- 元の写真や動画を書き換えません。プロジェクトや設定は `%LOCALAPPDATA%` の Looment 用フォルダーに保存します。

## 主な特徴

- **完全ローカル・プライバシー優先**：上記のとおり、素材を外部に送らずに処理します。
- **対応素材**：JPEG・PNG・HEIC（iPhone の写真）および MP4・MOV の動画。写真フォルダーは複数（最大 8 個・各 10,000 件・合計 20,000 件まで）登録できます。
- **自動選別と手動編集**：撮影日の偏りや連写・似た写真を考慮して代表写真を自動で選び、採用候補の入れ替え・並べ替え・除外が自由に行えます。
- **多彩な演出**：1 枚の表示秒数（0.5〜10 秒）、切替アニメーション、ゆっくりズーム・パン、写真の収め方（黒帯・ぼかし背景・画面いっぱい）、写真ごとのキャプション、撮影日表示、前後のタイトルスライド。
- **柔軟な出力と BGM**：横長（16:9）・縦長（9:16）・正方形（1:1）の MP4 書き出し。ローカルの音楽ファイル（MP3・M4A・FLAC・WAV、最大 5 曲連結）を BGM として追加でき、曲の長さに合わせた枚数の自動計算、開始位置・音量・くり返し・末尾フェードアウトに対応しています。
- **アプリ内プレビュー**：MP4 を書き出す前に、仕上がりや演出をアプリ内で再生して確認できます。

## 基本的な使い方

1. **はじめに**：**新しいムービーを作る** → **写真フォルダーを選ぶ** から、PC 本体のローカル NTFS フォルダーを登録します。
2. **写真一覧の読み込み**：**写真一覧を読み取る** を実行し、続いて **写真を読み込む** で解析を開始します（最大 8 フォルダーまで追加可能）。
3. **期間と枚数**：対象期間・1 枚の表示秒数・枚数（または BGM の長さに合わせた自動計算）・動画の形（横長・縦長・正方形）を指定して候補を自動選別します。期間内の写真で目標枚数に届かなければ、撮影日時が不明な写真も候補に入ります。「連写や似た写真から自動でベストな1枚を選ぶ」が有効なときは、日時不明の写真も画像の特徴を比較して選びます。
4. **写真を選ぶ・動画を作る**：候補の入れ替えや順番変更、キャプション・撮影日表示、前後のタイトルスライド、切替アニメーション、写真の収め方、ゆっくりズームを設定し、**書き出す前にプレビューで確認** で仕上がりを確かめます。
5. **MP4 書き出し**：**動画を保存する（MP4 書き出し）** から保存先を選んで書き出します。

## 開発者向け

### ビルド前提

- Windows 11 x64、PowerShell 7.2 以降、Git
- .NET 10 SDK と、起動確認用の .NET 10 Desktop Runtime x64（10.0.15 以降）
- Rust 1.100.0（`x86_64-pc-windows-gnu`）と MinGW-w64 ツールチェーン（`gcc.exe` / `ar.exe` / `dlltool.exe`）
- 検証済み FFmpeg 9.1 の BGM 構成一式（[エンコーダーの準備](docs/encoder.md)）

### ビルドと起動

```powershell
pwsh -NoProfile -File tools/dev/Build.ps1 -EncoderDirectory 'C:\path\to\ffmpeg-bgm-verified'
pwsh -NoProfile -File tools/dev/Launch.ps1
```

ローカルのツールチェーンを指定する場合は、`Build.ps1` に `-CargoHome`、`-RustupHome`、`-GnuBin`、`-DotnetSdk`、`-RuntimeRoot` を渡せます。

- ビルドのたびに `out/local-demo/<revision>-<timestamp>-<id>/app/` に実行ファイル一式が出力されます。
- 引数なしの `Launch.ps1` は最新のビルドを自動選択し、ファイルの SHA-256 とランタイムを検証してから起動します。特定のビルドを起動したい場合は `-Build <フォルダー名>` を指定します。
- 配布用 ZIP は `tools/release/Package.ps1` で作ります。手順は [公開リリース手順](docs/release-offline.md#公開リリース手順) を参照してください。

### リポジトリ構成

```text
crates/
  images/           画像・動画のデコード、EXIF/HEIF/MP4 解析、正規化、知覚ハッシュ
  selection/        類似・連写グルーピング、画質評価、期間分散に基づく自動選別
  catalog/          SQLite カタログ、ローカル NTFS 走査、隔離メディアワーカー (looment-media-worker)
  projects/         プロジェクト設定・手動編集履歴 (Undo/Redo)・選別プランの永続化
  frames/           フレーム合成、タイムライン、アニメーション・テキストオーバーレイ
  renderer/         MP4 レンダリング、BGM 処理、検証済み FFmpeg 実行制御
  desktop-host/     WPF クライアントと通信するローカルホストプロセス (looment-desktop-host)
  windows-privacy/  Windows のクラッシュダンプ・エラーダイアログ抑止などプライバシー保護
desktop/
  windows/          Windows x64 WPF デスクトップアプリ (Looment.Desktop)
  protocol/         WPF ⇔ Rust ホスト間の JSON Lines v1 通信スキーマと検証テスト
packaging/          配布 ZIP に入れる利用者向けの案内
tools/
  dev/              ビルド・起動スクリプト (Build.ps1 / Launch.ps1)
  encoder/          検証済み FFmpeg 9.1 のビルドレシピ、SHA-256 台帳、静的ランタイムの通知
  release/          ローカル検査、SBOM / ライセンス監査、配布 ZIP の作成 (Package.ps1)
  diagnostics/      Windows 起動・エラーモード診断ツール
docs/               設計・仕様・運用ドキュメント（初期調査・PoC 記録は docs/archive/）
```

### テストと検証

```powershell
# Windows の通常チェック（Rust 全クレート、プロトコル、WPF の実画面、実ホストとワーカー）
py -3.14 tools/release/check.py --toolchain 1.100.0-x86_64-pc-windows-gnu

# 同梱エンコーダーを使い、初回起動時の BGM 付き MP4・動画素材・ズームも検証
py -3.14 tools/release/check.py --toolchain 1.100.0-x86_64-pc-windows-gnu --encoder-directory out/encoder --step-timeout 600
```

対話可能な Windows デスクトップから実行します。WPF の標準操作、初回ガイド、かんたんモード、バージョン情報を個別に起動します。実ホストの結合試験は毎回専用のカタログと合成素材を使います。対象クレートの絞り込みとオフライン環境の準備は [検証手順](docs/release-audit.md) を参照してください。

### ドキュメント

詳しい設計・仕様・配布前確認手順は [docs/README.md](docs/README.md) を参照してください。
初期の技術選定調査や PoC の検証記録は [docs/archive/](docs/archive/) に保管しています。

## ライセンス

Looment は [MIT ライセンス](LICENSE) です（Copyright (c) 2026 kasa）。

配布 ZIP に同梱している FFmpeg 9.1（`encoder` フォルダー）は LGPL-2.1-or-later です。対応するソースは同じ Release の `ffmpeg-9.1.tar.xz` と、このリポジトリの [`tools/encoder/`](tools/encoder/) にあります。Looment は FFmpeg を別プロセスとして呼び出し、ライブラリとしてはリンクしていません。そのほかの第三者ソフトウェアの表示は ZIP 内の `THIRD_PARTY_NOTICES.txt` と `licenses` フォルダーにあります。
