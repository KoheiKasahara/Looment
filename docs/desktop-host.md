# Windows デスクトップホスト

WPF は隣接する `looment-desktop-host.exe` を引数なしで起動する。ホストは Windows の `SEM_FAILCRITICALERRORS` と `SEM_NOGPFAULTERRORBOX` が親から継承されていることを確認する。標準入出力はローカルの JSON Lines v1 に使う。要求64KiBと応答1MiBの上限、版・引数・ID・ページサイズを検証する。生のパス、例外、SQL は応答に出さない。エンコーダのフォルダーと出力先は画面で明示選択する。[通信仕様](../desktop/protocol/README.md)

## 合成試験の範囲

通常のホストは `personal_local` で、利用者が登録したローカルフォルダーを扱う。`synthetic-test` を指定してビルドしたホストは `synthetic_only` で、生成画像、生成したEXIF、未対応形式と破損画像の見本を使用する。試験のSQLiteと原本フォルダーは個人用のカタログ領域から分離する。生成時に記録したボリューム・ファイルID、ファイル長、SHA-256の記録を用い、認めた名前だけをワーカーに渡す。許可済みパスの実体をワーカーのハンドルで照合し、JPEG/PNGは実際にコピーしたバイト列を照合してからデコードする。HEICと動画はメタデータだけ扱う。プレビューは承認済み素材の現行IDと生成時のバイト証拠に結び付ける。

ホストと画像ワーカーは同じリビジョンでビルドし、2本を一緒に置く。許可リストを理解する内部メッセージ v4 は新しいメッセージ名を使い、旧版ワーカーでの受理を防ぐ。ローカル合成試験の範囲は固定NTFS上の生成デモと、試験認可を組み込んだ外部生成フォルダー。私的な写真、実際のGoogle Driveや外付けHDDは試験対象外。[ローカル保存元の登録境界](local-source-enrollment.md)

通常版は `project_create` で空のプロジェクトを作成し、登録したフォルダーの写真を扱う。合成写真を生成する `demo_create` は `synthetic-test` ビルド専用。既存カタログは同じ場所で開き、過去の処理履歴には従来の識別子を使用する。初期走査は `scan_start` で開始し、正常終了を確認してから再選別できる。再起動後はプロジェクトと編集履歴を開ける。保存元の利用可否は走査で更新する。未対応・解析不能・撮影日未解決は個々の項目および要確認一覧に反映する。選別版を指定した連写候補とサムネイルを開き、採用差し替え、Undo/Redoを実行できる。手動編集は期待版に一致する場合だけ適用する。

採用・不採用の候補ページは、指定された保存済み選別版の全枠を対象に、論理素材キーで索引照合する。ホストは最大101行分の候補だけを取り出し、最大100行を返す。未対応HEIC・動画は既存の保存元一覧で確認できる。既存の選別版は同じ採用枠を返し、現在のカタログの状態は走査・再起動後に更新される。

連写分割は保存済み選別版と、その版の複数枚の連写に属する素材を確認して記録する。再選別すると指定素材が独立した連写単位となり、イベント・撮影日時と日別・イベント別などの枠制限は継続する。分割は素材のrevisionとバイト証拠に結び付き、変更された編集対象は要確認になる。完全一致の重複は既存の選別規則に従う。元の選別版のグループは保持する。

## ジョブとMP4

走査と書き出しはアプリ専用SQLiteの単一writerをバックグラウンドへ移して1件ずつ行う。処理中に `job_get` と `job_cancel` を使える。別のカタログ操作には `host_busy` を返す。走査は観測と解析の件数、書き出しはステージとエンコードの実数に基づいて進捗を返す。MP4は検証と公開が完了して成功となる。有効なワーカーとエンコーダの子プロセスは Windows Job Object で管理する。親の標準入力が閉じた場合は進行中の仕事を取り消して終了する。ジョブのスレッドが異常終了した場合、ホストは以降の要求に `host_job_failed` を返す。WPFはこれを切断として扱い、応答がなくなった場合と同様にホストを自動で1回だけ起動し直す。新しいホストは中断したジョブを `interrupted` にし、WPFは保存済みの状態を読み直す。開始要求が保存済みかは分からない場合があるため、書き出しや走査などの中断した操作は自動で再送しない。再接続に失敗した場合だけ画面に「再試行」を表示し、安全設定の確認に失敗した場合はアプリ本体の再起動を案内する。

