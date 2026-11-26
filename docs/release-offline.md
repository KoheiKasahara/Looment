# Windows オフライン導入と受入

家族共有を想定する Windows x64 の手順案。通常ビルドと同じ構成のパッケージを合成写真で検証する。私的な写真の使用と家族共有は、下の受入を確認してから判断する。JPEG/PNG を対象とする技術 MVP と、HEIC/HEIF が多いライブラリでの実用評価は個別に確認する。[画像入力の検証](archive/poc-images.md)

## 開発者が用意する

1. [README の手順](../README.md) に従い、PowerShell 7.2 以降で `tools/dev/Build.ps1` を実行する。WPF、Rust ホスト、メディアワーカーを、同じリビジョンの固定 lock から Release ビルドする。依存の準備が必要な場合は接続中に済ませる。このスクリプトは NuGet の外部フィードを使わず、Cargo もキャッシュでビルドする。
2. `out/local-demo/<ビルド>/app/` に WPF の exe と managed DLL、deps.json、runtimeconfig.json、`looment-desktop-host.exe`、`looment-media-worker.exe` の6ファイルと、`encoder/` 内の検証済み FFmpeg 一式を揃える。同じビルドの `artifact-manifest.json` と `app/` を [配布前監査](release-audit.md) に渡す。ネイティブのリンクマップが必要なら `Build.ps1 -LinkMaps` で生成する。マップや `build.json` にはローカルパスが含まれるため手元で扱う。
3. 受入環境に Microsoft 公式 Windows x64 **.NET Desktop Runtime** の最新サポート中の .NET 10 パッチを用意する。2026-11-23 現在は 10.0.15。オフラインの試験機には外部から取得した公式インストーラーを持ち込み、配布前に公式メタデータの SHA-512 と Microsoft Authenticode を確認する。タスク専用フォルダーでの試験には、対応する Core と Desktop の x64 ZIP を双方検証して同じ `dotnet` ルートに展開し、起動シェルでのみ `DOTNET_ROOT_X64` を指定できる。公開や家族への転送用のランタイム束は用意していない。[.NET 10 ダウンロード](https://dotnet.microsoft.com/en-us/download/dotnet/10.0)・[公式 SHA-512](https://builds.dotnet.microsoft.com/dotnet/release-metadata/10.0/releases.json)
4. ビルド時に検証済み FFmpeg を入力し、`app/encoder/` に同梱する。[エンコーダーの準備](encoder.md) を参照。受け取る側のフォルダー指定は不要。配布前監査の `--encoder-dir` には生成した `app/encoder/` を指定し、対応ソースと再配布条件を確認する。

## オフラインで起動する

必要な環境とファイルを先に導入した Windows x64 で、接続を遮断した試験環境から `tools/dev/Launch.ps1` を実行する。起動後にプロジェクトを作成し、事前に用意した合成写真のローカルフォルダーを追加する。メタデータを走査して画像解析を承認する。候補のプレビュー、手動修正、プラン保存と再起動、横・縦 MP4 の生成と既定プレーヤーでの再生を確認する。出力先は同期対象外の別のローカルフォルダーを選ぶ。入力の SHA-256 と mtime、生成された MP4 のハッシュ、実際にロードした `coreclr.dll` と `wpfgfx_cor3.dll` のパッチ版を控える。確認結果を試験に使ったステージのハッシュへ結び付ける。

通常の PR チェックは [配布前監査](release-audit.md) のローカル `check.py` を使う。重い試験は必要時に個別実行する。50,000件は [カタログ PoC の合成ベンチマーク](archive/poc-catalog.md)、MFT と Windows の再生は [エンコーダー PoC](archive/poc-encoder.md)、プロセス別通信と通常終了・クラッシュは [ネイティブプレビューの合成試験](archive/poc-native-preview.md) に手順がある。結果は集計値を記録し、原本、raw trace、巨大な動画やビルド成果物は Git/Issue/CI に追加しない。

2026-11-23 の Windows 11 Home x64 では、ビルド `7c09c66` の6ファイルを使い、パッチ済み WPF の起動、ホスト接続、合成索引、連写候補の差し替えと復帰、プロジェクト再読込を確認した。書き出しを取り消して再試行し、5枚を H.264 1920×1080、30fps、150フレームの5秒 MP4 に生成した。ffprobe と全編デコード、Windows WPF MediaPlayer で末尾までの再生を確認した。処理前後で11個の合成原本の SHA-256 と最終更新時刻は一致した。接続遮断と通信の隔離計測は別の受入試験となる。

## 配布を判断する前に

| Issue | 確認済み | 残る受入 |
| --- | --- | --- |
| #1 プライバシー | Tauri/WebView2 は合成プロファイルで外向き送信を観測した。WPF PoC は合成素材の通常起動・強制クラッシュとプロセス単位の WER 方針を測定した。 | 最終 WPF、ホスト、ワーカー、FFmpeg と OS の関連処理を含めた通常時・クラッシュ時の通信を隔離した環境で計測し、ネットワーク切断下の操作を完走する。[WPF PoC](archive/poc-native-preview.md)・[WebView2 PoC](archive/poc-webview.md) |
| #2 エンコーダー | 特定構成の FFmpeg 9.1 で Windows MFT CPU/HW、横と縦、30fps を試験した。 | 家族側 Windows で MP4 再生と対象エディションを確認する。FFmpeg を同梱する場合の法的条件、対応ソースと静的リンク部分の表示を確定する。[FFmpeg PoC](archive/poc-encoder.md) |
| #3 画像入力 | JPEG/PNG の制限付きローカル処理を検証。 | HEIC/HEIF が支配的なライブラリでは入力形式の対応を別途確認する。[画像 PoC](archive/poc-images.md) |
| #5 保存場所 | NVMe/NTFS で合成50,000件のメタデータ走査と、少数の画像デコードを計測した。 | 実 Google Drive の Mirror/Stream、外付け HDD の処理中切断・再接続・復帰と無意図の再取得防止を対象端末で確認する。[カタログ PoC](archive/poc-catalog.md) |
| #6–#9 操作と書き出し | 統合ビルドの合成索引、手動修正と再読込、書き出し・取消・再試行、原本保全を確認した。レンダラー単体で縦と横の両プリセット、120枠、ディスク容量不足、途中終了からの復帰を測定した。 | 受け取り側の端末・保存場所での実用確認を行う。[レンダラー](renderer.md) |
| #10 配布 | 統合デモ6ファイルのハッシュ、Windows 向け SBOM と第三者通知の根拠、検証済み FFmpeg、実際の .NET ランタイムを確認した。 | Looment 自身の LICENSE、配布許諾と範囲、署名方式、同梱物と最終通知を確定する。導入時に使うインストーラーと同じパッケージで再監査する。[監査手順](release-audit.md) |
