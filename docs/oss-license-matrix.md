# Looment OSSライセンス・配布条件一覧

確認日: **2026-11-23（日本時間）** / 状態: **構成設計のための範囲限定調査。配布物の適合確認は未完了**

採用方針は [architecture-decision.md](architecture-decision.md)、実装・配布ゲートは [mvp-plan.md](archive/mvp-plan.md)、実コードの調査は [research-report.md](archive/research-report.md) を参照する。今回は資料のみを追加し、第三者コードやバイナリをLoomentへ取り込んでいない。

## 1. 判断の前提と確認範囲

**無料で実行できること、コードを改変できること、改変物や実行ファイルを再配布できることは別々に確認する。** リポジトリの公開状態やREADMEの「free」だけで流用を決めない。ルートのライセンスは、全依存、同梱コーデック、フォント、画像、テスト素材まで同じ条件であることを意味しない。

本書の「確認済み」は、リンクした時点のLICENSE、manifest、関連する実ソース等を確認した意味であり、法律上の包括的適合認定ではない。**全推移依存のSBOM・脆弱性・ライセンス照合、Windows実機、実行時の通信、配布用バイナリのビルド構成は未検証**。採用する安定版・feature・lockfileと完成インストーラが決まった段階で再監査する。

各commit固定リンクは調査の再現位置であり、依存にそのHEADを採用する指示ではない。特に`image`の調査HEADは未公開の次期開発を含むため、PoCで公開済み安定版を選び直す。`OR`表記の二重ライセンスは、許された一方を選べる意味であり、両方が常に義務になるという意味ではない。

## 2. 主要ライセンスの違い

