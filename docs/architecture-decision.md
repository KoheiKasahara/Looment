# Looment 技術選定・アーキテクチャ決定

2026-11-23（日本時間）時点の状態は **合成素材の Windows 開発デモに WPF を採用。私的素材の利用と家族配布は受入待ち**。

現行の Windows x64 デモは WPF、Rust ホスト・メディアワーカー、SQLite、別途用意した検証済み FFmpeg で動く。WebView2 の PoC では外部 HTTPS リクエストと送信イベントを観測した。WPF の合成 PoC、統合デモの操作、実ファイル6件のビルド・監査を実施した結果を参照できる。[WebView2 PoC](archive/poc-webview.md)・[ネイティブ WPF PoC](archive/poc-native-preview.md)・[Windows デスクトップ](desktop.md)・[実ファイル監査](release-audit.md)

私的素材は Issue #1 の受入を待つ。最終 Windows ビルドで、接続を遮断した操作と、オンラインでの通常時・クラッシュ時の TCP／UDP 連続観測を隔離ゲストで確認する。子プロセスと WER による転送・遅延キューも対象。現在の非昇格 Windows 11 Home では、利用できる隔離 Windows ゲストを確認できず、Pktmon の状態照会と限定したプロセス開始イベントの購読もアクセス拒否になった。[Issue #1](https://github.com/KoheiKasahara/Looment/issues/1)・[隔離側の試験範囲](archive/poc-native-preview.md#独立端末での受入)

既存の [アーキテクチャ仮案](archive/architecture-draft.md) を残し、本書を今回の意思決定記録とする。要件は [product-requirements.md](archive/product-requirements.md)、調査証拠は [research-report.md](archive/research-report.md)、配布条件は [oss-license-matrix.md](oss-license-matrix.md) を参照。

以下は初期設計の履歴。Tauri を第一候補とし、PoC の結果で WPF に切り替える条件付きの判断を当時の記述のまま残す。

## 1. 決定の要約

**Windows 11 x64 / Tauri 2 + React + TypeScript / Rust / SQLite / FFmpeg CLI** を採用する。画像処理は `image`・`image_hasher`・`kamadak-exif` を中心に限定した機能で構成し、選別ルールはLooment側で実装する。Czkawka Core、OpenCV、Python、RemotionはMVPの実行時依存に入れない。

完成アプリを移植するより、用途の小さいライブラリと独自の決定論的な選別処理を組み合わせる方が、読み取り専用、通信制御、メモリ上限、再開処理を一貫させやすい、という設計判断である。性能優位を実測した結論ではない。

| 項目 | 決定 | 変更条件・出荷前の確認 |
|---|---|---|
| UI | Tauri 2、React、TypeScript、Vite | WebView2のクラッシュ送信対策・オフライン動作をPoCで確認できない場合はWPFへ |
| 解析 | Rust、`image`はJPEG/PNG等の必要なfeatureだけ、`image_hasher`、EXIF parser | デコード上限・向き・ICC・依存featureを固定版で確認 |
| 重複 | サイズ→部分ハッシュ候補→全体SHA-256→必要時バイト比較 | 部分ハッシュやpHashだけで完全重複と確定しない |
| 類似 | 時間窓＋dHash/pHash、曖昧なら別グループとして保持 | SSIMは比較PoCのみ。合成画像だけで実用精度を保証しない |
| DB | `rusqlite` + 同梱SQLite、ローカルのWAL、単一writer | 版固定・マイグレーション・復元をPoCで確認 |
| 動画 | FFmpeg/ffprobeを別プロセスで実行 | LGPL構成、ビルド証跡、`h264_mf`の動作確認が配布ゲート |
| 形式 | JPEG/PNGから、1080p/30fps/1枚30フレームのMP4 | HEIC利用割合を先に調査し、必要なら実用版前に拡大 |
| 保存元 | ローカル・外付けHDD・Drive for desktopが公開するパス | Drive API/OAuthなし。ストリーミング取得は明示操作 |
| 通信 | アプリのHTTP/更新/分析/クラッシュ送信なし | OS・WebView2・Drive側の通信と分けて試験・説明 |

