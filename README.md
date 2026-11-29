# Looment

**Looment**（ルーメント）は、PC に保存した写真や動画から、思い出の振り返りムービー（MP4）を作る Windows 向けの無料アプリです。写真の選別から書き出しまで、すべて PC の中だけで行います。

## ダウンロード

**[最新版のダウンロード（GitHub Releases）](https://github.com/KoheiKasahara/Looment/releases/latest)**

`Looment-v<版>-win-x64.zip` をダウンロードし、PC 本体のフォルダー（「ダウンロード」や `C:\Looment` など）に展開して、`Looment.Desktop.exe` を起動します。導入・更新・アンインストールの手順は、ZIP の中の `はじめにお読みください.txt` に書いています。

- 電子署名をしていないため、初回の起動時に「Windows によって PC が保護されました」と表示されることがあります。「詳細情報」→「実行」で起動できます。
- 更新は、アプリの「バージョン情報」→「最新版を確認（ブラウザで開く）」で配布ページを開き、新しい ZIP に置き換えます。アプリが自動で更新を確認したり、ダウンロードしたりすることはありません。
- 同じ Release に、同梱している FFmpeg の対応ソース（`ffmpeg-9.1.tar.xz`）と `SHA256SUMS.txt` を置いています。

## 動作環境

- **OS**：Windows 11（64 ビット）。Windows 10 はサポートが終了しており、動作を確認していません。
- **.NET 10 デスクトップ ランタイム（x64）10.0.15 以降**：[.NET 10.0 のダウンロード](https://dotnet.microsoft.com/ja-jp/download/dotnet/10.0) の「.NET デスクトップ ランタイム」Windows x64 インストーラー、または `winget install Microsoft.DotNet.DesktopRuntime.10` で入れます。入れずに起動すると英語の案内（`You must install .NET Desktop Runtime to run this application.`）が表示され、「Download it now」から入手できます。
- **HEIC・動画を使う場合**：Microsoft Store の「HEIF 画像拡張機能」と「HEVC ビデオ拡張機能」（有料の場合があります）。JPEG・PNG の写真だけなら不要です。
- **MP4 の書き出し**：BGM に対応した検証済みの FFmpeg 9.1 を同梱しています。追加の設定は不要です。
- **アプリの置き場所**：PC 本体のドライブに展開します。OneDrive で同期しているフォルダー、USB メモリ、ネットワークドライブに置くと「アプリの保存場所を確認できません」と表示され、使えません。

## プライバシー

- 写真・動画・音楽を、クラウドや外部の AI サービスに送信しません。解析・選別・プレビュー・書き出しまで PC の中で完結します。
- アプリはインターネットに接続しません。「最新版を確認」は配布ページを既定のブラウザーで開くだけです。
- 元の写真や動画を書き換えません。プロジェクトや設定は `%LOCALAPPDATA%` の Looment 用のフォルダーに保存します。

## 主な特徴

- **かんたんモードと詳細モード**：3 ステップで作るかんたんモードと、切替効果・文字入れ・連写の入れ替えなどを細かく編集できる詳細モードを、いつでも切り替えられます。
- **対応する素材**：JPEG・PNG・HEIC（iPhone の写真）と、MP4・MOV の動画。写真フォルダーは 8 個まで登録できます。
- **自動選別と手動編集**：期間と枚数を決めるだけで、撮影日の偏りや連写・似た写真を考慮して写真を自動で選びます。採用・除外・固定・並べ替え・撮影日時の修正を自由に行え、Undo/Redo もできます。AI や顔認識は使いません。
- **演出**：1 枚の表示秒数（0.5〜10 秒）、切替アニメーション（クロスフェード・黒フェード・スライド）、ゆっくりズーム、写真の収め方（黒帯・ぼかし背景・画面いっぱい）、写真ごとのキャプション、撮影日の表示、前後のタイトルスライド。
- **出力と BGM**：横長（16:9）・縦長（9:16）・正方形（1:1）の 1080p の MP4。ローカルの音楽ファイル（MP3・M4A・FLAC・WAV、5 曲までつなげる）を BGM にでき、曲の長さに合わせた枚数の自動計算、開始位置・音量・くり返し・最後のフェードアウトに対応しています。
- **プレビュー**：MP4 を書き出す前に、仕上がりをアプリの中で再生して確かめられます。

## 使い方

初回の起動時に「はじめてのガイド」が開き、モードを選べます。左メニューの上の「かんたん」「詳細」ボタンで、いつでも切り替えられます。

### かんたんモード

1. **写真を選ぶ**：「写真フォルダーを選ぶ」で、PC 本体のフォルダーを登録し、写真を読み込みます。
2. **期間と枚数**：振り返る期間、写真の枚数、動画の向き、BGM（1 曲）を決めて、写真を自動で選びます。
3. **確認して保存**：プレビューで確かめ、必要なら写真を入れ替えて、MP4 を保存します。

### 詳細モード

1. **はじめに**：「新しいムービーを作る」でプロジェクトを作るか、保存済みのプロジェクトを開きます。
2. **写真を読み込む**：「写真フォルダーを選ぶ」でフォルダーを登録し、「写真一覧を読み取る」→「写真を読み込む」の順に進めます。それぞれ確認画面で承認すると始まります。
3. **期間と枚数**：期間、1 枚の表示秒数、枚数（または BGM の長さに合わせた自動計算）、動画の向きを決めて、写真を自動で選びます。期間内の写真で枚数が足りないときは、撮影日時が分からない写真からも選びます。
4. **写真を選ぶ**：選ばれた写真を確かめ、「必ず入れる」「使わない」、連写の写真との入れ替え、撮影日時の修正をします。
5. **動画を作る**：並び順、キャプション、切替、写真の収め方、ゆっくりズーム、タイトルスライド、BGM を設定し、「書き出す前にプレビューで確認」で確かめてから、「動画を保存する（MP4 書き出し）」で保存先を選びます。

書き出しの進み具合や過去の処理は「処理の進捗・履歴」で確認でき、中断した処理は再試行できます。画面の詳しい説明は [デスクトップ UI](docs/desktop.md) にあります。

## 制限事項

- 写真フォルダーは、PC 本体のドライブ（NTFS）にある通常のフォルダーを選びます。OneDrive などのクラウド同期フォルダー、ネットワークドライブ、FAT32/exFAT のドライブは使えません。外付けドライブでの動作は確認していません。
- 解析するのは 1 フォルダーあたり 10,000 件、選別の対象は合計 20,000 件までです。書き出せる動画は 10 分までです。
- 動画素材は、1 枚の表示秒数と同じ長さだけ中央付近を切り出して使います。動画の音声は使いません。

そのほかの制限は [アーキテクチャ](docs/architecture.md#既知の制限) にまとめています。

## 開発者向け

### ビルド前提

- Windows 11 x64、PowerShell 7.2 以降、Git、Python 3.14（テスト用）
- .NET 10 SDK と、起動の確認用の .NET 10 Desktop Runtime x64（10.0.15 以降）
- Rust 1.100.0（`x86_64-pc-windows-gnu`）と MinGW-w64 のツールチェーン（`gcc.exe`・`ar.exe`・`dlltool.exe`）
- 検証済みの FFmpeg 9.1 の BGM 構成（[エンコーダー](docs/encoder.md) の手順でビルドし、`out/encoder` に置く）

### ビルドと起動

```powershell
pwsh -NoProfile -File tools/dev/Build.ps1
pwsh -NoProfile -File tools/dev/Launch.ps1
```

- `Build.ps1` は WPF、Rust のホストとワーカーを同じリビジョンからビルドし、`out/local-demo/<revision>-<timestamp>-<id>/app/` に FFmpeg を含む一式を作ります。FFmpeg を `out/encoder` 以外に置いた場合は `-EncoderDirectory <フォルダー>` で指定します。ツールチェーンを指定する場合は、`-CargoHome`・`-RustupHome`・`-GnuBin`・`-DotnetSdk`・`-RuntimeRoot` を渡せます。
- 引数なしの `Launch.ps1` は最新のビルドを選び、ファイルの SHA-256 とランタイムを確かめてから起動します。特定のビルドを起動する場合は `-Build <フォルダー名>` を指定します。リポジトリ直下の `Launch.bat` をダブルクリックしても同じように起動できます。
- 開発用のビルドも、配布版と同じ `%LOCALAPPDATA%` のデータを使います。
- 配布用の ZIP は `tools/release/Package.ps1` で作ります。手順は [公開リリース手順](docs/release.md) を参照してください。

### リポジトリ構成

```text
crates/
  images/           写真・動画の読み込み、EXIF・HEIF・MP4 の解析、正規化、知覚ハッシュ
  selection/        完全一致・連写のまとめ方、画質の順位、期間と上限に沿った自動選別
  catalog/          SQLite のカタログ、NTFS の走査、隔離したメディアワーカー（looment-media-worker）
  projects/         プロジェクト設定、手動編集の履歴（Undo/Redo）、選別結果の保存
  frames/           タイムライン、切替、ゆっくりズーム、文字の重ね方、BGM のフィルター
  renderer/         MP4 の書き出し、BGM の処理、検証済み FFmpeg の実行と検査
  desktop-host/     WPF の画面と通信するホストプロセス（looment-desktop-host）
  windows-privacy/  Windows のエラーモードとクラッシュダンプの保存先の検査
desktop/
  windows/          Windows x64 の WPF アプリ（Looment.Desktop）と受入テスト（tests/）
  protocol/         WPF とホストの間の JSON Lines v1 の定義と検査
packaging/          配布 ZIP に入れる利用者向けの案内
tools/
  dev/              ビルド・起動のスクリプト（Build.ps1・Launch.ps1）
  encoder/          FFmpeg 9.1 のビルドレシピ、SHA-256 の台帳、静的ランタイムの通知
  release/          ローカルのチェック、SBOM・ライセンスの監査、配布 ZIP の作成（Package.ps1）
  diagnostics/      開発中に使った Windows のエラーモードの観測ツール
docs/               設計・テスト・リリースのドキュメント
```

### テストと検証

```powershell
# Windows の通常のチェック（Rust 全クレート、プロトコル、WPF の実画面、実ホストとワーカー）
py -3.14 tools/release/check.py --toolchain 1.100.0-x86_64-pc-windows-gnu

# 同梱する FFmpeg で、BGM 付き MP4・動画素材・ズームと、通常版ホストの初回の書き出しも確かめる
py -3.14 tools/release/check.py --toolchain 1.100.0-x86_64-pc-windows-gnu --encoder-directory out/encoder --step-timeout 600
```

操作できる Windows のデスクトップで実行します（WPF のテストは実際のウィンドウを開きます）。`check.py` を実行する前に、GNU のリンクに必要な環境変数を設定してください。テストは毎回専用の合成データを作り、私的な写真は使いません。準備や個別のテストは [テストと検証](docs/testing.md) を参照してください。

### ドキュメント

設計・テスト・リリースのドキュメントは [docs/README.md](docs/README.md) にまとめています。v1.0.0 までの初期調査や技術検証（PoC）の記録は [開発の経緯](docs/history.md) にあります。

## ライセンス

Looment は [MIT ライセンス](LICENSE) です（Copyright (c) 2026 kasa）。

配布 ZIP に同梱している FFmpeg 9.1（`encoder` フォルダー）は LGPL-2.1-or-later です。対応するソースは同じ Release の `ffmpeg-9.1.tar.xz` と、このリポジトリの [`tools/encoder/`](tools/encoder/) にあります。Looment は FFmpeg を別のプロセスとして呼び出し、ライブラリとしてはリンクしていません。そのほかの第三者ソフトウェアの表示は、ZIP の中の `THIRD_PARTY_NOTICES.txt` と `licenses` フォルダーにあります（[ライセンスと第三者ソフトウェア](docs/licenses.md)）。

## 不具合の報告

不具合の報告やご意見は [Issues](https://github.com/KoheiKasahara/Looment/issues) へお寄せください。返信や修正をお約束することはできません。
