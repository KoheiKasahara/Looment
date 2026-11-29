# Windows x64 の配布前監査

対象は固定したソースと、用意した場合は同じリビジョンのローカル成果物。監査レポートは `tools/release/out/` にローカル保存する。Looment 本体のライセンスは MIT（ルートの `LICENSE`、Copyright (c) 2026 kasa）で確定した。GitHub Releases から ZIP を無料で一般公開し、コード署名はしない。配布 ZIP はこの監査の結果から `tools/release/Package.ps1` で作る（[公開リリース手順](release-offline.md#公開リリース手順)）。配布前の残作業は [オフライン導入と受入](release-offline.md) に記載した。

## 手元で再現する

PowerShell でリポジトリルートから実行する。Python 3.14 標準ライブラリ、Git、対象の Rust ツールチェーン、固定 lock に対応するローカル Cargo キャッシュを使う。MSVC ビルドを監査する場合は `--target x86_64-pc-windows-msvc` と実際に使ったツールチェーンを指定する。通常の開発チェックでは対象の manifest を選べる。

```powershell
py -3.14 tools/release/check.py --toolchain 1.100.0-x86_64-pc-windows-gnu `
  --manifest crates/catalog/Cargo.toml --manifest crates/renderer/Cargo.toml
py -3.14 tools/release/collect.py --toolchain 1.100.0-x86_64-pc-windows-gnu `
  --report windows-source
```

通常の `check.py` は監査スクリプトの単体テスト、プロトコル例、各クレートの fmt・test・build を実行する。整形エラーがあっても独立したテストを続け、最後に失敗項目をまとめて終了コード1を返す。既定は並列ジョブ数2、1ステップ180秒。初回ビルドが長い場合は `--step-timeout 600` を指定できる。複数のクレートでコンパイル済みの依存を共有するには、実行前に `$env:CARGO_TARGET_DIR = Join-Path $PWD 'out/pr-check/cargo'` を指定する。

通常チェックは対話可能な Windows セッションで実行する。WPF テストを同梱のオフライン NuGet 設定と lock で復元し、Release ビルド後に標準操作・初回ガイド・かんたんモード・バージョン情報の4試験を実行する。さらに専用の GUID を埋め込んだ合成テスト用ホストとワーカーを一時ディレクトリに配置し、Python 経由で索引、選別、編集、再起動を試す。`--manifest` を指定すると Rust の対象を絞り、実ホスト結合試験は desktop-host を含む場合に実行する。絞り込み時に WPF も実行するには `--dotnet-project desktop/windows/Looment.Desktop.csproj` を併用する。

`--encoder-directory out/encoder` を加えると、登録済みの BGM 対応一式を使って動画素材・ズーム写真の MP4 を検証する。さらに、新しい個人用テストカタログと製品と同じ `encoder/` 配置で起動し、手動設定を介さず BGM 入り MP4 を生成してデコードする。大規模索引やエンコーダー強制終了の手順は[デスクトップ受入](desktop-acceptance.md)と[レンダラー受入](renderer-acceptance.md)に記載している。

`collect.py` には配布用バイナリを作る Cargo manifest を `--manifest` で指定できる。省略時は `crates/*/Cargo.toml` のライブラリ単位の候補一覧になる。WPF と実際の配布候補が揃ったら、同一コミットで実ビルドし、明示したファイルだけをローカルの空フォルダーに揃える。次の引数を追加する。

- `--dotnet-project desktop/windows/Looment.Desktop.csproj` で NuGet の `packages.lock.json` とローカルランタイムを確認する。`--dotnet-runtime` に検証済みのタスク用 `dotnet.exe` を指定できる。
- `--artifact-dir` と `--artifact-manifest` をセットで指定する。manifest の `build` にコミット、ターゲット、プロファイル、ツールチェーンを記録する。`files` は相対 `path`、`role`、`provenance` の配列。例は `{"path":"Looment.Desktop.exe","role":"looment","provenance":"WPF apphost from the recorded build"}`。ロールは `looment`、`third-party`、`prerequisite`、`documentation`、`configuration`、`symbols`。由来は公開可能なビルド情報に限定する。
- `tools/dev/Build.ps1 -LinkMaps` を使った場合は出力された `app/` と `artifact-manifest.json` を指定し、`--gnu-link-map` を2本の `.map` ごとに指定する。記録済みマップの SHA-256 と照合し、GNU ld が取り込んだ Rust 標準ライブラリ、libgcc、MinGW CRT、SQLite のうち該当するアーカイブとメンバー数を記録する。リンク入力そのものの SHA-256 を取るため、同じビルドのキャッシュを使う。
- Rust 1.100.0 の GNU 向けリンクマップから公式ツールチェーンのランタイムを確認したときは、候補 SBOM に静的リンクとして追加する。Rust の標準ライブラリ通知はローカルのツールチェーンから収集する。`--gnu-notice-dir` は、Rust の 1.100.0 リリース用 CI が参照する GCC 14.2.0 と MinGW-w64 RT v12 に対応する通知を検証して収集する。GCC の COPYING3 と COPYING.RUNTIME はそれぞれ `GCC-COPYING3` と `GCC-COPYING.RUNTIME`、MinGW の通知は元のファイル名で保存する。[Rust のビルド設定](https://github.com/rust-lang/rust/blob/1.100.0/src/ci/scripts/install-mingw.sh)・[GCC GPL 本文](https://raw.githubusercontent.com/gcc-mirror/gcc/releases/gcc-14.2.0/COPYING3)・[GCC Runtime Library Exception](https://raw.githubusercontent.com/gcc-mirror/gcc/releases/gcc-14.2.0/COPYING.RUNTIME)・[MinGW-w64 runtime 通知](https://raw.githubusercontent.com/mingw-w64/mingw-w64/v12.0.0/COPYING.MinGW-w64-runtime/COPYING.MinGW-w64-runtime.txt)
- `--cargo-audit` と `--advisory-db` で公式 RustSec のローカルスナップショットを指定する。`--cargo-deny` は事前に `cargo deny fetch db` で同じ公式 DB を用意し、版と取得日を記録する。監査は固定 lock 全体と、Windows ターゲットの dev 依存を外したグラフをそれぞれ報告する。オフライン監査では crates.io の yank を照会しない。[RustSec](https://rustsec.org/)・[cargo-deny CLI](https://embarkstudios.github.io/cargo-deny/cli/common.html)
- `--encoder-dir`、`--ffmpeg-source-archive` に監査対象のローカル FFmpeg 一式と、署名検証済みの FFmpeg 9.1 ソースを指定する。デバッグ用の `ffmpeg_g.exe` と `ffprobe_g.exe` がある場合は `--encoder-nm` に同系統 GNU `nm.exe` を指定できる。FFmpeg を含む最終パッケージの再配布条件は [エンコーダーの準備](encoder.md) および [P0-B の再配布条件](archive/poc-encoder.md) に従う。

## 収集される証拠

- `candidate.cdx.json` は CycloneDX 1.6。Cargo の Windows フィルターと解決グラフを使用し、runtime、target build、proc macro、テストをそれぞれの manifest ごとに記録する。[Cargo metadata](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html)・[Cargo tree](https://doc.rust-lang.org/cargo/commands/cargo-tree.html)・[CycloneDX](https://cyclonedx.org/specification/overview/)
- `THIRD_PARTY_NOTICES.*.txt` と `*.notice-index.json` は、取得元ごとの SPDX 宣言と、収集した LICENSE・NOTICE・COPYING 等を指す。本文の原バイトは SHA-256 名で `licenses/` に保存する。未取得の本文、複数条件、ネイティブコード、配布物固有の通知はレビュー対象。配布 ZIP の `THIRD_PARTY_NOTICES.txt` は `Package.ps1` がこれらをまとめて作り、FFmpeg の節（対応ソースと静的ランタイムの通知）を冒頭に置く。レビュー待ちの項目が残っていれば `Package.ps1` は止まる。
- `evidence.json` はリビジョン、ターゲット、lock の SHA-256、監査ツールと結果、SQLite の source ID と amalgamation hash、明示した実ファイルの SHA-256 と PE インポートを記録する。配布ステージに未指定ファイルやリパースポイントがあれば停止する。ステージにはアプリ・設定・通知・正規インストーラー等の検査対象だけを置く。私的な写真、個人パス、実データ由来ログを用いない。
- PE の通常・遅延インポートは、OS 提供の CRT と同梱ランタイム DLL を調べる出発点。静的リンクと動的ロードは、最終バイナリのリンクマップ、リンカ入力の版・ハッシュ、実行時にロードされた DLL で照合する。Rust 標準ライブラリ、GCC/libgcc、MinGW-w64 CRT、利用時の MSVC 再配布物は、crate の依存表とは別に確認する。パッケージファイルが別に存在するだけでは配布への採用を意味しない。[PE 形式](https://learn.microsoft.com/en-us/windows/win32/debug/pe-format)・[Rust のライセンス](https://rust-lang.org/policies/licenses/)・[GCC Runtime Library Exception](https://www.gnu.org/licenses/gcc-exception.html)・[MinGW-w64 のライセンス](https://www.mingw-w64.org/getting-started/license/)・[MSVC 再配布条件](https://learn.microsoft.com/en-us/visualstudio/releases/2026/redistribution)
- SQLite 3.54.1 の public-domain notice は同梱される `sqlite3.c` そのものから収集する。Rust wrapper のライセンスは別に収集する。FFmpeg 9.1 は [ビルドレシピ](../tools/encoder/build.sh) と一式の SHA-256 に対応し、ソースの LGPL 2.1 本文・LICENSE.md・CREDITS を抽出する。最終同梱する場合は供給する対応ソース、改変と構成、必須通知、置換や再リンクに関する条件、生成物に実際に含まれる別ランタイムを確定する。[SQLite の著作権](https://sqlite.org/copyright.html)・[FFmpeg の法的情報](https://ffmpeg.org/legal.html)
- WPF の `runtimeconfig.json` は外部 framework と同梱 framework を区別する。ローカルの .NET LICENSE/ThirdPartyNotices を記録する場合も、配布時に採用する版とパッケージを確認する。WebView2 固有の再配布・オフライン導入は Tauri を採用する場合に必要になる。[.NET の配布形態](https://learn.microsoft.com/en-us/dotnet/core/deploying/)・[WebView2 のランタイム配布](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution)

## 2026-11-23 の Windows GNU 実測

| 対象 | 確認結果 |
| --- | --- |
| Cargo | Rust/Cargo 1.100.0、RustSec `8b75c83c3c9142dd18e93d75b8d895a13d285861`、cargo-audit 0.23.0 と cargo-deny 0.22.0。監査時の対象ライブラリは catalog・projects・renderer の3件。候補の lock 全体と Windows GNU ターゲットで指摘0件。PoC と合わせた7 lock 中、WebView2 の lock 全体でのみ unmaintained `RUSTSEC-2026-0543`・`RUSTSEC-2024-0370`、unsound `RUSTSEC-2024-0429`。Windows GNU の dev 依存を外した cargo-deny で指摘0件。 |
| npm | Tauri PoC の lock で npm advisory 0件。製品 WPF の監査対象外。 |
| SQLite | `rusqlite 0.43.0` → `libsqlite3-sys 0.40.0` → SQLite 3.54.1。source ID `2026-10-16 14:45:20 555e07ef33f69a0957d24d8e555b702464a131d6f1607f4c3c1e4551e8e6ca76`。amalgamation SHA-256 `0c657666d819f261cc4007526ad57e1669de9949df7a8ea847aa284a2bf0ee52`。catalog では target build、projects 単独ではテスト用の bundled 機能を確認。 |
| FFmpeg | [P0-B](archive/poc-encoder.md) の8ファイルと公式ソース tar.xz の SHA-256 一致。8ファイルに `msvcrt.dll` のインポート。実行ファイル2本の `.text` はデバッグ版と一致し、`___chkstk_ms`、`__gcc_register_frame`、`__mingw_fprintf` の静的定義を確認した。最終同梱時は個々のコードに対応する GCC/MinGW-w64 の版・ソース・通知を突合する。[FFmpeg の修正一覧](https://ffmpeg.org/security.html) |
| 実ファイル | 合成素材専用 WPF PoC の exe、dll、deps.json、runtimeconfig.json、pdb を直接ハッシュ化。Core と WindowsDesktop を外部 framework として確認。製品の成果物とインストーラーはこの測定の範囲外。 |

.NET Desktop Runtime 10.0.12 は初期 PoC の実測版。Microsoft は 10.0.12 の WindowsDesktop x64 を CVE-2026-70174 の影響範囲とし、10.0.13 で修正した。Core x64 の CVE-2026-70197 は 10.0.14 で修正された。10.0.15 は 11 月の修正も含むため受入の最低パッチとする。ASP.NET/Blazor と Visual Studio のみの修正は、製品の assets、runtimeconfig、開発ツールの監査で該当範囲を確認する。[WindowsDesktop の通知](https://github.com/dotnet/announcements/issues/456)・[Windows Core の通知](https://github.com/dotnet/announcements/issues/493)・[.NET 10 の CVE 一覧](https://github.com/dotnet/core/blob/main/release-notes/10.0/cve.md)・[2026年11月の Runtime 通知](https://github.com/dotnet/announcements/issues/498)

Microsoft の Windows x64 Core と Desktop 10.0.15 ZIP を公式 SHA-512 で検証し、双方をタスク専用フォルダーに展開した。ランタイムホストの Authenticode は Valid の Microsoft 署名。合成 WPF PoC を `DOTNET_ROOT_X64` で直接起動し、`coreclr.dll` と `wpfgfx_cor3.dll` が 10.0.15 からロードされ、プレビューから正常終了することを確認した。システムに既存の SDK を使った開発ビルドと、受入でロードする外部ランタイムは別の証拠として残す。[公式リリースメタデータ](https://builds.dotnet.microsoft.com/dotnet/release-metadata/10.0/releases.json)・[.NET ランタイム探索](https://learn.microsoft.com/en-us/dotnet/core/runtime-discovery/troubleshoot-app-launch)

WindowsDesktop Runtime 10.0.15 x64 オフラインインストーラーは公式 SHA-512 と Microsoft の Authenticode を確認した。別端末でのオフラインインストールは受入に残る。[公式リリースメタデータ](https://builds.dotnet.microsoft.com/dotnet/release-metadata/10.0/releases.json)

## 統合デモの実ファイル監査

Windows x64 のクリーンな開発ビルド `7c09c66` で、`Build.ps1 -LinkMaps` の6ファイルを監査した。SHA-256 と PE インポート、`runtimeconfig.json`、ネイティブリンク入力をローカルの `evidence.json` に記録した。WPF は公式 SHA-512 と署名を確認した .NET SDK 10.0.404 で作成。NuGet lock の依存は0件。Core と WindowsDesktop はともに 10.0.15 を最小値とし、`LatestPatch` で後続の 10.0 パッチを選ぶ。10.0.12 だけのルートでは exe の直接起動が管理コードの実行前に拒否され、確認用ルートでは実際に両方の 10.0.15 をロードした。外部ランタイムの再配布を検討する場合は公式配布物の通知を照合する。[.NET のランタイム指定](https://learn.microsoft.com/en-us/dotnet/core/project-sdk/msbuild-props#runtimeframeworkversion)・[WPF のライセンス](https://github.com/dotnet/wpf/blob/v10.0.15/LICENSE.TXT)・[WPF の第三者通知](https://github.com/dotnet/wpf/blob/v10.0.15/THIRD-PARTY-NOTICES.TXT)

候補 SBOM 83件、PoC SBOM 327件は CycloneDX 1.6 スキーマで検証した。実際のホスト/ワーカーのリンクマップで Rust 標準ライブラリ、Rust 同梱の GCC 14.2.0 と MinGW-w64 RT v12、SQLite の静的オブジェクトを確認。SQLite の C コンパイルには別途 w64devkit GCC 16.2.0 を使用した。ホストと catalog の Windows GNU 解決グラフと lock 全体の RustSec は指摘0件。Tauri PoC の全 lock の既知警告3件は報告に残し、npm advisory と Windows GNU の対象グラフは指摘0件だった。FFmpeg 9.1 は実際に使った外部8ファイルを照合した。

外部 FFmpeg 9.1 の実物については、再リンクにより GCC 16.2.0、MinGW-w64 14.0.0 と avutil の winpthreads 静的オブジェクトを確認した。GCC と MinGW-w64 の固定ソースアーカイブ、通知、w64devkit のビルド定義を照合した。[FFmpeg の静的ランタイム照合](archive/poc-encoder-native.md)

固定した公式ソースとツールから再構築した FFmpeg も2回とも既存の8つの SHA-256 に一致した。再構築した一式でエンコードし、`--encoder-dir` で既存台帳と PE インポートを、`--ffmpeg-source-archive` で対応ソースの SHA-256 と通知を照合した。[再構築の手順と実測](archive/poc-encoder.md#再現コマンド)
