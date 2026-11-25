# Momentia 未解決事項・採用ゲート

更新: 2026-11-23（日本時間）

調査結果から推奨構成と実装順序は決めた。下記は「すべて決まるまで何もしない」という一覧ではなく、小さなPoCで先に潰す不確実性と、配布/実用段階で必要になる判断を分けたものである。今回、私的写真の読込、Windowsアプリの実行、性能測定、依存の全量監査は行っていない。

関連: [調査](research-report.md) / [ライセンス](oss-license-matrix.md) / [技術決定](architecture-decision.md) / [MVP計画](mvp-plan.md)。

## 1. P0: 本格実装前に解消する項目

| ID | 未解決の問い | 現時点の判断 | 解消方法・通過条件 | 未解決なら |
|---|---|---|---|---|
| Q01 | Tauri/WebView2でメディアを含み得るクラッシュ報告を停止できるか | Tauriは条件付き採用。独自telemetryなしだけでは不足 | 安定版を固定し、環境生成時のcustom crash reporting・ローカルdump・通常/クラッシュ時の通信をWindowsで検証 | 個人写真を読み込まずWPFを再評価 |
| Q02 | 配布可能なFFmpeg buildと`h264_mf`が対象Windowsで動くか | GPL/nonfreeなし＋Media Foundationを第一候補 | source/build flags/全依存/hashを固定し、通常/N版・CPU/GPUの合成encode、再生、frame数を確認 | exeを同梱しない。個人PoCは検証した外部exe、必要なら別encoder/直接MFを再設計 |
| Q03 | 実際の写真形式の大半がHEICか | JPEG/PNGを技術MVP、HEICは実用性の優先判定対象 | PC内で拡張子別件数のみ集計。HEICが中心ならcodec/色管理PoCを前倒し | HEIC中心のコレクションで実用完成を宣言しない |
| Q04 | Rustライブラリで向き・色・巨大画像を安全に扱えるか | `image`/`image_hasher`/`kamadak-exif`を採用予定 | 実際に採用する安定releaseを固定し、orientation1～8、ICC/alpha、破損/巨大画像、allocation limitを試験 | 対応形式/画素上限を制限。追加codecは別途license監査 |
| Q05 | 類似グループの誤統合を許容範囲に抑えられるか | 時間窓＋dHash/pHash＋anchor、曖昧なら分けて残す | holdout、連鎖A-B-C、似た背景/違う被写体、夜景/低textureで評価。precision98%を目標としてrecallも報告 | thresholdを保守的にし手動確認を増やす。SSIM/ORBは改善根拠があれば追加 |
| Q06 | Driveの取得状態をどのAPIで安全に見分けられるか | 一般のWindows placeholder機構と同じとは仮定しない | Drive版/OS/stream・mirror/アカウント状態、列挙/属性/openによるdownloadを実測 | 「状態不明」とし、Driveでoffline準備する導線を使用 |
| Q07 | 50,000枚と切断時のRAM・時間・再開は十分か | 有界queue、HDD1読込、最大2worker、DBローカル | cold/warm、SSD/HDD、peak private bytes、read bytes、cancel、途中抜去/再接続を記録 | worker/画像上限/キャッシュ方針を調整。速度を宣伝値にしない |