明示設定されたP0-BのFFmpeg/ffprobeとDLL一式を使用し、開始時にファイルのハッシュを照合する。書き出しの計画・出力先はジョブ作成時に保存する。前後スライドを含めて10分以内の確定計画から、素材ごとの版・バイト長・SHA-256・衝突区分をレンダラーに渡す。登録済み保存元とアプリ領域を出力先の除外に含める。書き出しはH.264 1080p/30fps、1枚あたり0.5〜10秒のMP4。既存ファイルへの上書きを拒否する。

`export_start` に `music_path` を付けると BGM 付きで書き出す。ホストはパスを確認し、設定済みのエンコーダが登録済みの BGM 一式であることを確かめてから、その場で音楽ファイルのバイト長・SHA-256・形式を計画に固定する。パスは計画に入れず `desktop_job_music` に保存し、リトライでは同じパスと固定値を使う。変更されたファイルは `export_music_changed`、見つからないファイルは `export_music_unavailable`（ジョブは `blocked`）、読めない形式は `export_music_unsupported` になる。P0-B のエンコーダで BGM を指定すると `encoder_soundtrack_required` を返す。`encoder_get` の `soundtrack` は BGM 一式かどうかを示す。音楽の扱いは [レンダラー](renderer.md) を参照。再起動時の進行中ジョブは中断として扱い、明示的なリトライで元の固定計画と出力先を使う。既に公開したMP4はレンダラーの保存済み受領記録と実体の照合で回復する。[レンダラー](renderer.md)・[P0-B](archive/poc-encoder.md)

保存済みのジョブは起動後も `jobs_page` で確認できる。既存データは保存済みの走査元ID、または書き出しの凍結計画のプロジェクトIDで照合する。新しいジョブでは同じ書き込みトランザクションで所有プロジェクトを記録する。別スコープのジョブは履歴、個別取得、キャンセル、再試行の対象外。受領記録と出力は従来どおり、同じ凍結計画との整合性を確認する。

## Windows x64 の再現手順

Windows GNU Rust 1.100.0 と、カタログの既定のビルド設定を使う。タスク専用GNU環境の `gcc.exe`、`ar.exe`、`dlltool.exe` を指定する。実行用の2本はWPFのビルド出力と同じディレクトリに置く。

```powershell
$env:CARGO_TARGET_DIR = Join-Path (Get-Location) 'crates/desktop-host/target'
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/catalog/Cargo.toml --bin looment-media-worker
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml
cargo +1.100.0-x86_64-pc-windows-gnu test --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml
```

独立した結合試験はビルド時に `LOOMENT_SYNTHETIC_TEST_NAMESPACE` を新しいGUIDに設定し、`--features synthetic-test` でホストを再ビルドする。次のテストは作成した合成写真とジョブだけを対象とし、既存のホスト利用とは別領域で行う。 `--encoder` を指定すると、設定したエンコーダでの書き出し、衝突、取り消し、回復と、独立したffprobeおよびフレーム連結点の復号まで検証する。

```powershell
$env:LOOMENT_SYNTHETIC_TEST_NAMESPACE = [guid]::NewGuid().ToString()
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml --features synthetic-test
py -B crates/desktop-host/tests/windows_host.py --namespace $env:LOOMENT_SYNTHETIC_TEST_NAMESPACE --host (Join-Path $env:CARGO_TARGET_DIR 'release/looment-desktop-host.exe') --encoder '<検証済みのBGM対応一式>'
```

