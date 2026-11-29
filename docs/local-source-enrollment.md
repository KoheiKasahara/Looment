# Windowsのローカル保存元を登録する境界

#6と#8の段階実装。個人用ホストは利用者によるローカルフォルダーの登録と、走査後の画像解析の確認を受け付ける。外部の合成フォルダーを許可していない合成試験用ホストは `privacy_gate_pending` を返す。その状態での確認要求は固定エラーで停止し、選択パスを使った属性取得、列挙、画像読込は開始しない。

## 処理と状態

1. ホストはネイティブ選択結果の `directory` と、新規登録または既存 `source_id` の再接続を受け取る。合成試験の許可範囲では、最初の操作でパスの字句上の範囲を検証し、表示名と確認IDを返す。
2. 90秒以内の確認を受け、固定ワーカーでフォルダーのボリューム・ファイルIDと親フォルダーを照合する。確認IDは現在のホストで一度だけ使え、次の選択や起動し直しで無効になる。利用者が選んだフルパスは応答に含めない。
3. 既存のローカル登録・再接続処理に渡す。新規登録ではsource UUIDを発行し、再接続では同一フォルダーIDの確認後に元のUUIDを維持する。登録・再接続の直後は走査待ち状態。
4. `scan_start` はこの登録に対してメタデータ走査を起動する。`sources_page` と `source_entries_page` は保存元IDで状態を表示する。画像は解析待ちとして返し、走査が完了したときに不在項目を確定する。ドライブやルートを開けない場合は既存の項目を保持し、保存元を利用不能にする。
5. フォルダー名変更による再接続で同一ボリューム・同一フォルダーIDを保つ。個々のファイルの改名は同じ認可済みファイルを新しい相対パスで観測し、旧パスは不在とする。明示解析で内容の一致を確認できれば、元の素材ID・revisionを新しい相対パスに引き継ぎ、古い不在行を整理する。メタデータ段階では画像の内容同一性を証明せず、メディアのrevisionは発行しない。

カタログはメタデータ先行の登録を保存する。v5では有効なフォルダーの登録順を記録する。フォルダーを外して追加し直すと、同じUUIDを保ったまま末尾に移る。登録済みフォルダーを再接続すると順序を保つ。旧版のカタログとバックアップは開くときに移行し、以前の初回登録順を引き継ぐ。登録しただけの保存元は従来の一括解析の入口から本文を読めない。カタログの既存drive providerとデモ用JPEG/PNG経路は従来どおり扱う。

## 明示確認後の合成画像解析

隔離試験では、生成時にファイルIDと長さに加えてSHA-256を記録したJPEGとPNGを実解析できる。`local_source_analysis_prepare {source_id}` は完了済みのメタデータ走査の版と解析対象件数を固定し、確認IDを返す。 `local_source_analysis_confirm {confirmation_id}` が、既存のbackground jobと実workerを起動する。確認は一度限りで、新しい走査・再接続・再起動後は新しい確認を使う。履歴では従来のscanジョブに `action: "image_analysis"` を付ける。 `job_retry` は解析の承認を引き継がない。

workerは開いているファイルハンドルからIDと長さを照合し、同じハンドルから作るスナップショットのSHA-256を照合してから画像を復号する。同じID・長さ・変更時刻で内容が変わった場合は `source_changed` として解析前に保留し、旧素材revisionは保持する。対応外形式はメタデータに残す。登録済み素材を既存の候補・プレビュー・選別版へ渡し、手動採用済みの内容変更は要確認へ反映する。書き出し時は同じ保存元IDと素材revisionに対応するルートID・ファイルID・長さ・SHA-256を再照合し、登録済み保存元の内部への出力を拒否する。

合成試験では、試験権限のない保存元、SHA-256が記録されていないメタデータ試験用素材、選択外のフォルダーは従来のメタデータ境界を維持する。

## 合成試験での有効化

試験用の外部フォルダーは通常デモとは別の空のローカル試験領域に生成する。`local-source-test` featureを明示した隔離試験バイナリにだけ、生成時の親・ルートIDと512件以下のファイルID・長さを組み込む。起動時の引数やIPCでは認可情報を渡せない。この登録は通常のネスト走査に通し、認可済みのファイルを認可済みルート内からのみ返す。走査時のチェックポイント16,384件、メタデータジョブの既存期限、最大100件の応答ページがある。64件は別の固定デモの上限。ワーカー内部のv4メッセージを用いるため、ホストとワーカーを同じソースから作る。