Q01の根拠: [WebView2プライバシー](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/data-privacy)、[custom crash API](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2environmentoptions3)。Q02の根拠: [FFmpegライセンス](https://ffmpeg.org/legal.html)、[MF encoder](https://ffmpeg.org/ffmpeg-codecs.html)、[Microsoft H.264 MFT](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder)。Q06の根拠: [Drive offline仕様](https://support.google.com/drive/answer/2375012)。

## 2. P1: MVP完成・配布前の判断

| ID | 未解決事項 | 初期方針と必要な判断 |
|---|---|---|
| Q08 | 個人専用か、家族への配布か、一般公開か | まず個人用PoC。公開repository/一般配布を今回勝手に有効化しない。配布範囲に応じFFmpeg/codec/署名/更新の条件を確認 |
| Q09 | Momentia自身のライセンス | 既存repoにLICENSEなし。今回の調査では新規LICENSEを追加しない。外部OSSの許諾とMomentia自身の公開方針は別。MIT等を選ぶ場合も依存条件は保持 |
| Q10 | 固定する安定依存版・最低Rust/Windows要件 | 監査HEADを製品versionにしない。P0でrelease/lock/toolchainを固定、直接/推移依存SBOMとadvisoryを確認。監査対象SHAは調査の証拠として保持 |
| Q11 | 色管理・HDRの対応水準 | 初期はSDR/sRGBを基準。非sRGB ICC/HDRを無言で同一扱いにせず、変換可否を判定。JPEG/PNGでもprofileによって追加対応が必要。HEIC/MOV HDRは別ゲート |
| Q12 | 日付不明・旅行・手動上書きのUX | raw日時/offset/source/confidenceを保存。unknownを勝手にUTC扱いしない。日付修正はDBのみ、EXIFは変更しない |
| Q13 | 署名・インストーラ・WebView2導入 | MVPは手動導入。オフライン用WebView2導入経路とMicrosoftの再配布条件を確認。完全OSSのみで実行できるstackとは表示しない。署名費用を無料OSSの費用と混同しない |
| Q14 | UI/worker/OSの境界を越える通信制御 | アプリのリモートURL/API/自動更新はなし。OS診断/Defender/WebView2更新/Drive同期まで一律にゼロ通信を保証しない。写真・特徴量・dumpの送信は別途禁止・試験 |
| Q15 | キャッシュ・DBの保存/復元・秘密性 | アプリデータはローカルWindowsユーザー領域。thumbnailも個人情報として容量管理。暗号化DB/portable同期はMVP外。backup APIと復元を試験 |

FFmpegのコーデック特許、OSのcodec許諾、公開配布地域等について、ライセンス名だけで一律「問題なし」と結論しない。実際の配布形態を決めた時点で必要な範囲の確認を行う。個人PoCの設計調査をこのために停止する必要はない。

## 3. 第2段階で決める項目

- **HEIC/HEIF**: 2026-11-24 に OS の WIC で画素を読む方式で実装した。コンテナ（サイズ・`irot`/`imir`・`colr`・Exif）は自前で解析し、Display P3 と ICC は sRGB に変換する。WIC が回転を適用するかはサイズの入れ替わりで判定する。Windows に「HEIF 画像拡張機能」「HEVC ビデオ拡張機能」が無い場合は `codec_unavailable` として案内する。実機の iPhone 写真（グリッド画像・回転・P3）での確認は未実施。
- **MOV/MP4入力**: 2026-11-24 に実装した。解析は自前のボックス解析と Media Foundation による中央の1フレーム、書き出しは拡張版 FFmpeg で表示秒数ぶんを中央から切り出す（音声なし）。切り出し位置の手動指定、VFR・HDR→SDR・破損動画の実測、動画の音声の扱いは未対応。
- **BGM**: 利用者が選んだローカルの音楽を、動画の長さで切り最後の2秒をフェードアウトする実装を追加した。[BGM 用の FFmpeg 一式](poc-encoder.md#bgm-用の構成)の Windows ビルドとハッシュ登録、`aac_mf` の出力長と再生互換の実測が残る。2026-11-24 に曲の開始位置、音量（10〜200%）、くり返し、最大5曲の連結を追加した（拡張版一式）。音量の自動正規化は未対応。配布音源の許諾は未検討で、無許諾音源を同梱しない。
- **演出**: 切替（クロスフェード・黒フェード・スライド）、写真の文字、撮影日表示に加え、2026-11-24 にゆっくりズーム・パン、写真の収め方（黒帯・ぼかし背景・画面いっぱい）、正方形の出力、書き出し前のプレビュー再生を追加した。ズームと動画素材はフレームを1枚ずつ合成して標準入力に流すため、長い動画では書き出し時間が延びる。所要時間の実測は未実施。
- **定期実行**: Task Scheduler、HDD未接続、Drive未起動、二重実行、通知、実行履歴。自動送信は別途の明示要件がない限り追加しない。
- **SSIM/ORB**: hashで曖昧なpairに改善があるか測定。新しいnative依存が必要なら、精度利得と配布/保守費用を比較する。
- **Windows ARM64/Windows 10/NAS**: サポート需要、runtime/codec/ファイルシステムの検証費用を確認してから対象化。

## 4. ライセンス不明の候補

`yukimomo/weekly-slideshow-engine` と `rg422/photoTools` は監査時点で十分な再利用許諾を確認できなかった。**コードのコピー・翻訳移植・依存化はしない**。今回、権利者への問い合わせは行っていない。許諾が出た場合だけ固定commitを再監査する。設計上の一般的なアイデアを独立実装することと、表現を写すことを区別する。

Czkawka CoreやSlideshowのMIT部分を将来コピーする場合は、対象path/SHA、元copyright、変更内容、配布先のLICENSE/NOTICEをIssueとcommitに記録する。今回のPRは調査文書だけで、第三者コードは取り込まない。

## 5. 今回確認したこと / 今回確認していないこと

| 確認済み | 未検証 |
|---|---|
| READMEとdocs全4文書、開始時main SHA | Windowsアプリのbuild/install/起動 |
| 指定6OSSと追加候補の実ソース・LICENSE・manifest・主要CI/test | 全推移依存のCVE/SBOM完全監査 |
| ソース上のhash定義、削除/書込/外部通信経路の具体例 | 実行時ネットワークcapture、公開installerの中身 |
| FFmpeg/Remotion/WebView2/Drive/SQLite公式仕様 | 同梱用FFmpeg build、encoder性能/品質 |
| 主要候補の監査SHAと最終commit日時、CIの定義/一部run | 個人の写真形式分布、自然写真での選別満足度 |
| 設計・データモデル・段階分け・PoCとIssue | 50k性能、HDD/Drive実機復旧、出力MP4実物 |

## 6. 再評価の条件

OSSの採用版が変わった時、FFmpegのbuild flagsが変わった時、WebView2/Tauri APIが変わった時、Driveの実装が変わった時に、対応するP0の最小検証を再実施する。日常の文書編集や無関係な変更で毎回50k/動画の重い試験を走らせない。

次の作業はP0-A/P0-B/P0-Cの小規模PoCである。調査段階での未検証を隠して本体開発へ移ることを避け、各PoCの成功/失敗と選定変更をこの文書へ追記する。
