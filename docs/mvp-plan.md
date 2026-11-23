# Momentia MVP設計・実装順序

更新: 2026-11-23（日本時間） / 状態: **実装可能な設計案。アプリ本体・Windows PoCは未実装/未実行**

技術決定は [architecture-decision.md](architecture-decision.md)、根拠は [research-report.md](research-report.md)、保留事項は [open-questions.md](open-questions.md)。既存の [要件仮案](product-requirements.md) は履歴として保持する。

## 1. MVPで完成させる体験

「フォルダを指定する → 期間を選ぶ → 似た写真が間引かれた候補を見る → 気になる写真だけ直す → MP4を保存する」をWindows 11で完結させる。

元の写真/動画を更新・削除しない。ユーザーの写真をAIへ渡さず、ローカルAIモデルも導入しない。顔認識、表情認識、学習済みHaar分類器等を選別の前提にしない。手動修正は例外対応ではなく、MVPの中心機能に含める。

### 初期設定（製品上の提案値）

| 項目 | 初期値 |
|---|---|
| 対象OS | Windows 11 x64。ARM64/Windows 10は初期サポート外 |
| 入力 | JPEG/PNG静止画。壊れたファイルは件数と理由を表示して継続 |
| 期間 | 月/四半期/年/任意。月は60枚、四半期90枚、年120枚を上限目安として編集可能 |
| 長さ | 1枚1秒、30fps、30フレーム/枚。写真不足なら短くする |
| 出力 | MP4/H.264、1920×1080または1080×1920、音声なし、fit＋余白 |
| 類似の扱い | 完全一致は1内容1枠。同一連写グループから原則1枚 |
| 偏り抑制 | 同イベント候補2枚/同日3枚を初期上限。ユーザー固定は優先し超過を表示 |
| キャッシュ | 2GiB上限、LRU、job使用中は保持 |
| 並列 | source読込1、解析worker最大2、レンダリング1 |
| デコード制限 | 初期案100MiB/60MP、解析worker群の合計予算512MiB。予約残量に応じ1workerへ減らす。P0で確定 |

これらは「最良と測定済みの値」ではない。閾値・上限の変更は設定hashとalgorithm versionに記録する。

## 2. 機能の段階分け

| 機能 | MVP | 第2段階 | 将来/現方針で不採用 |
|---|---|---|---|
| ローカル/HDD入力 | 複数root、差分、切断復帰 | watcher/USN最適化 | NASは独立検証後 |
| Drive | mirror、offline準備済みstream、明示した限定読込 | provider特性に応じた取得制御 | API/OAuthは必要性が出るまで導入しない |
| 写真形式 | JPEG/PNG、EXIF orientation、日時の信頼度 | HEIC/HEIF、ICCの拡張、RAWプレビュー | HEIC多数なら第2段階を実用版前に前倒し |
| 動画入力 | 非対応と表示し無視せず件数を報告 | MOV/MP4の1秒切出し、回転/VFR/HDR/音声対処 | Live Photosペア認識等 |
| 画像選別 | 完全重複、近接連写、品質順位、日/イベント配分 | SSIM/ORBによる改善を検証後追加 | AI/顔識別/感情理解は採用しない |
| 修正 | 入替え、固定、除外、順序、日時/イベント補正、Undo | クリップ長変更、複数プロジェクト比較 | 多人数の共有編集 |
| 出力 | 1秒静止画、縦横2種、余白、MP4、manifest | BGM、字幕、fade/zoom、タイトル | 自動外部アップロード |
| 運用 | 手動起動、進捗、キャンセル、復旧 | Task Scheduler、通知 | 常駐クラウドサービスは不要 |
| 配布 | 個人PoC→条件を満たした手動インストール | 署名・更新導線の改善 | 無断の自動更新チェックなし |

HEICを読めないまま「家族写真で実用可能」とは扱わない。最初にユーザーPC内で拡張子別の件数だけを数え、実写真を外へ送らず対象形式を確認する。今回、その私的フォルダにはアクセスしていない。

## 3. 画面と操作フロー

### A. ホーム / プロジェクト

新規作成、前回の続き、実行中job、保存済み結果。source未接続や前回中断を表示し、直ちに元素材へアクセスする自動スキャンはしない。

### B. 保存元・索引