| 条件 | 私的利用・改変 | ソース/バイナリ配布時の主な義務 | 自作部分・特許等への影響 |
|---|---|---|---|
| [MIT](https://opensource.org/license/mit) | 商用を含め可能 | 著作権表示と許諾文・免責を保持。バイナリ配布でも必要な表示を付属文書等へ残す | 通常、自作部分のソース公開義務はない。Apacheのような明示的特許条項はない |
| [Apache-2.0](https://www.apache.org/licenses/LICENSE-2.0) | 商用を含め可能 | ライセンス文、必要な著作権等の表示、変更ファイルの変更表示を保持。上流に該当するNOTICEがあれば引き継ぐ | 通常、自作部分の公開義務はない。限定された明示的特許許諾と特許訴訟時の終了条項がある。商標許諾ではない |
| [BSD-2-Clause](https://opensource.org/license/bsd-2-clause) | 商用を含め可能 | ソースに著作権・条件・免責を保持。バイナリでは付属文書等に再掲 | 通常、自作部分の公開義務はない。BSD-3-Clauseには推薦/宣伝への名称使用を制約する条項もある |
| [LGPL-2.1](https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html) / LGPL-3.0 | 私的利用・改変だけで公開義務は生じない | 配布するライブラリと改変の対応ソース、表示等を用意。結合方法に応じ、ユーザーによる交換・再リンクとそのための解析を許容する条件を満たす | アプリ全体の公開を常に要求するものではない。静的リンクでは再リンク用object等が必要になる場合がある。DLLにすれば無条件適合という意味でもない |
| [GPL-3.0](https://www.gnu.org/licenses/gpl-3.0.html)（FFmpegにはGPL-2.0以降の構成もある） | 私的利用・改変、商用利用とも可能 | covered workの配布時にGPL本文、表示、変更記録、Corresponding Source等を提供。結合・派生物の範囲と適合する配布方法を確認 | ソース提供先・方法は条文と配布方法による。「私用でも全世界へ公開」「別exeなら義務なし」「同梱したら必ず全体GPL」の一律判断はしない |
| Public domain | 原則自由 | SQLite本体の提供コードには通常のOSSライセンス条件がない。来歴は記録する | build script、拡張、wrapperは別ライセンス。地域等により権利確認が必要なら別途扱う |
| 独自のsource-availableライセンス | 許諾された用途・組織条件による | 無料条件、利用目的、再配布/派生物条件を個別に確認 | ソースが読めてもOSI定義のOSSとは限らない。Remotionが該当 |
| ライセンス不明 | 公開を許諾の代わりにしない | 権利者から明示的許諾を得るまでコードのコピー・翻訳移植・組込み・再配布を行わない | 一般的アイデアを独自実装することとコード流用を区別する |

GNUの[FAQ: リンク・単なる同梱の区別](https://www.gnu.org/licenses/gpl-faq.html)も参照する。GNUページ取得が一部timeoutしたため、公式FFmpegツリーの [LGPL-2.1本文](https://github.com/FFmpeg/FFmpeg/blob/201bb8737db0f372f190893e3fe837630a302648/COPYING.LGPLv2.1) と [GPLv3本文](https://github.com/FFmpeg/FFmpeg/blob/201bb8737db0f372f190893e3fe837630a302648/COPYING.GPLv3) も照合した。無ライセンスについては [GitHubの解説](https://choosealicense.com/no-permission/) を参照。

## 3. 指定された6件のOSS

| 対象・一次情報 | 確認したライセンスと流用範囲 | 配布・依存上の注意 | Loomentでの判定 |
|---|---|---|---|
| **qarmin/czkawka Core** — [core LICENSE](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/LICENSE_MIT)、[manifest](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/Cargo.toml) | CoreはMIT。BK-tree等の独立ロジックは表示保持のうえ部分流用可能 | 完成GUI/バイナリまでMIT一式とは扱わない。coreの[test assets](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/LICENSE_CC_BY_4_TEST_FILES)には別条件。BK-treeには別作者由来のMIT表示もあり保持が必要。音声/圧縮/画像等の全依存は未監査 | **設計参考・部分流用候補**。MVPの直接依存にはしない |
| **feliperun/slideshow** — [LICENSE](https://github.com/feliperun/slideshow/blob/953543c72dcd1ad8fd5a6740bf6765c47b4b4995/LICENSE)、[package](https://github.com/feliperun/slideshow/blob/953543c72dcd1ad8fd5a6740bf6765c47b4b4995/package.json) | 本体MIT。整数フレーム配分や手動変更保持の小さな独立処理が流用候補 | Copyright 2026 Felipe RunとMIT本文を保持。Remotion、Sharp/native依存、FFmpegの条件は別。MITアプリが依存ライブラリをMITへ変更するわけではない | **設計参考・一部流用候補**。固定1秒MVPではコード取込み不要、可変尺等の段階で再評価 |
| **danielroehrig/vinutes** — [LICENSE](https://github.com/danielroehrig/vinutes/blob/a10095b1e71813800d7c7302b1eea3dd80d682c6/LICENSE)、[package](https://github.com/danielroehrig/vinutes/blob/a10095b1e71813800d7c7302b1eea3dd80d682c6/package.json) | 本体MIT、Copyright 2020 Daniel Röhrig。コードを流用するなら表示を保持 | repoに同梱FFmpegバイナリがあり、そのbuild/license/sourceは別確認が必要。旧Electron/Vue/native依存もそのまま持ち込まない | **UI・操作フローの設計参考**。バイナリ流用なし |
| **yukimomo/weekly-slideshow-engine** — [固定tree](https://github.com/yukimomo/weekly-slideshow-engine/tree/d7b46bdb68f2d7d3f4afa0d3a5487aa36ea67d1d)、[manifest](https://github.com/yukimomo/weekly-slideshow-engine/blob/d7b46bdb68f2d7d3f4afa0d3a5487aa36ea67d1d/pyproject.toml) | 確認treeにLICENSE/COPYING/NOTICEなし。README/manifestにも十分な再利用許諾を確認できない | Python/MoviePy/Pillow/FFmpegの条件以前に、当該コードの許諾が未解決。Windows CI成功は許諾の証拠ではない | **不採用・コード流用不可**。明示的許諾が得られるまで保留 |
| **techygeekshome/ReelGeek** — [LICENSE](https://github.com/techygeekshome/ReelGeek/blob/6887abddcafac6ad0e87a1e587a2c59cefd82a85/LICENSE)、[render](https://github.com/techygeekshome/ReelGeek/blob/6887abddcafac6ad0e87a1e587a2c59cefd82a85/reelgeek/render.py) | GPL-3.0表記。`or-later`を根拠なく補わない。直接統合には派生・結合物のGPL適合確認が必要 | UIはFFmpegをLGPLと表示するが、[CI](https://github.com/techygeekshome/ReelGeek/blob/6887abddcafac6ad0e87a1e587a2c59cefd82a85/.github/workflows/build-windows.yml)はGyan essentialsを取得し、renderはlibx264指定。Gyan公式の通常buildはGPLv3。実リリースの適合状況は未検証 | **演出・Windows配布設計の参考のみ**。コード/完成exeは流用しない |
| **rg422/photoTools** — [固定tree](https://github.com/rg422/photoTools/tree/05eb365cb9060dded9c6ff7ac8f5c85a5f87451c)、[README](https://github.com/rg422/photoTools/blob/05eb365cb9060dded9c6ff7ac8f5c85a5f87451c/README.md) | LICENSE/COPYINGなし、READMEに許諾記載なし、repo metadataのlicenseも未指定 | 品質順位の説明という発想は参考にできるが、実装のコピー・翻訳移植はしない。元写真を改変する機能もLoomentの要件と異なる | **不採用・コード流用不可** |

ReelGeekについては、UI表示とコード/取得先の不整合を記録している。公開バイナリを検査せず、ライセンス違反だと断定するものではない。[Gyan公式ビルド説明](https://www.gyan.dev/ffmpeg/builds/)。

## 4. MVPに採用する部品

ここでの採用はアーキテクチャ上の選択。特定の安定版、features、推移依存、同梱ファイルの適合確認はP0/P1の配布ゲートで完了させる。

| 部品・用途 | 調査時の一次情報 | 条件と配布対応 |
|---|---|---|
| **Tauri 2** / Windows UIの外枠・Rust IPC | [Cargo](https://github.com/tauri-apps/tauri/blob/e6281849e559cc0ba76435f264d6a03801f3e5b8/Cargo.toml)、[MIT](https://github.com/tauri-apps/tauri/blob/e6281849e559cc0ba76435f264d6a03801f3e5b8/LICENSE-MIT)、[Apache](https://github.com/tauri-apps/tauri/blob/e6281849e559cc0ba76435f264d6a03801f3e5b8/LICENSE-APACHE-2.0) | `Apache-2.0 OR MIT`。選択した許諾の本文/表示を保持。plugin、wry/tao、Windows SDK/loader、installer部品は実lockと成果物から別々に確認。WebView2 runtime自体をMITとは扱わない |
| **React / React DOM** / UI | [LICENSE](https://github.com/react/react/blob/33e52451f2ab39e0a4d186256b2b4d55277e6041/LICENSE) | MIT。実際にbundleした版の表示・本文を含める。調査時のcanonical repoは`react/react`（旧`facebook/react`からの移転をAPI確認） |
| **TypeScript** / 型検査・変換 | [LICENSE](https://github.com/microsoft/TypeScript/blob/01f1a759d92b19ea7024776da02358995d56a7ff/LICENSE.txt) | Apache-2.0。通常は開発時tool。コンパイラを使っただけで自作コード全体がApacheになるわけではない。再配布するtool/追加runtime helperがあれば別に記録する |
| **Vite** / frontend build | [LICENSE](https://github.com/vitejs/vite/blob/3567471998e3da315675086f44368e266c9c0e33/LICENSE) | MIT。製品にdev serverを持ち込まない。tool自体と、生成JSへ実際に含まれる第三者コードを区別する。plugin/bundler等の推移依存はlockで確認 |
| **rusqlite** / SQLite adapter | [LICENSE](https://github.com/rusqlite/rusqlite/blob/8bfc7a82bd0cba1d25ceae29abbf47c057b4285c/LICENSE)、[Cargo](https://github.com/rusqlite/rusqlite/blob/8bfc7a82bd0cba1d25ceae29abbf47c057b4285c/Cargo.toml) | MIT。表示/本文を保持。`bundled`で入るSQLite、libsqlite3-sys、利用featureを別に記録する。SQLCipher等の未採用featureの条件を混同しない |
| **SQLite本体** / ローカル索引 | [公式copyright](https://www.sqlite.org/copyright.html) | 提供library codeはpublic domain。使用・改変・配布可能。採用するamalgamation版/source hashを記録。build scriptや追加extensionまでpublic domainとは断定しない |
| **image** / JPEG・PNGの読込・縮小 | [Cargo](https://github.com/image-rs/image/blob/e70e9fe5073f4b298a33b72993847241a8eaaca6/Cargo.toml)、[MIT本文](https://github.com/image-rs/image/blob/e70e9fe5073f4b298a33b72993847241a8eaaca6/LICENSE-MIT) | `MIT OR Apache-2.0`。必要codec featureだけを有効化し、decoder依存を実lockで監査。調査HEADは次期開発中であり公開安定版を別途選ぶ |
| **image_hasher**（repo `qarmin/img_hash`） / dHash・DCT系hash | [Cargo](https://github.com/qarmin/img_hash/blob/6d822fecd7bfa38d2bffde3d1d3cf935b0580a72/Cargo.toml)、[MIT本文](https://github.com/qarmin/img_hash/blob/6d822fecd7bfa38d2bffde3d1d3cf935b0580a72/LICENSE-MIT) | `MIT OR Apache-2.0`。image、rustdct、transpose等を含め固定する。既定OFFのunstable featureを無意識に有効化しない。版でhashの定義を固定する |
| **kamadak-exif** / EXIF読取 | [LICENSE](https://github.com/kamadak/exif-rs/blob/e81442a9673e2fba51b2b1d68c63ad779bae8cd2/LICENSE)、[Cargo](https://github.com/kamadak/exif-rs/blob/e81442a9673e2fba51b2b1d68c63ad779bae8cd2/Cargo.toml) | BSD-2-Clause。著作権・条件・免責をソース/バイナリ付属文書へ保持。EXIF対応形式とpixel decoderの対応形式を混同しない |
| **FFmpeg / ffprobe** / MP4生成・検査 | [固定LICENSE](https://github.com/FFmpeg/FFmpeg/blob/201bb8737db0f372f190893e3fe837630a302648/LICENSE.md)、[公式legal](https://ffmpeg.org/legal.html) | 基本LGPL-2.1-or-later、有効化した部品でGPL等へ変わる。**別exeでもそのexeの配布義務は残る**。実buildの条件は次節で判定 |

SHA-256の実装crate、Windows IPC/Job Object/COM用crate、UI部品、installer等の細部は未選定。名前のない実装を「監査済み」と扱わず、追加時に本表とSBOMを更新する。写真・サムネイル・ログを扱う依存は、許諾だけでなく通信と書込範囲の確認も行う。

### OSSではないWindows側の部品

| 部品 | 扱い | 未完了の確認 |
|---|---|---|
| **Microsoft Edge WebView2 Runtime** | Microsoftの利用・再配布条件に従うruntime。TauriのOSSライセンスとは別。[公式配布方式](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution)、[runtime配布ページ](https://developer.microsoft.com/en-us/microsoft-edge/webview2/) | Evergreen/固定版/オフラインinstallerの方式、取得時のMicrosoft Software License Termsと同梱物を記録。今回runtimeの許諾全文・完成installerは未監査 |
| **Windows Media Foundation H.264 encoder** | FFmpegの`h264_mf`はLGPLのwrapperだが、呼び出すOS encoderはWindows側の部品。[FFmpeg wrapper](https://github.com/FFmpeg/FFmpeg/blob/201bb8737db0f372f190893e3fe837630a302648/libavcodec/mfenc.c)、[Microsoft仕様](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder) | Windows/N版/Media Feature Pack、OS許諾、対象配布形態でのcodec特許論点。OSSのcopyright条件を満たせばこれらがすべて消えるわけではない |

WebView2は独自の診断・クラッシュ送信を持つ。[Microsoft公式プライバシー](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/data-privacy)に基づき、custom crash設定等をP0で検証する。**無料runtimeであることと、Loomentの「無断送信なし」を満たすことは別の採用条件**。要件を満たせない場合はWPFへ切り替える。

## 5. 追加比較候補

| 候補・一次情報 | ライセンス上の確認 | 採用判断・残る条件 |
|---|---|---|
| **OpenCV / contrib** — [公式license](https://opencv.org/license/)、[調査したimg_hash](https://github.com/opencv/opencv_contrib/blob/2f5266f0489c8d32f23ce6d564a67ea7b2278a35/modules/img_hash/src/phash.cpp) | OpenCV 4.5.0以降Apache-2.0、4.4以前BSD-3-Clause。binding、third-party codecs、contrib moduleごとの例外を別確認 | **比較PoCのみ、MVP不採用**。採用時は必要module限定buildと依存/モデル不使用を再監査 |
| **imageproc** — [LICENSE](https://github.com/image-rs/imageproc/blob/e825693df99237d9472fb06d8bfa3355ef51ef38/LICENSE)、[Cargo](https://github.com/image-rs/imageproc/blob/e825693df99237d9472fb06d8bfa3355ef51ef38/Cargo.toml) | MIT。nalgebra等の推移依存、display featureのSDL2は別条件 | **必要時追加候補**。Laplacian等だけのために依存を増やす価値をPoCで確認 |
| **libheif** — [COPYING](https://github.com/strukturag/libheif/blob/12a259a5882dd99d45ec5fc77e296a3b620d1e2e/COPYING)、[README](https://github.com/strukturag/libheif/blob/12a259a5882dd99d45ec5fc77e296a3b620d1e2e/README.md) | libraryはLGPLv3、sample applications等はMIT。decoder/encoder plugin、Rust binding、codec特許は別。MITのCLIにしただけで下層LGPLの義務はなくならない | **第2段階候補**。HEIC多数なら前倒し評価。必要なdecoderだけの構成と対応source、更新体制を確認 |
| **Remotion** — [4.0.489 LICENSE](https://github.com/remotion-dev/remotion/blob/69d5a16b3723eaca36036b7e7e0babbc3d6d34d6/LICENSE.md)、[4.0.545時点LICENSE](https://github.com/remotion-dev/remotion/blob/970849fc1921ed7e0c3175132fe9580e8875ab2f/LICENSE.md)、[公式FAQ](https://www.remotion.dev/docs/license/faq) | 独自Remotion License、OSI定義のOSSではない。個人/従業員3人以下等は無料対象だが、組織規模・用途・派生/再配布条件がある | **MVP不採用**。MITのslideshowとは別条件。採用する版・API・配布用途・telemetryを再評価 |
| **dupeGuru** — [LICENSE](https://github.com/arsenetar/dupeguru/blob/7466154c23b823e51cd678eae2f94cf87356dc26/LICENSE)、[requirements](https://github.com/arsenetar/dupeguru/blob/7466154c23b823e51cd678eae2f94cf87356dc26/requirements.txt) | GPLv3。Python/Qt/C extension等も別途確認 | **設計参考のみ**。GPLコード・完成アプリを取り込まない |
| **0xnirlin/photo-slideshow-maker** — [LICENSE](https://github.com/0xnirlin/photo-slideshow-maker/blob/889af2ccabe8d17b1149af93b3aa1f15e14abc2a/LICENSE)、[実装](https://github.com/0xnirlin/photo-slideshow-maker/blob/889af2ccabe8d17b1149af93b3aa1f15e14abc2a/slideshow.py) | 本体MIT。外部FFmpeg/libx264の条件は別 | **batch描画設計の参考**。独自EXIFや繰返し再encodeはそのまま移植しない |
| **PhantomAnas/Slideshow-Maker** — [LICENSE](https://github.com/PhantomAnas/Slideshow-Maker/blob/9ba2b47fe33529d05f3109172d232c9cdff1e9f8/LICENSE)、[package](https://github.com/PhantomAnas/Slideshow-Maker/blob/9ba2b47fe33529d05f3109172d232c9cdff1e9f8/pyproject.toml) | 本体MIT。PySide6/Qt、FFmpegは別条件でありMIT一式ではない | **preview/render共通計画の設計参考**。Python/Qt runtimeとHTTP download機能は採用しない |

### Remotionの版と通信経路を混同しない

調査時の [規約入口](https://www.remotion.dev/docs/terms) はv5.0の**Upcoming**を表示しており、[現行v4規約](https://www.remotion.dev/docs/terms-4-0)が別にある。5.0の新条件をslideshow固定の4.0.489に遡及して適用しない。

4.0.489の [Node `renderMedia`](https://github.com/remotion-dev/remotion/blob/69d5a16b3723eaca36036b7e7e0babbc3d6d34d6/packages/renderer/src/render-media.ts) はlicenseKeyがnullならusage報告をskipする。一方、4.0.545時点の [Web renderer](https://github.com/remotion-dev/remotion/blob/970849fc1921ed7e0c3175132fe9580e8875ab2f/packages/web-renderer/src/send-telemetry-event.ts) には無料指定でも送信する経路がある。[公式telemetry説明](https://www.remotion.dev/docs/telemetry)。動画内容のuploadを確認したという意味ではないが、通信の有無はAPI単位で判定する。

## 6. FFmpegのビルド・使用・配布

### 6.1 配布方針

採用するのはFFmpeg/ffprobeの別プロセスCLI。第一候補は **GPL/nonfreeを有効化しない監査済みビルド + `h264_mf`** とする。これはまだビルドしていない設計方針であり、配布承認済みの実行ファイルはない。

| 構成 | 権利・配布上の扱い | Loomentでの判定 |
|---|---|---|
| LGPL構成のFFmpegをCLI呼出・同梱 | FFmpeg本体と同梱依存の表示・本文・対応ソース等を用意する。Loomentと別exeでも義務は残る | **第一候補、P0/P1ゲート付き** |
| GPL構成 + libx264をCLI呼出・同梱 | FFmpeg自体がGPL条件。Corresponding Source等が必要。Loomentとの独立性/結合性を通信と配布形態も含め検討 | 明示的な代替候補。MVPで黙ってfallbackしない |
| GPL構成のlibav*をLoomentへリンク | 結合物の範囲・GPL適合性の問題が増える。単にDLL化して解決するとは限らない | MVP不採用 |
| `--enable-nonfree`構成 | 公式LICENSEは生成バイナリを再配布不可とする | **同梱不採用** |
| ユーザー管理の外部FFmpeg | Loomentがそのbinaryを配らない個人PoCと、Loomentによる再配布を分ける。未知のexeや古い構成の安全性まで解決するわけではない | 個人PoCでのみ許容し、絶対パス・hash・buildconfを記録 |

FFmpegの[公式legal checklist](https://ffmpeg.org/legal.html)は主にライブラリへリンクする場合の推奨手順であり、全項目が独立CLI呼出に同じ形で適用されるとは限らない。一方、バイナリだけを置き、上流トップページへのリンクだけで対応ソース提供義務を満たしたことにもならない。**実際に配るbinaryに対応したソース・patch・build情報と、適法な提供方法を一組で管理する。**

OSSのcopyrightライセンスと、H.264/HEVC/AAC等の特許・OS部品の許諾は別問題。個人用、一般公開、商用配布の範囲が決まるまで、特許料の要否を一律に断定しない。MP4はcontainerであり、使うcodec条件を別に確認する。

### 6.2 リリースに必要な証拠

1. **来歴**: FFmpegと全同梱依存のversion/source SHA、取得元、binary SHA-256、build script、configure、patch一覧。自動検出で意図しない外部libraryが混ざらない構成にする。
2. **実binaryの確認**: `-version`、`-buildconf`、`-L`、`-encoders`、`-protocols`を保存。`--enable-gpl`/`--enable-nonfree`がないことだけで全license監査完了とはせず、組み込まれたファイルと依存まで突合する。
3. **表示とソース**: 必要なLICENSE/COPYING/著作権/第三者表示をinstallerとアプリ内の参照先に含め、配布binaryに対応するsource一式を受領者が取得できるようにする。EULAがOSSの権利を不当に制限しないことも確認する。
4. **安全性と更新**: [FFmpeg security](https://ffmpeg.org/security.html)と依存advisoryに照合し、該当する未解消の重大問題があれば配布を止める。固定版を長期放置しない。
5. **Windows実行**: `h264_mf`が一覧にあるだけで合格にしない。対象Windows 11/N版、Media Feature Pack条件、ソフトウェア/ハードウェア経路で合成素材をencodeし、正しいframe数・色・MP4互換性を確認する。未実行の時点では本項は未完了。

ネットワーク無効buildと必要protocolへの制限、元写真保護、キャンセル、作業域の削除範囲は [architecture-decision.md](architecture-decision.md) の安全設計に従う。これはライセンス義務の代替ではなく、別の製品要件である。

## 7. 取り込み・配布時の運用

### 部分流用の記録

MIT等の小さな処理を移植する場合も、元repo、固定SHA、元path、作者/著作権、選んだlicense、変更内容、Looment側のpathを記録する。言語を変えて移植しても元コードの許諾が不要になるとは考えない。元にさらに別作者の由来表示がある場合も保持する。今回、この取込みは実施していない。

ライセンス不明のweekly-slideshow-engine/photoToolsは、許諾の確認前にコードをコピーしない。設計上の一般的な考え方を参考にする場合も、式や構造を機械的に写して独自実装と呼ばない。

### リリース単位の一覧

採用版のCargo/npm lockから、実行時、build時、optional feature、テスト素材、配布binary、フォント/BGM等を一覧にする。SBOMと第三者表示を生成し、機械判定でunknown/複数license/例外が残ったものは本文を確認する。`cargo deny`/advisoryやnpm auditは補助であり、出力が通ることだけで配布適合を保証しない。

配布 ZIP での配置は [公開リリース手順](release-offline.md#公開リリース手順) で決めた。第三者表示は `THIRD_PARTY_NOTICES.txt`、本文は `licenses/`、FFmpeg の対応ソースは同じ Release の `ffmpeg-9.1.tar.xz` に置き、`tools/release/Package.ps1` が作る。本書自体は配布物に必要な全文を代わりに同梱したものではない。公開OSSのサンプル写真にも別権利があり、ライセンス不明の画像や個人写真をfixtureにしない。MVPは無音とする。BGM は利用者が自分で選んだローカルの音楽だけを使い、Looment は音源を同梱しない。BGM 用の FFmpeg 一式で追加する部品は LGPL 2.1-or-later の範囲にある。UIフォント等を同梱する場合はその許諾も登録し、外部配信に依存しない。

## 8. 未解決事項

| 項目 | 現在の扱い | 完了条件 |
|---|---|---|
| **Looment自体のライセンス** | **確定: MIT**（Copyright (c) 2026 kasa）。所有者の方針で、リポジトリを公開し GitHub Releases から無料で一般配布する。ルートの `LICENSE` を配布 ZIP に `LICENSE.txt` として同梱し、アプリの「バージョン情報」にも表示する | 完了。同梱する第三者部品（FFmpeg は LGPL-2.1-or-later など）は Looment の MIT とは別の条件のままで、`THIRD_PARTY_NOTICES.txt` と `licenses/` に表示する（[公開リリース手順](release-offline.md#公開リリース手順)） |
| 安定版と全依存 | アーキテクチャのみ選択、完全SCA未実施 | 実lock/feature/完成binaryに対してSBOM、license、advisoryを突合 |
| FFmpeg同梱物 | binary・build方式未確定 | 第6節の証拠とWindows PoCを完了 |
| WebView2 | OSSとは別のMicrosoft runtime | 配布方式・取得時の使用許諾・プライバシーPoCを完了 |
| HEIC | 第2段階候補 | 必要形式割合、decoder/bindingの版、LGPLとcodec条件、更新体制を確認 |
| 無ライセンス2件 | コード流用不可 | 権利者が対象コードへ明示した許諾を確認して再評価 |

これらは調査文書のマージを妨げる未解決問題ではなく、**本体実装の前提検証と第三者へのバイナリ配布を進めるためのゲート**である。詳細な優先順位は [open-questions.md](archive/open-questions.md) と [mvp-plan.md](archive/mvp-plan.md) に従う。
