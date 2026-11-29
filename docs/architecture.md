# アーキテクチャ

Looment は、画面を担当する WPF アプリと、索引・選別・書き出しを担当する Rust のプロセス群、MP4 を作る FFmpeg に分かれた Windows x64 向けのデスクトップアプリです。すべての処理は PC 内で完結し、アプリ自身はネットワークに接続しません。

## プロセス構成

```mermaid
flowchart LR
  UI["Looment.Desktop.exe<br/>WPF の画面"] -- "JSON Lines v1<br/>標準入出力" --> Host["looment-desktop-host.exe<br/>索引・選別・ジョブ"]
  Host --> DB[("SQLite カタログ<br/>%LOCALAPPDATA%")]
  Host -- "内部メッセージ" --> Worker["looment-media-worker.exe<br/>走査・デコード・特徴量"]
  Worker -. "読み取り専用" .-> Photos["写真フォルダー"]
  Host -. "読み取り専用（書き出し時）" .-> Photos
  Host -- "引数配列で起動" --> FFmpeg["encoder/ffmpeg.exe<br/>encoder/ffprobe.exe"]
  FFmpeg --> MP4["MP4<br/>検証後に保存"]
```

| プロセス | ソース | 役割 |
| --- | --- | --- |
| `Looment.Desktop.exe` | [`desktop/windows`](../desktop/windows) | 画面、フォルダー・保存先・音楽の選択、アプリ内プレビュー。ホストを子プロセスとして起動し、型付きの要求だけを送る。[デスクトップ UI](desktop.md) |
| `looment-desktop-host.exe` | [`crates/desktop-host`](../crates/desktop-host) | カタログの唯一の書き込み役。プロジェクト、選別、編集履歴、走査・解析・書き出しのジョブを管理する。[デスクトップホスト](desktop-host.md) |
| `looment-media-worker.exe` | [`crates/catalog`](../crates/catalog) | フォルダーの列挙、写真・動画のコピーと SHA-256 照合、デコード、サムネイルと特徴量の作成。Windows Job Object の中で動く。[カタログとメディアワーカー](catalog-runtime.md) |
| `ffmpeg.exe`・`ffprobe.exe` | [`tools/encoder`](../tools/encoder) | H.264／AAC の MP4 の作成と、保存前の検査。ハッシュを照合した同梱の一式だけを使う。[エンコーダー](encoder.md) |

Rust のライブラリは次のように分かれています。

| クレート | 内容 |
| --- | --- |
| [`images`](../crates/images) | 写真・動画の安全な読み込み、EXIF・HEIF・MP4 の解析、正規化サムネイル、知覚ハッシュ |
| [`selection`](../crates/selection) | 完全一致・連写のまとめ方、画質の順位、期間と上限に沿った配分。[写真の自動選別](selection.md) |
| [`catalog`](../crates/catalog) | SQLite カタログ、NTFS の走査と保護、メディアワーカー、サムネイルキャッシュ |
| [`projects`](../crates/projects) | プロジェクト設定、手動編集と Undo/Redo、選別結果の保存。[プロジェクトと編集履歴](projects.md) |
| [`frames`](../crates/frames) | タイムライン、切替、ゆっくりズーム、文字の重ね方、BGM のフィルター |
| [`renderer`](../crates/renderer) | 書き出し計画の検証、素材のステージング、FFmpeg の実行と MP4 の検査・保存。[MP4 レンダラー](renderer.md) |
| [`desktop-host`](../crates/desktop-host) | 上記をまとめるホストの実行ファイル |
| [`windows-privacy`](../crates/windows-privacy) | エラーモードとクラッシュダンプの保存先の検査 |

## 処理の流れ

1. **写真フォルダーの登録**：画面で選んだフォルダーをホストが検査し、確認画面で承認されたものだけを登録します。最大 8 フォルダー。[写真フォルダーの登録と解析の承認](local-source-enrollment.md)
2. **写真一覧の読み取り**：ワーカーがフォルダーを列挙し、ファイル名・サイズ・更新時刻・ファイル ID だけを記録します。この段階ではファイルの中身を開きません。
3. **写真の読み込み（解析）**：件数を示した確認画面で承認されると、ワーカーが写真・動画を 1 件ずつ作業用にコピーし、SHA-256 を照合してからデコードします。撮影日時、向き、サムネイル、知覚ハッシュ、画質の指標をカタログに保存します。
4. **自動選別**：期間・枚数・上限の設定から、完全一致と連写をまとめ、日付が偏らないように写真を選びます。結果は版付きでプロジェクトに保存します。
5. **確認と編集**：採用・除外・固定・並べ替え、撮影日時やイベントの修正、キャプションを編集します。編集は版付きで記録され、Undo/Redo できます。
6. **プレビュー**：ホストが書き出しと同じ収め方で縮小した写真を返し、WPF が切替・ズーム・文字・BGM を重ねて再生します。
7. **書き出し**：保存済みの選別結果から書き出し計画を固定し、素材を作業用にコピー・照合してから FFmpeg で MP4 を作ります。ffprobe と全編デコードで検査し、既存ファイルを上書きしない名前変更で保存します。

## データの保存場所

アプリの設定とデータは、Windows の `%LOCALAPPDATA%`（固定ドライブ上のローカルフォルダー）に保存します。元の写真・動画のフォルダーには何も書き込みません。

