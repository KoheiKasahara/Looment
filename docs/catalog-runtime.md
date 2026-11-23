# ローカル索引・画像worker基盤

2026-11-23 / [Issue #6](https://github.com/KoheiKasahara/Momentia/issues/6)

`crates/catalog` は Windows の製品用カタログと `momentia-media-worker.exe` を提供する。P0-E の Windows ファイルガード、走査、SQLite 起動・バックアップ処理を共有し、`pocs/catalog` のベンチマークと復旧試験の入口を維持した。[P0-E の測定](poc-catalog.md)

## 索引・改訂・完全一致

- `SourceId` はUUID。アプリ内で発行する `MediaId`・`RevisionId`・`JobId` は独立した整数ID。Windows のボリュームシリアル、128ビットfile ID、mtime、サイズ、UTF-16相対パスを使う。既知の同一・包含ルートを拒否する。ボリュームの直接マウントとNTFSを確認し、各ディレクトリをガードした上でreparse・offline・recall・unpinned属性のパスを除外する。[Windows FILE_ID_INFO](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_info)・[Windows属性](https://learn.microsoft.com/en-us/windows/win32/fileio/file-attribute-constants)
- 走査は一度に256件を書き、全列挙・live root 再確認・キャンセルチェックに通った世代だけ、未観測locationを `missing` にする。失敗や保留は過去の映像選定キーを保持する。再接続には同じルートのボリューム・file IDを要求する。
- 新しい location は確認済みの本文SHA-256を受け取ってから公開する。確認済みのコピーはそれぞれ自分の `MediaId`・改訂を持つ。長さ＋SHA-256で一致候補を引き、参照可能な代表画像と実byteが等しい場合に同じ完全一致groupにする。代表を確認できなければ独立した `byte_variant` とする。単一で曖昧さのない改名は元のfile ID、サイズ、mtime、SHA-256を照合して `MediaId` を継続する。
- メタデータに変化のない通常走査では画像本文を開かない。明示検証の `verify_all` は同じmtimeとサイズの置換も読み直す。内容が変われば新しい改訂を発行し、以前の改訂と他のコピーを残す。SQLiteトリガーでも既存改訂の変更・削除を拒否する。

HEIC/HEIF、動画、その他の既知の未対応形式は拡張子とファイル属性だけで一覧に含める。本文の読み込み、SHA-256取得、素材IDや改訂の発行を行わない。破損や符号化サイズ・画素数・画像worker予算の上限などの解析スキップは固定の理由コードを保持し、メタデータに変化のない再走査で再試行しない。保留中のプロバイダーの未対応・スキップ件数は不明として返す。

撮影時刻の由来は `original_exif`、`digitized_exif`、`modified_exif`、`file_mtime` または `unknown`。EXIFの壁時計時刻とoffset状態、元ファイルの更新時刻を保持する。既定の選別が使用できる日時は、#4 と同じく信頼済みの EXIF 撮影日時に限る。[選別PoC](poc-selection.md)

## 保存元の扱い

`DriveMirror`、`DriveStream`、`UnverifiedProvider` は登録時から判定保留として記録し、それぞれの準備案内を返す。列挙、属性取得、本文の読み込みをしない。登録済みのプロバイダー範囲をローカルとして登録し直す要求も、既知パスの比較で拒否する。ネイティブ走査は直接マウントされたローカルNTFSを明示選択したルートに限る。Windowsの属性で把握できない任意の同期プロバイダーを自動識別する機能は提供していない。[Google Drive のミラーとストリーミング](https://support.google.com/drive/answer/13401938)・[Driveのオフライン準備](https://support.google.com/drive/answer/2375012)

必要なファイルだけをユーザーがWindows側でオフライン保存し、アプリが生成した空のローカル取込フォルダにコピーできる。信頼済みホストが確認済みファイルを1つ指定すると、そのファイル名だけを登録してガードし、同じ場所の他のファイルは列挙しない。Momentiaは元のDriveファイルをコピー操作の入力として開かない。ローカル取込コピーの保存先は `%LOCALAPPDATA%\Momentia\media-intake` 内。

## worker、キャッシュ、復旧

- 単一のカタログwriterがSQLite WAL、外部キー、`synchronous=FULL` を使用する。保存先は Windows Known Folder の固定NTFSにある `%LOCALAPPDATA%\Momentia\catalog`。アプリIDとschema versionを読み取りで照合し、同名の別SQLiteファイルはWALに変更せず拒否する。DB、writer、WAL、SHM、rollback journalのハードリンクとreparseも拒否する。[SQLite WAL](https://www.sqlite.org/wal.html)
- カタログv3は保存元・素材IDの索引を持つ。保存元ごとに要求されたページ分だけを取得して統合し、採用フィルターは保存済み計画の素材キーを探す。旧版DBとバックアップをv3へ移行しても保存済み選別版を読み出せる。[実索引と候補ページの5万件試験](desktop-index-scale.md)
- 書込APIを持つRustホストがジョブを永続化する。キューは32件、解析要求は最大64候補、列挙workerの結果チャネルは32枠、内部フレームは最大400 KiB。ページ取得は最大500件。ホストのバックグラウンドで `run_next` を実行し、別の読み取り専用 `ProgressReader` で待機・進捗を取得できる。
- 固定の子exeをshellなしで起動し、Windows Job Objectに割り当てた後に要求を送る。子プロセスは1つ、Job Objectの最大コミット量は512 MiB。画像処理でも #3 のメモリ予算を使用する。期限・キャンセルではJobを閉じて終了させ、終了が確定するまでは同じexecutorで後続workerを起動しない。[Windows Job Objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects)・[画像PoC](poc-images.md)
- 1ファイルずつ検証済み読み取りハンドルを開き、最大100 MiBまでローカル作業コピーにSHA-256付きで保管する。同じコピーを既存の JPEG/PNG解析と選別特徴量に渡す。元EXIF/GPSはサムネイルに含めず、DBには判定できた撮影日時と選別用の数値だけを保存する。正規化・hash・特徴量・設定の版を持つ。[選別PoC](poc-selection.md)
- 2 GiBのPNGキャッシュは最大512 KiBの派生画像を同一ボリュームで確定し、サイズ・SHA-256を照合する。最終参照順で未pinのキャッシュを追い出す。job pinは終了・復旧で解放し、DBにない生成済みキャッシュや消失したファイルの参照を回復時に整理する。
- 起動時は実行中だったjobを中断状態にし、復旧済みのsourceも次の確認まで利用不可として返す。ユーザーが持つバックアップIDだけを復元に利用する。復元前に現DBのバックアップを確定し、schemaと整合性を検査したバックアップをSQLite Backup APIで復元する。バックアップには再生成可能なPNGや元写真を含めない。[SQLite Online Backup API](https://www.sqlite.org/backup.html)

## ホスト契約

| 用途 | Rust API |
|---|---|
| 開始 | `Catalog::open`、`MediaWorker::installed`。生成デモは `Catalog::open_synthetic_sandbox` で隔離 |
| 保存元 | `register_source`、`rebind_source`、`sources_page`、`prepare_local_copy`、`register_confirmed_copy` |
| 実行 | `queue_scan`、`queue_analysis`、`run_next`、`progress_reader`、`cancel_queued` |
| 一覧・描画 | `media_page`、`source_entries_page`、`selection_page`、`thumbnail(RevisionId)`、`begin_cache_lease`、`pin_thumbnail`、`release_cache_lease` |
| プロジェクト | `project_transaction`。信頼済みRustの `project_*` スキーマで同じwriterを使う |
| 出力 | `approve_render_source` で現在の選択キー・完全一致証拠とlive rootを照合。`protected_roots_page` で出力先除外を得る。未確認プロバイダーのルートは文字列範囲としてのみ扱う |

一覧の応答は元画像のパスを持たない。承認済みのルート・相対パスを返すAPIはRustレンダラー専用で、レンダラーも書き出し前に本文のSHA-256と長さを検証する。SQLの引数化と失敗の固定エラーコードを使用し、素材のパスをアプリログやUIプロトコルに載せない。

## 確認範囲

Windows 11 Home x64（26300.9974）、内蔵NVMe NTFSで合成素材のみを使用。実子workerでJPEGの索引、正常/明示再走査、親子重複、Unicode長パス、改名、mtime保持変更、同一byteの別コピー、PNGの取得、job期限/取消、停止状態の復旧、バックアップ復元、限定取込を確認した。キャッシュ上限を小さくした試験でpinとLRUの順序を確認した。P0-Eの復旧試験を共有処理に対して再実行した。

未対応の合成HEICとMOV、および符号化サイズ超過の合成JPEGは、本文を開くと共有違反になる状態で走査した。未対応2件、解析スキップ2件、利用可能1件を正しくページ取得し、変更なし再走査では追加解析0件だった。合成 `DateTimeDigitized` と元ファイルmtimeは表示用に保持され、選別用の信頼済み日時には入らなかった。

外付けHDDの途中抜去、実際のDriveプロバイダー、製品UIと子workerを合わせたメモリ、製品パッケージでの配布検証は残る。物理5万枚や真のcold cacheの計測はこの変更で繰り返していない。[P0-Eの既存証跡](poc-catalog.md)

直接依存は既存の画像・選別PoC、固定済み `rusqlite` 0.43.0（MIT、SQLite 3.54.1を含む）、`windows-sys` 0.61.2、`sha2` 0.11.1、`serde` 1.0.229、`serde_json` 1.0.154（後者4件はMITまたはApache-2.0）。2026-11-23にcrate lockのregistry 66件を OSV API で照合し、該当は0件だった。ライセンスと更新状態は出荷成果物のSBOMで再確認する。[OSV](https://google.github.io/osv.dev/post-v1-querybatch/)・[SQLite 3.54.1](https://www.sqlite.org/releaselog/3_54_1.html)

P0-E と同じ Windows GNU toolchain・w64devkit の `$kit` を使う。

```powershell
$env:CC_x86_64_pc_windows_gnu = Join-Path $kit 'gcc.exe'
$env:AR_x86_64_pc_windows_gnu = Join-Path $kit 'ar.exe'
$dlltool = Join-Path $kit 'dlltool.exe'
$env:CARGO_ENCODED_RUSTFLAGS = @('-C', 'link-self-contained=yes', '-C', "dlltool=$dlltool") -join [char]0x1f
cargo +1.100.0-x86_64-pc-windows-gnu test --locked --release --all-features --manifest-path crates/catalog/Cargo.toml -- --test-threads=1
cargo +1.100.0-x86_64-pc-windows-gnu test --locked --release --features decode-benchmark --manifest-path pocs/catalog/Cargo.toml -- --test-threads=1
```
