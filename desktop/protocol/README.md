# Looment ローカルデスクトップ通信 v1

WPFとRustホストが共用する契約は [v1.schema.json](v1.schema.json)。操作の `args` と正常な `data` の型は `x-operations`、共有上限は `x-limits` にある。[v1.fixtures.json](v1.fixtures.json) には全操作の合成例と版競合・書き出し拒否の例がある。実装のテストは同じファイルを参照する。

UTF-8（BOMなし）の標準入力／標準出力を使う。1行に1レコード、区切りはLF。CRLFも受理できる。行上限は改行を除いて要求64KiB、応答1MiB。要求IDは実行中に重複させない。要求ごとに同じIDの応答を1件返す。UIは非同期で送受信し、ジョブ操作の完了はポーリングする。想定外の版、ID不一致、無効なUTF-8、上限超過、途中EOFは読込を終了して再接続する。

```json
{"v":1,"id":1,"op":"project_get","args":{"project_id":1}}
{"v":1,"id":1,"ok":false,"error":{"code":"project_missing"}}
```

標準出力は応答だけを返す。エラーは固定コードと、必要に応じた現在版または現在素材キーを含む。生の例外・パス・stderr・SQLは応答しない。 `project_revision_changed` の `current_revision` を受けたら現在の画面を読み直す。利用者の編集は新しい版に自動で再適用しない。`selection_asset_changed` も同様に素材を再取得する。

| 操作 | 使い方 |
|---|---|
| `hello`、`demo_create` | 起動時に指定したモードと一致するホストを確認し、そのモードのプロジェクトを作る |
| `projects_page`、`project_get`、`project_settings` | 保存済みプロジェクトを開き、期間・枠・出力・1枚の表示秒数・切替アニメーション・前後文字スライドを編集する。`reselect:true` で再選別まで1回で保存する |
| `sources_page`、`scan_start`、`source_entries_page`、`catalog_page` | 許可された保存元を確認・再走査し、未対応形式（WebP・AVIF など）や未取得・利用不能な項目、登録済み素材を読む。個人用フォルダーは `display_name` にフォルダー名（最後の1階層だけ）を返す |
| `preview_frame` | 承認済みの素材を、書き出しと同じ出力サイズ・写真の収め方で長辺960pxのJPEGにして返す。文字・ズーム・切替は WPF が描く |
| `local_source_remove` | 個人用フォルダーを一覧から外す。ファイルとカタログの記録は残し、同じフォルダーを再登録すると引き継ぐ |
| `project_candidates_page` | 版指定の候補を全候補・採用・不採用でページ取得する |
| `thumbnail` | 承認済みの `media_id` と `revision_id` を指定し、PNGを1枚取得する |
| `reselect`、`plan_page`、`notices_page`、`burst_members_page` | 選別を現行版に保存し、採用順・理由・要確認項目と連写内の候補を版指定で読む |
| `apply_edits`、`undo`、`redo` | #7の編集バッチ（写真キャプション含む）、履歴操作を現行版に適用する。`reselect:true` で再選別まで1回で保存する |
| `encoder_get`、`encoder_configure` | 状態を確認し、利用者が選択したディレクトリ内の信頼済みバイナリをハッシュ照合する。`soundtrack:true` は BGM を付けられる一式、`extended:true` はズーム・パンと動画素材も書き出せる一式 |
| `music_inspect` | 利用者が選んだローカルの音楽ファイル（MP3・M4A・FLAC・WAV）の形式と再生時間（ミリ秒）を返す。パスやタグは返さない |
| `export_start`、`job_get`、`job_cancel`、`job_retry` | 確定済みの選別版で書き出しを開始し、走査／書き出しの状態を監視・制御する。任意の `music_path` で BGM を付け、`extra_music_paths`（最大4曲）を続けて流し、`music_options` で開始位置・音量・くり返しを指定する |
| `jobs_page` | 起動後も、許可されたプロジェクトのジョブを新しい順に取得する |

ページは最大100件とし、最初は `after:null`、次は前ページの `next_after` を渡す。末尾は `next_after:null`。採用順と要確認項目は変更されない `selection_revision` を指定する。保存元の項目は `location_id` でページ化し、未対応などで素材キーが未確定ならnullを返す。サムネイル要求は画面上の表示対象だけを行い、最大512KiBのPNGをBase64で返す。受信側は復号後のbyte数と寸法を検証する。日時の `offset_minutes:null` は不明のまま扱い、ファイル変更時刻は撮影時刻と区別する。 `source_mtime_100ns` はUTCのWindows FILETIME（1601年起点）。