| フォルダー | 内容 |
| --- | --- |
| `Looment\` | 画面の設定（`ui-preferences.json`。初回ガイドの表示、かんたんモード、プロジェクトごとの BGM の選択など） |
| `LoomentCatalogSandbox-<ID>\` | カタログ（`catalog\looment-catalog.sqlite`）。写真の一覧、解析結果、プロジェクト、編集履歴、ジョブの記録、サムネイルキャッシュ（最大 2 GiB）、バックアップ |
| `LoomentDesktopDemo-<ID>\` | 書き出しジョブの作業領域（固定した計画、検証済みの派生画像と音声） |
| `LoomentDesktopScratch\` | ホストとワーカーの一時フォルダー |

`<ID>` は通常版で `b9108211-e962-4c0c-8b05-d11045b90692` です。フォルダー名の `Sandbox`・`Demo` は開発時の名残ですが、通常版の実データの置き場所です。テスト用のビルドは別の ID を使い、通常版のデータには触れません。

## プライバシーと安全性の設計

- **通信しない**：アプリには通信処理がありません。同梱の FFmpeg は `--disable-network` と `file`（BGM 構成では `pipe` も）以外のプロトコルを無効にしてビルドしています。「最新版を確認」は配布ページの URL を既定のブラウザーに渡すだけです。
- **元のファイルを変えない**：写真・動画・音楽は読み取り専用で開きます。再解析ポイント（シンボリックリンク、ジャンクション、クラウド同期のプレースホルダー）やオフライン属性のファイルは開きません。MP4 の保存先として、登録した写真フォルダーの中やアプリのデータフォルダーは選べません。
- **パスを外に出さない**：ホストの応答には元のファイルのパスを含めません（フォルダーは最後の 1 階層の名前だけ）。エラーは固定のコードで返し、子プロセスの標準エラー出力は表示も保存もしません。サムネイルには元の EXIF や GPS を含めません。
- **クラッシュ時の送信を抑える**：WPF は起動直後に `SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX` を設定して子プロセスに継承させ、ホストは継承されていなければ起動を拒否します。WPF・ホスト・ワーカー・レンダラーは、入力を受け付ける前や子プロセスを起動する前に、Windows エラー報告（WER）の `LocalDumps` の保存先がローカルで、OneDrive などの同期フォルダーやネットワーク上でないことを確かめます。
- **リソースの上限**：要求 64 KiB・応答 1 MiB、1 ページ 100 件、ワーカーのメモリ 512 MiB、写真 100 MiB・6,000 万画素、動画 4 GiB、音楽 128 MiB、動画の長さ 10 分などの上限を設け、超えたものは理由を付けてスキップまたは拒否します。
- **起動するプログラムを固定する**：ホスト・ワーカー・FFmpeg は、アプリのフォルダーにある決まったファイルだけを絶対パスで起動し、シェルを使いません。FFmpeg は 8 ファイルの SHA-256 が登録済みの台帳と一致した場合だけ使います。

## 技術スタック

| 部分 | 使っているもの |
| --- | --- |
| OS | Windows 11 x64 |
| 画面 | .NET 10 の WPF。ランタイムは同梱せず（framework-dependent）、10.0.15 以降の 10.0 系パッチで動く。NuGet パッケージは使わない |
| 処理 | Rust 1.100.0（`x86_64-pc-windows-gnu`、edition 2024）。主な依存は `image`（JPEG/PNG のみ）、`image_hasher`、`kamadak-exif`、`moxcms`、`rusqlite`（SQLite 3.54.1 を同梱）、`sha2`、`serde`、`windows-sys` |
| Windows の機能 | HEIC のデコードに WIC と「HEIF 画像拡張機能」「HEVC ビデオ拡張機能」、動画のフレーム取得に Media Foundation、H.264／AAC のエンコードに Media Foundation の MFT（FFmpeg の `h264_mf`・`aac_mf` 経由）、文字の描画に GDI |
| 動画 | FFmpeg 9.1（LGPL-2.1-or-later、BGM 構成）を `encoder\` に同梱 |

依存の版はすべて `Cargo.lock` と `packages.lock.json` で固定しています。ライセンスは [ライセンスと第三者ソフトウェア](licenses.md) を参照してください。

## 既知の制限

- 対応 OS は Windows 11 x64 だけです。Windows 10、Arm 版 Windows、Windows 11 N では確認していません。
- 写真フォルダーは NTFS のローカルドライブ上の通常のフォルダーに限ります。OneDrive などのクラウド同期フォルダー、ネットワークドライブ、FAT32/exFAT のドライブは使えません。外付けドライブでの動作は確認していません。
- 登録できるのは 8 フォルダー、解析するのは 1 フォルダーあたり 10,000 件、選別の対象は合計 20,000 件までです。
- 書き出せる動画は前後のタイトルスライドを含めて 10 分までです。
- HEIC と動画の解析には Microsoft Store の拡張機能が必要です。動画素材の音声は使いません。
- 電子署名をしていないため、初回起動時に SmartScreen の警告が出ます。自動更新はありません。
- ネットワークを遮断した隔離環境での、Windows エラー報告を含むプロセス別の通信計測は行っていません。ほかに確認していない項目は [開発の経緯](history.md#7-公開時点で行っていない検証) にまとめています。
