# Windows オフライン導入と受入

家族共有を想定する Windows x64 の手順案。通常ビルドと同じ構成のパッケージを合成写真で検証する。GitHub Releases での一般公開は末尾の[公開リリース手順](#公開リリース手順)にまとめた。私的な写真の使用と家族共有は、下の受入を確認してから判断する。JPEG/PNG を対象とする技術 MVP と、HEIC/HEIF が多いライブラリでの実用評価は個別に確認する。[画像入力の検証](archive/poc-images.md)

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
| #10 配布 | 統合デモ6ファイルのハッシュ、Windows 向け SBOM と第三者通知の根拠、検証済み FFmpeg、実際の .NET ランタイムを確認した。Looment 本体は MIT ライセンス（ルートの `LICENSE`）で、GitHub Releases から ZIP を無料で一般公開する。同梱物と最終通知は `tools/release/Package.ps1` が作る（下の[公開リリース手順](#公開リリース手順)）。 | コード署名はしないため、初回起動時の SmartScreen の通し方を案内文に書いている。.NET を入れていない Windows 11 での初回起動、OneDrive 同期フォルダーに展開したときの表示は、リリースごとに配布 ZIP そのもので確認する。[監査手順](release-audit.md) |

## 公開リリース手順

Looment の配布物は GitHub Releases の ZIP だけ。アプリは更新を確認する通信をせず、「バージョン情報」→「最新版を確認」で `https://github.com/KoheiKasahara/Looment/releases/latest` をブラウザで開く。.NET 10 Desktop Runtime は同梱せず（framework-dependent）、導入方法は利用者向けの [`packaging/はじめにお読みください.txt`](../packaging/はじめにお読みください.txt) に書いている。

ZIP を展開すると `Looment-v<版>-win-x64/` の直下に次のものが並ぶ。

| パス | 内容 |
| --- | --- |
| `Looment.Desktop.exe` ほか5ファイル | `Build.ps1` の6ファイル。`build.json` の SHA-256 と照合する |
| `encoder/` | 登録済み BGM 構成の FFmpeg 9.1 の8ファイルだけ。renderer が内容を厳密に照合するため、ここには何も足さない |
| `LICENSE.txt` | ルートの `LICENSE`（MIT） |
| `はじめにお読みください.txt` | `packaging/` の案内文。UTF-8（BOM 付き）・CRLF |
| `THIRD_PARTY_NOTICES.txt` | 冒頭に FFmpeg の節、続いて Looment 本体の MIT、`collect.py` の `THIRD_PARTY_NOTICES.*.txt` |
| `licenses/` | `collect.py` が保存した本文（`<SHA-256>/notice.txt`）、`ffmpeg/` に FFmpeg ソースの `COPYING.LGPLv2.1`・`LICENSE.md`・`CREDITS`、`ffmpeg-runtime/` に FFmpeg の DLL に静的に入る GCC 16.2.0・MinGW-w64 14.0.0・winpthreads の通知 |

`ffmpeg-runtime/` の通知は `tools/encoder/notices/` に置いた原文。w64devkit 2.11.0 のビルド定義が指す `gcc-16.2.0.tar.xz`（SHA-256 `e6738e29597f733270731aa90600f37ffdc045079dfc27ec7e8192cc81085c3e`）と `mingw-w64-v14.0.0.tar.bz2`（`6eaf921d9eb987d3820b364ea9775bc19b965ec81490b6fdd716526c28e1995c`）から取り出し、`Package.ps1` がそれぞれの SHA-256 を照合する。[FFmpeg の静的ランタイム照合](archive/poc-encoder-native.md)

手順は PowerShell 7.2 以降でリポジトリのルートから実行する。`Build.ps1` のツールチェーン指定（`-CargoHome` など）は README のとおり。

1. **版を決める。** `desktop/windows/Looment.Desktop.csproj` の `<Version>` と、`crates/*/Cargo.toml` の `[package]` の `version` を同じ値にする。各クレートの `Cargo.lock` は次のコマンドで自クレートの版だけを更新し、コミットする。依存の版は変わらない。

   ```powershell
   Get-ChildItem crates/*/Cargo.toml | ForEach-Object {
       cargo +1.100.0-x86_64-pc-windows-gnu update --offline --workspace --manifest-path $_.FullName
   }
   ```

2. **ビルドする。** 作業ツリーに変更がない状態で `pwsh -NoProfile -File tools/dev/Build.ps1 -LinkMaps` を実行する。`out/local-demo/<ビルド>/` に `app/`、`artifact-manifest.json`、`build.json`、2本の `.map` ができる。

3. **第三者表示の根拠を集める。** 同じコミットのまま `collect.py` を実行する。`--gnu-notice-dir` には [配布前監査](release-audit.md#手元で再現する) の Rust 1.100.0 GNU 用通知（`GCC-COPYING3`、`GCC-COPYING.RUNTIME`、`COPYING.MinGW-w64-runtime.txt`）を置いたフォルダーを渡す。

   ```powershell
   $stage = 'out/local-demo/<ビルド>'
   py -3.14 tools/release/collect.py --toolchain 1.100.0-x86_64-pc-windows-gnu `
     --manifest crates/catalog/Cargo.toml --manifest crates/desktop-host/Cargo.toml `
     --dotnet-project desktop/windows/Looment.Desktop.csproj `
     --artifact-dir "$stage/app" --artifact-manifest "$stage/artifact-manifest.json" `
     --gnu-link-map "$stage/looment-desktop-host.map" --gnu-link-map "$stage/looment-media-worker.map" `
     --gnu-notice-dir 'C:\path\to\rust-1.100.0-gnu-notices' `
     --encoder-dir "$stage/app/encoder" --ffmpeg-source-archive 'C:\path\to\ffmpeg-9.1.tar.xz' `
     --report release-v1-0-0
   ```

   `--manifest` は配布する2つの実行ファイル（ホストとメディアワーカー）のクレートに絞る。レポート名には英数字・`-`・`_` だけが使える（`.` は不可）。`--dotnet-runtime` に検証済みの .NET 10.0.15 以降の `dotnet.exe` を渡すと、記録する .NET ランタイムをその版に限れる。終了コード 2 は RustSec の監査結果に指摘がある場合で、内容を確認してから進める。

4. **ZIP を作る。** `-Build` を省くと最新のビルドを使う。

   ```powershell
   pwsh -NoProfile -File tools/release/Package.ps1 `
     -NoticesReport tools/release/out/release-v1-0-0 -FfmpegSourceArchive 'C:\path\to\ffmpeg-9.1.tar.xz'
   ```

   作成前に、`build.json` の `purpose` と `workingTreeChanges`、作業ツリーがビルドと同じコミットで変更がないこと、6ファイルの SHA-256、`encoder/` が `binary-sha256-bgm.json` と一致すること、FFmpeg ソースの SHA-256（`Build-VerifiedSuite.ps1` と同じ値）、csproj と各 `Cargo.toml` の版、`collect.py` の結果が同じビルドのファイルとリンクマップを指していることを確かめる。レビュー待ちの通知が残っていれば止まる（同梱しない .NET ランタイムの記録だけは許す）。`out/release/` に `Looment-v<版>-win-x64.zip`、`ffmpeg-9.1.tar.xz`、`SHA256SUMS.txt` を書き出す。同じ名前のファイルがあれば上書きせずに止まる。ZIP は .NET の `ZipFile` で作り、ファイル名は UTF-8 で記録する。

5. **展開して確かめる。** ZIP をエクスプローラーの「すべて展開」で「ダウンロード」に展開し、日本語のファイル名が化けないこと、`Looment.Desktop.exe` が起動すること、「バージョン情報」の版と各ボタン、展開した場所から BGM 付き MP4 を書き出せることを確認する。配布版は開発用ビルドと同じ `%LOCALAPPDATA%` のカタログを使い、登録した写真フォルダーはすべてのプロジェクトで共有されるため、書き出しの確認は別の Windows ユーザーで行うか、`LoomentCatalogSandbox-…` と `LoomentDesktopDemo-…` を一時的に退避して合成素材で行う。できれば .NET を入れていない Windows 11（Windows サンドボックスなど）で、英語の案内 → ランタイムの導入 → 起動の流れと、OneDrive 同期のデスクトップに展開したときの「アプリの保存場所を確認できません」を確かめる。

6. **タグを付ける。** ビルドしたコミットに `v<版>` を付けて push する。

   ```powershell
   git tag v<版> <コミット>
   git push origin v<版>
   ```

7. **Release を作る。** タグ `v<版>` の Release に、`out/release/` の `Looment-v<版>-win-x64.zip`、`ffmpeg-9.1.tar.xz`、`SHA256SUMS.txt` の3つを添付する。本文には動作環境（Windows 11 64bit、.NET 10 Desktop Runtime x64 10.0.15 以降）と、FFmpeg の対応ソースが同じ Release にあることを書く。
