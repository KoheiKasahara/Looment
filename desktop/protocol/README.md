# Looment デスクトップ通信プロトコル v1

WPF の画面（`Looment.Desktop.exe`）と Rust のホスト（`looment-desktop-host.exe`）の間の通信の約束です。定義は [`v1.schema.json`](v1.schema.json) にあり、操作ごとの `args` と正常時の `data` の型は `x-operations`、共通の上限は `x-limits` にあります。[`v1.fixtures.json`](v1.fixtures.json) には、すべての操作の合成例と、版の競合や書き出しの拒否などの例があります。WPF とホストのテストも同じファイルを使います。

## 伝送

- ホストの標準入力と標準出力を使います。UTF-8（BOM なし）で、1 行に 1 レコード、区切りは LF です（CRLF も受け付けます）。
- 1 行の上限は改行を除いて、要求 64 KiB、応答 1 MiB（`preview_frame` の `detail` のみ 6 MiB） です。
- 要求の ID は、実行中の要求と重ならないようにします。ホストは要求ごとに、同じ ID の応答を 1 件返します。
- 画面は非同期で送受信し、ジョブの完了は `job_get` で確かめます。
- 想定外の版、ID の不一致、不正な UTF-8、上限の超過、途中の EOF を受け取った側は、読み込みをやめて接続し直します。

```json
{"v":1,"id":1,"op":"project_get","args":{"project_id":1}}
{"v":1,"id":1,"ok":false,"error":{"code":"project_missing"}}
```

標準出力には応答だけを書きます。エラーは固定のコードと、必要な場合は現在の版や素材のキーだけを返し、例外の内容・パス・標準エラー出力・SQL は返しません。`project_revision_changed` を受け取ったら、`current_revision` を使って画面を読み直します。利用者の編集を新しい版に自動で適用し直すことはしません。`selection_asset_changed` の場合も、素材を読み直します。

## モード

`hello` はホストのモード（`mode`）と、書き出しができるか（`can_export`）を返します。

| `mode` | ホスト | 内容 |
| --- | --- | --- |
| `personal_local` | 通常版 | 利用者が登録したローカルフォルダーを扱う |
| `synthetic_only` | 合成試験用のビルド | 生成した合成写真だけを扱う |

WPF は、期待するモードのホストであることを確かめてからプロジェクトを読み込みます。素材の範囲はホストが強制し、URL・シェルのコマンド・任意の SQL は受け付けません。

## 操作