`project_candidates_page` は許可された保存元の現在のカタログを `media_id` 順に返す。各行の `selected` と0始まりの `slot` は保存済み選別版の全枠と、素材ID・素材revisionの組で照合する。同じファイルの別revisionや書き出しに使う完全一致コピーは元の採用枠を継承しない。 `filter` は `all`、`selected`、`not_selected`。変更したフィルターや選別版では `after:null` から始める。元の選別版と選別後の保存元利用可否は独立して表示できる。

候補行の任意項目 `manual_decision` は、指定した選別版でその素材ID・素材revisionに保存された `Pin`、`Include`、`Exclude` または null を返す。`has_manual_edit` は、その行に「手動編集を解除」で取り消せる個別編集があることを示す。

更新は `project_id` と `expected_revision` を要求する。再選別前の更新応答に `plan:null` があり得る。`apply_edits`・`undo`・`redo` に任意の `reselect:true` を付けると、同じトランザクションで再選別も保存し、新しい `plan` を返す。再選別できない場合は編集も保存しない。WPFはこの形で編集する。書き出しは現在版の保存済み計画に対する明示操作であり、要確認が残る場合は `selection_plan_needs_review` を返す。`music_path` はネイティブのファイル選択で得たローカルの音楽ファイルで、省略または null なら無音。ホストは要求時にファイルをハッシュするため、WPF はこの操作に長い timeout を使う。BGM に対応しないエンコーダでは `encoder_soundtrack_required` を返す。ジョブのキーは `kind` と `job_id`。進捗の母数が未確定なら `total:null`、リトライは実際に使うジョブキーを返す。

`jobs_page` は `before:null` から始め、古い履歴には前回の `next_before` を渡す。件数は最大100件で、対象が一つもない場合や末尾には `next_before:null` を返す。各行は `job_get` と同じ状態、進捗、理由コードを返す。保存先や保存元のパスは含めない。書き出し先は、WPFが今回の起動中に自分で選んだ場合に限って保持する。処理中の履歴要求には `host_busy` を返す。

連写分割は `apply_edits` の `{"SplitBurst":{"anchor":AssetKey,"member":AssetKey}}` を使う。期待版は連写一覧を読み出した現行の保存済み選別版とする。指定素材はその連写に属し、グループには2枚以上が必要。再選別後、指定素材を独立した連写単位として扱い、撮影日時・イベント・各枠制限は維持する。採用枠に現れた場合は `manual.burst_separated:true`。Undo/Redoは通常の編集履歴を使う。

v1の `mode` は通常起動の `personal_local` と、合成試験専用の `synthetic_only`。通常のWPFは `personal_local` の応答を確認してからプロジェクトを読み込む。試験ハーネスでは合成試験専用ホストとの接続も検証する。ホストが許可された素材の範囲を強制し、URL、shell、任意SQLを受け付けない。個人用プレビューのプライバシー検証は未完了。利用者が明示選択したエンコーダのディレクトリとMP4出力パスを実体と照合し、配布・上書きの条件を検証する。

`local_sources_get` はローカルフォルダーの登録可否と登録済みの `source_id`（最初のフォルダー）を返し、`source_ids` に登録済みの全フォルダー、`max_sources` に登録できる上限を返す。 `personal_local` のホストは同名の登録状態を返す。 `synthetic_only` のホストは試験用の登録状態 `synthetic_test` または `privacy_gate_pending` を返す。未登録時やゲートが閉じているときのIDはnull。有効な状態では、利用者が指定したフォルダーのパスと再接続するUUIDを `local_source_prepare` に渡せる。新規登録は `reconnect_source_id:null`。画面で利用者が確認した後、`local_source_confirm` に期限付きの `confirmation_id` を渡す。登録済みのUUIDでメタデータ先行の `scan_start` と既存の保存元ページを使う。保存元のフルパスはUIへ返さない。[ローカル保存元の登録境界](../../docs/local-source-enrollment.md)

完了済み走査の画像を利用者が解析するときは `local_source_analysis_prepare` の `eligible_count` を確認画面に表示し、承認を受けてから `local_source_analysis_confirm` に確認IDを渡す。履歴の `kind:"scan", action:"image_analysis"` は画像解析専用。解析の再試行は新しい確認を取得する。通常ホストの解析操作は `source_privacy_gate_pending` を返す。

```powershell
py -B desktop/protocol/check.py
```

この確認はインターネット・個人素材・追加Pythonパッケージを使わない。別途JSON Schema検証環境がある場合は `--schema` で全例の形状も確認できる。