`--encoder` に P0-B を指定すると、BGM 付きの要求が `encoder_soundtrack_required` で拒否されることを確認する。登録済みの BGM 一式を指定すると、合成 WAV を BGM にした書き出し、読めない形式と存在しないファイルの拒否、AAC 48kHz・2ch の音声と全編デコード、エンコード中の取り消し後に元の音楽ファイルを消してからのリトライまでを確認する。

個人用ホストの初回書き出しは `windows_personal_local.py` で検証する。ビルド時に `LOOMENT_PERSONAL_TEST_NAMESPACE` へ新しいGUIDを設定し、通常のfeature構成で作ったホストとワーカーを同じ試験用ディレクトリに配置する。その直下の `encoder/` に配布用のBGM対応一式を置く。ホストは初回起動で同梱一式を検出する。試験は手動設定が空のデータベースで合成WAVと写真からMP4を書き出し、H.264のフレーム数、AACのチャンネル数とサンプルレート、復号した音声に音があることを確認する。同じ試験で複数フォルダーの登録・除外・再追加を行い、再起動後のフォルダーIDと登録順を照合する。

```powershell
py -B crates/desktop-host/tests/windows_personal_local.py --host (Join-Path $testApp 'looment-desktop-host.exe') --scratch $newScratchDirectory --namespace $env:LOOMENT_PERSONAL_TEST_NAMESPACE
```

40枠を超える候補ページの試験では、新しい試験用GUIDに加えてビルド時に `LOOMENT_SYNTHETIC_TEST_WIDE=1` を設定し、ホストをビルドする。生成写真を50枚追加して48採用枠を作り、全候補・採用・不採用の全ページを保存済み枠と照合する。日付・イベント補正とUndo、再起動後の採用状態を同じホストで確認する。

```powershell
py -B crates/desktop-host/tests/windows_candidates.py --host (Join-Path $env:CARGO_TARGET_DIR 'release/looment-desktop-host.exe')
```

連写の結合試験は新しい試験用GUIDと標準の11件の合成デモを使う。ビルド時に `LOOMENT_SYNTHETIC_TEST_WIDE` を指定しない。試験は連写2枚の分割、イベント上限、版競合、再起動・再選別、Undo/Redo、原本のSHA-256と変更時刻を確認する。

```powershell
py -B crates/desktop-host/tests/windows_burst_split.py --namespace $env:LOOMENT_SYNTHETIC_TEST_NAMESPACE --host (Join-Path $env:CARGO_TARGET_DIR 'release/looment-desktop-host.exe')
```

2026-11-23のローカルWindows GNU試験ではカタログ7件、ホスト2件、通信例26件が通過した。ホストの結合試験では11件の原本を観測し、対応9件を解析して計20件の進捗を記録した。HEIC・動画は未対応、破損JPEGはスキップとなった。連写候補2枚からの差し替え、再起動とUndo/Redo、ホスト強制終了後の走査リトライ、既定5枚でのH.264 1920×1080・150フレームと連結点の復号を確認した。書き出し中の取り消しと再試行、公開後の中断を模したジョブ行からの受領記録回復も確認した。出力衝突時の既存MP4、および走査・復号・書き出しを通した原本のSHA-256と更新時刻は一致した。同じファイルID・長さ・更新時刻でバイト列だけ変えた合成素材は走査で拒否した。

Windows GNUのlockは、RustSec `8b75c83c3c9142dd18e93d75b8d895a13d285861` とcargo-audit 0.23.0で指摘0件。PNGを応答するBase64は既存の解決グラフにある `base64 0.22.1`（MIT OR Apache-2.0）を直接参照する。SQLite、画像、選別、レンダラーは各既存クレートの版を共有する。配布する実行ファイル、追加ランタイムと同梱通知は配布前監査の対象。[配布前監査](release-audit.md)