フォルダ追加、source種類（local/HDD/Drive）、接続状態、対象/未対応/日時不明/未取得の件数を表示。root重複やDB/出力先の混入を防ぐ。Driveのオンライン専用ファイルは、読み込むと取得通信が起きる説明と対象範囲の選択を用意する。「解析停止」と「登録解除」を分け、登録解除でも元ファイルは触らない。

### C. 期間・仕上がり

期間、目標秒数/写真数、縦横、日付/イベントの分散、似た写真の間引き強さを設定。日時不明は別枠で通知し、mtime由来を撮影日と同等に表示しない。期間内に未解析/取得待ちがあれば、候補が不完全なことを表示する。

### D. 候補レビュー

左に日付/イベント候補、中央にページ化・仮想化したサムネイル、右に連写グループと品質内訳。採用理由の例は「同じ連写の中でブレ指標が低い」「この日の最初の枠」「手動固定」。不採用素材も見ることができ、ワンクリックで入替え/固定/除外。グループの分割とイベント修正を可能にする。誤判定を永久削除で表現しない。

### E. タイムライン・書き出し

採用順をドラッグ/キーボードで変更し、Undo。秒数と不足枠を表示。出力先・同期領域であるか・空き容量を確認して開始。プレビューは低解像度の静止画シーケンスでよく、フル動画を毎回作らない。レビュー中の再選別でも手動固定を残す。

### F. 完了 / 回復

完成MP4を開く、保存先を開く、再編集。失敗時は「素材待ち」「対応していないencoder」「空き容量不足」「異常画像」など回復可能な理由を表示。生stderrや個人パスをIssueへ自動添付しない。

```mermaid
stateDiagram-v2
  [*] --> SourceSetup
  SourceSetup --> Indexing
  Indexing --> WaitingSource: 未接続・未取得
  WaitingSource --> Indexing: 再接続・再試行
  Indexing --> Review: 候補生成
  Review --> Review: 入替え・固定・再選別
  Review --> Rendering: manifest確定
  Rendering --> Completed: 検証成功
  Rendering --> Interrupted: 停止・失敗
  Interrupted --> Review: 修正
  Interrupted --> Rendering: 入力再検証後に再生成
```

## 4. データモデル

UUID/安定IDを使い、表示名やdrive letterを主キーにしない。以下は実装時migrationの設計であり、今回はDBを作っていない。

| エンティティ | 主な列 | キー・整合性 |
|---|---|---|
| `sources` | id, kind, root_path, volume_guid/serial, availability, last_successful_scan | rootは変更可。source状態は`online/offline/unknown` |
| `scan_runs` | id, source_id, generation, status, cursor, counts, started/finished_at | `completed/partial/cancelled/failed`を区別 |
| `media` | id, kind, created_at | 人の選択が参照する論理ID。パス変更で作り直さない |
| `media_revisions` | id, media_id, sha256?, byte_length, mime, width, height, orientation, capture_raw, offset?, capture_sort, time_source, time_confidence, decode_status | 内容/解析入力が変わるたび新revision。昔の選択を黙って新内容に置換しない |
| `media_locations` | id, media_id, revision_id, source_id, relative_path, os_file_id?, size, mtime_ns, last_seen_generation, availability | `(source_id, relative_path)` unique。複数コピーを残す |
| `content_groups` / `content_members` | id, full_hash, byte_length / revision_id, verification_kind | 全体hash一致等の証拠を記録。partial hashは確定groupにしない |
| `features` | revision_id, algo_version, normalization_version, settings_hash, dhash, phash, entropy, sharpness, exposure metrics, resolution_score | 複合unique。異なるhash定義を比較しない |
| `groups` | id, kind(event/similarity), parent_event_id?, project_id, generation, method, start/end, anchor_revision, threshold_config | eventと同構図はkindで区別。similarityだけeventを親に持つ |
| `group_members` | group_id, revision_id, distance, quality_rank, reason | group_idは共通groups表へのFK。連鎖結合の証拠/保留状態を保持 |
| `projects` / `project_revisions` | id / id, project_id, period, timezone_policy, target_count, output_config, algorithm_version | 自動再計算でも旧revisionを残す |
| `selections` | project_revision_id, media_id, revision_id, slot, auto_selected, reason, score_parts | `(project_revision_id, slot)` unique |
| `user_overrides` | id, project_id, target_kind(media/content_group), target_id, base_revision_id, action, explicit_order?, date_override?, event_override?, override_version, created_at | `include/exclude/pin/order`は自動選択と別管理。基準revision変更を検知できる |
| `render_jobs` | id, project_revision_id, manifest_path/hash, state, encoder_build_hash, progress, output_path, error_code | ジョブ所有lock/lease。完了は検査後のみ |
| `cache_entries` | key, revision_id, kind, path, bytes, last_access, pinned_job_id? | キャッシュ削除と元ファイル削除を混同しない |

