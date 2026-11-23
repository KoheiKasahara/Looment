# Windows オフライン導入と受入

家族共有を想定する Windows x64 の手順案。現時点の手順は合成写真で検証する開発用。私的な写真の使用と家族共有は、下の受入を確認してから判断する。JPEG/PNG を対象とする技術 MVP と、HEIC/HEIF が多いライブラリでの実用評価は個別に確認する。[画像入力の検証](poc-images.md)

## 開発者が用意する

1. WPF の `desktop/windows/Momentia.Desktop.csproj` と製品 Rust ホスト、メディアワーカーを、同じリビジョンの固定 lock から Release ビルドする。WPF は `dotnet restore --locked-mode` の後に `dotnet build -c Release --no-restore`。Rust は実際に選んだツールチェーンで `cargo build --release --locked --offline`。依存キャッシュ準備は接続中に済ませる。
2. `Momentia.Desktop.exe` と managed DLL、deps.json、runtimeconfig.json、`momentia-desktop-host.exe`、`momentia-media-worker.exe` を同じローカルフォルダーに揃える。実ビルドで必要なファイルを [配布前監査](release-audit.md) の明示的な manifest に記録する。製品ホストが揃う前の試験には [合成 WPF PoC](poc-native-preview.md) を使う。
3. 受入環境に Microsoft 公式 Windows x64 **.NET Desktop Runtime** の最新サポート中の .NET 10 パッチを用意する。2026-11-23 現在は 10.0.15。オフラインの試験機には外部から取得した公式インストーラーを持ち込み、配布前に公式メタデータの SHA-512 と Microsoft Authenticode を確認する。タスク専用フォルダーでの試験には、対応する Core と Desktop の x64 ZIP を双方検証して同じ `dotnet` ルートに展開し、起動シェルでのみ `DOTNET_ROOT_X64` を指定できる。公開や家族への転送用のランタイム束は用意していない。[.NET 10 ダウンロード](https://dotnet.microsoft.com/en-us/download/dotnet/10.0)・[公式 SHA-512](https://builds.dotnet.microsoft.com/dotnet/release-metadata/10.0/releases.json)
4. 変換まで試す場合は [P0-B](poc-encoder.md) と同一の検証済み FFmpeg / ffprobe および DLL 一式を、利用者が用意した別のローカルフォルダーに置く。配布前監査で既知ハッシュと一致を確認する。ソースや DLL が異なる FFmpeg ビルドを使う場合は、そのビルドの出力・プライバシー・ライセンスを確認する。

## オフラインで起動する

必要な環境とファイルを先に導入した Windows x64 で、接続を遮断した試験環境から `Momentia.Desktop.exe` を起動する。最初は合成 JPEG/PNG 用の入力フォルダーと、別のローカル作業・出力フォルダーを指定する。候補のプレビュー、手動修正、プラン保存と再起動、横・縦 MP4 の生成と既定プレーヤーでの再生を確認する。入力の SHA-256 と mtime、生成された MP4 のハッシュ、実際にロードした `coreclr.dll` と `wpfgfx_cor3.dll` のパッチ版を控える。製品で確認した事実だけを記録してステージと同じハッシュへ結び付ける。

通常の PR チェックは [配布前監査](release-audit.md) のローカル `check.py` を使う。重い試験は必要時に個別実行する。50,000件は [カタログ PoC の合成ベンチマーク](poc-catalog.md)、MFT と Windows の再生は [エンコーダー PoC](poc-encoder.md)、プロセス別通信と通常終了・クラッシュは [ネイティブプレビューの合成試験](poc-native-preview.md) に手順がある。結果は集計値を記録し、原本、raw trace、巨大な動画やビルド成果物は Git/Issue/CI に追加しない。

## 配布を判断する前に

| Issue | 確認済み | 残る受入 |
| --- | --- | --- |
| #1 プライバシー | Tauri/WebView2 は合成プロファイルで外向き送信を観測した。WPF PoC は合成素材の通常起動・強制クラッシュとプロセス単位の WER 方針を測定した。 | 最終 WPF、ホスト、ワーカー、FFmpeg と OS の関連処理を含めた通常時・クラッシュ時の通信を隔離した環境で計測し、ネットワーク切断下の操作を完走する。[WPF PoC](poc-native-preview.md)・[WebView2 PoC](poc-webview.md) |
| #2 エンコーダー | 特定構成の FFmpeg 9.1 で Windows MFT CPU/HW、横と縦、30fps を試験した。 | 家族側 Windows で MP4 再生と対象エディションを確認する。FFmpeg を同梱する場合の法的条件、対応ソースと静的リンク部分の表示を確定する。[FFmpeg PoC](poc-encoder.md) |
| #3 画像入力 | JPEG/PNG の制限付きローカル処理を検証。 | HEIC/HEIF が支配的なライブラリでは入力形式の対応を別途確認する。[画像 PoC](poc-images.md) |
| #5 保存場所 | NVMe/NTFS で合成50,000件のメタデータ走査と、少数の画像デコードを計測した。 | 実 Google Drive の Mirror/Stream、外付け HDD の処理中切断・再接続・復帰と無意図の再取得防止を対象端末で確認する。[カタログ PoC](poc-catalog.md) |
| #6–#9 操作と書き出し | 各モジュールの Windows 試験を記録した。 | 同一製品ビルドで原本 SHA-256/mtime、手動修正と再読込、有効な出力、キャンセルと再試行を測定する。[レンダラー](renderer.md) |
| #10 配布 | Windows 向け依存 SBOM、通知本文、既知 FFmpeg と WPF PoC のローカル実ファイル監査手順がある。 | 製品の同一コミット/実バイナリ・インストーラーに対して再監査する。Momentia 自身の LICENSE、配布許諾と範囲、署名方式、第三者通知を確定する。[監査手順](release-audit.md) |
