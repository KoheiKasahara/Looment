# P0-E ローカル索引・差分走査の検証

2026-11-23 / [Issue #5](https://github.com/KoheiKasahara/Momentia/issues/5) / [技術決定](architecture-decision.md)

Windows 11 Home x64 26H2（26300.9974）、AMD Ryzen AI 5 340、内蔵 NVMe SSD の NTFS で合成素材を使った。ローカル索引の復旧試験5件、100〜50,000件のメタデータ走査、12MP RGB JPEG 100枚の実デコードを確認した。今回の対象はローカル合成試験で、外付けHDDと実際の Google Drive の検証は残る。

## 索引と欠損の確定

- `SHGetKnownFolderPath(FOLDERID_LocalAppData)` で取得したローカル固定NTFS配下にDBを作る。ルートとDB置き場の重複を拒否する。既存のDB、WAL、SHM、rollback journal、writer ファイルは属性とハンドルのリンク数を検査し、reparse や複数のハードリンクがあれば書き込み前に拒否する。[Known Folder API](https://learn.microsoft.com/en-us/windows/win32/api/shlobj_core/nf-shlobj_core-shgetknownfolderpath)
- データベースごとに Windows の排他共有モードで開いたファイルハンドルを保持する。SQLite は WAL、`synchronous=FULL`、外部キー、4 MiBのページキャッシュを使用。発見済みファイルを256件ずつ確定し、一覧はカーソルと最大500件でページングする。走査中に全件をメモリへ蓄積しない。[SQLite WAL](https://www.sqlite.org/wal.html)
- ルートはアプリ発行UUID、ルートとファイルの識別は NTFS のボリュームシリアルと128-bit file ID。相対パスはUTF-16コード単位を保存する。同一または包含するルート登録を拒否する。同一のルートIDで保存場所を再登録できる。個別のファイル移動ではパスごとに location を保持し、製品の恒久 `MediaId` と手動修正の引き継ぎは #6 で扱う。[FILE_ID_INFO](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_info)
- 正常に全体を列挙し、最終キャンセルチェック直後にルートを開き直して同一性と可用性を確認できた場合に限り、未観測行をまとめて `missing` にする。途中でアクセスや読込に失敗したときや未確認のサブツリーがあるときは既存行の欠損確定を保留する。前に確定したバッチは残し、次の世代で再走査する。
- `Metadata` は画像本文を開かない。`HashChanges` は識別子・サイズ・更新時刻と既存SHA-256から必要なものだけを読み直す。明示指定の `VerifyAll` は同一統計の内容変更も1ファイルずつSHA-256で検出し、改訂を更新する。データハンドルで同一性と読込前後の状態を照合した。同一統計の書換えに備えた出力時の内容照合は #6/#9 に引き継ぐ。
- Backup APIで排他的に作成した一時DBへコピーし、`quick_check` と同期後、同じボリュームに上書きなしで確定する。WALを使用中の元DBをファイルコピーしない。[SQLite Backup API](https://www.sqlite.org/backup.html)

## 未確認の保存元

走査対象として明示登録したネイティブのローカルNTFSだけを走査する。reparse、offline、recall、unpinned 属性を検出したパスは開かず、欠損確定も保留する。クラウドプロバイダーと宣言されたソースには一律保留状態を返し、存在確認・列挙・本文読み込みを行わない。Windows属性の不在からクラウドファイルのローカル常駐を推定しない。ローカルとして登録された任意の同期フォルダを自動判別する機能は提供していない。[Windowsファイル属性](https://learn.microsoft.com/en-us/windows/win32/fileio/file-attribute-constants)・[Google Drive のミラーとストリーミング](https://support.google.com/drive/answer/13401938)

ミラー、ストリーム、offline、online-only、状態不明、停止、ログアウトを模した合成テストでは、全て同じ保留経路に入りファイルシステムへの走査コールが0件だった。実ドライバーでの取得・通信の検証は行っていない。Drive対応を開く前に、ミラーとストリーミング・オフラインの判定根拠、明示読込、切断時に欠損確定しないことを、検証用アカウントと合成素材で試験する。[Google Drive の offline 利用条件](https://support.google.com/drive/answer/2375012)

## Windows の復旧試験

| 試験 | 確認結果 |
|---|---|
| 同一元・親子重複・Unicodeと260文字超 | 同一/包含を拒否し、長い日本語パスを相対パスのまま索引に保存 |
| 元のパス消失・同じ場所の別ルート | 別ルートを拒否し欠損を確定しない。同じNTFSディレクトリを移動後に再登録するとUUIDとlocation IDを保持 |
| 同サイズ・mtimeの書換え | 通常の再走査は本文0バイト。明示検証でSHA-256の差を検出し改訂を進める |
| 中断・共有違反・列挙中のファイル消失・完了直前エラー | 既存の行は保持され、再開して全走査が終わったときだけ欠損1件を確定。ページングとバックアップからの照合も通過 |
| 停止した子worker | 256件のバッチ確定後に意図的に停止させ、親の期限で終了できることを確認。同じDBを再度開くとwriterロックが解放され、欠損を誤確定せず再開 |
| ジャンクションとDBの別名 | ソースのジャンクションを辿らず、DB置き場のwriter・DB・WAL・SHM・journalのハードリンクとjournalのジャンクションを拒否。合成原本の内容と更新時刻を保持 |

本番UIや物理切断はこの試験の対象外。完了前のエラー注入とプロセス強制終了はローカルSSD上で実施した。

## 性能

| 素材 | 候補 | 初回 / 変更なしの壁時計（秒） | CPU時間（秒） | private bytes標本の最大（MiB） |
|---|---:|---:|---:|---:|
| 462バイト JPEG | 100 | 0.015 / 0.013 | 0.016 / 0.000 | 1.58 / 1.57 |
| 462バイト JPEG | 1,000 | 0.138 / 0.202 | 0.109 / 0.156 | 1.99 / 2.03 |
| 462バイト JPEG | 10,000 | 2.501 / 1.547 | 1.438 / 1.250 | 5.88 / 5.88 |
| 462バイト JPEG | 50,000 | 8.087 / 5.105 | 7.047 / 4.266 | 6.50 / 6.58 |
| 4,000×3,000 RGB JPEG | 100 | 31.614 / 0.724 | 28.797 / 0.031 | 50.63 / 2.34 |

小型JPEGの行はメタデータ走査で、画像本文・デコードは初回も0。先に書き込んだ合成素材を使った新規DBと変更なしDBの対比較で、OSのキャッシュを消していない。NVMeのみ、各1回の記録。小型5万件の数値は50,000枚の12MP画像をデコードした場合の性能へ外挿できない。[測定値とread bytes](../pocs/catalog/windows-benchmark.json)

12MP batch は6,883,929バイトの RGB JPEG 100個を読み、初回に索引SHA-256で688,392,900バイト、#3の画像workerでも同量を読み、同じダイジェストを確認した。格納済み改訂に変更がない再走査では本文バイト、SHA読込、デコードを全て0に抑えた。全100個の原本ハッシュと更新時刻が実行前後で一致した。2回の読込はPoCの境界によるもので、製品のworkerには検証した同一スナップショットを渡す。[画像PoC](poc-images.md)

メモリは単一のベンチマークプロセスの Windows `PrivateUsage` を約10ms間隔で採取した値で、#3の予約量のピークは74.91 MiBだった。UIやWebView2、別workerプロセスとの合計1GiB条件は実装統合後に確認する。`process_read_bytes` は操作中のプロセスI/O転送カウンターで、SQLiteなどの読み込みも含み、物理ディスクアクセスには置き換えられない。[Windows private bytes](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex)

## 依存と再現

Rust 1.100.0 Windows GNU、w64devkit 2.11.0の GCC 16.2.0、Rustの自己完結リンクを使用。`rusqlite` 0.43.0（MIT）の `backup`/`bundled`/`cache`、`libsqlite3-sys` 0.40.0（MIT）と組み込まれる SQLite 3.54.1（public domain）、`sha2` 0.11.1、`windows-sys` 0.61.2（後者2件はMITまたはApache-2.0）を固定した。SQLite ソースIDは `555e07ef33f69a0957d24d8e555b702464a131d6f1607f4c3c1e4551e8e6ca76`、同梱 `sqlite3.c` のSHA3-256は `e2b869d3003b33c942b7dd7063604fbc53553e1b66609570df39b9b7b558ee81` で公式値と一致。[rusqlite](https://github.com/rusqlite/rusqlite/releases/tag/v0.43.0)・[SQLite 3.54.1](https://www.sqlite.org/releaselog/3_54_1.html)・[SQLite の著作権](https://www.sqlite.org/copyright.html)

2026-11-23に固定したregistryパッケージ62件（オプションの画像検証とビルド依存も含む）をOSV APIで確認し、該当するアドバイザリは返らなかった。rusqlite公式の3件は0.43.0の対象範囲外。SQLiteの公式一覧を同梱元の3.54.1に照合し、掲載された WAL-reset、FTS、WAL処理などの修正を確認した。ユーザーのSQLや拡張読み込みを提供しない。配布時には実成果物のランタイムと推移依存をSBOM・第三者表示に含める。`decode-benchmark` の画像依存と、合成素材作成の Python/Pillow は測定用。[rusqlite advisories](https://github.com/rusqlite/rusqlite/security/advisories)・[SQLite CVE一覧](https://sqlite.org/cves.html)・[OSV API](https://google.github.io/osv.dev/post-v1-querybatch/)

リポジトリのルートで以下を実行する。`$kit` は [P0-Bで固定した w64devkit](poc-encoder.md) の `bin`、`$python` は Pillow 13.0.0 が入ったローカルの Python 3.14 のパス。Rustとライブラリを取得した後の走査と測定はローカルで動く。

```powershell
$env:CC_x86_64_pc_windows_gnu = Join-Path $kit 'gcc.exe'
$env:AR_x86_64_pc_windows_gnu = Join-Path $kit 'ar.exe'
$dlltool = Join-Path $kit 'dlltool.exe'
$env:CARGO_ENCODED_RUSTFLAGS = @('-C', 'link-self-contained=yes', '-C', "dlltool=$dlltool") -join [char]0x1f
cargo +1.100.0-x86_64-pc-windows-gnu test --locked --release --features decode-benchmark --manifest-path pocs/catalog/Cargo.toml -- --test-threads=1
cargo +1.100.0-x86_64-pc-windows-gnu build --locked --release --features decode-benchmark --manifest-path pocs/catalog/Cargo.toml
& $python -B pocs/catalog/benchmark.py --exe pocs/catalog/target/release/momentia-catalog-poc.exe
```

測定用のDBと合成素材は LocalAppData の専用ディレクトリに作成する。12MPのみを測り直す場合は `--only-12mp` を使う。外付けHDDの途中抜去・ドライブ文字変更・復帰、実Google Driveでの全モードと無断取得の観測、真のcold cache、UI/workerを含めたメモリ、ファイル移動と手動編集の結合は残るゲートとして扱う。