索引は `(source_id,last_seen_generation)`、`(source_id,os_file_id)`、`(capture_sort,id)`、`(byte_length,sha256)`、`(project_revision_id,slot)` 等。巨大な画像BLOBはSQLiteに格納しない。DB schema versionとmanifest schema versionは別々に管理する。

同一bytesのコピーはcontent groupで選択時に1枠化し、既存media IDを統合/削除しない。コピーの1箇所が変更されたら、そのmedia/locationを新revisionへ分離する。未接続の別コピーを同時に変更済み扱いにしない。利用不能なコピーを同内容の別locationで代替するときは、固定したcontent hashとの一致を確認し、manifestに実際のlocationを残す。

overrideは `(project_id,target_kind,target_id,action種類)` ごとに有効な最新版を1つとし、過去版はUndo用に保持する。同じ対象へのincludeとexcludeは単一操作のtransactionで排他的に更新する。content groupの除外と、その中の別mediaの固定が衝突したらレビュー待ちにし、無言で一方を優先しない。「この写真を除外」は既定で確認済み同内容groupを対象とし、別コピーで再登場させない。

## 5. 撮影日時の扱い

1. ユーザーの明示修正。
2. EXIF `DateTimeOriginal` + `SubSecTimeOriginal` + `OffsetTimeOriginal`。
3. EXIFのその他日時（例: Digitized）、種類を記録。
4. ファイルmtimeを低信頼fallbackとして保持。コピーで変化する作成日時を撮影日時と同一視しない。
5. 取得不能は「日時不明」。ユーザーの仮指定で期間に含められるようにする。

offsetなしのEXIFを無条件にUTCへ変換しない。raw wall time、offsetの有無、ユーザー指定の表示timezone、信頼度を保存する。旅行・時差・同一日付の深夜を考慮し、撮影日の比較規則をmanifestに残す。GPSはMVPのevent識別に使わず、不要な位置情報を取り込まない。

mtimeだけの低信頼日時・日時不明を根拠に、写真を同じ連写/eventへ自動統合しない。コピー時にmtimeが揃った多数の別場面を間引くのを防ぐ。これらは未解決bucketで表示し、ユーザーが日時を修正するか「この仮日時で期間に含める」を明示した場合だけその日付配分へ参加させる。完全重複の確認は日時に依存せず行える。

## 6. 写真選択処理

### 6.1 前処理

画像の向きを適用し、色空間/alphaの扱いを固定して長辺512px程度へ縮小する。ハッシュ用縮小と画質計算に同じ正規化ルールを使い、元画像を直接書き換えない。ICCの対応範囲はPoCで確定し、未対応profileを無言でsRGBと断定しない。

メタデータだけの索引ではsha256未取得を許すが、**候補サムネイル/特徴量を作る時点で、実際にdecodeする同じ入力bytesの全体SHA-256をrevisionへ固定する**。上限付きの所有bufferまたはprivate snapshotを用い、hashとdecodeで元ファイルを別々に開かない。bufferもworker予算に含める。これにより、レビューに使った画像とrender前照合の基準を結び付ける。decoderが末尾まで読まない場合も全bytesのhashを省略しない。

