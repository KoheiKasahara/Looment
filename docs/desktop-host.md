# デスクトップホスト（`crates/desktop-host`）

`looment-desktop-host.exe` は、WPF の画面から起動される Rust のプロセスです。カタログ（SQLite）の唯一の書き込み役として、写真フォルダー、プロジェクト、選別、編集履歴、走査・解析・書き出しのジョブを管理します。画面とのやり取りは標準入出力の JSON Lines で、形式は [通信プロトコル v1](../desktop/protocol/README.md) に定義しています。

## 起動と終了

- 引数は受け付けません。引数がある場合、または親から `SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX` が継承されていない場合は、起動を拒否します。
- 実行ファイル名と、WER の `LocalDumps` の保存先がローカルであることを確かめてから、カタログを開きます。
- 別のホストがカタログを使用中の場合は、最初の要求に `host_catalog_in_use` を返して終了します。
- 標準入力が閉じられると、進行中のジョブを取り消して終了します。

## ビルドの種類

通常のビルド（既定の feature）が配布版です。テスト用の機能は Cargo の feature とビルド時の環境変数で切り替え、通常版のデータには触れません。

| ビルド | モード | 用途 |
| --- | --- | --- |
| 既定 | `personal_local` | 配布版。利用者が登録したローカルフォルダーを扱う。FFmpeg は exe と同じフォルダーの `encoder\` を起動時に検査して使う |
| 既定 + `LOOMENT_PERSONAL_TEST_NAMESPACE` | `personal_local` | 通常版と同じ動作を、別のデータフォルダー（`LoomentPersonalTest…-<GUID>`）で試す |
| `--features synthetic-test` + `LOOMENT_SYNTHETIC_TEST_NAMESPACE` | `synthetic_only` | 生成した合成写真（`demo_create`）だけを扱う。FFmpeg のフォルダーは `encoder_configure` で指定する |
| `--features local-source-test` | `synthetic_only` | ビルド時に埋め込んだ合成フォルダー（`LOOMENT_LOCAL_SOURCE_TEST_SCOPE_JSON`）の登録と解析を試す |
| `--features catalog-scale-test` | `synthetic_only` | 5 万件の索引を使った読み取り専用の試験 |

`synthetic_only` のビルドに `LOOMENT_SYNTHETIC_TEST_WIDE=1` を付けると、合成デモの写真が増えます（40 枠を超える候補ページの試験用）。通常版のビルドに `LOOMENT_SYNTHETIC_TEST_NAMESPACE` を設定すると、ホストは起動を拒否します。各テストの手順は [テストと検証](testing.md) を参照してください。

## 扱う範囲

`personal_local` のホストが扱うのは、登録した写真フォルダー（最大 8 個）の中身だけです。選別候補は、そのムービーが選んだフォルダーと現在登録されているフォルダーの両方に属する素材です。解析は 1 フォルダーあたり 10,000 件、選別の対象は合計 20,000 件まで（超えると `catalog_scope_limit`）です。書き出しの前にも、各素材の SHA-256 と長さが登録したフォルダーの内容と一致することを確かめます。

ジョブの履歴、個別の取得、キャンセル、再試行は、現在の範囲（プロジェクトとフォルダー）に属するものだけが対象です。

## ジョブ

人物優先の準備（または顔スマートクロップ用の顔位置検出）は、プロジェクトで有効にした後の選出時に `people_prepare` で行います。1 回に最大 32 件の保存済みサムネイルを扱い、写真の版・検出処理の版に対応する選出用の点数と、顔重心（千分率の `(x, y)` 座標のみ。切り抜き画像や個人識別情報は保存しません）をカタログに保存します。次の選出では未処理分だけを調べます。縮小画像がない場合や Windows の顔検出が使えない場合も、時間と画質による選出を利用できます。

走査（`scan_start`）、画像の解析（`local_source_analysis_confirm`）、書き出し（`export_start`）は、同時に 1 ジョブだけ実行します。画像解析ジョブの中では、1 つのワーカー内で最大 2 スレッド並列、さらに PC の余力に応じて最大 2 個のワーカーで写真を並列に処理します。

- 実行中は `job_get` で進捗を取得し、`job_cancel` で取り消せます。承認済みの解析中は `job_get` で現在のページのサムネイルも取得できます。ほかのカタログ操作には `host_busy` を返します。
- 進捗は実際の件数で返します。走査は観測・解析した件数、書き出しはステージングとエンコードのフレーム数です。母数が決まっていないときは `total:null` です。
- ワーカーと FFmpeg の子プロセスは Windows Job Object に入れ、取り消しや時間切れのときは Job ごと終了させます。
- ジョブのスレッドが異常終了した場合、以降の要求には `host_job_failed` を返します。WPF はこれを切断として扱い、ホストを 1 回だけ起動し直します。
- ホストを起動し直すと、終わっていなかったジョブを `interrupted`（理由 `host_restarted`）にします。走査と書き出しは `job_retry` で再試行します。画像解析を再開するには、利用者が対象件数を改めて確認して承認します。
- 保存されたジョブは `jobs_page` で新しい順に読めます。応答に保存先や写真フォルダーのパスは含めません。

プレビュー用のビート解析（`beat_cuts`）、簡易波形プレビュー（`music_waveform`）、選ばれた写真・動画の一括コピー（`export_photos`）、カバー画像保存（`export_cover`）はジョブではなく、要求の中で処理します。`beat_cuts` は書き出しと同じ方法で書き出し計画と BGM の証拠を作り、レンダラーの作業領域の一時フォルダーに曲をコピー・照合して PCM にし、ビートに合わせた各写真の長さを返します。`music_waveform` は 1〜5 曲を 8 kHz PCM にデコードして正規化した音量バー配列と総再生時間を返します。`export_photos` と `export_cover` は現在の版の保存済み選別結果から原本を読み取り専用で照合し、保護対象ルート外の出力先へ上書きせずに書き出します。ジョブの実行中は `host_busy` を返します。

## 書き出し

`export_start` は、プロジェクトの現在の版に保存された選別結果から書き出し計画を作り、ジョブとして固定します。

1. 計画には、プロジェクトと選別の版、設定（書き出しの画質とビートに合わせた切り替えを含む）、各素材の版・バイト長・SHA-256 を入れ、パスは入れません。要確認の項目が残っている場合は `selection_plan_needs_review` を返します。
2. 前後のタイトルスライドを含めて 10 分を超える場合は `export_duration_limit` を返します。
3. 出力先は `.mp4` の絶対パスに限り、登録した写真フォルダー（一覧から外したものを含む）とアプリのデータフォルダーの中は拒否します。既存のファイルは上書きせず、`export_output_exists` を返します。
4. `music_path` を付けると BGM を入れます。`extra_music_paths`（最大 4 曲）を続けて流し、`music_options` で開始位置・音量・くり返し・複数曲のクロスフェード（`crossfade_ms`）を指定します。ホストは要求の時点で各曲のバイト長・SHA-256・形式を計画に固定し、パスは計画とは別のテーブルに保存します。プロジェクトで「ビートに合わせて写真を切り替える」が有効な場合は、BGM があるときだけ計画の `beat_sync` を有効にします（無音の書き出しでは一定の間隔のまま）。
5. 必要な FFmpeg がない場合は、`encoder_unverified`（一式が見つからない・ハッシュが一致しない）、`encoder_soundtrack_required`（BGM に無音構成を使おうとした）、`encoder_extended_required`（ズーム・ビートに合わせた切り替え・動画素材・個別秒数・縦写真ペア・`PhotoBlur` 背景・動画元音声ミックスに無音構成を使おうとした）を返します。
6. 再試行は同じ計画と出力先を使います。検証済みの音声がジョブに残っていれば、元の曲は開きません。残っていない場合、曲のファイルが変わっていれば `export_music_changed`、見つからなければ `export_music_unavailable`、読めない形式なら `export_music_unsupported` になります。
7. MP4 を保存した直後に処理が止まった場合も、再試行でレンダラーの記録と保存済みファイルの内容を照合して、完了として回復します。
8. 書き出しスレッドの実行中は `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)` で Windows のアイドルスリープを抑止し、完了・中断・エラー時のいずれでも終了時に自動で解除します。

MP4 の作り方と検査の詳細は [MP4 レンダラー](renderer.md) を参照してください。

## ビルド

Windows x64 で、Rust 1.100.0（`x86_64-pc-windows-gnu`）と MinGW-w64 の `gcc.exe`・`ar.exe`・`dlltool.exe` を使います。通常は `tools/dev/Build.ps1` がホストとワーカーをビルドして WPF と同じフォルダーに置きます。個別にビルドする場合は、ホストとワーカーを同じリビジョンから作り、同じフォルダーに置きます（内部メッセージの形式が一致する必要があるため）。

```powershell
$env:CARGO_TARGET_DIR = Join-Path (Get-Location) 'crates/desktop-host/target'
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/catalog/Cargo.toml --bin looment-media-worker
cargo +1.100.0-x86_64-pc-windows-gnu build --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml
cargo +1.100.0-x86_64-pc-windows-gnu test --offline --locked --release --manifest-path crates/desktop-host/Cargo.toml
```

GNU ツールチェーンの環境変数の設定は [テストと検証](testing.md#準備) を参照してください。実ホストを使った結合テストも同じ文書にまとめています。