採用候補の調査HEADを依存バージョンとして自動採用しない。最初のPoCで安定版、Rust toolchain、Cargo/npm lock、FFmpegの版・SHA-256・ビルド構成を固定し、[MVP計画](archive/mvp-plan.md) のP0を通過させる。

Tauriは少なくとも**2.11.6以降の公開安定版**を選び、当日の全advisoryも再確認する。公式に2.0.0～2.11.5のIPC channelアクセス制御問題と、2.11.0以前のWindows/Android origin判定問題が公表されている。下限を満たすことだけで安全性が保証されるわけではない。[channel advisory](https://github.com/tauri-apps/tauri/security/advisories/GHSA-w28w-mhc8-qvjv)、[origin advisory](https://github.com/tauri-apps/tauri/security/advisories/GHSA-7gmj-67g7-phm9)。

## 2. ADR-001: デスクトップ基盤

| 観点 | Tauri + React/TS | Electron + React/TS | .NET + WPF / WinUI |
|---|---|---|---|
| UI開発 | 既存のTS/React経験を使える | 同じ利点がありNode処理を共有しやすい | C#/XAML/MVVM。ユーザーのC#への関心とも合う |
| 解析との境界 | Rustの型付きコマンド、重処理をUIから分離 | mainを塞がずutility process等が必要 | Task/worker processとネイティブAPI連携が容易 |
| 配布 | 本体はChromiumを同梱しないがWebView2が必要 | Chromium/Nodeを配布し、アプリ側で更新を担う | self-containedなら.NET同梱。WPFはWindows専用 |
| メモリ | 小さくできる可能性。WebView2子プロセスを含め測定必須 | 同じ画面で測定するまで差を数値化しない | WebView不要のWPFは有力。画像保持量次第 |
| セキュリティ | capabilityに加えて独自コマンドの入力・scope検査が必要 | sandbox/contextIsolation/限定preload IPCが必要 | ブラウザ境界が減るがファイル・デコーダ対策は必要 |
| 主な懸念 | Rust/TS二言語、WebView2診断、Windows向けFFmpeg同梱 | 依存・更新対象と配布サイズ、Nodeネイティブ依存 | UIの作り直し、画像ライブラリの再選定 |
| 判定 | **第一選択** | 採用を見送る | **代替はWPF**。WinUIはMVPで必要な固有機能がない |

TauriにはWindows向けテスト定義があり、`rusqlite`にもWindowsでbundled版を試すCIがある。ただし、本アプリの性能・プライバシー・配布動作が保証されるわけではない。[Tauri CI](https://github.com/tauri-apps/tauri/blob/e6281849e559cc0ba76435f264d6a03801f3e5b8/.github/workflows/test-core.yml)、[rusqlite CI](https://github.com/rusqlite/rusqlite/blob/8bfc7a82bd0cba1d25ceae29abbf47c057b4285c/.github/workflows/main.yml)。

一次情報: [Tauri Windows配布](https://v2.tauri.app/distribute/windows-installer/)、[Electron process model](https://www.electronjs.org/docs/latest/tutorial/process-model)、[Electron security](https://www.electronjs.org/docs/latest/tutorial/security)、[WPF公式](https://learn.microsoft.com/en-us/dotnet/desktop/wpf/overview/)。

### WebView2を理由に「無通信」を断言しない

MicrosoftはWebView2に診断収集と標準クラッシュレポートがあると説明している。クラッシュダンプはメモリを含み得るため、アプリ独自の送信機能がなくても写真の機密性を守る設計上の対象になる。[公式プライバシー仕様](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/data-privacy)。

P0で環境生成前に `IsCustomCrashReportingEnabled=true` を設定し、ダンプを送信しないローカル扱いにする。Tauriの監査HEADには既存WebView2環境を渡す `with_environment` があるが、採用する安定版・COM環境作成・クラッシュ時の挙動をWindowsで検証する必要がある。[Tauri実装](https://github.com/tauri-apps/tauri/blob/e6281849e559cc0ba76435f264d6a03801f3e5b8/crates/tauri/src/webview/webview_window.rs)、[Microsoft API](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2environmentoptions3)。

外部ナビゲーション・外部リソースを禁止した上で、SmartScreen等のWebView2設定も確認する。必要な診断通信すべてをアプリが停止できるという保証はしない。通常時・強制クラッシュ時の通信試験でメディア/パス/ダンプ送信を抑制できない場合、個人写真を読み込む前にWPFへ切り替える。OS全体の診断、Driveの同期、ユーザーが選んだ出力先の同期は別の管理境界である。

## 3. ADR-002: 解析エンジンの分離

```mermaid
flowchart TD
  UI["React UI"] --> IPC["限定コマンドと入力検査"]
  IPC --> Core["Rust ジョブ管理・選別"]
  Core --> DB["ローカル SQLite"]
  Core --> Worker["Rust メディアworker"]
  Worker --> Source["HDD・ローカル・Driveの読み取り"]
  Worker --> Cache["サムネイル・特徴量"]
  Core --> Manifest["固定した生成マニフェスト"]
  Manifest --> Renderer["FFmpeg 子プロセス"]
  Renderer --> Output["検証後に確定するMP4"]
```

| モジュール | 責務 | 許可しない処理 |
|---|---|---|
| `desktop` | 画面、フォルダ選択、IPC、プレビュー | 任意パスの読み書き、任意コマンド、リモートHTML |
| `core` | 純粋な選別関数、設定/manifest version、状態遷移 | ネットワーク、UI依存、元素材の変更 |
| `catalog` | SQLite migration、差分、トランザクション | source配下へのDB/サイドカー保存 |
| `source` | root検証、列挙、volume/file identity、可用性 | 削除、リネーム、EXIF更新、無断hydration |
| `media-worker` | 制限付き読込、デコード、特徴量、期限付きI/O | 外部API、無制限のメモリ確保 |
| `renderer` | staging、FFmpeg引数生成、監視、ffprobe検証 | shell文字列、元ファイルを出力に指定 |

長時間止まり得るDrive I/OとデコードはUIプロセスから分離する。Rust共通crateを使うworkerプロセスを少数起動し、ローカルIPCで仕事を渡す。起動パス・引数はバックエンドが固定する。再利用の単位は写真1件。通常のキャンセルは新規投入停止と協調停止、期限を越えたI/Oはworker終了・再起動で回復する。OS I/Oが常に即時中断できるとは約束しない。

HDDは同一source 1読込、CPU解析は初期最大2worker、FFmpegは1ジョブ。解析worker群の合計メモリ予算を512MiBとし、寸法・画素形式・向き補正/変換用コピーを含むbyte budgetを仕事開始前に予約する。残量不足なら1workerへ減らし、単体で上限を超える素材は理由を示してスキップする。待ち行列を有界にし、ファイル数に比例してデコード済み画像を保持しない。異常ファイルは隔離状態で記録し、全バッチを失敗させない。

## 4. ADR-003: SQLite・差分スキャン・復旧

### 保存配置

- `%LOCALAPPDATA%/Looment/` 内にDB、サムネイル、job、制限付きローカルログを保存する。Drive/OneDrive/外付けHDDへDBの生ファイルを置かない。
- SQLiteは `foreign_keys=ON`、WAL、busy timeout、単一writer、短いバッチtransactionを基本とする。`synchronous=FULL` を初期値とし、耐久性を確認せず性能優先に変更しない。
- スキャンは100～500件単位を初期バッチ候補とする。UIへはページ単位で返し、DB全件をJSON配列で渡さない。
- 定期checkpoint、スキーマ更新前backup、復元導線を持つ。稼働中DBを単純コピーせずSQLite backup APIを使う。
- SQL extensionロードを公開せず、全クエリをパラメータ化する。DBの暗号化はMVP外。WindowsユーザーACLで管理し、サムネイルも個人データとして扱う。

根拠: [SQLite WALの制約](https://www.sqlite.org/wal.html)、[online backup API](https://www.sqlite.org/backup.html)、[rusqlite feature定義](https://github.com/rusqlite/rusqlite/blob/8bfc7a82bd0cba1d25ceae29abbf47c057b4285c/Cargo.toml)。

### 安定した識別

`Source.id` はアプリ発行UUID。root pathは再接続で変更できる。取得可能ならvolume GUID/serialとfile IDを保持するが、Drive仮想ファイルやファイルシステム差を前提にする。ドライブ文字だけで同一HDDと判断しない。serial/file IDも永続不変とは扱わず、サイズ・mtime・ハッシュと照合する。コピー、再フォーマット、file ID再利用に注意する。[Windows FILE_ID_INFO](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_info)。

`Media` の既存IDは保持する。同一写真の別コピーは完全一致を確認して同じcontent groupへ結び付けるが、既存media ID自体を破壊的に統合しない。`MediaLocation` は保存場所を保持し、rename/reconnectで同一性を確認できたものを追跡する。表示/手動選択のIDを、単なるパス変更や利用可能なコピーの切替で失わせない。

### 差分走査

1. sourceの利用可能性を確認し、新しいscan generationを開始する。
2. rootを列挙し、path/file ID/size/mtimeをupsertする。reparse point・symlink・junctionは既定で辿らず、重複rootを検知する。
3. 新規/変更ファイルだけ再解析する。読込前後のsize/mtime/identityが変われば結果を破棄し、有限回だけ再試行する。
4. 解析結果にはcontent revision、algorithm version、normalization version、設定hashを付ける。
5. **root全域の列挙が正常終了した場合だけ**、未観測のlocationを「見つからない」にする。切断・権限エラー・キャンセルでは欠損確定しない。
6. 写真も履歴も自動削除しない。見つからない素材の手動ロックや選択を保持する。

size/mtimeは差分検出の最適化であり、内容が同じである証明ではない。同じサイズ/mtimeで書き換わる可能性に備え、手動の全体検証モードを用意し、出力対象はレンダリング前に内容hashを再確認する。

### キャッシュ

キーは `(media revision, normalization version, algorithm, settings hash)`。JPEGサムネイル等を一時名で書き、完成後にrenameする。向き適用後、必要な画素だけを書き出しEXIF/GPSを持ち越さない。上限初期値は2GiB、LRUで再生成可能なキャッシュから整理し、進行中jobはpinする。DB・手動修正・manifestをLRU削除の対象にしない。

metadataのみの索引は全体hash未取得でもよいが、サムネイル/特徴量を確定するときはdecodeする同じ所有buffer/snapshotの全体hashを保存する。候補レビューと書き出しの間で内容が変わったことを、mtimeだけに頼らず検出できるようにする。読込bufferもworker群のbyte budgetに算入する。

## 5. ADR-004: Google Driveはファイル入力として扱う

MVPでDrive API、OAuth、独自同期サービスは作らない。Drive for desktopのミラー領域/ストリーミング領域をsourceとして登録する。[Google公式: streaming/mirroring](https://support.google.com/drive/answer/13401938)、[offline](https://support.google.com/drive/answer/2375012)。

| 状態 | Loomentの扱い |
|---|---|
| ミラー済み・ローカルに存在 | 通常のフォルダとして解析。Drive停止中/オフラインも試験する |
| ストリーミング・オフライン利用可 | Driveプロセス・アカウント状態も必要。可用性を逐次検証 |
| ストリーミング・オンライン専用/不明 | 既定では未解析として表示。「読み込む」でダウンロードが起こる旨を示して対象を限定 |
| Drive停止、ログアウト、回線断、キャッシュ不足 | `waiting_source` / `needs_download`。削除扱いにしない |

Windows Cloud Files APIのplaceholderフラグがGoogle Driveでも必ず使えるとは仮定しない。属性だけで確実に判定できない場合は「不明」にし、先にユーザーがDriveでオフライン利用可能にする経路を提供する。EXIF取得、hash、サムネイルのためのファイルopen自体がダウンロードを誘発し得る。列挙/属性取得の挙動も実機PoCの対象である。

ストリーミング領域から数万枚を無条件に読むと、ローカル解析でも大量ダウンロードになる。期間を絞った解析、少数同時読込、進捗・キャンセル・空き容量表示を行う。撮影日時が未取得の素材を、mtimeだけで期間外と断定して取りこぼさない。

## 6. ADR-005: FFmpegによるMP4生成

### レンダラの選択

| 方式 | 評価 | 決定 |
|---|---|---|
| FFmpeg CLI | 画像→CFR MP4、process分離、進捗/終了コードが扱いやすい。ビルドごとのライセンス確認が必要 | **採用** |
| Remotion + browser | Reactで演出可能。ただしChromium/Node、独自ライセンス、実行経路による通信を追加監査 | MVP不採用 |
| Windows Media Foundation直接 | Windowsとの親和性。COM/encoder/タイムスタンプ処理を独自実装 | FFmpegの代替調査経路 |

画像1枚を30fpsで30フレーム保持し、N枚なら30Nフレーム・N秒。MVPはクロスフェードなし、音声なし。BGM は任意で、利用者が選んだローカルの音楽を別の検証済み FFmpeg 一式で 48kHz ステレオの PCM にし、`aac_mf` で AAC にする（[BGM 用の構成](archive/poc-encoder.md#bgm-用の構成)）。縦横混在はfit＋余白を既定とし、顔や主題の自動クロップを行わない。16:9と9:16を選べる。画像の向きはstaging前に確定させる。

### バイナリとコーデック

配布候補は **GPL/nonfree機能を有効化しない、構成を確認したFFmpeg + Windowsの`h264_mf`**。`ffmpeg -version/-buildconf/-encoders`、バイナリhash、対応ソース、patch/build script、依存ライセンスを一組で保管する。`h264_mf`の存在だけで実際にエンコード可能と判断しない。Windows 11の対象端末・N版/Media Feature Pack条件・ソフトウェア/ハードウェア経路をPoCで確認する。

`libx264`を使う構成はGPL条件になるため、自動fallbackしない。個人向けPoCでユーザー指定のFFmpegを使う場合も設定と出力を記録する。外部exeだからGPL義務がなくなる、OS codecを使えば特許論点が全部消える、という扱いはしない。詳細は [ライセンス表](oss-license-matrix.md)。

### 実行と復旧

1. 選択をrevision付きmanifestとして固定し、sourceの可用性・想定content hash・空き容量を検証する。
2. 採用写真のbytesをjob専用の一時snapshotへstreaming copyし、**その同じstreamの全体hash**が固定したrevisionと一致した場合だけsnapshotを確定する。別readでの事前hash検査だけに依存しない。snapshotから向き・サイズ・色空間を正規化し、`000001.png` 等のアプリ生成名で保存する。snapshot/正規化画像のchecksumをmanifestに記録する。
3. shellを経由せず固定exeの引数配列で起動する。`-nostdin`、必要なprotocolだけ、`-map_metadata -1`、固定filter、固定codecを使う。concat等に利用者のパス/文字列を直接挿入しない。
4. `-progress` とstderrを別々に読み、pipe詰まりを防ぐ。stderrに含まれる元パスをローカルログへそのまま永続化しない。
5. 同じ出力volumeの一時名で生成し、ffprobeでcodec、解像度、fps、フレーム数/長さ、メタデータを検査し、FFmpegによる全編decodeでエラーも検査する。合格後、既存ファイルを上書きしない確定名へrenameする。
6. cancel時はプロセスツリーをWindows Job Object等で終了させる。未完成MP4は完成扱いにしない。stagingだけ安全に再利用し、MVPでは動画全体を再レンダリングする。

出力先がDrive等の同期領域なら完成MP4がそのサービスに同期され得るため、保存画面でその事実を示す。既定の出力先はアプリが管理するローカル領域。入力root内部、入力ファイル自身、保護対象パスは出力先として拒否する。

## 7. ADR-006: 安全性・再現性・供給網

- Tauriの自作commandは登録だけで許可され得る。`AppManifest::commands` と明示capability、command内部のroot/ID検査を併用する。フロントから任意shell/HTTP/fs権限を与えない。[capabilities](https://v2.tauri.app/security/capabilities/)、[scopeの実装責任](https://v2.tauri.app/security/scope/)。
- UIの全JS/CSS/fontを同梱し、CSPとnavigation handlerで外部を拒否する。CSPをRust/OSプロセス全体のネットワーク遮断と混同しない。
- メディアは信頼できない入力として、magic/形式、ファイルサイズ、画素数、デコーダ割当量、時間制限を検証する。初期上限例は100MiB・60MP、解析worker群の合計512MiB。ライブラリがデコード前の上限を守れるかPoCで確かめ、超過は明示的にスキップする。
- 数値・向き・EXIF文字列をそのままHTMLやコマンドにしない。非UTF-8/長いパス/日本語/引用符/先頭ハイフンを試験する。
- 同じ入力revision/設定/アルゴリズム版から同じ選択を得る。同点は撮影日時、content hash、安定IDの順に決める。MP4バイナリの完全一致はハードウェアencoder間では保証しない。
- `Cargo.lock`/npm lock、`cargo audit`/`cargo deny`、npm advisory、SBOM、第三者表示を版固定ごとに確認する。監査用DB/パッケージ取得は開発時の通信であり、実行時に写真を送る仕組みを入れない。
- upstreamの全ソース/推移依存を今回完全監査したとはしない。未解消の適用可能な重大脆弱性、ライセンス不明、出所不明バイナリはリリースを止める。

## 8. 数万枚の性能設計

以下は**設計上の試算・検証目標で、実測結果ではない**。

| 項目 | 見積もり・方針 |
|---|---|
| 50,000枚×5MiB | 約244GiB。80MiB/sで全量を1回読むだけでも約52分。seek/再読込/デコードで増える |
| 画像処理5～20枚/秒という仮定 | 50,000枚で約2時間47分～42分。実際の速度は端末/形式/Driveに依存 |
| 全組比較 | 50,000枚で1,249,975,000ペア。禁止。時間窓・近傍候補を有界化 |
| 候補32枚/素材 | 最大約160万候補評価を目安にする。SSIMを将来導入する場合も上位候補だけ |
| 12MP RGBA | 1枚約45.8MiB。全画像をメモリ保持せず2workerと割当上限を守る |
| 64bit hash 2種類×50,000 | 生データ約0.76MiB。DB索引/文字列等は別途必要 |
| thumbnail 40KiB×50,000 | 約1.91GiB。上限管理と遅延生成が必要 |
| RAM検証目標 | 12MP主体の標準fixtureでUI/WebView2/worker合計のpeak private bytes 1GiB以下。FFmpeg実行は別に計測 |

初回は時間がかかる前提で、撮影日索引→指定期間の解析→許可範囲内の残りを背景解析、の順で進める。背景対象はローカル/オフライン準備済みの素材に限定し、Driveのオンライン専用・状態不明素材は別の明示操作なしに開かない。ただし日時不明を通知して見落としを防ぐ。再走査は変更なし画像をデコードせず、一覧ページング・キャンセル・再開で操作を止めない。測定方法と合否は [mvp-plan.md](archive/mvp-plan.md) に定義する。
