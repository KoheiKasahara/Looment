# Momentia

Momentia は、写真を選別して1枚1秒の振り返り動画を作る Windows 向けローカルアプリです。

## 合成素材の開発デモを起動する

Windows x64 の WPF 画面、Rust ホスト、SQLite カタログ、メディアワーカーを使います。デモは内蔵の合成素材で索引、候補レビュー、並べ替え、MP4 書き出しを試せます。個人素材の通常利用と家族配布には [残る受入条件](docs/release-offline.md) があります。

開発時は Windows x64、PowerShell 7.2 以降、Git、.NET 10 SDK、Rust 1.100.0 Windows GNU と x64 の MinGW-w64 コンパイラ一式を用意します。Cargo の固定依存は事前にキャッシュします。起動には現在のセキュリティパッチが入った Windows x64 .NET 10 Desktop Runtime が必要です。[.NET 10 の公式配布](https://dotnet.microsoft.com/en-us/download/dotnet/10.0)

```powershell
pwsh -NoProfile -File tools/dev/Build.ps1
pwsh -NoProfile -File tools/dev/Launch.ps1
```

作業用ツールチェーンの場合は `Build.ps1` に `-CargoHome`、`-RustupHome`、`-GnuBin`（gcc.exe・ar.exe・dlltool.exe のあるフォルダー）、`-DotnetSdk`（SDK の dotnet.exe）、`-RuntimeRoot`（検証済みの .NET x64 ランタイムルート）を指定できます。ビルドのたびに `out/local-demo/` に新しい起動フォルダーを作成します。無引数の `Launch.ps1` は最新の合成デモを選び、ファイルのハッシュとランタイムを確認して起動します。以前の合成デモは `-Build` にフォルダー名を指定して起動できます。[ビルド・オフライン受入手順](docs/release-offline.md)

1. **プロジェクト** で **合成デモを作成** を選びます。
2. **保存元・索引** で合成保存元を選択し、索引を更新します。
3. **期間・仕上がり** で選別し、**候補レビュー** と **タイムライン** で結果を確認します。
4. 書き出す場合は、**エンコーダを設定** で別途用意した FFmpeg 一式を指定します。**出力先を選んで書き出す** からローカルの保存先を選びます。[検証済みの FFmpeg 一式](docs/poc-encoder.md)
5. BGM を付ける場合は、BGM 用の FFmpeg 一式を設定してから **BGM を選ぶ** でローカルの MP3・M4A・FLAC・WAV を選びます。曲は動画の長さで切り、最後の2秒をフェードアウトします。BGM 用の一式は Windows でビルドしてハッシュを登録するまで使えません。[BGM 用の構成](docs/poc-encoder.md#bgm-用の構成)

## 個人用プレビュー

個人用プレビューは、明示的に選ぶ開発者向け機能です。合成デモとは別のカタログを使います。

```powershell
pwsh -NoProfile -File tools/dev/Build.ps1 -PersonalLocal
pwsh -NoProfile -File tools/dev/Launch.ps1 -PersonalLocal
```

`Launch.ps1 -PersonalLocal` は最新の個人用プレビューを選びます。個人用プレビューの版を指定する場合も、`-PersonalLocal` と `-Build <フォルダー名>` を併用します。指定した用途とビルドが一致しない場合は起動を拒否します。

起動後に **プロジェクトを作成** → **フォルダーを追加** と進み、ローカル NTFS フォルダーの絶対パスを入力します。登録後に **メタデータを走査** し、続けて **画像解析を確認** で JPEG・PNG の読み取りを承認します。保存元は1件、解析対象は最大512件です。プレビューではまず生成した素材で操作を確認してください。隔離環境でのオフライン動作、通常時・クラッシュ時の通信と WER の確認（#1）、家族向け配布の受入は未完了です。[隔離試験の範囲](docs/poc-native-preview.md#独立端末での受入)・[配布前の条件](docs/release-offline.md)

## 設計・検証の記録

初期の OSS 調査では Tauri 2 を候補にしました。Windows PoC の観測を受け、デモには WPF を採用しました。[WebView2 PoC](docs/poc-webview.md)・[WPF PoC](docs/poc-native-preview.md)

- [調査報告・一次ソース](docs/research-report.md)
- [OSSライセンス・配布条件](docs/oss-license-matrix.md)
- [アーキテクチャ決定](docs/architecture-decision.md)
- [MVP画面・データモデル・PoC・開発Issue](docs/mvp-plan.md)
- [未解決事項・採用ゲート](docs/open-questions.md)

開発タスクは [先行PoC #1～#5 とMVP実装 #6～#10](https://github.com/KoheiKasahara/Momentia/issues) にまとめています。次の節とそこで参照する4資料は初期構想の記録です。

## 初期構想

**Momentia** は、写真や動画の思い出を「1素材あたり約1秒」の短いシーンとしてつなぎ、月・四半期・年などの振り返りムービーを自動生成することを目指す **Windows向けローカルアプリ** です。

> この節は初期構想時点（2026-11-23）の記録です。当時は機能が未実装で、記載する技術は仮案でした。現在の構成は [アーキテクチャ決定](docs/architecture-decision.md) にあります。
>
> 参考にするのは「みてね」の1秒動画の体験であり、同アプリの非公開実装・素材をコピーするものではありません。

## 譲れない要件

- **プライバシー優先**: 写真・動画をクラウドAIや外部AI APIに送らない。MVPではローカルAIモデルも使わず、ルールベース/従来型の画像処理で選別する。
- **ローカル完結**: 写真のメタデータ解析、類似判定、選別、プレビュー、動画レンダリングをWindows PC内で実行する。独自サーバーへのメディア送信、テレメトリー、無断アップロードを行わない。
- **保存元を選べる**: 直接参照する外付けHDD/ローカルフォルダと、Google DriveのPC同期/ストリーミング領域を想定する。Google Photosは別サービスとして扱い、API制約があるため対象化の可否を別途調査する。
- **似た写真を連続採用しすぎない**: 同じ場面で大量に撮った写真は類似グループ化し、代表写真を選ぶ。時系列と日付の分散も考慮する。
- **編集の余地**: 自動選択に不満があれば写真の入替え・除外・再生成ができるようにする。
- **OSSを有効活用**: 無料かつライセンスに適合するOSSを優先する。ただしセキュリティ・配布条件・保守状況を確認してから採用する。

## 想定する基本フロー

1. ユーザーが写真フォルダと期間（月/四半期/年）を指定
2. 撮影日時（EXIF等）、形式、解像度等をローカルで収集
3. 撮影時間の近さ + perceptual hash等で類似写真をまとめる
4. ブレ・露出・解像度・日付の偏りを踏まえ、代表素材を選ぶ
5. 採用候補と順序をプレビューし、手動で修正
6. FFmpeg等を利用してMP4を生成し、指定フォルダへ保存

## 技術構成（**未決定の候補**）

- Windowsデスクトップ: **Tauri + React + TypeScript**
- 画像解析/選別: **Rust** / **OpenCV** / 知覚ハッシュ等（OSS再利用も比較）
- ローカルインデックス: **SQLite**
- 動画処理: **FFmpeg/ffprobe** またはライセンスを確認した代替構成
- 自動実行: Windowsタスクスケジューラ等
- Google Drive: 原則はデスクトップ版Driveが公開するファイルを扱い、API認証の導入は必要性とリスクを検討後に判断

## 今後の資料

- [要件・MVPの仮案](docs/product-requirements.md)
- [アーキテクチャ仮案](docs/architecture-draft.md)
- [OSS調査候補と注意事項](docs/oss-candidates.md)
- [OSS調査・構成検討の実行ブリーフ](docs/research-brief.md)

## 設計上の現時点の注意

- 「ローカルで解析」と「写真をGoogle Driveに預けること」は別論点。Drive由来のファイルを読む際はGoogleの既存の保存/同期機能を使うが、**Momentiaから外部AIへ写真を送らない**。
- 現時点ではアニメーション、1素材あたりの厳密な表示秒数、HEIC/動画入力範囲、配布方法は未決定。BGM は利用者が選んだローカルの音楽だけを使い、音源を同梱しない。
- 個人の実写真をGit、CI、デバッグログや外部サービスに載せない。

## 状態

2026-11-24: 合成素材の開発デモで、索引、選別、候補レビュー、並べ替え、MP4 書き出しまで動作する。家族配布には [残る受入条件](docs/release-offline.md) がある。

2026-11-23: 初期設計メモを登録。
