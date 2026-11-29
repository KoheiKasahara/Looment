# Looment

**Looment** は、PC に保存された写真や動画から思い出の振り返りムービー（MP4）をローカル完結で作る Windows 向けデスクトップアプリです。

## 主な特徴

- **完全ローカル・プライバシー優先**：写真・動画・BGM をクラウドや外部 AI API に送信しません。解析・選別・プレビュー・書き出しまで PC 内で完結します。
- **対応素材**：JPEG・PNG・HEIC（iPhone の写真）および MP4・MOV の動画。写真フォルダーは複数（最大 8 個・各 10,000 件・合計 20,000 件まで）登録できます。
- **自動選別と手動編集**：撮影日の偏りや連写・似た写真を考慮して代表写真を自動で選び、採用候補の入れ替え・並べ替え・除外が自由に行えます。
- **多彩な演出**：1 枚の表示秒数（0.5〜10 秒）、切替アニメーション、ゆっくりズーム・パン、写真の収め方（黒帯・ぼかし背景・画面いっぱい）、写真ごとのキャプション、撮影日表示、前後のタイトルスライド。
- **柔軟な出力と BGM**：横長（16:9）・縦長（9:16）・正方形（1:1）の MP4 書き出し。ローカルの音楽ファイル（MP3・M4A・FLAC・WAV、最大 5 曲連結）を BGM として追加でき、曲の長さに合わせた枚数の自動計算、開始位置・音量・くり返し・末尾フェードアウトに対応しています。
- **アプリ内プレビュー**：MP4 を書き出す前に、仕上がりや演出をアプリ内で再生して確認できます。

## 動作環境・ビルド前提

- **OS**：Windows 10 / 11（x64、ローカル NTFS ドライブ）
- **実行時ランタイム**：Windows x64 [.NET 10 Desktop Runtime](https://dotnet.microsoft.com/en-us/download/dotnet/10.0)（10.0.15 以降）
- **HEIC / 動画読み込み（任意）**：Microsoft Store の「HEIF 画像拡張機能」「HEVC ビデオ拡張機能」
- **MP4 書き出し**：BGM対応の検証済み FFmpeg を同梱しています。ZIPを展開し、アプリで曲を選ぶと、追加設定なしで音声入りMP4を書き出せます。
- **ビルド時ツールチェーン**：PowerShell 7.2 以降、Git、.NET 10 SDK、Rust 1.100.0（`x86_64-pc-windows-gnu`）および MinGW-w64 ツールチェーン（`gcc.exe` / `ar.exe` / `dlltool.exe`）

## クイックスタート（ビルドと起動）

```powershell
pwsh -NoProfile -File tools/dev/Build.ps1 -EncoderDirectory 'C:\path\to\ffmpeg-bgm-verified'
pwsh -NoProfile -File tools/dev/Launch.ps1
```

ローカルのツールチェーンを指定する場合は、`Build.ps1` に `-CargoHome`、`-RustupHome`、`-GnuBin`、`-DotnetSdk`、`-RuntimeRoot` を渡せます。

- ビルドのたびに `out/local-demo/<revision>-<timestamp>-<id>/app/` に実行ファイル一式が出力されます。
- 引数なしの `Launch.ps1` は最新のビルドを自動選択し、ファイルの SHA-256 とランタイムを検証してから起動します。特定のビルドを起動したい場合は `-Build <フォルダー名>` を指定します。

## 基本的な使い方

1. **はじめに**：**新しいムービーを作る** → **写真フォルダーを選ぶ** から、PC 本体のローカル NTFS フォルダーを登録します。
2. **写真一覧の読み込み**：**写真一覧を読み取る** を実行し、続いて **写真を読み込む** で解析を開始します（最大 8 フォルダーまで追加可能）。
3. **期間と枚数**：対象期間・1 枚の表示秒数・枚数（または BGM の長さに合わせた自動計算）・動画の形（横長・縦長・正方形）を指定して候補を自動選別します。期間内の写真で目標枚数に届かなければ、撮影日時が不明な写真も候補に入ります。「連写や似た写真から自動でベストな1枚を選ぶ」が有効なときは、日時不明の写真も画像の特徴を比較して選びます。
4. **写真を選ぶ・動画を作る**：候補の入れ替えや順番変更、キャプション・撮影日表示、前後のタイトルスライド、切替アニメーション、写真の収め方、ゆっくりズームを設定し、**書き出す前にプレビューで確認** で仕上がりを確かめます。
5. **MP4 書き出し**：**動画を保存する（MP4 書き出し）** から保存先を選んで書き出します。
   - BGM 付き書き出し・ゆっくりズーム・パン・動画素材の書き出しには拡張版 FFmpeg 一式を使用します（[エンコーダーの準備](docs/encoder.md)）。

## リポジトリ構成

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
tools/
  dev/              ビルド・起動スクリプト (Build.ps1 / Launch.ps1)
  encoder/          検証済み FFmpeg 9.1 のビルドレシピと SHA-256 台帳
  release/          ローカル検査・SBOM / ライセンス監査スクリプト
  diagnostics/      Windows 起動・エラーモード診断ツール
docs/               設計・仕様・運用ドキュメント（初期調査・PoC 記録は docs/archive/）
```

## テストと検証

```powershell
# Windows の通常チェック（Rust 全クレート、プロトコル、WPF の実画面、実ホストとワーカー）
python tools/release/check.py --toolchain 1.100.0-x86_64-pc-windows-gnu

# 同梱エンコーダーを使い、初回起動時の BGM 付き MP4・動画素材・ズームも検証
python tools/release/check.py --toolchain 1.100.0-x86_64-pc-windows-gnu --encoder-directory out/encoder --step-timeout 600
```

対話可能な Windows デスクトップから実行します。WPF の標準操作、初回ガイド、かんたんモードを個別に起動します。実ホストの結合試験は毎回専用のカタログと合成素材を使います。対象クレートの絞り込みとオフライン環境の準備は [検証手順](docs/release-audit.md) を参照してください。

## ドキュメント

詳しい設計・仕様・配布前確認手順は [docs/README.md](docs/README.md) を参照してください。
初期の技術選定調査や PoC の検証記録は [docs/archive/](docs/archive/) に保管しています。
