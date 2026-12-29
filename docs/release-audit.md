# 配布前監査（SBOM・第三者表示・ネイティブコード）

`tools/release/collect.py` は、固定したソースと、同じリビジョンでビルドした配布物から、SBOM・第三者表示・脆弱性監査・ネイティブコードの記録をローカルに作ります。何もアップロードせず、結果は `tools/release/out/<レポート名>/` に保存します。配布 ZIP は、この結果を使って `tools/release/Package.ps1` が作ります（[公開リリース手順](release.md)）。

Looment 本体のライセンスは MIT（ルートの [`LICENSE`](../LICENSE)、Copyright (c) 2026 kasa）です。

## 準備

- Python 3.14（標準ライブラリだけを使います）、Git、Rust 1.100.0（`x86_64-pc-windows-gnu`）、固定した `Cargo.lock` に対応するローカルの Cargo キャッシュ
- 配布物を監査する場合は、`tools/dev/Build.ps1 -LinkMaps` で作ったビルド（`app/`、`artifact-manifest.json`、2 本の `.map`）
- Rust 1.100.0 の GNU 向けリリースが使う GCC 14.2.0 と MinGW-w64 RT v12 の通知を置いたフォルダー（`--gnu-notice-dir`）。GCC の `COPYING3` と `COPYING.RUNTIME` はそれぞれ `GCC-COPYING3`・`GCC-COPYING.RUNTIME` という名前で、MinGW の通知は元のファイル名（`COPYING.MinGW-w64-runtime.txt`）で置きます。[Rust のビルド設定](https://github.com/rust-lang/rust/blob/1.100.0/src/ci/scripts/install-mingw.sh)・[GCC GPL 本文](https://raw.githubusercontent.com/gcc-mirror/gcc/releases/gcc-14.2.0/COPYING3)・[GCC Runtime Library Exception](https://raw.githubusercontent.com/gcc-mirror/gcc/releases/gcc-14.2.0/COPYING.RUNTIME)・[MinGW-w64 runtime の通知](https://raw.githubusercontent.com/mingw-w64/mingw-w64/v12.0.0/COPYING.MinGW-w64-runtime/COPYING.MinGW-w64-runtime.txt)
- RustSec で監査する場合は、`cargo-audit` と公式 advisory DB のローカルのスナップショット、または事前に `cargo deny fetch db` を済ませた `cargo-deny`

## 実行

ソースだけを監査する場合（候補の一覧を作る）：

```powershell
py -3.14 tools/release/collect.py --toolchain 1.100.0-x86_64-pc-windows-gnu --report windows-source
```

`--manifest` を省くと `crates/*/Cargo.toml` のすべてが対象になります。配布物の監査に使う引数の全体は [公開リリース手順](release.md#手順) の手順 3 を参照してください。

| 引数 | 内容 |
| --- | --- |
| `--manifest <Cargo.toml>` | 配布する実行ファイルのクレート。配布では `crates/catalog`（ワーカー）と `crates/desktop-host`（ホスト）を指定する |
| `--dotnet-project <csproj>` | NuGet の `packages.lock.json` と、ランタイムの構成（`runtimeconfig.json`）を記録する |
| `--dotnet-runtime <dotnet.exe>` | 記録する .NET ランタイムを、検証済みのこの `dotnet.exe` の版に限る |
| `--artifact-dir` ／ `--artifact-manifest` | 配布するファイルを置いたフォルダーと、その一覧（`Build.ps1` が作る）。一覧にないファイルや再解析ポイントがあれば止まる |
| `--gnu-link-map` | `Build.ps1 -LinkMaps` が作った 2 本の `.map`。記録済みの SHA-256 と照合し、静的に取り込まれた Rust 標準ライブラリ・libgcc・MinGW CRT・SQLite のアーカイブとメンバー数を記録する |
| `--gnu-notice-dir` | 上の通知のフォルダー。リンクマップで確認したランタイムを SBOM に静的リンクとして加え、通知を集める |
| `--cargo-audit` ＋ `--advisory-db` ／ `--cargo-deny` | RustSec の監査。固定した lock 全体と、Windows ターゲットで dev 依存を除いたグラフをそれぞれ報告する。オフラインでは crates.io の yank は照会しない |
| `--encoder-dir` ／ `--ffmpeg-source-archive` | 同梱する FFmpeg の 8 ファイルを台帳と照合し、PE のインポートを記録する。対応ソースの SHA-256 を照合し、`COPYING.LGPLv2.1`・`LICENSE.md`・`CREDITS` を取り出す |
| `--encoder-nm` | FFmpeg のデバッグ用の `ffmpeg_g.exe`・`ffprobe_g.exe` があるときに、同じ系統の GNU `nm.exe` で静的な定義を調べる |
| `--report` | レポートのフォルダー名（英数字・`-`・`_`。既定は UTC の日時） |

## 作られる記録

- **`candidate.cdx.json`**：CycloneDX 1.6 の SBOM。Cargo の Windows 向けの解決グラフから、実行時・ビルド時・proc macro・テストの依存を manifest ごとに記録します。[CycloneDX](https://cyclonedx.org/specification/overview/)
- **`THIRD_PARTY_NOTICES.*.txt` と `*.notice-index.json`**：取得元ごとの SPDX 宣言と、集めた LICENSE・NOTICE・COPYING などの一覧。本文の原バイトは SHA-256 の名前で `licenses/` に保存します。本文が見つからないもの、複数の条件があるもの、ネイティブコード、配布物に固有の通知は「レビュー待ち」として残り、残っている間は `Package.ps1` が止まります。
- **`evidence.json`**：リビジョン、ターゲット、lock の SHA-256、監査ツールと結果、SQLite の source ID と amalgamation のハッシュ、配布ファイルの SHA-256 と PE のインポート。

確認の考え方は次のとおりです。

- PE の通常・遅延インポートは、OS が提供する DLL と同梱する DLL を調べる出発点です。静的リンクは、最終バイナリのリンクマップとリンカーの入力の版・ハッシュで確かめます。Rust 標準ライブラリ、GCC/libgcc、MinGW-w64 CRT は、クレートの依存表とは別に確認します。[PE 形式](https://learn.microsoft.com/en-us/windows/win32/debug/pe-format)・[Rust のライセンス](https://rust-lang.org/policies/licenses/)・[GCC Runtime Library Exception](https://www.gnu.org/licenses/gcc-exception.html)・[MinGW-w64 のライセンス](https://www.mingw-w64.org/getting-started/license/)
- SQLite の public domain の表示は、同梱される `sqlite3.c` そのものから集めます。Rust のラッパー（`rusqlite`・`libsqlite3-sys`）のライセンスは別に集めます。[SQLite の著作権](https://sqlite.org/copyright.html)
- WPF の `runtimeconfig.json` で、外部のフレームワーク（Microsoft.NETCore.App と Microsoft.WindowsDesktop.App）を参照していることを確かめます。.NET ランタイムは同梱しません。[.NET の配布形態](https://learn.microsoft.com/en-us/dotnet/core/deploying/)
- 記録にはローカルのパスが含まれる場合があります（リンクマップ、`build.json` など）。公開する前に中身を確認し、私的な写真・個人のパス・実データ由来のログは使わないでください。

## .NET ランタイムの最低版

WPF は `RuntimeFrameworkVersion` を 10.0.16、`RollForward` を `LatestPatch` にしており、10.0.16 以降の 10.0 系パッチで動きます。10.0.12 の WindowsDesktop x64 は CVE-2026-70174 の対象で 10.0.13 で修正され、Core x64 の CVE-2026-70197 は 10.0.14 で修正されました。10.0.16 は Windows 向け .NET Core にも適用される 2026 年 12 月のセキュリティ修正を含むため、Core と Windows Desktop の最低版を揃えています。[2026 年 12 月のリリースノート](https://github.com/dotnet/core/blob/main/release-notes/10.0/10.0.16/10.0.16.md)[WindowsDesktop の通知](https://github.com/dotnet/announcements/issues/456)・[Core の通知](https://github.com/dotnet/announcements/issues/493)・[.NET 10 の CVE 一覧](https://github.com/dotnet/core/blob/main/release-notes/10.0/cve.md)・[2026 年 11 月の通知](https://github.com/dotnet/announcements/issues/498)

ランタイムのインストーラーや ZIP を検証に使う場合は、公式のリリースメタデータの SHA-512 と Microsoft の Authenticode 署名を確かめてください。[公式リリースメタデータ](https://builds.dotnet.microsoft.com/dotnet/release-metadata/10.0/releases.json)

## FFmpeg

同梱する FFmpeg の来歴（ソースとツールチェーンの SHA-256、ビルドの設定、再現ビルド）、静的に入るランタイムの通知、対応ソースの扱いは [エンコーダー](encoder.md) にまとめています。リリースのたびに [FFmpeg のセキュリティ情報](https://ffmpeg.org/security.html) を確認し、該当する未修正の重大な問題があれば配布を止めます。

## GitHub Actions での継続監査

**Dependency review** は main 向けの全 PR で、GitHub が生成したマージコミットとその第 1 親（PR のベース）の差分を調べます。Cargo の manifest・lock、WPF の project・lock、エンコーダーの台帳・レシピ・パッケージ手順などの変更に応じて、下表の該当する検査を実行します。監査スクリプトやワークフローの変更時は全対象です。検査対象に差分がない PR にも成功結果を返します。差分取得エラーは未判定として失敗します。

**Release dependency audit** は毎週月曜 12:17 JST と `Dependency audit` の手動実行時に、同じソースをその時点の外部情報と照合します。Actions の実行サマリーに対象と結果が残ります。

| 対象 | 結果の読み方 |
| --- | --- |
| Rust のホストとワーカー | RustSec の公式 Windows 版 cargo-audit 0.23.0 を SHA-256 で固定し、毎回 advisory DB を取得。配布対象 2 本の Cargo.lock 全体を `collect.py` と同じ関数で検査し、DB のコミット・指摘 ID・警告を表示します。PR ではそのほかに追加・変更されたクレートの lock も調べます。全ターゲットと dev 依存を含み、yank は照会しません。Windows GNU での出荷グラフに含まれるかは配布前の cargo-deny とリンクマップで確認します。[cargo-audit リリース](https://github.com/RustSec/rustsec/releases/tag/cargo-audit/v0.23.0) |
| WPF と受入テスト | 両方の packages.lock.json の全フレームワークからプロジェクト参照を除き、直接・推移パッケージの確定した名前と版を OSV の NuGet エコシステムで照合します。現在の外部パッケージは 0 件です。[OSV API](https://google.github.io/osv.dev/post-v1-querybatch/) |
| 外部の .NET ランタイム | csproj の最低版と LatestPatch を読み、同じ系列の Core と WindowsDesktop の公開版を確認します。それより新しい security リリースがあれば要確認です。Microsoft の security フラグは SDK や ASP.NET なども含むので、CVE の対象製品・OS・修正版を確認します。利用者の PC のインストール状況は計測しません。[Microsoft のメタデータ](https://builds.dotnet.microsoft.com/dotnet/release-metadata/10.0/releases.json) |
| FFmpeg | 配布監査が固定するソースコミットを OSV に問い合わせます。0 件は OSV が対応付けた指摘の件数です。main と手動のメディア検証では、BGM 版 8 ファイルの構成・SHA-256・x64 PE のインポート、対応ソースの SHA-256 と通知 3 件を `ffmpeg-files` で確認します。リリース時には上流の修正、使用するデコーダー・フィルター、静的ランタイムの通知も確認します。SQLite の amalgamation・GNU ランタイム・Windows Media Foundation も、ロックファイルとは別の確認対象です。[FFmpeg Security](https://ffmpeg.org/security.html) |

PR と定期監査で同じ判定を使います。検査対象内の既知の脆弱性、または最低ランタイムの要確認で終了コード 2、監査不能で 1 を返します。RustSec の情報警告はサマリーに残します。PR で `Dependency review` を必須にすると、脆弱性のある版を修正するか、監査サービスが復旧して再実行が成功するまでマージは保留されます。定期監査は PR の必須チェックに指定しません。

GitHub 公式の Dependency Review Action は公開リポジトリで利用できます。Dependency graph の有効化が必要で、対応する manifest に限られるため、ここでは Git と配布時の監査入力から PR を検査します。[Dependency Review Action v5](https://github.com/actions/dependency-review-action/tree/v5.0.0)・[GitHub が認識するファイル](https://docs.github.com/en/code-security/reference/supply-chain-security/dependency-graph-supported-package-ecosystems)

Dependabot は公開リポジトリで使える GitHub Actions の版更新を月次で提案します。フル SHA とタグのコメントを一緒に更新するための設定です。Cargo の複数 lock はリリース手順で同期させます。CodeQL は公開リポジトリで C# と Rust のソースを解析できますが、今回のロックファイル・ランタイム・FFmpeg 監査とは対象が異なるため導入を見送りました。[Dependabot の対応範囲](https://docs.github.com/en/code-security/reference/supply-chain-security/supported-ecosystems-and-repositories)・[CodeQL の対応言語とビルド方式](https://docs.github.com/en/code-security/concepts/code-scanning/codeql/codeql-for-compiled-languages)
