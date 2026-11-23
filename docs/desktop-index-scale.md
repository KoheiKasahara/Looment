# Windowsの実索引と候補ページの5万件試験

固定NTFSの隔離サンドボックスで2段階を実行した。最初に、50個の子フォルダーに小型マーカーファイルを計5万件生成し、実カタログの `register_source`、`queue_scan` と固定v4 workerでメタデータを索引化した。保存元の5万位置すべてを位置ID順に確認し、媒体ID・revision・解析特徴が0件であることを検査した。マーカーは復号用画像の代わりに少量の既知バイトを持つ。

次に同じSQLiteの位置行へ、テストが生成したrevisionと特徴を追加した。これは画像解析済みの行構造を再現するSQL fixtureである。別の小さな選別入力から既存のプロジェクト処理で3枠の計画を保存した。実ホストは通常の保存元・プロジェクト・候補のSQLとカーソルを使用する。試験ホストは専用Cargo featureと組込みGUIDでだけ起動し、登録済みの生成元を閲覧できる。解析、走査、書き出し、保存元の登録は操作できない。対象外の合成保存元・プロジェクト・素材キーを別途置き、取得の拒否を試験した。同じGUIDの通常ビルドは、この試験DBからの接続を拒否した。

## Windowsでの測定結果

実ファイル生成39.516秒、v4メタデータ走査5.398秒、SQL fixture書き込み4.180秒。独立の1回のローカル試行で、OSキャッシュは初期化していない。

| 実ホストの操作 | 行数 | ページ | 往復p95 |
| --- | ---: | ---: | ---: |
| 保存元の項目 | 50,000 | 500 | 2.599ms |
| 素材の一覧 | 50,000 | 500 | 0.992ms |
| 全候補 | 50,000 | 500 | 6.669ms |
| 採用 | 3 | 1 | 1.590ms |
| 不採用 | 49,997 | 500 | 5.864ms |

WPFは同じfixtureと実ホストで40行ずつ表示した。全候補・不採用とも1250ページを通過し、最大3個の行コンテナを観測した。各1244ページ遷移のp95は全候補13.01ms、不採用8.58ms。採用フィルターは先頭付近・中間・末尾付近の3枠を返した。観測したprocess private bytesの最大値はWPF 143,179,776 bytes、ホスト8,683,520 bytes。画像5万枚の復号、実画像のサムネイル負荷、実HDD・Driveは試験範囲外。

## 再現

固定NTFSと既存のWindows GNU開発ツールを使用する。合成用に新しいGUIDを設定し、ホストとworkerを同じ `CARGO_TARGET_DIR` にビルドする。

```powershell
$env:MOMENTIA_SYNTHETIC_TEST_NAMESPACE = [guid]::NewGuid().ToString()
$env:CARGO_TARGET_DIR = Join-Path (Get-Location) 'crates/desktop-host/target'
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/catalog/Cargo.toml --bin momentia-media-worker
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml --features catalog-scale-test
$env:MOMENTIA_SCALE_WORKER = Join-Path $env:CARGO_TARGET_DIR 'release/momentia-media-worker.exe'
$hostExe = Join-Path $env:CARGO_TARGET_DIR 'release/momentia-desktop-host.exe'
cargo +1.100.0-x86_64-pc-windows-gnu test --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml --features catalog-scale-test seed_real_index -- --ignored --nocapture
py -B crates/desktop-host/tests/windows_index_scale.py --host $hostExe --other-source '<seedが表示したother_source>' --other-project 2
```

WPF受入ではテストの隣へ上記2本のEXEを配置する。CLIを終了してから `Momentia.Desktop.Tests.exe --candidate-host-scale` を起動する。索引とSQL fixtureの試験結果を別々に確認できるよう、試験は固有GUIDの生成用領域を保持する。通常の固定デモ64件と許可付き外部素材512件は従来の制限を使用する。
