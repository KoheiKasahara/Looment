# Windowsのローカル保存元を登録する境界

#6と#8の段階実装。ホストの通常ビルドでは、利用者が選んだフォルダーに対する#1の承認状態を `privacy_gate_pending` として返す。確認要求は固定エラーで停止し、選択パスを使った属性取得、列挙、画像読込は開始しない。従来の合成デモの許可済みファイルと上限は維持する。

## 処理と状態

1. ホストはネイティブ選択結果の `directory` と、新規登録または既存 `source_id` の再接続を受け取る。合成試験の許可範囲では、最初の操作でパスの字句上の範囲を検証し、表示名と確認IDを返す。
2. 90秒以内の確認を受け、固定ワーカーでフォルダーのボリューム・ファイルIDと親フォルダーを照合する。確認IDは現在のホストで一度だけ使え、次の選択や起動し直しで無効になる。利用者が選んだフルパスは応答に含めない。
3. 既存のローカル登録・再接続処理に渡す。新規登録ではsource UUIDを発行し、再接続では同一フォルダーIDの確認後に元のUUIDを維持する。登録・再接続の直後は走査待ち状態。
4. `scan_start` はこの登録に対してメタデータ走査を起動する。`sources_page` と `source_entries_page` は保存元IDで状態を表示する。画像は解析待ちとして返し、走査が完了したときに不在項目を確定する。ドライブやルートを開けない場合は既存の項目を保持し、保存元を利用不能にする。
5. フォルダー名変更による再接続で同一ボリューム・同一フォルダーIDを保つ。個々のファイルの改名は同じ認可済みファイルを新しい相対パスで観測し、旧パスは不在として履歴に残す。メタデータ段階では画像の内容同一性やメディアのrevisionを発行しない。

カタログSQLite v2はmetadata-onlyの状態を保存する。v1のカタログとバックアップは読込み後に移行する。この保存元では解析ジョブ、内容比較、画像ワーカーの本文読込、書き出し元への解決を拒否する。画像用の承認経路は#1の確認後の別段階。カタログの既存drive providerとデモ用JPEG/PNG経路は従来どおり扱う。

## 合成試験での有効化

試験用の外部フォルダーは通常デモとは別の空のローカル試験領域に生成する。`local-source-test` featureを明示した隔離試験バイナリにだけ、生成時の親・ルートIDと512件以下のファイルID・長さを組み込む。起動時の引数やIPCでは認可情報を渡せない。この登録は通常のネスト走査に通し、認可済みのファイルを認可済みルート内からのみ返す。走査時のチェックポイント16,384件、メタデータジョブの既存期限、最大100件の応答ページがある。64件は別の固定デモの上限。ワーカー内部のv3メッセージを用いるため、ホストとワーカーを同じソースから作る。

```powershell
# 固定NTFS上に、既存データを含まない試験用の親ディレクトリを用意する
$testRoot = '<ローカル試験領域の絶対パス>'
$fixture = Join-Path $testRoot 'external-fixture'
$grant = Join-Path $testRoot 'scope-proof.json'
$env:CARGO_TARGET_DIR = Join-Path (Get-Location) 'crates/desktop-host/target'
$env:MOMENTIA_SYNTHETIC_TEST_NAMESPACE = [guid]::NewGuid().ToString()
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/catalog/Cargo.toml --bin momentia-media-worker
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml
$hostExe = Join-Path $env:CARGO_TARGET_DIR 'release/momentia-desktop-host.exe'
py -B crates/desktop-host/tests/windows_local_source.py locked --host $hostExe

py -B crates/desktop-host/tests/windows_local_source.py seed --container $fixture --grant $grant
$env:MOMENTIA_SYNTHETIC_TEST_NAMESPACE = [guid]::NewGuid().ToString()
$env:MOMENTIA_LOCAL_SOURCE_TEST_SCOPE_JSON = Get-Content -Raw -Encoding utf8 -LiteralPath $grant
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml --features local-source-test
py -B crates/desktop-host/tests/windows_local_source.py run --host $hostExe --namespace $env:MOMENTIA_SYNTHETIC_TEST_NAMESPACE --container $fixture
```

最初のビルドは組込み許可を設定していないシェルで実施する。GNUのローカル環境は[ホスト手順](desktop-host.md)を参照する。試験はUnicodeと複数階層の合成72件を対象とし、確認の再利用・別ルートを拒否する。合成ルート名を移動して利用不能を再現し、別IDの拒否、同じIDの再接続、再走査、原本のSHA-256と更新時刻、画像本文に由来するDB行がないことを確認する。実写真、実機HDD／Drive、公開版への組込みは試験範囲外。WPFの選択・確認とモーダル表示中の診断上の制約は[デスクトップの受入](desktop-acceptance.md#合成保存元の選択と再接続)を参照する。