```powershell
# 固定NTFS上に、既存データを含まない試験用の親ディレクトリを用意する
$testRoot = '<ローカル試験領域の絶対パス>'
$fixture = Join-Path $testRoot 'external-fixture'
$grant = Join-Path $testRoot 'scope-proof.json'
$env:CARGO_TARGET_DIR = Join-Path (Get-Location) 'crates/desktop-host/target'
$env:LOOMENT_SYNTHETIC_TEST_NAMESPACE = [guid]::NewGuid().ToString()
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/catalog/Cargo.toml --bin looment-media-worker
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml --features synthetic-test
$hostExe = Join-Path $env:CARGO_TARGET_DIR 'release/looment-desktop-host.exe'
py -B crates/desktop-host/tests/windows_local_source.py locked --host $hostExe
py -B crates/desktop-host/tests/windows_local_analysis.py locked --host $hostExe

py -B crates/desktop-host/tests/windows_local_source.py seed --container $fixture --grant $grant
$env:LOOMENT_SYNTHETIC_TEST_NAMESPACE = [guid]::NewGuid().ToString()
$env:LOOMENT_LOCAL_SOURCE_TEST_SCOPE_JSON = Get-Content -Raw -Encoding utf8 -LiteralPath $grant
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml --features local-source-test
py -B crates/desktop-host/tests/windows_local_source.py run --host $hostExe --namespace $env:LOOMENT_SYNTHETIC_TEST_NAMESPACE --container $fixture
```

最初のビルドは組込み許可を設定していないシェルで実施する。GNUのローカル環境は[ホスト手順](desktop-host.md)を参照する。試験はUnicodeと複数階層の合成72件を対象とし、確認の再利用・別ルートを拒否する。合成ルート名を移動して利用不能を再現し、別IDの拒否、同じIDの再接続、再走査、原本のSHA-256と更新時刻、画像本文に由来するDB行がないことを確認する。実写真、実機HDD／Drive、公開版への組込みは試験範囲外。WPFの選択・確認とモーダル表示中の診断上の制約は[デスクトップの受入](desktop-acceptance.md#合成保存元の選択と再接続)を参照する。

実解析の試験では、新しい試験ディレクトリとGUIDで `windows_local_analysis.py seed` に同じ `--container`・`--grant` を渡し、SHA256付きのJPEG・PNGおよび未対応HEICを生成する。試験用ホストを上記と同じfeatureで再ビルドし、次を実行する。

```powershell
py -B crates/desktop-host/tests/windows_local_analysis.py run --host $hostExe --namespace $env:LOOMENT_SYNTHETIC_TEST_NAMESPACE --container $fixture --encoder '<検証済みP0-Bの絶対パス>'
```

試験はメタデータから明示解析へ遷移し、PNGサムネイル、重複のバイト比較、固定と再選別、1080p・90フレームのH.264 MP4のフルデコードを検証する。固定したPNGを改名しても同じ素材ID・revisionを保つ。同一ID・長さ・変更時刻でバイトを変えると、旧計画は再走査前も再解析後も `source_unavailable` で停止する。再選別は固定素材に書き出しを阻止する要確認項目を返す。復元と再解析後は同じ素材ID・revisionが再び候補になり、旧選別版とジョブ履歴を再起動後も読み出せる。

## WPFの画像解析確認

登録済みの合成保存元のメタデータ走査後に「画像解析を確認」を押す。確認画面はホストが返したJPEG・PNGの対象件数と、比較情報・サムネイルの作成を説明する。既定の選択は「取り消す」。開始したジョブを中止した場合は保存元に戻り、新たな確認から再開する。完了画面から候補レビューを開き、再選別と書き出しへ進める。通常ビルドではボタンは無効。

実WPFの受入では、v4ホストとworkerを `Looment.Desktop.Tests.exe` に隣接配置する。隔離試験ビルドには新しいGUIDと、`windows_local_analysis.py seed` で `external-fixture` に生成した認可情報を使う。`--local-source-analysis <external-fixtureの絶対パス> <検証済みP0-Bの絶対パス>` が事前登録後の実UIを操作し、取消時に解析ジョブ・素材revision・サムネイルが作られないこと、中止後の再承認、レビューとMP4作成を確認する。外部フォルダーの認可がない場合は、`synthetic-test` でビルドした別GUIDのホストを使い、`--local-source-analysis-locked` で確認できる。受入では試験ハーネスが合成出力先を指定する。
