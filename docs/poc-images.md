# P0-C Windows画像解析PoC

対象は [Issue #3](https://github.com/KoheiKasahara/Momentia/issues/3) と [Q03・Q04・Q10・Q11](open-questions.md)。`pocs/images` のライブラリとCLIで、JPEG/PNGの読み取り、日時と向き、SHA-256・dHash・pHash、正規化済みサムネイル、拡張子集計を検証した。試験データはすべて合成データ。

## 実行

リポジトリのルートから実行する。Cargo依存は事前に `cargo fetch --locked --manifest-path pocs/images/Cargo.toml` で取得でき、取得後は `--offline` でテスト・ビルドできる。

```powershell
cargo +1.100.0 test --manifest-path pocs/images/Cargo.toml --locked
cargo +1.100.0 build --manifest-path pocs/images/Cargo.toml --release --locked
& pocs/images/target/release/momentia-image-poc.exe analyze 'C:\temp\synthetic.jpg' 'C:\temp\thumb.png'
& pocs/images/target/release/momentia-image-poc.exe inventory 'D:\Photos'
```

`analyze` の出力先は任意で、新規パスのみ作成する。既存ファイル、ハードリンク、Windowsの代替データストリームへの書き込みを拒否する。ハッシュが必要なローカル実験では `--show-hashes` を付ける。既定出力は形式・寸法・バージョン・状態等のみで、パス、ファイル名、実際の日時、GPS、ハッシュの出力やファイルへのログ保存は行わない。エラーは固定の `skip=理由` と終了値2、使い方の誤りは終了値64。書込中に障害が起きた場合は新規の出力に部分データが残り得るため、本体では一時ファイルからキャッシュを確定する。

## デコードと色の範囲

- マジックバイトでJPEG/PNGを判定し、ファイルサイズ・寸法・画像種別をデコーダ呼び出し前に検査する。JPEGは8bitのグレースケールと一般的な3成分のベースライン／プログレッシブを対象とする。PNGは静止画の1〜8bitで、インデックスカラーと透過を含む。APNG、16bit PNG、CMYK JPEG等は理由付きでスキップする。
- ICC付きはプロファイルの種類を問わず `unsupported_color` にする。Display P3の有効な合成ICCを埋め込んだJPEG/PNGで確認した。ICCの伸長・解釈は行わない。PNGのHDRタグや対象外の `cICP`、sRGB指定がなく標準フォールバック値と異なる `gAMA`/`cHRM`、JPEG/PNG EXIFのsRGB以外の `ColorSpace` も同じ扱い。宣言が確認できるものは `tagged_srgb`、指定のないものは `assumed_srgb`。プロファイル変換とHDR処理は出荷前の色管理ゲートで判断する。
- `DateTimeOriginal`、`DateTimeDigitized`、`DateTime` の順で範囲を検証し、対応するサブ秒とoffsetを取得する。offsetなしと不正を区別し、壁時計時刻を保存する。日時がなければファイルmtimeを低信頼の別ソースとして返す。破損EXIFは `invalid` として扱い、向き不明は1。GPS情報の抽出やサムネイルへのコピーは行わない。
- Windowsでは固定・リムーバブルディスク上の明示指定済みローカルファイルを対象にする。親ディレクトリのredirect、葉のreparse/offline/recall属性や、デバイス・UNCパスを拒否する。葉は `OPEN_REPARSE_POINT` と `OPEN_NO_RECALL` を指定した読み取りハンドルで開き、属性・サイズ・mtimeを同じハンドルで確認する。ディレクトリの同時差し替えとストリーミングプロバイダーの動作保証は #5/#6 のsource境界で扱う。 [CreateFileW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew)

## 正規化とハッシュ契約

Phase 1 は Rust API `analyze(path, &budget)` の結果を参照できる。キャッシュとfeature rowに `momentia-srgb8-fit256-v1` と `momentia-image-hash64-v1` を保存し、契約やデコーダを変える場合はgoldenを再検証し、バージョンを更新する。

1. EXIF orientation 1〜8 を表示座標から元画像座標へ写像する。向き補正後の長辺を最大256pxとし、小さい画像は拡大しない。短辺は最も近い整数に丸めて最低1pxとする。各出力画素は区間境界を `floor(i * 入力辺 / 出力辺)` とする分割内の平均で、端数は四捨五入する。
2. 平均の前に、ガンマ符号化済みの8bit RGB値を黒背景と `(channel * alpha + 127) / 255` で合成する。RGB8を新規PNGにエンコードし、原本のメタデータは引き継がない。原寸の回転・合成・グレースケール用コピーは発生しない。
3. dHashとpHashは同じRGB8サムネイルから整数の `(2126*r + 7152*g + 722*b + 5000) / 10000` で作ったL8を使用する。dHashは `Gradient`／Lanczos3／9×8に縮小または拡大し、行内の右画素が左画素より大きいと1。pHashは `Median`＋DCT-II／Lanczos3／16×16から左上8×8（DCを含む）を取り、中央値以上を1とする。両方64bitで、行優先、各バイトはLSB-first。既存の他実装とのHamming距離の閾値共有は想定しない。DCTの浮動小数点演算はWindows x64 GNUでgoldenを確認し、別ターゲットの採用時に再検証する。 [image_hasher 3.1.1](https://docs.rs/crate/image_hasher/3.1.1/source/src/)
4. SHA-256はデコーダに渡す所有スナップショット全体に対して計算する。完全重複は後続の選別工程で全体ハッシュと必要に応じた実バイト比較により確定する。

## byte予約と実測

- 上限は入力100MiB、60,000,000px。初回のヘッダー検査は小さなバッファで行い、予約取得後に一度だけファイル全体を確保・読み込む。同一ハンドルのサイズ／mtimeと、所有スナップショットのヘッダーを再照合してからデコードする。PNGは全チャンクのCRCを照合し、JPEGは終端・スキャンのフレーミングも確認する。読込・デコーダのエラーは外部のエラー文字列を使用せず固定の理由で返す。
- 同一プロセスの解析には共通の `WorkerBudget` を渡す。予約 `16MiB + 画像形式別の見積もり` はアトミックに取得し、結果が破棄されるまで保持する。容量不足は単体で収まらない `worker_budget` と他の解析完了後に再試行可能な `worker_busy` に区別する。PNGは `入力bytes + 8×画素数`、JPEGは `2×入力bytes + 4×画素数 + 係数面`。JPEGの2倍は `image` 内部の入力コピーを含む。プログレッシブ等の係数面はMCU境界で切り上げたブロック数×64×2bytes。固定枠はデコード行、メタデータ解析、256pxへの縮小とPNGエンコードの作業領域を見込む。PNGデコーダの自身の割当設定は `4×画素数 + 8MiB`、コンテナの構造検査は最大8,192レコードとし、PNGのIDAT以外／JPEG先頭部分のメタデータ等を1MiB、EXIFを256KiBに制限した。
- 512MiBは単一プロセスで共有する**解析予約枠**。ランタイムやアロケータ、プロセス固有領域を含めたOSのハード制限ではない。本体で複数workerプロセスを使う場合はコーディネーターが枠を共有させ、プロセス全体の上限、タイムアウト、停止と再起動を検証する。

Windows 11 Home x64（build 26300）、Ryzen AI 5 340、ローカルNTFS、Rust 1.100.0のGNUターゲット、releaseプロファイルで測定した。作業領域の生成を終えてから計時し、Windows APIでワーキングセットとprivate bytesを5ms間隔でサンプリングした。表は単一テストプロセスの値。OSキャッシュが残る合成データの試験で、実写真やHDD／Driveの速度評価には使用しない。

| 合成データとworker数 | 解析時間 | 最大予約 | 最大ワーキングセット | 最大private bytes |
|---|---:|---:|---:|---:|
| 160×120 JPEG/PNG 100件、2worker | 250ms | 32.3MiB | 13.0MiB | 2.8MiB |
| 160×120 JPEG/PNG 1,000件、2worker | 2,523ms | 32.3MiB | 13.5MiB | 3.3MiB |
| 24MP PNG（入力21.1MiB）を2workerで同時解析 | 758ms | 440.4MiB | 192.9MiB | 183.4MiB |
| 48MP PNG（入力42.2MiB）、1worker | 1,111ms | 424.4MiB | 193.1MiB | 183.1MiB |

合成の機能試験はdebugとreleaseで各11件、計測試験は別実行で1件通過。テストは向き8通り、サブ秒とoffset、offsetなし／不正、EXIFなし／破損、非sRGB ICC、HDR、透過、縮小、hash golden、破損と上限、合成ディレクトリの拡張子集計、GPS除去、元bytes／mtimeと既存出力の保護を含む。`fmt --check`、`clippy --all-targets -- -D warnings`、releaseビルドも通過。プログレッシブJPEG fixtureは48×32pxの各RGB値 `(7x+3y, 5x+13y, 11x+17y) mod 256` をPillow 12.3.0でquality 90／4:2:0にエンコードした。通常のテスト実行にはPillowが不要。

```powershell
# Windows GNUホストの今回の再現手順
$env:RUSTFLAGS = '-C link-self-contained=yes'
cargo +1.100.0-x86_64-pc-windows-gnu test --manifest-path pocs/images/Cargo.toml --release --locked measure_synthetic_workloads -- --ignored --nocapture
```

## 固定版と依存監査

Cargoの安定リリースを使用し、チェックサムを含め `Cargo.lock` に固定した。依存とfeatureは `cargo tree --locked --target x86_64-pc-windows-gnu --edges features --format '{p} | {l} | {f}'` で再現できる。

| 直接依存 | 有効機能と用途 | 公開ライセンス |
|---|---|---|
| `image 0.25.10` | `jpeg,png` のみ。既定形式・rayon無効 | MIT OR Apache-2.0 |
| `image_hasher 3.1.1` | 追加featureなし。fast_resize_unstable無効 | MIT OR Apache-2.0 |
| `kamadak-exif 0.6.2` | 追加featureなし。サイズが制限されたEXIFを読む | BSD-2-Clause |
| `sha2 0.11.1` | 追加featureなし。全体SHA-256 | MIT OR Apache-2.0 |
| `crc32fast 1.5.0` | PNGから統合された `default,std`。チャンクCRC | MIT OR Apache-2.0 |
| テスト用 `moxcms 0.8.1` | 合成Display P3 ICCを生成。実行時にも `image` が同版を推移依存として使う | BSD-3-Clause OR Apache-2.0 |

- JPEGの推移依存は `zune-jpeg 0.5.15` の `default,neon,std,x86` と `zune-core 0.5.3` の `std`。両方MIT／Apache-2.0／Zlibの選択式。PNGは `png 0.18.1`、`flate2 1.1.11` のRust backend（`miniz_oxide`）、`fdeflate 0.3.7` 等。アクティブなcodec依存はRustで、HEIC/AVIF・C zlib・外部変換ツールはリンクしない。
- DCTの推移依存は `rustdct 0.7.1`、`rustfft 6.4.1` の `avx,default,neon,sse`、`transpose 0.2.3` 等。EXIFの `mutate_once 0.1.2` はBSD-2-Clause、色計算の `moxcms`／`pxfm` はBSD-3-Clause OR Apache-2.0、ビルド時の `unicode-ident` は `(MIT OR Apache-2.0) AND Unicode-3.0`。GNUのrelease実行ファイルのPE importはOS標準DLLのみ。今回の成果物はソースと合成fixtureで、配布用バイナリや同梱codecは含まない。リリース時は実際に同梱・リンクされる成果物を確定し、各選択ライセンスの本文・著作権表示・NOTICEを用意する。CLIに通信処理はなく、実行時通信のパケット捕捉は未実施。
- `cargo-audit 0.23.0` で `Cargo.lock` を照合し、RustSecスナップショット `8b75c83c3c9142dd18e93d75b8d895a13d285861`（1,561件）に対する警告・脆弱性の検出は0件。GitHub Advisory Databaseもlockのレジストリcrateを版指定して照合し、該当は0件。EXIFの `0.6.2` は公開変更履歴に `GHSA-53gf-vqf6-qvp8` の修正を明記している。 [RustSecスナップショット](https://github.com/RustSec/advisory-db/tree/8b75c83c3c9142dd18e93d75b8d895a13d285861)・[EXIF公開変更履歴](https://docs.rs/crate/kamadak-exif/0.6.2/source/NEWS)
- `png 0.18.1` にはPLTE形状に関する公開panic報告がある。PoCはPLTE形状と透過のサイズをデコード前に検査する。その他のunwind可能なEXIF/デコーダpanicを固定エラーに変換し、CLIでpanicフックを秘匿化する。依存更新後の再監査とデコーダのプロセス隔離は本体前に再確認する。 [png upstream #721](https://github.com/image-rs/image-png/issues/721)・[image JPEG/PNGソース](https://docs.rs/crate/image/0.25.10/source/src/codecs/)

## HEICの優先度

`inventory` はユーザーが選んだローカルフォルダを走査し、`heic`・`heif`・`hif` を含む大文字小文字を区別しない固定拡張子分類の件数だけを標準出力へ表示する。該当しない拡張子や拡張子なしは `other` にまとめる。ファイル内容は読み込まず、再解析ポイントのあるディレクトリ等には入らない。深さ上限128を超えるか列挙に失敗した場合は部分集計を表示しない。フォルダ列挙そのものが同期プロバイダーに与える影響は未検証で、オンライン専用領域の可用性判定は #5 で扱う。

技術MVPはJPEG/PNGで進める。実用版より前に必要な写真群の件数をPC内で集計し、HEIC/HEIF/HIFが主要な形式、または必要な期間・イベントを大きく損なう場合はHEIC PoCを前倒しする。そのPoCではWICの環境別利用可否とlibheifのLGPL/codecプラグイン/対応ソース、HEVCの配布条件、向き/ICC/HDRを評価する。合成データで集計ロジックは確認した。私的コレクションの件数は未取得で、実用版の優先判定はこの結果待ち。 [既存のHEIC条件](open-questions.md)・[libheif](https://github.com/strukturag/libheif)