`image_hasher`の既定はDCT pHashではない。dHash系はGradient、pHash系はMedian+DCT等を明示し、resize・bit数・bit orderまでversionに含める。異なる実装のHamming閾値を移植しない。[実ソース](https://github.com/qarmin/img_hash/blob/6d822fecd7bfa38d2bffde3d1d3cf935b0580a72/src/lib.rs)。

### 6.2 完全重複

サイズで候補を分け、必要なら先頭/末尾の部分hashで候補数を減らす。一致候補は全ファイルのSHA-256を取り、厳密一致のfixtureや疑義がある場合はstreaming byte比較する。縮小画像のhash、mtime、EXIF一致だけで「完全重複」と呼ばない。重複が見つかっても元のlocationは残す。

### 6.3 eventと連写は別々に扱う

「イベント候補」は撮影日と時間gapで区切る。開始値はgap30分、最大4時間。同じイベントの別アングルをpHashで無理に同一化せず、イベント枠で偏りを抑える。日跨ぎ/複数日旅行は意味を自動理解しないので、手動結合/分割で補正する。

連写候補の開始値は隣接10秒、最大span2分、比較候補上限32/写真。pHash64の距離6以下かつdHash64の距離8以下を**調整前の実験値**とし、実写精度を保証しない。低entropy/似た背景/異なる表情の負例を必ず評価する。条件が曖昧なら別グループのまま残す。SSIMは比較PoCで有効性を示した場合に限定導入し、MVP必須依存にはしない。

グループは代表anchorとの距離と最大時刻幅を常に確認し、単純union-findで推移結合しない。anchorは安定した順序で決定し、品質順で代表を選び直しても、元のgroup判定を不透明に変えない。巨大burst/低entropyで候補上限に達したら、未比較を記録し、時刻で分割する。候補上限がrecallを下げる可能性もレポートする。

### 6.4 画質順位

同じ連写グループ内で、正規化画像のLaplacian分散/勾配、極端に暗い・明るい画素の比率、出力に対して十分な解像度を相対比較する。初期案は `0.40×sharpness + 0.35×exposure + 0.25×resolution`。各値は0～1へ正規化し、解像度は出力に十分なら加点を飽和させる。PoCで分布を見て調整する。

夜景、被写界深度、ノイズ、被写体の動きで誤るため、このスコアは「思い出として最高」の意味ではない。hard除外はデコード不能など利用不能な素材に限る。画質が低くても人が選べる。SSIMは写真1枚の品質点には使わない。

### 6.5 日付配分と手動修正

```text
plan(project, catalog_revision, overrides):
  candidates = available_supported_media_in_period + explicitly_included_unknown_dates
  candidates = resolve_exact_content_groups(candidates)
  respect_user_excludes(candidates)
  events = group_by_time_with_user_event_overrides(candidates)
  bursts = conservative_anchor_groups(events, versioned_thresholds, candidate_limit)
  ranked = rank_within_each_burst(bursts, quality_parts, stable_tie_break)

  selected = load_manual_pins_and_includes(overrides)
  validate_override_base_revisions_and_cross_target_conflicts()
  if pins_exceed_budget_or_duplicate_content:
      report_conflict_for_review()  # 固定を黙って落とさない

  remove_selected_media_and_content_groups_from_auto_candidates()
  count_pins_against_total_month_day_event_and_burst_budgets()
  # 手動固定で上限以上のbinに自動追加しない

  bins = nonempty_month_bins_if_long_period_then_day_bins(ranked)
  distribute_remaining_slots_round_robin(bins, events, one_per_burst)
  enforce_default_day_and_event_caps_except_explicit_overrides()
  redistribute_unused_slots_to_eligible_bins()
  # 上限を自動で緩めない。候補不足なら短い結果と理由を返す
  sort_by_capture_time_then_apply_explicit_user_order()
  return versioned_plan_with_reasons_and_unresolved_items()
```

目標数より日数/月数が多い場合は期間を等間隔の時間binへ分け、最も近い採用可能日を選ぶ。常に早い月/日だけから埋めない。2日間に100枚と5枚がある場合も枚数比例ではなく日/イベント枠から配分する。枠不足・手動固定超過・同内容の手動重複はレビュー画面で解決し、黙って制約を書き換えない。

自動再生成はauto planだけ更新し、user overrideは保存する。入力revisionが変わった固定写真は「内容変更」として確認待ちにし、自動で別写真へ差し替えない。

## 7. MP4生成処理

### マニフェストの最低限

`schema_version`、project/selection revision、algorithm/settings hash、出力サイズ/fps/frame_count、各slotのmedia/revision/content hash/相対location参照/採用理由/手動override、前処理version、FFmpeg binary hash/build info/encoder/引数、開始/完了状態を保存する。

manifestはローカル用。共有版を作る場合はsource root、個人ファイル名、撮影日時などを別途削る。MP4にmanifestやGPSを埋め込まない。

### 手順

1. 接続状態、内容変更、必要な空き容量、encoder動作をpreflightする。欠損写真を黙って飛ばさない。
2. sourceからjob用一時snapshotへcopyする**同じbyte stream**のSHA-256を計算し、期待するrevisionに一致したときだけ確定する。事前hash計算と後続の別readの間の変更を見逃さない。確定snapshotから向き補正済み・出力サイズに正規化した連番PNGを作る。snapshot/派生PNGのchecksum、色変換、補間をmanifestで固定し、再開時はhash/versionが一致する完成stagingだけ再利用。
3. 1秒/画像のimage sequenceを30fpsに変換する。プロトタイプのコマンドはPoCで `image2`/frame timingを確認して確定する。利用者由来のfilter文字列やURLは受け取らない。
4. FFmpegを固定パス・引数配列で実行し、進捗はframe/out_timeから求める。`h264_mf`を試験済み設定で使い、失敗時はライセンスの異なるencoderへ自動変更しない。
5. 出力一時ファイルをffprobe＋FFmpeg全編decodeで検証。N=1/30/60/120などでフレーム数30N、長さN秒（コンテナの時間基準による許容は最大1フレーム）を確認する。
6. 同一volumeで最終名へrenameし、jobをcompletedにする。既存MP4や元素材を上書きしない。

キャンセル/クラッシュ後の未完成動画を途中から追記する機能はMVPに入れない。レンダリングは最初からやり直せることを保証し、索引/特徴量/手動編集/stagingの再利用で待ち時間を抑える。HDD切断時もUIは応答し、必要なsourceが戻るまで待機状態を保持する。

## 8. 実装順序と小さなPoC

P0を先に行い、採用できない前提が見つかったらUIを広げる前に変更する。各PoCは合成/再配布可能な素材だけで実施する。実写真による好み評価はユーザーPC内のみで、画像やサムネイルをGit/CI/Issueに載せない。

| ID / 優先度 | 独立した成果 | 検証・合否 |
|---|---|---|
| P0-A | Tauriの小さな窓＋安全なRustコマンド | 2.11.6以降の公開安定版＋当日のadvisory照合。offlineで起動。未許可path/URL/command拒否。通常/クラッシュ時にメディア・パス・dump送信なし。custom crash設定の適用確認。満たせなければWPF |
| P0-B | 30枚から30秒MP4を作るCLI | Windows 11対象端末で`h264_mf`実動作、向き/縦横/日本語path、正しいframe/time。FFmpeg版/hash/build/license/sourceを特定。未解決なら同梱しない |
| P0-C | 画像/EXIFを読む小CLI | 合成100～1,000枚、向き1～8、日時/offsetなし、ICC/alpha、破損/巨大画像、画素割当上限。形式別件数集計。HEIC拡張の要否を決定 |
| P0-D | selection関数と評価レポート | byte duplicate負例FP=0、連写false merge/false split、A-B-C連鎖、夜景/低texture、日分散、pin保存。閾値はholdoutで評価 |
| P0-E | source/SQLite最小scanner | HDD途中抜去、Drive offline/online-only/停止、半端なscan、mtime保持変更、50k。未完了scanでmissing確定しない。復帰後再解析を最小化 |
| P1-A | catalog/source/workerの製品化 | P0-Eの復旧要件、migration/backup、上限、キャッシュ、設定永続化 |
| P1-B | selection engineの製品化 | 固定version、理由、割当、手動override、Undoの整合性 |
| P1-C | A～Fの画面 | 仮想リスト、進捗、入替え、固定、キーボード、入力不備の回復 |
| P1-D | manifest/rendererの製品化 | cancel、disk-full、出力競合、同時起動、再開、MP4検証 |
| P1-E | 配布・最終受入 | lock/SBOM/NOTICE/脆弱性、オフラインインストール、Windows通信・元素材不変、利用手順 |

開発順は **P0-A/P0-B/P0-Cを小さく並行 → P0-D/P0-E → P1-A/P1-B → P1-C/P1-D → P1-E**。P0-DはP0-Cの正規化仕様、P1-Cはcommand/data contractに依存する。大規模GUI実装から始めない。

## 9. 実用精度・性能の測り方

### 評価データ

- 全体100/1,000/10,000/50,000点、byte同一複製、同size別bytes、EXIFだけ相違、再圧縮、色/明暗変化、回転/crop。
- 同じ背景で被写体が異なる写真、低texture、連鎖A-B-C、連写と別日同構図を別クラスにする。
- 既知のblur/noise/露出加工は数値指標の動作確認に使うが、意味的品質評価の代用にしない。
- 日付欠損/offset不明/夏時間境界、mtime保持上書き、重複root、長いUnicode path、途中切断。
- 閾値調整用とholdoutを分け、fixtureの由来/許諾/生成方法を記録する。

### 受入基準

| 分類 | 基準 |
|---|---|
| 元素材保護 | 試験前後のbytes hash/size/mtime不変。sourceへのwrite/delete/rename APIを呼ばない。OSがreadで更新するatimeは別記録 |
| 完全重複 | byte比較fixtureでFP=0、同じ内容は取り逃さない。perceptual類似をexactと表示しない |
| 類似 | holdoutでpairwise precision 98%以上を**目標**、recallも併記。誤統合した場面を必ず目視できる形で記録。未達は保守的thresholdへ |
| 選別 | 日/月binの分散、日/event上限、同burst1枚、pin/exclude/order保持、同入力同結果 |
| 通信 | offline完走。通常/異常時にアプリ/子プロセスからmedia/特徴量/フルパス/dump送信なし。Drive転送は別プロセス/明示操作として記録 |
| 性能 | 50kを完走。12MP主体fixtureのUI/WebView2/worker合計peak private bytes目標1GiB以下。変更なし画像の再decode=0 |
| 応答 | 通常操作のp95応答200ms以下を目標。cancel受付1秒以内、local処理のworker停止5秒以内を目標。Drive OS I/Oはtimeout回復を別計測 |
| 出力 | 縦横2種、30fps、30Nフレーム、N秒±1フレーム、正しい向き、非意図的クロップなし、GPS/元pathなし |
| 復旧 | source切断/強制終了/空き容量不足でDB・手動編集が壊れず、再接続後再試行可能 |

精度98%は未達/達成を測る目標であり本調査の結果ではない。場面の価値、表情、人物の重要度を自動評価できるとの合否は設定しない。初回スキャンの所要時間は合否を先に固定せず、CPU/RAM、HDD/SSD、cold/warm cache、bytes読込、Drive準備状態と一緒に測り、リリース目安を決める。

## 10. CI・検証コスト

文書のみの今回の変更では画像・動画を処理するCIを追加しない。実装後も通常PRは型check/Rust unit/buildを中心にし、Windows動画・50k fixtureの重い検証はP0/リリース前/手動起動に限定する。個人メディアをActionsへ送らず、巨大artifactを常時保存しない。測定の要約JSON/CSVと失敗時の必要最小限の合成資料を短期保存する。

## 11. Issueとの対応

以下の10件を登録した。各Issueに前提、成果物、受入条件、依存タスク、対象外を記載し、P0の結果が出るまで本体を大規模に実装しない。

| ID | Issue | 主な依存 |
|---|---|---|
| P0-A | [#1 Tauri/WebView2のプライバシー・権限・オフライン](https://github.com/KoheiKasahara/Momentia/issues/1) | なし |
| P0-B | [#2 FFmpeg配布構成・h264_mf](https://github.com/KoheiKasahara/Momentia/issues/2) | なし |
| P0-C | [#3 Rust画像/EXIF・メモリ上限・HEIC](https://github.com/KoheiKasahara/Momentia/issues/3) | CLI単独可、私的画像UIは#1後 |
| P0-D | [#4 非AI選別アルゴリズム比較](https://github.com/KoheiKasahara/Momentia/issues/4) | #3 |
| P0-E | [#5 SQLite/HDD/Drive/5万枚PoC](https://github.com/KoheiKasahara/Momentia/issues/5) | #3の予算/正規化契約 |
| P1-A | [#6 索引・キャッシュ・復旧基盤](https://github.com/KoheiKasahara/Momentia/issues/6) | #1 #3 #5 |
| P1-B | [#7 選別・手動固定の永続化](https://github.com/KoheiKasahara/Momentia/issues/7) | #4 #6 |
| P1-C | [#8 Windows UI](https://github.com/KoheiKasahara/Momentia/issues/8) | #1 #6 #7のAPI契約 |
| P1-D | [#9 manifest・MP4・キャンセル](https://github.com/KoheiKasahara/Momentia/issues/9) | #2 #6 #7、UI統合#8 |
| P1-E | [#10 配布・SBOM・受入](https://github.com/KoheiKasahara/Momentia/issues/10) | #1～#9の該当結果 |