| 分類 | 操作 | 内容 |
| --- | --- | --- |
| 接続 | `hello` | モードの確認 |
| プロジェクト | `projects_page`、`project_get`、`project_create`、`project_duplicate`、`project_delete` | 一覧・取得・作成・複製（任意の `include_plan:true` で選別結果・編集ごと複製、任意の `output` でアスペクト比切替可）・削除 |
| 設定 | `project_settings` | 期間・枚数・上限（`per_month`・`per_day`・`per_event` は `null` で自動）・選出方針・人物優先・出力・表示秒数・切替・撮影日の表示・前後のスライド（テーマに `PhotoBlur` を含む）・写真の収め方・顔スマートクロップ（`smart_crop`）・動画元音声ミックス（`video_audio_mix`）・縦写真 2 枚並べ（`pair_portrait_photos`）・動き・ビートに合わせた切り替え・書き出しの画質・章タイトル（`chapters`）。`reselect:true` で選別し直すところまで 1 回で保存する |
| 写真フォルダー | `local_sources_get`、`local_source_prepare`、`local_source_confirm`、`local_source_remove` | 登録できるかの確認、フォルダーの登録・再指定（確認 ID による 2 段階）、一覧から外す |
| 走査と解析 | `scan_start`、`local_source_analysis_prepare`、`local_source_analysis_confirm` | 写真一覧の読み取り、件数を確認したうえでの解析の開始 |
| 人物優先 | `people_prepare` | 人物優先や顔スマートクロップを指定したとき、選別前に保存済みの縮小画像から顔の指標と正規化中心座標を準備する。1 回最大 32 件。`after:null` で開始し、`next_after` がある間は続ける。`available:false` の場合も、ほかの条件で選別を続ける |
| 一覧 | `sources_page`、`source_entries_page`、`catalog_page` | フォルダーの状態、フォルダー内の項目（形式と読み取り状態）、解析済みの素材 |
| 画像 | `thumbnail`、`preview_frame` | 承認済みの素材のサムネイル（PNG、512 KiB まで）。プレビューの `view` が `photo` の場合は元の縦横比で長辺最大 1600 px、`movie` は指定レイアウトで長辺最大 1280 px（任意の `focus`・`smart_crop` を反映）、省略時は従来の長辺最大 960 px。`detail` は原本から長辺最大 3200 px、JPEG の Base64 は 600 万文字以内。他のビューは 100 万文字以内 |
| 選別結果 | `reselect`、`plan_page`、`notices_page`、`project_candidates_page`、`burst_members_page` | 選別し直す。採用順（選んだ理由・個別秒数・切り抜き中心・動画設定・`is_portrait` を含む）・確認が必要な項目・候補（すべて・採用・不採用）・同じ連写や似た構図の写真を、版を指定して読む |
| 編集 | `apply_edits`、`undo`、`redo` | 手動編集（キャプション・区切りスライド・個別秒数 `DurationMs`・切り抜き中心 `Focus`・動画開始位置 `VideoStartMs`・動画元音声 `VideoAudio`・連写の分離を含む）と履歴。`reselect:true` で選別し直すところまで 1 回で保存する |
| エンコーダー | `encoder_get`、`encoder_configure` | FFmpeg 一式の状態（`soundtrack:true` は BGM を付けられる一式、`extended:true` はズーム・ビートに合わせた切り替え・動画素材・各種拡張演出も書き出せる一式）。通常版は同梱の `encoder\` を使い、`encoder_configure` は現在の状態を返すだけ |
| 音楽 | `music_inspect`、`music_waveform`、`beat_cuts` | 選んだ音楽ファイル（MP3・M4A・FLAC・WAV）の形式と再生時間（ミリ秒）。パスやタグは返さない。`music_waveform` は 1〜5 曲の簡易波形バー配列（`0..=100`）と総再生時間を返す。`beat_cuts` はプレビュー用に、書き出しと同じ方法で曲を調べ、ビートに合わせた各写真の長さを返す |
| ジョブ・書き出し | `export_start`、`export_photos`、`export_cover`、`job_get`、`job_cancel`、`job_retry`、`jobs_page` | MP4 書き出しの開始、選ばれた写真・動画の一括コピー（`export_photos`）、カバー画像 JPEG/PNG 保存（`export_cover`）、走査・解析・書き出しの状態取得・取消・再試行、保存されたジョブ一覧 |
| 合成試験 | `demo_create` | 合成試験用のホストで、合成写真とプロジェクトを作る |

個人用デスクトップは `project_create` に `select_folders:true` を渡します。新規ムービーの `settings.source_ids` は空配列で、素材は未選択です。`project_settings` に登録済みフォルダーの ID を配列で渡すと、その組み合わせをムービーの版に保存します。旧形式の設定ではこの項目が省略され、登録済みの全フォルダーが対象です。`catalog_page` に `project_id` を渡すと現在の設定で絞り込み、`project_candidates_page` は指定した選別版の設定を使います。

`settings.selection_style` は `Balanced`（標準）、`Variety`（いろいろな場面を残す）、`PhotoCount`（よく撮った場面を多めに残す）のいずれかです。`settings.prefer_people` はどの方針とも組み合わせられる真偽値です。`settings.beat_sync`（真偽値）は BGM のビートに合わせて写真を切り替えるか、`settings.export_quality` は `Light`（720p）・`Standard`（1080p）・`High`（1080p・高ビットレート）のどれで書き出すか、`settings.smart_crop`・`settings.video_audio_mix`・`settings.pair_portrait_photos`（いずれも真偽値）は顔スマートクロップ・動画元音声ミックス・縦写真 2 枚並べの有効／無効です。これらを省略した既存の設定は既定値（`Balanced`・`false`・`Standard`）として読みます。人物優先や顔スマートクロップで初めて選び直すときは、`project_settings` で設定を保存し、応答のプロジェクト版で `people_prepare` のページを読み終えてから `reselect` を呼びます。

## ページと上限

- ページは最大 100 件です。最初は `after:null` を渡し、次は前のページの `next_after` を渡します。最後のページでは `next_after:null` が返ります。`jobs_page` だけは新しい順で、`before:null` から始めて `next_before` を渡します。
- 採用順と確認が必要な項目は、変わらない `selection_revision` を指定して読みます。
- フォルダー内の項目は `location_id` の順に返します。未対応などで素材のキーが決まっていない項目は、`media_id`・`revision_id` が null です。個人のフォルダーは、`display_name` に最後の 1 階層の名前だけを返し、フルパスは返しません。
- サムネイルは画面に表示する分だけを要求します。受け取った側は、デコード後のバイト数と寸法を確かめます。
- 日時の `offset_minutes:null` は時差が不明なことを表します。ファイルの更新時刻は撮影日時と区別します。`source_mtime_100ns` は UTC の Windows FILETIME（1601 年起点）です。

## 候補の一覧

`project_candidates_page` は、範囲内の現在のカタログを `media_id` の順に返します。各行の `selected` と 0 始まりの `slot` は、指定した選別結果の全枠と、素材 ID・版の組で照合した値です。同じファイルの別の版や、書き出しに使う完全一致のコピーは、元の採用枠を引き継ぎません。`filter` は `all`・`selected`・`not_selected` で、フィルターや選別結果を変えたら `after:null` から読み直します。

`plan_page` の各枠の任意の項目 `detail` は[選んだ理由](../../docs/selection.md#選んだ理由)です。`group_size`（まとめた枚数）、`similar_scenes`（まとめた似た構図の連写の数、1 はなし）、`scene_choices`（同じ場面の候補数、日時不明は 0）、`avoided_shake`、`people`、`new_place` を返します。以前の版で保存した選別結果では省略されます。

任意の項目 `manual_decision` は、その素材 ID・版に保存された `Pin`・`Include`・`Exclude` または null を返します。`has_manual_edit` は、その行に「自動に戻す」で取り消せる個別の編集があることを表します。

## 編集

- 更新の要求には `project_id` と `expected_revision` が必要です。選別し直す前の応答では `plan:null` になる場合があります。
- `apply_edits`・`undo`・`redo` に `reselect:true` を付けると、同じトランザクションで選別し直し、新しい `plan` を返します。選別し直せない場合は、編集も保存しません。WPF はこの形で編集します。
- 写真の前の区切りスライドは `apply_edits` の `{"Chapter":{"Title":{"title":"…","subtitle":"…"}}}`（文字を指定）、`{"Chapter":"Hidden"}`（入れない）、`{"Chapter":null}`（自動に戻す）です。`plan_page` の各枠は、その前に入る区切り（`chapter`。自動のものは `auto:true`）と、それより前の区切りの数（`chapters_before`）を返します。区切りの総数は `Plan` の `chapter_count` です。
- 連写の分離は `apply_edits` の `{"SplitBurst":{"anchor":AssetKey,"member":AssetKey}}` です。期待する版は、連写の一覧を読んだ選別結果の版にします。指定する写真はその連写に属し、連写は 2 枚以上である必要があります。選別し直すと、その写真は独立した写真として扱われ、撮影日時・イベント・各上限は保たれます。採用枠に入った場合は `manual.burst_separated:true` になります。Undo/Redo は通常の履歴を使います。

## 書き出しとジョブ

- `export_start` は、現在の版に保存された選別結果に対する明示的な操作です。確認が必要な項目が残っている場合は `selection_plan_needs_review` を返します。
- `export_photos` は、`project_id`・`expected_revision`・`output_directory` を受け取り、保存済みの選別結果に含まれる写真・動画だけを保護対象ルート外のローカル／リムーバブルフォルダーへ再生順の連番付きファイル名で読み取り専用コピーします（既存ファイルは採番して上書きしません）。応答にはコピー件数（`copied`）のみを返し、パスは返しません。ジョブ実行中は `host_busy` を返します。
- `export_cover` は、`project_id`・`expected_revision`・`output_path`（`.jpg`/`.jpeg`/`.png`）・`mode`（`opening_slide`・`photo_with_title`・`photo_only`）および任意の `slot`・`title`・`subtitle`・`theme` を受け取り、出力解像度（1080p）のカバー画像を生成して上書き禁止で保存します。応答は `width`・`height`・`format`・`bytes` です。ジョブ実行中は `host_busy` を返します。
- `beat_cuts` は `export_start` と同じ `project_id`・`expected_revision`・`music_path`・`extra_music_paths`・`music_options` を受け取り、`photo_frames`（採用順の各写真の長さ、30 fps のフレーム数）、`tempo_bpm`（ビートがない曲では null）、`on_beat`（ビートに合わせた切り替えの数）を返します。曲をコピーして PCM にするため、WPF はこの操作に長めの時間切れを使います。ジョブの実行中は `host_busy` を返します。
- `music_path` は Windows 標準のダイアログで選んだローカルの音楽ファイルで、省略するか null なら無音です。`extra_music_paths`（最大 4 曲）を続けて流し、`music_options`（`start_ms`・`volume_percent`（10〜200）・`loop_music`・任意の `crossfade_ms`（0〜5,000））で開始位置・音量・くり返し・複数曲のクロスフェードを指定します。ホストは要求の時点で曲をハッシュするため、WPF はこの操作に長めの時間切れを使います。BGM を付けられない一式では `encoder_soundtrack_required` を返します。
- `music_waveform` は `music_path`・`extra_music_paths`・`bars`（16〜240）を受け取り、総再生時間（`duration_ms`）と正規化した音量バー配列（`peaks`、`0..=100`）を返します。曲をデコードするため、WPF は長めの時間切れを使います。
- ジョブのキーは `kind`（`scan` または `export`）と `job_id` です。解析のジョブは `kind:"scan"`・`action:"image_analysis"` で、`job_retry` では再試行できず、新しい確認が必要です。
- 進捗の母数が決まっていない場合は `total:null` です。`job_retry` は、実際に使うジョブのキーを返します。
- 承認済みの画像解析が `running` のとき、`job_get` に `preview_offset`（0 以上、`total` 未満の 8 の倍数）を指定すると、応答に `preview: {offset, total, items}` が付きます。`total` は今回の解析対象数、`items` はそのページで用意できた画像（0〜8 件）です。進捗だけを取得するには `preview_offset` を省略します。
- 各画像には一覧全体での 0 始まりの `position`、`location_id`、長辺最大 160 px・80 KiB までの PNG を Base64 にした `bytes` があります。次の問い合わせでは、受信した各画像の `position - offset` に対応するビットを `preview_mask` に立てると差分を取得できます。ページを変えるときはマスクを 0 に戻します。取り消し中・完了後は進捗と結果だけが返ります。
- `jobs_page` の各行は `job_get` と同じ状態・進捗・理由のコードを持ち、保存先や写真フォルダーのパスは含みません。ジョブの実行中に別のカタログ操作を要求すると `host_busy` を返します。

## 写真フォルダーの登録

`local_sources_get` は、登録できる状態（`state`）、登録済みのフォルダーの `source_ids`（`source_id` は最初のフォルダー）、登録できる上限の `max_sources` を返します。通常版のホストは `personal_local` を返し、合成試験用のホストは `synthetic_test` または `privacy_gate_pending`（登録できない）を返します。

登録は、利用者が選んだフォルダーのパス（再指定ではその UUID も）を `local_source_prepare` に渡し、画面で確認した後に、期限付きの `confirmation_id` を `local_source_confirm` に渡します。新規の登録は `reconnect_source_id:null` です。解析も同じように、`local_source_analysis_prepare` が返す `eligible_count` を確認画面に表示し、承認を受けてから `local_source_analysis_confirm` に確認 ID を渡します。詳しくは [写真フォルダーの登録と解析の承認](../../docs/local-source-enrollment.md) を参照してください。

## 検査

```powershell
py -B desktop/protocol/check.py
```

インターネット、私的な素材、追加の Python パッケージは使いません。JSON Schema（Draft 2020-12）の検証環境がある場合は、`--schema` を付けるとすべての例の形も検証できます。
