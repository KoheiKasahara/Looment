# Windows MP4 レンダラー

[Issue #9](https://github.com/KoheiKasahara/Looment/issues/9) の Rust ライブラリ。対象は JPEG／PNG からの MP4。既定は無音で、利用者が選んだローカルの音楽を BGM として AAC で付けられる。BGM には音声処理を含む [BGM 用の FFmpeg 一式](archive/poc-encoder.md#bgm-用の構成) が必要になる。UI、カタログのアダプター、配布バイナリは別の変更で接続する。

## 呼び出し契約

- `Renderer::new` はアプリ管理のローカルジョブ領域と、検証済みの `VerifiedEncoder` を受け取る。ジョブ内の派生画像と manifest はローカルに保持する。この領域を共有・同期フォルダーに置かず、ユーザー ACL で管理する。
- `RenderPlan` はジョブ ID、project と selection の revision、設定 SHA-256、選別前処理の版、縦横 preset、合計10分以内で連続する 0 ベースの slot と理由を持つ。各 slot の論理選択 `selected` と実際に読む `source` を opaque SQLite `i64` の組で別々に保持する。全体 SHA-256、バイト長と byte variant も記録する。
- 呼び出し元のカタログは素材の revision を承認済みの root と相対ファイルへ引く。UI から root・入力パス・コマンドを受け取る API ではない。出力パスはバックエンドが確認した絶対パスに限り、末尾は `.mp4`。呼び出し元は未選択・新規登録分も含む全登録ルートを `ProtectedRoot` として毎回渡す。ホストはレンダー要求の確認・実行とルート登録を直列化する。異なる既存ファイルは競合として返す。
- `Control` は処理段階と数値だけを返し、別スレッドからキャンセルできる。同期の `render` は UI スレッド外で実行する。timeout はジョブ全体で確認する。
- BGM は `RenderPlan.soundtrack` にバイト長・SHA-256・コンテナ種別だけを固定する。ファイルのパスは計画と manifest に入れず、`render_with_soundtrack` の引数として別に渡す。無音の計画はこのフィールドを持たず、保存済みの計画と manifest の形は変わらない。`Soundtrack::inspect` は書き出し要求時に、写真と同じハンドル検査でローカルの通常ファイルを開き、先頭バイトで MP3・MP4／M4A・FLAC・WAV を判定して全体をハッシュする。上限は128MiB。

## 検証と再開

1. ジョブ・一時出力の作成前に、登録ルート全体を出力と作業領域に照合する。パスを開く前に DOS の大文字小文字・通常形式と拡張形式を正規化して比較する。取得可能なローカルルートはハンドルの最終パスでも照合する。declared provider は字句比較だけで、共有先・Drive を開かない。provider の別名や共有マッピングを管理する場合は既知の保護パスも登録セットに含める。この照合は staging のみで再開する場合にも行う。
2. manifest をローカルの同一ボリュームで原子的に確定する。選択と出力仕様、renderer 正規化版、FFmpeg のビルド名と EXE/DLL 一式の SHA-256 識別子、30fps／30N フレームを記録する。出力先は UTF-16 パスの SHA-256 で固定し、manifest に元のフルパスを書かない。同じジョブ ID に異なる manifest が来れば拒否する。
3. 入力の各パス要素を固定／リムーバブルのローカルドライブで確認し、Windows のファイルハンドルから境界と属性を確認する。junction・再解析点、オンライン専用属性と hard link を拒否する。原本は読み取り専用。実際にスナップショットへ書く byte stream のサイズと SHA-256 を照合し、そのスナップショットを共通の bounded JPEG／PNG デコーダーで再検証してから画素を読む。別の事前読込の結果を信用しない。
4. EXIF の向きを適用し、共通の sRGB8 前提で fit＋黒余白へ変換する。縮小は整数ビンの平均、拡大は最近傍。元の EXIF／GPS を転記しない。派生 PNG の SHA-256、元の revision に対応する SHA-256／長さ、正規化版と寸法を slot ごとの receipt に保存する。破損・中断で receipt と PNG が食い違えば再生成する。完全に検証済みの staging は元ドライブが切断されても再利用できる。検証済み staging のない素材が見つからなければエラーにする。
5. P0-B の最小構成は PPM をデコードする。正規化 PNG を保持し、同じ RGB 画素を試行専用の連番 PPM に渡す。入力名は ASCII 相対名。CPU 側 Windows Media Foundation の `h264_mf` を固定し、1写真1秒の 30fps、1920×1080 または1080×1920、H.264／yuv420p、音声なしで最初から生成する。[P0-B の実機結果とビルド条件](archive/poc-encoder.md)
6. 子は PATH や引数を UI に従わせず、固定 exe の絶対パスを `CreateProcessW` に渡す。作成時に Win32 Job Object を指定し、許可した標準入出力ハンドルだけを継承する。標準出力と標準エラーを別々に drain し、ffprobe の出力は2MiB上限。FFmpeg の進捗はローカルファイルから frame 数だけ読む。キャンセルや timeout 時は Job Object を終了する。Win32 ファイルシステムがブロックしている読み込みの即時中断は別の worker 管理で扱う。[UpdateProcThreadAttribute](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute)
7. BGM がある場合は写真の staging 後に、音楽ファイルを試行専用フォルダーへコピーし、同じストリームの長さと SHA-256 が固定値と一致したときだけ使う。FFmpeg には `soundtrack.bin` と判定済みの `-f`（`mp3`、`mov`、`flac`、`wav`）だけを渡し、最初の音声ストリームを 48kHz・ステレオ・16bit に変換する。動画より長い曲は切り、短い曲は無音で埋め、最後の2秒（2秒未満の動画では後半）をフェードアウトして、ちょうど N 秒分の PCM を作る。PCM のバイト数を照合し、SHA-256・元の長さと SHA-256・処理版・エンコーダ一式の識別子を receipt に保存する。再試行では検証済みの PCM を再利用するため、元の音楽ファイルがなくてもよい。エンコードでは PCM を `aac_mf` の 192kbps でステレオ AAC にし、映像と多重化する。曲のタグ・カバー画像・チャプターは転記しない。
8. 出力ボリューム上のジョブ専用一時ファイルを flush する。コピー元ファイルの読み取りハンドルを保持し、短い作業フォルダーから ffprobe で H.264/寸法/タイムスタンプ間隔/フレーム数/長さ/メタデータを照合し、FFmpeg で全編デコードする。BGM 付きでは映像1本と AAC（48kHz・2ch、`mp4a`）1本だけを受け付け、音声のデコード済みサンプル数と長さが N 秒から0.1秒以内であること、タイムスタンプの増加、タグの許可リストも照合し、音声も全編デコードする。0.1秒の許容は Media Foundation の AAC が加えるプライミングと末尾の詰め物のためで、Windows 実機で確定する。コピー先を公開ハンドルから再ハッシュし、検証済みのコピー元と一致することを確認した同じハンドルから上書きを許可しないリネームで確定する。容量不足などは I/O エラーとして返す。確定前に同じジョブの `publication.json` に検証済み SHA-256 と長さを flush して保存する。リネーム後に通知前の停止があっても、同一 manifest の再呼び出しが同じ出力バイトを確認して `recovered_publication` を返す。辞書上の同一性やファイル名だけでは復旧しない。リネーム前の停止で出力がなければ検証済み staging から全編を再生成する。実行中に同じジョブ領域を使う多重実行はファイルの排他ハンドルで拒否する。異常終了で残った一時 MP4 や PPM を再開入力に使わない。[FileRenameInfo](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_rename_info)

## ビルドと試験

Rust 1.100.0、Cargo.lock 固定。Windows x64、GNU ホストでも再現できる。GNU では `dlltool.exe` を含む既存の MinGW ツールディレクトリを現在の PATH に入れ、必要なら Rust 同梱リンクライブラリを選ぶ。

```powershell
$env:RUSTFLAGS = '-C link-self-contained=yes'
cargo +1.100.0-x86_64-pc-windows-gnu test --locked --manifest-path crates/renderer/Cargo.toml

$env:LOOMENT_ENCODER_DIRECTORY = '<検証済み FFmpeg/ffprobe と DLL のローカルフォルダー>'
cargo +1.100.0-x86_64-pc-windows-gnu test --locked --manifest-path crates/renderer/Cargo.toml -- --ignored --test-threads=1
```

BGM の統合試験（`renders_music_and_reuses_the_decoded_soundtrack` など）は、`LOOMENT_ENCODER_DIRECTORY` に登録済みの BGM 一式を指定して同じコマンドで実行する。P0-B を指定すると BGM の試験は失敗し、BGM の計画は `SoundtrackEncoder` で拒否される。

動画素材と写真のズームの受入試験は、配布用の拡張版 FFmpeg で生成した MP4 を全フレーム復号する。音声付きの合成動画では中央1秒の色の順序と原音の除外を、縞模様の写真ではズームによる幅の変化とパンによる位置の変化を確認する。どちらも1080×1080、30 fps、30フレーム、1秒を検証する。BGM の試験では周波数の異なる3曲をつなぎ、開始位置を4秒に指定する。書き出した14秒の MP4 の音声を復号し、曲の切り替わりと6秒・12秒の折り返しの前後で周波数を照合する。

```powershell
$env:LOOMENT_ENCODER_DIRECTORY = (Resolve-Path out/encoder).Path
cargo +1.100.0-x86_64-pc-windows-gnu test --locked --offline --release --manifest-path crates/renderer/Cargo.toml streaming_acceptance -- --ignored --test-threads=1
```

`LOOMENT_ENCODER_DIRECTORY` は合成素材統合試験用。P0-B の FFmpeg 9.1（`74e4393595cf2b5857f0da925c4e0dd74ea306e5`）と同じ SHA-256 一式、または登録済みの BGM 一式を受け付ける。配布版は [BGM 構成の SHA-256 台帳](../tools/encoder/binary-sha256-bgm.json) に一致する8ファイルを同梱する。別ビルドや未知の同梱 DLL は実行を拒否する。配布用ZIPには対応するFFmpegソース、ビルドレシピ、ライセンスを収録する。[P0-B のバイナリハッシュ](../tools/encoder/binary-sha256.json)

### Windows 実測

Windows 11 Home x64、Rust 1.100.0 GNU、P0-B のハッシュ照合済み FFmpeg で合成試験を実行した。横 2枚で60フレーム／2秒、縦1枚で30フレーム／1秒。ファイル名に日本語を使い、入力・出力両方で260 UTF-16コード単位超のパスを試験した。出力は全編デコードし、検証済みコピーの SHA-256 と公開後の値を照合した。

- FFmpeg 起動後のキャンセルで完成ファイルを出さず、4枚分の PNG を検証して原本アクセスなしで120フレーム／4秒を再生成した。破損した PNG があり原本を取得できないときは停止した。
- 同じジョブの完了後に元の hash を照合し再開結果を返した。別ジョブや書き換えた出力を上書きしなかった。
- manifest 不一致、原本 hash の不一致、期限切れ、NTFS junction／hard link、未許可の DLL、競合リネーム、未選択・追加登録ルートの別名を確認した。容量不足は Win32 のエラーを合成して変換を確認した。
- 共通画像クレートの既存試験と新しい hash／向き／予算保持の試験が成功した。任意の大規模ベンチマークは未実施。RustSec のローカル advisory DB は lock の62パッケージを照合し、脆弱性・警告を報告しなかった。

## 製品との統合

#6／#7 の adapter で ID・revision・位置と byte variant を解決し、承認済みの同期状態と出力ルートを維持する。`recovered_publication` を上位ジョブ状態へ反映する接続、合計時間の上限表示、ジョブ保持期間と異常停止で残った一時ファイルの廃棄は製品で扱う。正常な失敗・キャンセルでは試行専用一時領域を破棄する。120枠の異常停止・Windowsネイティブ再生・容量不足のエラー注入は [Windows受入結果](renderer-acceptance.md) を参照する。実ボリュームの容量枯渇、別端末／Windows N、プロセス別通信と WER の最終受入は別の確認項目とする。
