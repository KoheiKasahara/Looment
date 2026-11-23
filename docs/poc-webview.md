# P0-A: Tauri／WebView2 プライバシー PoC

対象は [Issue #1](https://github.com/KoheiKasahara/Momentia/issues/1) と [技術決定](architecture-decision.md) の Q01／Q14。アプリは1ウィンドウで、バックエンドに固定した合成 PNG 1枚を表示する。

## 構成と版

| 区分 | 固定版 | 許諾の確認 |
| --- | --- | --- |
| Rust / Cargo | 1.100.0、`rust-toolchain.toml`、`Cargo.lock` | 開発ツール。Rust 本体は MIT または Apache-2.0 |
| Rust 直接依存 | `tauri 2.12.7`、`tauri-build 2.7.6`、`webview2-com 0.39.1`、`windows 0.62.2`、`tempfile 3.27.0`、`base64 0.22.1` | 各 crate の manifest で MIT または Apache-2.0 の選択式、`webview2-com` は MIT。Windows API バインディングのライセンスと Microsoft の実行バイナリの条件は別 |
| フロントエンド | Node 24.19.0 / npm 11.17.0、React / React DOM 19.3.1、Tauri JS API 2.12.5、TypeScript 6.0.3、Vite 8.3.8、`package-lock.json` | React と Vite は MIT、TypeScript は Apache-2.0、Tauri JS API は MIT または Apache-2.0 |
| WebView2 | 検証機の Evergreen Runtime 157.0.4341.60 | Microsoft の別条件。Runtime とインストーラーはこのリポジトリに置かず、Evergreen の自動サービス更新は OS／Edge Update の境界 |
| Windows GNU 用 loader | `webview2-com-sys 0.39.1` が含む x64 `WebView2Loader.dll` | Rust ラッパーの MIT と、Microsoft WebView2 SDK の再配布条件を区別。DLL をリポジトリや配布物に含めていない |

採用日（2026-11-23）に [Tauri の公開 advisory 一覧](https://github.com/tauri-apps/tauri/security/advisories) を照合した。2.12.7 は [IPC channel の修正版下限 2.11.6](https://github.com/tauri-apps/tauri/security/advisories/GHSA-w28w-mhc8-qvjv) と [origin 判定の修正版下限 2.11.1](https://github.com/tauri-apps/tauri/security/advisories/GHSA-7gmj-67g7-phm9) を満たす。`npm audit` の検出は0件。`cargo-audit 0.23.0` は Cargo.lock 424パッケージを照合し、脆弱性のエラー0件、警告3件。Windows でも選択される `chrono` は [保守停止](https://rustsec.org/advisories/RUSTSEC-2026-0543)。[`glib` の unsound 警告](https://rustsec.org/advisories/RUSTSEC-2024-0429) と [`proc-macro-error` の保守停止](https://rustsec.org/advisories/RUSTSEC-2024-0370) は Windows GNU の解決グラフに含まれない。配布前に Windows 向け依存と実際に梱包するバイナリを再照合する。

Windows で解決される推移依存には MPL-2.0（`cssparser`、`cssparser-macros`、`dtoa-short`、`option-ext`、`selectors`）や Unicode-3.0 が含まれる。Windows の依存を `cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-gnu` で確認した。配布物の SBOM、ライセンス本文、NOTICE、各義務の最終確認は配布ゲートの [Issue #10](https://github.com/KoheiKasahara/Momentia/issues/10) で扱う。[Microsoft WebView2 Runtime 配布](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution)

## 境界

- WebView2 環境の生成前に `ICoreWebView2EnvironmentOptions3::SetIsCustomCrashReportingEnabled(true)` を設定し、同じ COM インターフェースで読み返す。Tauri 2.12.7 の `with_environment` へ渡し、ウィンドウの環境が渡した環境と同一であることを確認する。同一の環境を使えない場合は終了する。WebView2 のローカルダンプは生成され得る。[Microsoft の custom crash API](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2environmentoptions3)、[Tauri 2.12.7 API](https://docs.rs/tauri/2.12.7/x86_64-pc-windows-msvc/tauri/webview/struct.WebviewWindowBuilder.html)
- 非表示のウィンドウで制御を初期化し、WebView2 の SmartScreen 設定を無効化して読み返した後に、パッケージ済みページを表示する。許可するトップレベルナビゲーションは `https://tauri.localhost/` と `/index.html` のみ。起動時の `about:blank` は設定適用前の空画面に使う。別窓生成と OS の外部 URI 起動を拒否し、CSP はローカルの JS/CSS、画像の `data:`、Tauri のローカル IPC スキームに限る。公開ポート、リモート HTML、外部フォント、アプリ更新機能は設けない。[Microsoft WebView2 プライバシー](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/data-privacy)
- `AppManifest::commands` と `preview` ウィンドウ専用の local capability は `preview` だけを許可する。shell／HTTP／fs のプラグイン、Tauri core の既定 permission、asset protocol は設定しない。
- UI は固定 ID だけを送る。Rust はプロセスが作った合成素材用ディレクトリをハンドルで保持し、固定ファイルを再解析ポイントを辿らない設定で読み取り専用オープンする。同じハンドルで属性・最終パス・リンク数・サイズを確認し、組み込み合成素材と同一のバイト列だけを返す。UI へパスやファイル名を返さない。実写真、特徴量、HDD・Drive のスキャンはこの PoC の対象外。
- Windows Error Reporting、OS 診断／Defender、WebView2 の必要診断と更新、Google Drive 同期はそれぞれ別の管理境界。アプリ内 SmartScreen 設定は OS の Defender 設定に作用しない。実際のオンライン専用 Drive 素材はファイルを開く操作自体がダウンロードにつながり得る。[Microsoft WER](https://learn.microsoft.com/en-us/windows/win32/wer/about-wer)、[Drive のストリーミングとミラーリング](https://support.google.com/drive/answer/13401938)

## ビルドと実行

PowerShell でリポジトリ直下から実行する。依存取得には通信が必要。Windows 11 x64、WebView2 Evergreen と Visual Studio Build Tools の C++／Windows SDK が導入済みの環境では、MSVC を標準の再現経路とする。下記手順は配布用インストーラーを生成しない。

```powershell
Set-Location pocs/webview
npm.cmd ci
npm.cmd run build
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo build --locked --manifest-path src-tauri/Cargo.toml
& .\src-tauri\target\debug\momentia-webview-poc.exe
```

MSVC が未導入なら、検証時と同様に x64 GNU ホストツールチェーンを選べる。GNU の `windres.exe` を現在のシェルの PATH に通し、Rust 同梱の GNU リンクライブラリを使う。起動・テストの PATH に、Cargo キャッシュの `webview2-com-sys-0.39.1\x64` ディレクトリも加える。Loader DLL の版は Cargo.lock から解決される。

```powershell
rustup toolchain install 1.100.0-x86_64-pc-windows-gnu --profile minimal
$env:RUSTFLAGS = '-C link-self-contained=yes'
cargo +1.100.0-x86_64-pc-windows-gnu test --locked --manifest-path src-tauri/Cargo.toml
cargo +1.100.0-x86_64-pc-windows-gnu build --locked --manifest-path src-tauri/Cargo.toml
```

合成 PNG とアイコンは `node tools/generate-fixture.mjs` で再生成できる。通常の起動後は「プレビューを開く」で表示する。`--self-check` では、固定 ID のコマンド呼び出しから PNG デコードまでを実行し、禁止 ID、必須引数の欠落、未登録 IPC、未許可の core コマンド、外部 fetch の CSP 拒否、外部トップレベルナビゲーションの拒否を確認すると、ウィンドウのタイトルが `Momentia check passed` に変わる。

`--self-check-offline` はテスト時に WebView2 の HTTP(S) プロキシをローカルの未使用ポートに向け、名前解決を制限する。端末全体をオフラインにした試験は別途行う。`--self-check-crash` はプレビュー完了後に CDP の `Page.crash` で合成素材を保持しているレンダラーをクラッシュさせる。`--observe` では既定の粒度で WebView2 の NetLog を採取し、一時フォルダーを標準エラー出力に表示する。このフラグの試行はフォルダーを保持するため、記録後に対象がその試行専用であることを確認して削除する。ダンプや NetLog の原本は共有しない。[WebView2 の試験用ブラウザーフラグ](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/webview-features-flags)、[CDP Page API](https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-crash)

## 検証結果

Windows 11 Home x64、OS ビルド 26300、WebView2 Runtime 157.0.4341.60。通常状態、WebView2 の外部 HTTP(S) 制限、レンダラー異常終了の順に検証する。

| 試験 | 結果 |
| --- | --- |
| 依存取得済みの Windows ビルド | `npm ci --offline`、TypeScript／Vite ビルド、Rust GNU の `cargo test --offline --locked` と `cargo build --offline --locked` が成功。WebView2 Runtime は実機にインストール済み |
| Rust 単体試験 | 4件成功。固定 ID 以外、外部 URL・ファイル URL へのトップレベル遷移、外部合成素材への hard link、root とファイル位置の NTFS junction を拒否 |
| WebView2 通常試行 | ローカル IPC から 96×64 PNG デコードまで成功。禁止 ID／必須項目不足／未登録 IPC／未許可 core IPC／外部 fetch／外部トップレベル遷移の拒否を確認 |
| WebView2 の HTTP(S) 制限下 | ポート9に待受がないことを確認し、同じプレビューと拒否試験が成功。NetLog の TLS 接続・socket 送信イベントは0件 |
| WebView2 レンダラー強制クラッシュ | プレビュー後に `ProcessFailedKind=RenderProcessExited` を確認。Crashpad のローカル `.dmp` が1件生成された |

### 通信の観測

`Win32_Process` の親子関係から Momentia と、その WebView2 browser／renderer／GPU／utility／crashpad-handler の PID を分類した。同時に `netstat -ano` の TCP 行とローカル UDP エンドポイントを照合した。WebView2 のブラウザープロセスには `--observe` で NetLog を採取した。WER、Defender、Edge Update、Drive のプロセス名は別枠で検索した。Drive 素材を開く試験は行っていない。

| 試行 | 観測時間 / スナップショット | Momentia・WebView2 のスナップショット | WebView2 NetLog |
| --- | --- | --- | --- |
| 通常 | 22.48秒 / 31回 | TCP 接続と UDP エンドポイントの該当行0件 | 外部 HTTPS GET の開始3件、`SOCKET_BYTES_SENT` 12イベント |
| HTTP(S) 制限 | 14.94秒 / 33回 | 同0件 | 外部 HTTPS GET の開始3件、`SOCKET_BYTES_SENT` 0イベント |
| レンダラー強制クラッシュ | 14.72秒 / 33回 | 同0件 | 外部 HTTPS GET の開始3件、`SOCKET_BYTES_SENT` 9イベント、`QUIC_SESSION` 2イベント |

GET の開始は成功を意味しない。各試行で予約ドメイン `invalid.invalid` のリクエスト開始は記録されていない。NetLog の外部リクエストは WebView2 のネットワーク層の観測であり、各イベントをアプリのページや Crashpad の個別プロセスに割り当てる証拠は得ていない。パケットの PID 別連続観測を試みたが、端末の非管理者トークンでは PktMon がアクセス拒否を返した。このため短命接続、別プロセスの通信、TLS 内のメディア・パス・ダンプの有無はスナップショットおよび NetLog からは判定できない。機微な特徴量はこの PoC に含めていない。生のログとダンプは共有しない。

Issue #1 の採用判定には、外部接続を許可した隔離端末での PID 別 TCP／UDP 連続観測、ダンプ送信の有無の判定、Momentia 本体の強制クラッシュと WER の確認、端末をオフラインにした状態での再試験が必要。現時点の採用判定は未完了。条件を満たせない場合は、個人写真を扱う前に WPF を再評価する。
