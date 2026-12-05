# テストと検証

Looment のテストは、すべて生成した合成素材で行います。私的な写真をテストに使ったり、リポジトリ・Issue・CI に載せたりしないでください。テストは `%LOCALAPPDATA%` に GUID 付きの専用フォルダーを作り、通常版のデータ（[データの保存場所](architecture.md#データの保存場所)）には触れません。

## GitHub Actions

| 実行のきっかけ | 検査 |
| --- | --- |
| `main` 向け PR（文書だけの変更も対象） | PR の仮マージコミットで下記の Windows 3 ジョブを並列実行。別の `Dependency review` で配布依存の変更を確認。PR の更新時は古い実行をキャンセル |
| `main` への push | 反映されたコミットで Windows 3 ジョブ、Rust・WPF 通信部分のカバレッジ、検証済み FFmpeg による MP4 書き出し |
| 毎週月曜 12:17 JST（03:17 UTC） | 既定ブランチの配布依存を最新のアドバイザリと照合。依存の変更がなくても実行 |
| Actions → Run workflow | **Looment CI** は選択した ref で main と同じテスト・計測・書き出しを実行。**Dependency audit** は全対象を監査 |

PR の **Checks** から各ジョブに移動できます。**Actions → 対象の実行 → Summary** の「Windows CI」には、WPF・Rust・ホスト結合の成否、検査の内訳、セットアップを含むジョブの所要時間が並びます。検査名をクリックすると、そのジョブのログを開けます。`main` へのマージには、最新の `main` を取り込んだ PR で、GitHub Actions の **`Windows CI`**（desktop・rust・host の全成功が必要）と **`Dependency review`** が通ることが必要です。文書だけを変更した PR にも両方の結果が付きます。fork を含む PR は `pull_request` で実行し、リポジトリの読み取り権限だけを使用します。[基本 CI](../.github/workflows/ci.yml)・[依存監査](../.github/workflows/audit.yml)

- **Windows / desktop** は Python でリリースツールと全プロトコル例を検査し、空の NuGet ソースと両プロジェクトの lock を使って WPF とテストハーネスを Release ビルドします。`--protocol` は製品の C# のシリアライザ・応答の検証・改行フレームの読み取りをウィンドウを開かずに実行します。
- **Windows / rust** は 8 クレートそれぞれで `cargo fmt --check`・`cargo test`・`cargo build` を実行します。ホストのテストは C# と同じ全例の要求を Rust 側で検証し、不正要求とサイズ超過の拒否も検査します。通常の Rust テスト結果には、実行条件のある `#[ignore]` の件数も表示します。
- **Windows / host** は専用 GUID の合成試験用ホストとワーカーをビルドし、`windows_host.py` から標準入出力で通信します。NTFS と実 SQLite を使い、索引・選別・編集・再起動後の状態まで確認します。
- **Verified FFmpeg / synthetic MP4** は固定した FFmpeg 9.1 と w64devkit から BGM 構成を再ビルドします。既存の配布監査で入力と出力 8 ファイルの SHA-256、x64 PE のインポート表、対応ソースの通知 3 件を確認します。続いてレンダラーで動画・ズーム・BGM・区切りスライドの 4 件、通常版と同じ構成の隔離ホストで初回の BGM 付き書き出しを検査します。Windows Server の Media Foundation と H.264/AAC MFT が必要です。[ビルド入力と台帳](encoder.md)

ランナーは GitHub-hosted の `windows-2025` x64 です。Rust 1.100.0 GNU、w64devkit 2.11.0、.NET SDK 10.0.404（Desktop Runtime 10.0.15）、Python 3.14.7 を指定しています。ランナーの作業ドライブの形式に依存しないよう、ネイティブ実行ファイルと一時素材は固定 NTFS 上に作ります。Cargo は manifest ごとの `fetch --locked` 後に `--locked --offline` を使います。キャッシュするのは取得したクレート、索引、ハッシュ照合する GNU ツールチェーンのアーカイブです。ジョブ間でビルド済みアプリやテスト用のカタログは共有しません。[ランナーの構成](https://github.com/actions/runner-images/blob/main/images/windows/Windows2025-Readme.md)・[作業ドライブの変更](https://github.com/actions/runner-images/issues/15315)・[.NET の公式リリース記録](https://builds.dotnet.microsoft.com/dotnet/release-metadata/10.0/releases.json)・[Cargo の依存取得](https://doc.rust-lang.org/cargo/commands/cargo-fetch.html)

### カバレッジと監査結果

main と手動実行の **Rust function coverage (Windows GNU)** は、配布と同じ GNU ターゲットのデバッグ用テストバイナリを通常実行と GDB で実行し、テストごとの結果が一致することを確認します。分母は選んだ製品コードのうち、そのバイナリのデバッグ情報から識別できる関数の入口です。Rust 1.100.0 の Windows GNU 配布には LLVM の profiler runtime がないため、固定した w64devkit 同梱の GNU nm・addr2line・GDB を使います。[Rust の計測条件](https://doc.rust-lang.org/rustc/instrument-coverage.html)・[cargo-llvm-cov の Windows 対応範囲](https://github.com/taiki-e/cargo-llvm-cov#windows)・[GDB のブレークポイント](https://sourceware.org/gdb/current/onlinedocs/gdb.html/Breakpoints.html)

対象ごとの到達数・分母・割合は実行の Summary で確認できます。関数別の内訳が必要なときだけ、**Looment CI → Run workflow** で `save_coverage` をオンにします。**Artifacts → windows-gnu-coverage** に保存するのは 1 MiB 以下の詳細 JSON 1 件で、保持期間は 1 日です。MP4、FFmpeg、実行ファイル、生の計測ログはランナーの終了とともに破棄します。

| Rust の初回ローカル基準値（2026-11-29） | テスト成功数 | 到達した関数の入口 |
| --- | ---: | ---: |
| `frames/src`（フレーム構成） | 16 | 32/41（78.0%） |
| `selection/src`（合成素材の選別） | 10 | 143/180（79.4%） |
| `desktop-host/src/protocol.rs`（通信契約） | 2 | 33/47（70.2%） |

**Windows / desktop** では Microsoft の dotnet-coverage 18.12.0 を使い、同じ `--protocol` 実行で WPF 製品 DLL の `Protocol.cs` に到達した行を集計します。初回のローカル値は **81/86 行（94.19%）** でした。生の Cobertura XML は一時フォルダーだけに置きます。[dotnet-coverage の Windows x64 対応](https://learn.microsoft.com/en-us/dotnet/core/additional-tools/dotnet-coverage)・[採用したツール版](https://www.nuget.org/packages/dotnet-coverage/18.12.0)

どちらも基準値を継続して記録し、合格率の下限は設定しません。範囲外には、未リンクの Rust 関数・インライン展開のみの関数、別プロセスのワーカー、SQLite や OS・コーデック内部、FFmpeg、WPF の画面操作があります。これらを通る結合テストの合否は、カバレッジと別に Summary で確認します。

**Dependency review** と **Release dependency audit** の Summary には、検査対象、RustSec DB のリビジョン、指摘や確認が必要なランタイムの版を記録します。PR では変更のある対象で指摘・要確認があると失敗し、外部サービスのエラーや差分取得失敗は監査未完了として区別します。定期実行で指摘が出た場合は配布への影響を確認します。各サービスの対象外や、配布前に行う SBOM・ライセンス・バイナリ監査は[配布前監査](release-audit.md#github-actions-での継続監査)を参照してください。

手動実行と定期実行はワークフローが既定ブランチに入ってから利用できます。公開リポジトリで 60 日間活動がない場合、GitHub は定期実行を無効にします。その場合は Actions で **Dependency audit** を再有効化し、手動実行で最新の結果を確認できます。[GitHub の実行条件](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#schedule)

### ローカルで同じ検査を実行する

下記「準備」の GNU 環境変数を設定し、失敗したジョブと同じ入口を実行します。CI サマリーには失敗した段階と件数を残し、ローカル実行ではコンパイラーやテストの詳細も表示します。

導入時の Windows x64 での実測は、WPF のビルドと契約検査が 1 分 23 秒、空の Cargo キャッシュからの Rust 全 8 クレートが 15 分 41 秒、実ホスト・ワーカーが 6 分 35 秒でした。FFmpeg の再ビルドと照合は 9 分 24 秒、検証済み一式を使った MP4 テストは 7 分 14 秒でした。ジョブは一部並列で測定しています。GitHub-hosted runner での所要時間は初回実行の Summary で確認してください。

```powershell
py -3.14 tools/release/check.py --ci-suite desktop
py -3.14 tools/release/check.py --ci-suite rust --toolchain 1.100.0-x86_64-pc-windows-gnu --step-timeout 900
py -3.14 tools/release/check.py --ci-suite host --toolchain 1.100.0-x86_64-pc-windows-gnu --step-timeout 900
py -3.14 tools/release/check.py --ci-suite media --toolchain 1.100.0-x86_64-pc-windows-gnu --encoder-directory out/encoder --step-timeout 900
```

Rust の計測は w64devkit 2.11.0 の `bin` を PATH の先頭に置いて `py -3.14 -B tools/ci/coverage.py` で再現できます。WPF の計測も行う場合は、次のとおりテストツールを専用フォルダーに導入します。

```powershell
dotnet tool install dotnet-coverage --tool-path out/ci-tools --version 18.12.0 --allow-roll-forward
py -3.14 tools/release/check.py --ci-suite desktop --dotnet-coverage out/ci-tools/dotnet-coverage.exe
```

Windows 11 の実ウィンドウ、キーボード入力、システムのファイルダイアログ、WPF MediaPlayer での再生、Store の HEIF/HEVC 拡張、配布 ZIP からの初回起動は、対応するコーデックを導入した操作可能な Windows 11 デスクトップで確認します。既存の `check.py` の既定動作と、下記「WPF の受入テスト」「MP4 の書き出し」、[配布 ZIP の受入手順](release.md#リリースごとの確認) を使用してください。

## 準備

- Windows 11 x64 の、操作できるデスクトップセッション（WPF のテストは実際のウィンドウを開きます）
- PowerShell 7.2 以降、Git、Python 3.14（標準ライブラリだけを使います）
- .NET 10 SDK と .NET 10 Desktop Runtime x64（10.0.15 以降）
- Rust 1.100.0（`x86_64-pc-windows-gnu`）と MinGW-w64 の `gcc.exe`・`ar.exe`・`dlltool.exe`（w64devkit など）
- 書き出しのテストには、登録済みの FFmpeg 一式（[エンコーダー](encoder.md)）。以下の例では BGM 構成を `out/encoder` に置いています。

Cargo の依存は、接続できるときに `cargo fetch --locked --manifest-path crates/<クレート>/Cargo.toml` で取得しておけば、以降は `--offline` で動きます。NuGet は外部パッケージを使わず、[`tools/dev/NuGet.offline.config`](../tools/dev/NuGet.offline.config) で復元します。

`tools/dev/Build.ps1` は GNU のリンクに必要な環境変数を自分で設定します。`check.py` や `cargo` を直接実行する場合は、同じ PowerShell で先に次を設定します。`gcc.exe` を `PATH` に置くだけでは、Rust 同梱のランタイムを使えず `cannot find -lgcc_eh` でリンクに失敗します。

```powershell
$kit = 'C:\path\to\w64devkit\bin'   # gcc.exe・ar.exe・dlltool.exe のあるフォルダー
$env:PATH = "$kit;$env:PATH"
$env:CC_x86_64_pc_windows_gnu = Join-Path $kit 'gcc.exe'
$env:AR_x86_64_pc_windows_gnu = Join-Path $kit 'ar.exe'
$env:CARGO_ENCODED_RUSTFLAGS = @('-C', 'link-self-contained=yes', '-C', "dlltool=$(Join-Path $kit 'dlltool.exe')") -join [char]0x1f
```

## 通常のチェック（`check.py`）

変更を出す前に、リポジトリのルートで次を実行します。

```powershell
# Rust 全クレート、プロトコル、WPF の実画面、実ホストとワーカー
py -3.14 tools/release/check.py --toolchain 1.100.0-x86_64-pc-windows-gnu

# 同梱する FFmpeg で、BGM 付き MP4・動画素材・ズームと、通常版ホストの初回の書き出しも確かめる
py -3.14 tools/release/check.py --toolchain 1.100.0-x86_64-pc-windows-gnu --encoder-directory out/encoder --step-timeout 600
```

実行する内容は次のとおりです。失敗しても残りのステップを続け、最後に失敗したステップをまとめて表示して終了コード 1 を返します。

1. `tools/release` のスクリプトの単体テストと、[プロトコル](../desktop/protocol/README.md) の全例の検査
2. WPF のテストハーネスを lock どおりに復元・ビルドし、標準の画面、初回ガイド（`--welcome-guide`）、かんたんモード（`--simple-mode`）、バージョン情報（`--about`）を実行
3. `crates/*` の各クレートで `cargo fmt --check`、`cargo test`、`cargo build`
4. 新しい GUID を埋め込んだ合成試験用のホスト（`synthetic-test`）とワーカーを一時フォルダーに入れ、`crates/desktop-host/tests/windows_host.py` で索引・選別・編集・再起動を確かめる
5. `--encoder-directory` を付けた場合は、さらに次の 2 つを実行する
   - レンダラーの `streaming_acceptance`（動画素材の中央の切り出しと音声の除外、写真のズームとパン、つないだ曲の開始位置とくり返し、動く写真の前の区切りスライド）
   - 新しい GUID の個人用テストホストの隣に `encoder\` を置き、`windows_personal_local.py` で手動設定なしの BGM 入り MP4 の書き出しと、複数フォルダーの登録・除外・再登録を確かめる。さらに、2 本のムービーで選択を変え、候補・採用枚数・フォルダーを外したときの固定写真の扱いと、再起動後の選択復元を確かめる

| オプション | 内容 |
| --- | --- |
| `--manifest <Cargo.toml>` | Rust のチェックを指定したクレートに絞る（複数可）。指定すると WPF は `--dotnet-project` を付けたときだけ実行する。ホストの結合テストは `crates/desktop-host` を含むときだけ実行する |
| `--dotnet-project <csproj>` | WPF のチェックを実行する |
| `--toolchain` | 使う Rust ツールチェーン |
| `--jobs` | 並列ジョブ数（1〜8、既定 2） |
| `--step-timeout` | 1 ステップの制限時間（30〜900 秒、既定 180 秒）。初回のビルドが長いときは 600 などにする |

コンパイル済みの依存は `out/pr-check/cargo`（`CARGO_TARGET_DIR` で変更可）に置き、次回以降も使い回します。

## Rust のクレート

各クレートは単独でテストできます。

```powershell
cargo +1.100.0-x86_64-pc-windows-gnu test --offline --locked --manifest-path crates/<クレート>/Cargo.toml
```

| テスト | 実行のしかた | 内容 |
| --- | --- | --- |
| `crates/catalog` の Windows 実行時テスト | 通常（`-- --test-threads=1` を推奨） | ファイル ID、改名、同じ更新時刻のままの書き換え、PNG の再読み込みと破損・旧版キャッシュの再作成、ジャンクション、ハードリンク、長い日本語のパス、ワーカーの時間切れ、バックアップからの復元 |
| `crates/images` の Windows 通常テスト | 通常 | JPEG の縮小デコードと RGB の並び、元の縦横比・回転・ICC 色変換を確認。合成 PNG を WIC に渡すテストでは、縮小できないときの原寸への復帰と、ヘッダーとの寸法不一致の拒否を確認 |
| `crates/images` の `measure_synthetic_workloads` | `--release ... -- --ignored --nocapture` | 合成画像の解析時間とメモリの計測 |
| `crates/renderer` の実書き出しテスト | `LOOMENT_ENCODER_DIRECTORY` を設定して `-- --ignored --test-threads=1` | 下の「MP4 の書き出し」を参照 |
| `crates/selection` の評価プログラム | `run --release --example evaluate` | 合成画像での連写の判定方法の比較（[写真の自動選別](selection.md#評価用のプログラム)） |

通常のテストには、似た構図のまとめ・撮影場所での場面分け・ピンぼけ候補の入れ替え（撮影間隔、低コントラスト、露出、人物優先、手動採用、代替候補なし）・選んだ理由（`selection`）、EXIF の GPS の読み取りと丸め・指定中心切り抜き・ぼかし背景・縦写真 2 枚並べ合成（`images`）、合成したクリック音でのテンポ（90・125・150 BPM）と可変秒数ビート位置・切り替え位置の調整・フレーム単位のタイムライン・複数曲クロスフェード・動画音声ダッキング・簡易波形ピーク計算（`frames`）、個別秒数・切り抜き中心・動画開始位置・元音声編集の永続化と Undo/Redo・選別結果と編集および別アスペクト比を含むプロジェクト複製（`projects`）、画質ごとの出力フィルターとビットレート・ビート同期・縦写真ペア・`PhotoBlur` スライドの計画検証・選択済み写真の一括コピーと非上書き採番・カバー画像 JPEG/PNG 生成（`renderer`）、書き出し中スリープ抑止ガード（`desktop-host`）も含まれます。WPF のテストハーネス（引数なし）は、`beat_cuts`・`music_waveform`・`export_photos`・`export_cover`・選別込み複製の応答、選んだ理由の表示文、雰囲気プリセット、新規プロジェクト既定テンプレートと完了通知設定の永続化、一括コピー・既定テンプレート・ワンクリック別比率複製の画面操作、個別秒数とビートに合わせたプレビューの長さ、複数曲クロスフェードの再生位置を確かめます。ビートに合わせた計画や軽量・高画質で実際に MP4 を書き出す `#[ignore]` のテストはまだありません。[リリースごとの確認](release.md#リリースごとの確認) で配布 ZIP を使って確かめます。

JPEG・HEIC の読み込みを変更するときは、同じ素材と選別設定で旧版・新版を比較します。新規カタログでの所要時間に加え、旧カタログの再読み込み、選んだ写真と順序、拡大画像、書き出した動画のデコード後の画素を確認します。[HEIC 50 枚での比較結果](history.md#9-heic-50-枚の縮小デコード2026-12-01)、[JPEG・PNG・混在素材での比較結果](history.md#10-jpeg-の初回読み込みと既存素材の再読み込み2026-12-01)

## MP4 の書き出し

`crates/renderer` の `#[ignore]` のテストは、実際に FFmpeg で MP4 を作り、ffprobe と全編デコードで検査します。`LOOMENT_ENCODER_DIRECTORY` に登録済みの一式を指定します。BGM・ズーム・動画素材のテストには BGM 構成が必要です。

```powershell
$env:LOOMENT_ENCODER_DIRECTORY = (Resolve-Path out/encoder).Path
# すべての実書き出しテスト
cargo +1.100.0-x86_64-pc-windows-gnu test --offline --locked --release --manifest-path crates/renderer/Cargo.toml -- --ignored --test-threads=1
# 名前で絞る例
cargo +1.100.0-x86_64-pc-windows-gnu test --offline --locked --release --manifest-path crates/renderer/Cargo.toml release_acceptance -- --ignored --test-threads=1 --nocapture
```

| テスト | 内容 |
| --- | --- |
| `streaming_acceptance` の 4 件 | 音声付きの合成動画から中央 1 秒を切り出し、色の順序と元の音声の除外を確かめる。縞模様の写真のズームとパンによる変化を確かめる。周波数の違う 3 曲をつなぎ、開始位置 4 秒からのくり返しと曲の切り替わりを、書き出した音声の周波数で確かめる。ズームする写真の前に区切りスライドを入れ、最初の 1 秒がスライド、続く 1 秒が写真になることを画素で確かめる |
| `release_acceptance_120_slots_survives_unexpected_encoder_exit` | 120 枠の書き出し中に FFmpeg を強制終了し、完成ファイルが公開されないこと、再試行で元のファイルを読まずに派生画像から作り直せること、Windows の WPF `MediaPlayer` で再生できることを確かめる。空き容量 3 GiB 以上が必要 |
| `release_acceptance_simulated_destination_full_does_not_publish` | 出力の転送中に容量不足（`ERROR_DISK_FULL`）を注入し、何も公開されないことと、注入を外した再試行で書き出せることを確かめる |
| そのほか | 縦横の出力と素材の証拠の照合、120 枚を超える写真、取り消し後の作業ファイルの再利用、BGM の書き出しと PCM の再利用、読めない曲の拒否、表示秒数・キャプション・タイトルスライド・区切りスライド・切替、縦写真ペア・`PhotoBlur` 背景・個別秒数・切り抜き中心・複数曲クロスフェード・簡易波形取得（`enhanced_streaming_render_with_pairing_photoblur_focus_and_crossfade`）、ダンプ保存先の検査、同じ内容で別のファイル ID の差し替えの拒否 |

## WPF の受入テスト

`desktop/windows/tests` の `Looment.Desktop.Tests.exe` は、製品と同じ画面を実際に開いて操作します。

```powershell
dotnet restore desktop/windows/tests/Looment.Desktop.Tests.csproj --locked-mode --configfile tools/dev/NuGet.offline.config
dotnet build desktop/windows/tests/Looment.Desktop.Tests.csproj -c Release --no-restore
$test = 'desktop/windows/tests/bin/Release/net10.0-windows'
& "$test/Looment.Desktop.Tests.exe"
```

実ホストを使うモードでは、そのモードに合ったビルドのホストとワーカーを `$test` に置きます（作り方は次の節）。`<encoder>` は登録済みの FFmpeg 一式のフォルダーです。

| 引数 | 必要なホスト | 内容 |
| --- | --- | --- |
| （なし） | なし | 通信の例、ダイアログの方針、フレームの計算、画面の標準操作（「動画を作る」のグリッド／リスト切替や折りたたみ編集バー、最小ウィンドウでの書き出しボタン到達性を含む） |
| `--welcome-guide` ／ `--simple-mode` ／ `--about` | なし | 初回ガイド、かんたんモード、バージョン情報（ブラウザーや既定のアプリは実際には起動しない） |
| `--about-keyboard` | なし | バージョン情報を実際のキー入力で操作する |
| `--host-recovery` ／ `--desktop-mode-boundary` | なし（模擬ホスト） | ホストを 1 回だけ復旧し、元の操作を再送しないこと。解析中のサムネイルの差分表示・ページ移動・完了時の解放。通常版とテスト用ホストの取り違えの拒否 |
| `--host-launch-policy` | 合成試験用 | エラーモードが足りないときのホスト起動の拒否と、正常時の接続 |
| `--host` ／ `--host-export <encoder>` | 合成試験用 | 永続化と連写の入れ替え。書き出しの中止と再試行 |
| `--capture` ／ `--burst-split` ／ `--keyboard` | 合成試験用 | 実ウィンドウでの編集、連写からの分離と Undo、実際のキー入力 |
| `--native-export <encoder>` | 合成試験用 | 最小サイズ（900×620 DIP）のウィンドウでの書き出し、キャンセル、再試行、同名ファイルの保護 |
| `--dialogs <encoder>` | 合成試験用 | Windows 標準のフォルダー選択・保存ダイアログ、保存前の案内、完成した MP4 の場所 |
| `--candidate-host` | 合成試験用（`LOOMENT_SYNTHETIC_TEST_WIDE=1`） | 40 枠を超える採用・不採用の候補ページ |
| `--candidate-scale` | なし | アプリ内の仮想データ 5 万件で一覧のページ移動と仮想化 |
| `--candidate-host-scale` | `catalog-scale-test` | 実 SQLite の 5 万件で候補レビュー（下の「5 万件の索引」） |
| `--local-source-locked` ／ `--local-source-analysis-locked` | 合成試験用 | 許可のないホストでフォルダーの登録と解析が無効になること |
| `--local-source-dialogs <fixture>` | `local-source-test` | フォルダーの登録・取消・再指定・走査 |
| `--source-dialog-mode-probe <fixture>` | `local-source-test` | ダイアログ表示中・表示後のエラーモードの観測 |
| `--local-source-analysis <fixture> <encoder>` | `local-source-test` | 解析の承認・取消・再承認、レビュー、MP4 の作成 |
| `--local-personal-analysis <fixture> <encoder>` | 個人用テスト | 通常版と同じ動作での解析と書き出し |
| `--job-history` | — | `windows_job_history.py` から使う |

`--keyboard`、`--about-keyboard`、`--dialogs` は、次に行う操作をウィンドウのタイトルに表示します。

## 実ホストの結合テスト

`crates/desktop-host/tests/*.py` は、実際のホストとワーカーを起動して通信します。どのテストも、ビルドのたびに新しい GUID を使います。

```powershell
$env:CARGO_TARGET_DIR = Join-Path (Get-Location) 'crates/desktop-host/target'
$env:LOOMENT_SYNTHETIC_TEST_NAMESPACE = [guid]::NewGuid().ToString()
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/catalog/Cargo.toml --bin looment-media-worker
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml --features synthetic-test
$hostExe = Join-Path $env:CARGO_TARGET_DIR 'release/looment-desktop-host.exe'
py -B crates/desktop-host/tests/windows_host.py --host $hostExe --namespace $env:LOOMENT_SYNTHETIC_TEST_NAMESPACE --encoder (Resolve-Path out/encoder).Path
```

| スクリプト | ホストのビルド | 内容 |
| --- | --- | --- |
| `windows_host.py` | `synthetic-test` | 索引、選別、サムネイル、連写の入れ替え、再起動と Undo/Redo、強制終了後の再試行。`--encoder` を付けると書き出し・衝突・取り消し・回復と、BGM（無音構成では `encoder_soundtrack_required` で拒否されること） |
| `windows_burst_split.py` | `synthetic-test`（WIDE なし） | 連写の分離、イベントの上限、版の競合、再起動と再選別、元のファイルの SHA-256 と更新時刻 |
| `windows_candidates.py` | `synthetic-test` + `LOOMENT_SYNTHETIC_TEST_WIDE=1` | 48 枠の採用・不採用ページを保存済みの枠と照合。人物優先をオンにして縮小画像の顔検出を2ページ実行し、次の選び直しで検出済みの写真を再処理しないことを確認する。Windows の顔検出が利用できない環境では通常の選出への継続を確認する |
| `windows_job_history.py` | 旧版と新版の `synthetic-test` | 旧版で保存したジョブを新版で見つけ、中断した書き出しを WPF から再試行（`--old-host`・`--host`・`--desktop-test`・`--encoder`・`--namespace`） |
| `windows_personal_local.py` | 既定 + `LOOMENT_PERSONAL_TEST_NAMESPACE` | 隣の `encoder\` を使った BGM 入り MP4 と複数フォルダーの登録順。再起動直後に保存済みサムネイルと2400×600 px の写真の `detail` が同寸法で表示でき、再走査前の書き出しは `source_unavailable` になること。ファイル ID・長さ・更新時刻を保って原本を書き換えると `photo` と `detail` がともに `preview_unavailable` になること（`--scratch` に新しいフォルダー） |
| `windows_local_source.py` ／ `windows_local_analysis.py` | `local-source-test` | 下の「写真フォルダーの登録と解析」 |
| `windows_index_scale.py` | `catalog-scale-test` | 下の「5 万件の索引」 |

### 写真フォルダーの登録と解析

許可をビルドに組み込むテストです。最初の `locked` は、許可を設定していないシェルでビルドしたホストで実行します。

```powershell
$testRoot = 'C:\path\to\new-empty-folder'   # 固定 NTFS 上の、既存データのない親フォルダー
$fixture = Join-Path $testRoot 'external-fixture'
$grant = Join-Path $testRoot 'scope-proof.json'

# 許可のないホストで、登録と解析が止まることを確かめる
py -B crates/desktop-host/tests/windows_local_source.py locked --host $hostExe
py -B crates/desktop-host/tests/windows_local_analysis.py locked --host $hostExe

# 合成フォルダーと許可を生成し、許可を組み込んだホストをビルドして試す
py -B crates/desktop-host/tests/windows_local_source.py seed --container $fixture --grant $grant
$env:LOOMENT_SYNTHETIC_TEST_NAMESPACE = [guid]::NewGuid().ToString()
$env:LOOMENT_LOCAL_SOURCE_TEST_SCOPE_JSON = Get-Content -Raw -Encoding utf8 -LiteralPath $grant
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml --features local-source-test
py -B crates/desktop-host/tests/windows_local_source.py run --host $hostExe --namespace $env:LOOMENT_SYNTHETIC_TEST_NAMESPACE --container $fixture
```

`windows_local_source.py` は、Unicode と複数階層の合成 72 件で、確認 ID の再利用と別のフォルダーの拒否、フォルダーの移動と再指定、再走査を確かめ、画像の中身に由来する記録ができていないことを確認します。

解析の試験は、新しいテストフォルダーと GUID で `windows_local_analysis.py seed` を実行し（SHA-256 付きの JPEG・PNG と未対応の HEIC を生成します）、同じ手順でホストをビルドし直してから実行します。

```powershell
py -B crates/desktop-host/tests/windows_local_analysis.py run --host $hostExe --namespace $env:LOOMENT_SYNTHETIC_TEST_NAMESPACE --container $fixture --encoder (Resolve-Path out/encoder).Path
```

メタデータの走査から承認した解析、サムネイル、完全一致のバイト比較、固定と再選別、1080p の MP4 の全編デコードまでを確かめます。同じファイル ID・長さ・更新時刻のまま内容を変えると、古い計画が書き出しを止めることも確かめます。WPF から同じ流れを試すには、生成した `external-fixture` で `--local-source-dialogs` や `--local-source-analysis` を使います。

### 5 万件の索引

固定 NTFS 上の隔離した領域に 5 万件の小さなファイルを作り、実際のワーカーで索引を作った後、解析済みの行と選別結果を SQL で加えます。試験用のホストは読み取り専用で、走査・解析・書き出し・登録はできません。

```powershell
$env:LOOMENT_SYNTHETIC_TEST_NAMESPACE = [guid]::NewGuid().ToString()
$env:CARGO_TARGET_DIR = Join-Path (Get-Location) 'crates/desktop-host/target'
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/catalog/Cargo.toml --bin looment-media-worker
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml --features catalog-scale-test
$env:LOOMENT_SCALE_WORKER = Join-Path $env:CARGO_TARGET_DIR 'release/looment-media-worker.exe'
$hostExe = Join-Path $env:CARGO_TARGET_DIR 'release/looment-desktop-host.exe'
cargo +1.100.0-x86_64-pc-windows-gnu test --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml --features catalog-scale-test seed_real_index -- --ignored --nocapture
py -B crates/desktop-host/tests/windows_index_scale.py --host $hostExe --other-source '<seed が表示した other_source>' --other-project 2
```

WPF で確かめる場合は、上の 2 つの exe を `$test` に置き、`Looment.Desktop.Tests.exe --candidate-host-scale` を実行します。全候補と不採用を 40 件ずつ末尾までたどり、ページ移動の時間とメモリを表示します。

## 配布物の確認

配布 ZIP の作成と、リリースごとの確認項目は [公開リリース手順](release.md)、SBOM と第三者表示の監査は [配布前監査](release-audit.md) を参照してください。

`tools/diagnostics/windows-launch-mode/` は、開発中に Windows のエラーモードの変化を観測したときのツールです。通常のチェックには含めていません（[開発の経緯](history.md#6-製品化の段階で行った受入試験2026-11-23)）。
