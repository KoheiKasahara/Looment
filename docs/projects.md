# プロジェクトと選別履歴

[Issue #7](https://github.com/KoheiKasahara/Looment/issues/7) の実装。 `crates/projects` は、SQLiteの保護されたwriter transactionにプロジェクト設定・手動編集・選別結果を保存する。 [選別ルールと合成評価](archive/poc-selection.md)

## トランザクションと履歴

- 各関数はホストから `&rusqlite::Transaction` を受け取る。接続を開くのはカタログ所有者。外部SQLやファイルパスを受け取る公開APIは設けていない。`migrate` はforeign keyが有効な接続で実行し、`project_schema` で版管理する。カタログの `PRAGMA user_version` はカタログが持つ。
- 新規作成・設定更新・編集バッチ・Undo・Redo・選別保存は、設定と履歴の参照を持つ新しいproject revisionを作る。書込みは期待する現行project revisionと一致する場合のみ行い、失敗時は操作単位のsavepointから戻す。ホストが外側のtransactionをcommitした後に反映される。
- メディアの編集は `AssetKey { media_id, revision_id }` と、その時点でカタログが証明するSHA-256・バイト長を記録する。固定／採用／除外、0始まりの順序、撮影日時、イベントの編集は一括適用できる。撮影日時のoffset欠落はそのまま保持する。同じ対象の判断はinclude・pin・excludeのうち1つ。既に古い版に対する編集がある場合は、その編集を明示的にclearしてから現在版へ適用する。同じバッチで両方を行える。
- Undo・Redoは保存済みの手動編集バッチを対象とする。設定更新・再選別を挟んでも手動編集の履歴は維持する。Undo後に新しい編集を加えると新しい履歴へ進み、以前のrevisionから旧編集や旧選別結果を読み出せる。

## 現在のカタログから再選別

1. ホストは `CatalogSnapshot::new` に一貫した現在版の一覧を渡す。既知の利用不能な行も含める。未取得・互換性のない特徴量は自動候補に入れず、件数や手動編集に対する理由を返す。入力スナップショットのSHA-256は順序に依存しない。
2. 画像特徴量にはP0-Cの正規化／hashと、P0-Dの画質指標および設定版1を要求する。完全一致は全体SHA-256・バイト長・必要時の衝突区別値を使う。連写を有効にするとdHash／pHashともに距離4以下、最大候補32件のP0-Dルールを使う。設定hash、規則の版、比較件数・未比較件数、採用理由・品質内訳を選別結果と一緒に保存する。
3. Pin・include・明示順序は配分前に確保し、月／日／イベント／連写の枠を消費する。除外は同一内容の候補にも適用する。期間内の分散と不足数は選別エンジンで計算する。競合は理由付きで保持し、手動設定を自動で緩和しない。
4. 固定した版が利用できず、同じSHA-256・バイト長・衝突区別値を持つ利用可能なコピーがあるときは、固定した論理キーを保持したまま実際に使うコピーのキーと `ExactCopy` を記録する。同じ論理IDの内容が新しい版に置き換わった場合は `StaleRevision`。新しい内容で自動置換せず、要確認として返す。

## UIと書き出しの接続

| API | 用途 |
|---|---|
| `project_page`／`current_project`／`get_revision` | プロジェクト一覧、現在版、履歴の読出し |
| `create_project`／`update_settings` | 期間・上限・出力の設定 |
| `apply_edits`／`edits_at`／`undo`／`redo` | 手動編集の適用と復元 |
| `regenerate`／`plan_header` | 自動選別の保存、進行中・過去の選別概要 |
| `saved_slots`／`review_page` | 採用順または理由の位置をカーソルにしたページ読出し。最大500件 |
| `burst_members_page` | 採用枠の連写アンカーと保存済み選別版を指定して、同じ連写の候補をページで読む |
| `manifest_seed` | 期待する現在版の保存済み計画から、パスを持たない書き出し入力を確定 |

書き出し入力は、project／selection revision、設定とカタログのSHA-256、前処理／特徴量／選別の版、1080p縦・横、30fps・1枚30フレーム、採用順と各素材の論理キー・実際のsourceキー・完全一致の証拠を含む。確定済み枠から採用理由と手動編集の概要も取り出す。レンダラーの理由欄に渡せる安定コードは `SlotReason::code` が返す。固定不能な手動採用、手動除外の版競合、明示枠の衝突等は書き出し前に解決する。空の計画や編集前の計画は書き出せない。素材の現在の読み取り可否と同じストリームのSHA-256はレンダラーが改めて検証する。

スキーマ版2は、採用枠がいる連写について、選別時に確定したメンバーと品質内訳を保存する。版1の計画と手動編集はそのまま読める。連写の候補を確認するには、現在の素材から再選別する。

## 検証

`rusqlite 0.43.0` とカタログのtransaction境界を使用する。独立試験ではSQLiteを同梱し、合成項目を使ってWALのローカルDBを閉じて開き直した。Windows x64 GNUの8件で、カタログのschema namespace、並行書込時のrevision競合、失敗した編集バッチと外側rollback、履歴の分岐、順序・配分・出力の再選別、期間外や交換済み版、完全一致コピー、書き出しの要確認条件を確認した。固定した依存をP0-Cと同じRustSecスナップショットで照合し、警告・脆弱性の検出は0件だった。製品カタログのアダプターとWPF接続は別途統合する。

```powershell
cargo +1.100.0 test --locked --manifest-path crates/projects/Cargo.toml
cargo +1.100.0 test --release --locked --manifest-path crates/projects/Cargo.toml
```

Windows GNUでのSQLiteのビルド設定は [P0-Eの再現手順](archive/poc-catalog.md) と共通。実写真、クラウド、元素材の書込みは試験に使用していない。
