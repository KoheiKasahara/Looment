# Momentia OSS調査報告

調査日: **2026-11-23（日本時間）** / 状態: **静的調査・設計選定完了。Windows PoC、配布物監査、性能測定は未実施**

## 1. 結論

**Windows 11 x64 / Tauri 2 + React + TypeScript / Rust / SQLite / FFmpeg CLI** を推奨する。画像処理は `image`、`image_hasher`、`kamadak-exif` の小さなライブラリを中心に、完全重複、近接連写、品質の相対順位、日付・イベント配分を別々の段階にする。**SSIM・ORBは比較PoCのみ**とし、初期MVPの実行時依存には加えない。

完成アプリの移植より、必要な画像処理だけを採用し、Momentiaの原本不変・無断通信なし・手動修正保持をバックエンドで一貫して守る方がよいという設計判断である。Windows上の性能優位を実測した結論ではない。

- Czkawka CoreはMITだが画像以外の依存や削除経路も大きい。直接依存は見送り、重複候補の段階化や探索設計を参考にする。
- SlideshowのMIT部分は、manifest、手動編集保持、整数フレーム配分の一部流用候補。ただしRemotion全体を含む依存の配布条件は別である。
- VinutesとReelGeekはUX・演出・処理分割の設計参考。既存本体は組み込まない。
- weekly-slideshow-engineとphotoToolsは許諾を確認できず、コードをコピーしない。
- 動画は1枚30フレーム・30fps、ハードカット、音声なしから始める。GPL/nonfreeを有効にしないFFmpegと`h264_mf`が配布候補だが、Windows実エンコードと対応ソース・ライセンス確認が採用ゲートとなる。

今回、第三者の実装コードをMomentiaへ取り込んでいない。MVPの決定事項は [architecture-decision.md](architecture-decision.md)、具体的なフロー・データモデル・PoCは [mvp-plan.md](mvp-plan.md)、配布義務は [oss-license-matrix.md](oss-license-matrix.md)、未決事項は [open-questions.md](open-questions.md) を正とする。

## 2. 調査方法と証拠の範囲

### 2.1 既存資料の確認

作業基準は既存main [`3f3edb3ac0a9f4170a7e4fbdcf5441c33a598335`](https://github.com/KoheiKasahara/Momentia/commit/3f3edb3ac0a9f4170a7e4fbdcf5441c33a598335)。最初にREADME.mdとdocs配下の全資料を読み、以下を保護した。

- [README.md](../README.md)
- [product-requirements.md](product-requirements.md)
- [architecture-draft.md](architecture-draft.md)
- [oss-candidates.md](oss-candidates.md)
- [research-brief.md](research-brief.md)

既存の「仮案」と今回の判断を混ぜず、新しい調査・決定文書から参照する。

### 2.2 一次情報と検証レベル

GitHubのrepository/commit/tree/file/release/Actions API、固定コミットの実ソース・LICENSE・依存manifest・代表テスト・CI定義、提供元の公式仕様を確認した。最終更新日は**既定ブランチHEADのcommitter日時（UTC）**であり、調査日JST、release公開日、`updated_at`、`pushed_at`とは区別する。HEADは監査の再現位置であり、そのまま本番依存に使う版を指定するものではない。

| 証拠 | 本報告での扱い |
|---|---|
| 読んだLICENSE・ソースの関数/分岐 | 確認済みの実装事実。該当URLを付記 |
| CIファイルのWindows job | Windows検証の仕組みがある証拠。成功/実行範囲は別に記載 |
| 同SHAのActions成功 | そのworkflowが成功した証拠。skip・mock・配信のみ等を区別 |
| 実装からの計算量・保守コスト | 推論・設計判断として記載。ベンチマークと呼ばない |
| HTTP/AI/telemetryが見つからなかった | 読んだ経路における不検出。全依存の無通信保証ではない |
| パッケージ全体の安全性・配布適合 | lock/SBOM・バイナリ・動的試験が未完了のため認定しない |

外部コード/インストーラは実行せず、Windows実機を使用せず、個人の写真・動画を読み込まず、アップロードもしていない。全推移依存のSBOM/SCA、ネットワーク捕捉、侵入試験、HEIC/GPU実機検証は未実施である。

## 3. 指定6候補の比較

| 候補 | 主機能/言語 | Momentiaで有用な点 | ライセンス確認 | 採否 |
|---|---|---|---|---|
| qarmin/czkawka | Rust、重複/類似画像・ファイル整理 | サイズ→部分hash→全体hash、BK-tree、停止・キャッシュ | CoreはMIT。GUI/依存/試験素材は別 | **設計参考・将来の部分流用候補**。直接依存はMVP不採用 |
| feliperun/slideshow | TS/React、写真・動画・演出・manifest | 手動編集保持、フレーム整数配分、描画を解析から分離 | 本体MIT。Remotion独自条件、FFmpeg等は別 | **一部流用候補**。必要部分を将来固定SHAで移植 |
| danielroehrig/vinutes | JS/Electron/Vue、日別動画日記 | カレンダー、タイムライン、差し替え・進捗UX | 本体MIT。既存同梱FFmpegは別 | **設計参考** |
| yukimomo/weekly-slideshow-engine | Python/MoviePy、週次自動動画 | ISO週、スキャン理由表示、尺配分 | 許諾本文未確認 | **不採用・コード流用不可** |
| techygeekshome/ReelGeek | Python/pywebview、Windows動画演出 | 有界画像cache、seed、短尺演出の制限 | GPL-3.0。FFmpeg表記と取得構成に要確認点 | **設計参考** |
| rg422/photoTools | Python/Tkinter、重複・類似・品質整理 | 採用理由の表示、品質相対評価の発想 | 許諾本文未確認 | **不採用・コード流用不可** |

### 3.1 監査固定点・保守・テスト

| Repo | HEAD SHA / 最終commit（UTC） | release・保守状態 | Windows/テストの証拠と限界 |
|---|---|---|---|
| Czkawka | [`1cdc6a4373b6a626c3a306e455b79576357a0b41`](https://github.com/qarmin/czkawka/commit/1cdc6a4373b6a626c3a306e455b79576357a0b41) / 2026-11-15 04:46:40 | archived=false。release [12.0.2](https://github.com/qarmin/czkawka/releases/tag/12.0.2)、2026-09-09 | Windows cargo test定義、unit/benchあり。最新HEADのCI成功は今回未確認 |
| Slideshow | [`953543c72dcd1ad8fd5a6740bf6765c47b4b4995`](https://github.com/feliperun/slideshow/commit/953543c72dcd1ad8fd5a6740bf6765c47b4b4995) / 2026-07-16 14:37:32 | archived=false。公開releaseなし | Ubuntuのみ。同SHA [CI成功](https://github.com/feliperun/slideshow/actions/runs/29507437334)。Vitest7ファイル。実MP4描画の全体保証ではない |
| Vinutes | [`a10095b1e71813800d7c7302b1eea3dd80d682c6`](https://github.com/danielroehrig/vinutes/commit/a10095b1e71813800d7c7302b1eea3dd80d682c6) / 2023-04-13 20:13:25 | archived=false。release [v.0.3.5](https://github.com/danielroehrig/vinutes/releases/tag/v.0.3.5)、2021-12-08 | MSI設定あり。Ubuntu/Node12 testing定義はmaster/develop対象でdefault mainと不一致。取得時のrunsは空。Jest/mock・Spectronファイルあり |
| weekly | [`d7b46bdb68f2d7d3f4afa0d3a5487aa36ea67d1d`](https://github.com/yukimomo/weekly-slideshow-engine/commit/d7b46bdb68f2d7d3f4afa0d3a5487aa36ea67d1d) / 2026-02-11 09:30:10 | archived=false。公開releaseなし | 同SHAの[Windows/Ubuntu両job成功](https://github.com/yukimomo/weekly-slideshow-engine/actions/runs/21899646427)。ただしrender testは環境次第でskip |
| ReelGeek | [`6887abddcafac6ad0e87a1e587a2c59cefd82a85`](https://github.com/techygeekshome/ReelGeek/commit/6887abddcafac6ad0e87a1e587a2c59cefd82a85) / 2026-10-01 22:34:42 | archived=false。release [v1.0.0](https://github.com/techygeekshome/ReelGeek/releases/tag/v1.0.0)、2026-08-31 | Windows packagingあり。確認した[成功run](https://github.com/techygeekshome/ReelGeek/actions/runs/33450895443)は2026-08-31で監査HEADとは別。起動と称するstepも実質成果物検査 |
| photoTools | [`05eb365cb9060dded9c6ff7ac8f5c85a5f87451c`](https://github.com/rg422/photoTools/commit/05eb365cb9060dded9c6ff7ac8f5c85a5f87451c) / 2026-10-31 16:43:06 | archived=false。release [v1.0.2](https://github.com/rg422/photoTools/releases/tag/v1.0.2)、2026-10-31 | Windows build.ps1/PyInstaller、unittest3ファイル。treeにCIなし。50k精度試験は未確認 |

## 4. 指定候補のソース監査



### 4.1 Czkawka Core

基準URL: https://github.com/qarmin/czkawka/tree/1cdc6a4373b6a626c3a306e455b79576357a0b41

- [czkawka_core/Cargo.toml](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/Cargo.toml): Rust2024、MSRV1.94.1、MIT、image 0.25、image_hasher3.1 + fast_resize_unstable、rayon、crossbeam、hamming、BLAKE3/xxHash/CRC、serde/bincode。音楽解析のlofty/symphonia/rusty-chromaprint、zip/PDF/7z/tar系、RAW、HEIF/AVIF、similario_core、little_exif、trashも必須依存。画像だけに限定するfeatureはない。default=[]は「軽い」という意味ではない。
- [LICENSE_MIT](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/LICENSE_MIT): coreのコードはMIT。copyright/permission noticeの保持が必要。coreのlicenseだけで全依存・GUI・アイコン・test assetsのlicenseを代表できない。[test resources向け別ライセンスファイル](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/LICENSE_CC_BY_4_TEST_FILES)も存在するため、コード以外を安易に持ち込まない。
- [similar_images/core.rs](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/src/tools/similar_images/core.rs): collect_image_file_entryでデコード→image_hasher。compute_hashes_for_imageで任意の反転/90度回転対応、BK-tree+Hamming探索、キャッシュ、停止フラグ、rayon並列処理を持つ。collect_image_file_entryはhash_algを設定するがpreproc_dctを呼ばないため、「Coreの標準がpHash」と決めつけない。
- 同ファイルのfind_similar_hashes→merge_overlapping_groupsはDisjointSetで重なるグループを推移結合。A≈B、B≈CのときAとCが離れていても同一グループになる。重複整理アプリには合理的でも、連写の代表選択では多様な瞬間の取りこぼしを生みうる。Momentiaでは代表との距離/グループ最大時刻幅を別途制約する。
- [similar_images/traits.rs](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/src/tools/similar_images/traits.rs): Search::searchの末尾がdelete_filesを呼ぶ。delete_filesはDeleteMethod::Noneなら処理しない。よってcoreを使うPoCではNoneを明示し変更不能にするadapterが必須。[common/deletion.rs](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/src/common/deletion.rs)には削除/ゴミ箱/ハードリンク処理がある。削除が勝手に既定で動くと確認したわけではない。
- [common/image.rs](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/src/common/image.rs): get_dynamic_image_from_pathは500MiBのファイルサイズ上限→通常形式をstd::fs::readで全量読み込み→decode→20億画素上限を確認する。EXIF向き補正・panic捕捉はあるが、画素上限はデコード後。Momentiaに必要な事前画素上限・worker RAM制約の代わりにならない。traceにフルパスを含む。これは静的に確認した挙動で、実際にメモリ事故が起きたという報告ではない。
- [common/cache.rs](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/src/common/cache.rs): path/size/mtimeとversion付き独自cache。missing pathをcacheから整理するオプションがあるため、HDD未接続と削除済みを区別するMomentiaのDB索引を置換しない。
- [duplicate/core.rs](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/src/tools/duplicate/core.rs): サイズ→prehash→full hashの段階化、キャッシュ再使用は設計参考になる。厳密完全重複の最終判定には暗号学的全体hash（必要ならbytes再比較）を使用する。
- [common/bk_tree/mod.rs](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/src/common/bk_tree/mod.rs): arena構造のBK-tree。先頭にEugene Bulkinのrust-bk-tree 0.5.0 (MIT)由来表示があり、部分流用時はこの由来も維持する。
- [.github/workflows/windows.yml](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/.github/workflows/windows.yml): Windows用クロスビルドと、windows-latest上cargo testを別jobとして定義。
- [build.rs](https://github.com/qarmin/czkawka/blob/1cdc6a4373b6a626c3a306e455b79576357a0b41/czkawka_core/build.rs): ローカルgit実行によるbuild metadata取得を確認。

外部通信: 上記画像・重複・cache経路と直接manifestに画像を送信するHTTPクライアント/AI SDK/telemetryを確認しなかった。ただしGUI全体や全transitive dependencyの動的通信を監査した結果ではなく、「一切通信しない」「安全性保証」とはしない。open依存等の存在は確認済み。ビルド時のCargo取得通信と実行時通信は区別する。

**判定: 設計参考/部分流用候補、直接組み込みはPoC比較のみ。** 独立のMIT utilityを利用する方が要件に合うという設計判断。

### 4.2 feliperun/slideshow

#### 実装と流用価値

- TypeScript/React、Node>=22、pnpm11。主要依存はRemotion4.0.489、Sharp0.35.3、ExifReader4.41.0、Zod4.3.6等でmanifestは固定版指定。`pnpm-lock.yaml`あり（全推移依存のlicense/脆弱性監査までは未実施）。[package](https://github.com/feliperun/slideshow/blob/953543c72dcd1ad8fd5a6740bf6765c47b4b4995/package.json)
- `analyzeAssets` は直下ファイルを列挙し4workerで処理。サイズ/mtime/設定/パイプライン版に基づくキャッシュ、EXIF日付、正規化JPEG・サムネイル・背景生成、動画の短い区間切出しを備える。再帰的な数万枚index、切断ドライブ管理、完全同一hash、品質ランキングはこの実装の役割ではない。[analyze-assets.ts](https://github.com/feliperun/slideshow/blob/953543c72dcd1ad8fd5a6740bf6765c47b4b4995/src/analysis/analyze-assets.ts)
- **`perceptualHash`という名前だが、実装は8×8グレースケールの平均との大小比較、すなわちaHashでありDCT pHashではない。** 同ファイルの`hammingDistance`を使う。画像全候補の先行要素を総当たりし距離3以下を重複候補にするため最悪O(N²)。N=50,000なら約12.5億pairで、Momentiaへそのまま移植しない。[hash.ts](https://github.com/feliperun/slideshow/blob/953543c72dcd1ad8fd5a6740bf6765c47b4b4995/src/analysis/hash.ts)
- イベントgroupは「前の素材との差が20分以内」なら連鎖させる。連続的に撮り続けると長い日全体へつながる。Momentiaではevent上限とburst類似groupを分ける。
- `allocateFrames`は重み・最小/最大フレームを守り整数単位で配分する純TSロジック。外部依存が小さく部分移植候補。ただしMomentiaで使う際は入力の正数/有限値、重複ID、空配列等を自身の契約で制約する。[allocation.ts](https://github.com/feliperun/slideshow/blob/953543c72dcd1ad8fd5a6740bf6765c47b4b4995/src/timeline/allocation.ts)
- `applyManualEdits`はscene番号が変わっても素材ID集合とscene typeでユーザー変更を再適用する。Momentiaは安定media IDと選択snapshotを中心に独立設計すると再scanでも編集を保持しやすい。[manual-edits.ts](https://github.com/feliperun/slideshow/blob/953543c72dcd1ad8fd5a6740bf6765c47b4b4995/src/editor/manual-edits.ts)
- `renderSlideshow`はRemotion描画を15秒単位にcacheし、FFmpegで音声を結合。固定1秒MVPに対してブラウザ描画runtimeが重く、直接FFmpegの方が構成を小さくできる。[render.ts](https://github.com/feliperun/slideshow/blob/953543c72dcd1ad8fd5a6740bf6765c47b4b4995/src/rendering/render.ts)

#### ライセンス・安全性・Windows

- ルート[LICENSE](https://github.com/feliperun/slideshow/blob/953543c72dcd1ad8fd5a6740bf6765c47b4b4995/LICENSE)はMIT、Copyright 2026 Felipe Run。実コードを複製/移植するなら著作権表示とMIT本文を配布物に残す。**MITのSlideshow本体とRemotion、Sharp系nativeライブラリ、FFmpeg等の第三者条件は別。**
- 主要分析/描画/編集コードを検索・読解した範囲ではクラウドAI、画像upload、telemetry送信処理は発見していない。ただしRemotionとChromium等の推移依存・初回ブラウザ取得の通信は別途実行時監査が必要。「完全通信なし」とは断定しない。
- editorは`127.0.0.1`でVite serverを開き、ローカル素材をHTTP配信、PUTで手動編集JSONを保存。assetsのallowlistとpath containmentはあるが、Momentiaでは外部サーバーを持たずTauri IPC/asset protocolに置換する。自作APIのOrigin/CSRF/token検証は当該middlewareでは見つからない（Vite全体の防御を含む実証的脆弱性判定は未実施）。[server.ts](https://github.com/feliperun/slideshow/blob/953543c72dcd1ad8fd5a6740bf6765c47b4b4995/src/editor/server.ts)
- FFmpegを`execFile`/`spawn`引数配列で呼ぶ点は良い。一方、render browserには`ignoreCertificateErrors:true`、publicDirにproject root設定があり、安全な既定値として継承しない。入力と出力の同一性、link先、出力先重複をMomentia側で検査する。
- READMEはWindows動作可能性を述べるがmacOS/Linuxが要件でWindows CIなし。Windows実機でのFFmpeg引数、日本語/長いパス、Chromium/Sharp native依存は未検証。

### 4.3 danielroehrig/vinutes

#### 実装とUX参考

- JavaScript + Electron15 + Vue2/Vuex + better-sqlite3 7 + Sharp0.30 + fluent-ffmpeg2。yarn.lockあり。更新が数年止まった依存構成を新規基盤にはしない。[package.json](https://github.com/danielroehrig/vinutes/blob/a10095b1e71813800d7c7302b1eea3dd80d682c6/package.json)
- カレンダーに一日一素材を手動で配置、動画の開始点選択、複数タイムライン、期間を指定した出力。写真の類似性/品質による自動選別機能は確認した実装にはない。
- SQLiteの`media`主キーはtimelineId/mediaDate。missing filesを確認し、各素材を順次短いMP4にして結合する。動画切出しは実コードで**1.5秒**なので名称や宣伝だけで「厳密1秒実装」とみなさない。[PersistenceService.js](https://github.com/danielroehrig/vinutes/blob/a10095b1e71813800d7c7302b1eea3dd80d682c6/src/lib/PersistenceService.js)、[VideoRenderer.js](https://github.com/danielroehrig/vinutes/blob/a10095b1e71813800d7c7302b1eea3dd80d682c6/src/lib/VideoRenderer.js)
- 一日一枚のUIは扱いやすいが、月30秒固定とすると撮影数の少ない日/重要なイベントへの柔軟な配分が失われる。Momentiaでは自動均等配分後の調整画面の参考にする。

#### ライセンス・安全性・Windows

- [LICENSE](https://github.com/danielroehrig/vinutes/blob/a10095b1e71813800d7c7302b1eea3dd80d682c6/LICENSE)はMIT、Copyright2020 Daniel Röhrig。ただしrepoにWindows/macOS/Linux向けFFmpeg実行ファイルが含まれ、Linux用ディレクトリにGPLv3本文あり。全同梱バイナリのbuild構成・対応source・licenseを検証していないのでMITだけのパッケージとは扱わず、バイナリを流用しない。
- [background.js](https://github.com/danielroehrig/vinutes/blob/a10095b1e71813800d7c7302b1eea3dd80d682c6/src/background.js)で`webSecurity:false`、`file:` protocol登録、`new-window`のURLをallowlistなしに`openExternal`。写真フルパスのconsole/log記録もある。悪意の証拠ではないが安全設計の再利用には不向き。
- [preload.js](https://github.com/danielroehrig/vinutes/blob/a10095b1e71813800d7c7302b1eea3dd80d682c6/src/preload.js)はcontextBridgeを使うがsync IPCとSQLite verbose log、rendererに広めの操作APIがある。
- 主要background/preload/libを読んだ範囲で媒体uploadやAIモデルの使用は見つからない。外部リンクを開く機能はある。推移依存の全通信や旧バイナリの安全性は未検証。
- [vue.config.js](https://github.com/danielroehrig/vinutes/blob/a10095b1e71813800d7c7302b1eea3dd80d682c6/vue.config.js)にMSI生成設定、`bin/win64`への分岐あり。Windows対応のコード/配布意図は確認できるが、2026年のWindows11での起動確認はしていない。

### 4.4 yukimomo/weekly-slideshow-engine

#### 実装で確認した内容

- Python>=3.11、PyYAML>=6.0、optional Pillow/pillow-heif/MoviePy。依存版は上限固定なし、lockfileなし。[pyproject.toml](https://github.com/yukimomo/weekly-slideshow-engine/blob/d7b46bdb68f2d7d3f4afa0d3a5487aa36ea67d1d/pyproject.toml)
- `scan_media_with_report` / `_scan_paths`はEXIF→mtime、読めない/空ファイル等の理由を集計。ISO週範囲やflat/recursive scanがある。日付欠落や切断を説明するUXは参考になるが、Drive hydrationやSQLite差分indexは実装していない。[scan.py](https://github.com/yukimomo/weekly-slideshow-engine/blob/d7b46bdb68f2d7d3f4afa0d3a5487aa36ea67d1d/src/video_engine/scan.py)
- `build_timeline`には均等/重み/動画尺保持モードがある。時間超過時に末尾から素材を落とすため、期間全体の公平な配分や同イベント偏り防止は別設計が必要。[timeline.py](https://github.com/yukimomo/weekly-slideshow-engine/blob/d7b46bdb68f2d7d3f4afa0d3a5487aa36ea67d1d/src/video_engine/timeline.py)
- `render.py`はMoviePy経路と直接FFmpeg経路、ぼかし背景、BGM、subprocess引数配列、progress reader等が混在。`_select_video_encoder`は`ffmpeg -encoders`の一覧だけでGPU候補を選ぶ。ビルドにencoderが含まれていても実機GPUで使用可能とは限らないため短いencode試行が必要。
- `_stage_media_path`はパスにOneDriveという文字があるかで一時copyする。文字列判定はGoogle Driveや任意の同期フォルダ名を扱えず、copy自体がplaceholderのdownloadを引き起こす点も未管理。Momentiaはsource typeと実機availability検証で管理する。[render.py](https://github.com/yukimomo/weekly-slideshow-engine/blob/d7b46bdb68f2d7d3f4afa0d3a5487aa36ea67d1d/src/video_engine/render.py)

#### 採用できない理由

- 監査SHAの**再帰treeにLICENSE/COPYING/NOTICEなし**、pyprojectにlicenseなし、READMEに再利用許諾本文なし。公開されているだけでは著作権の許諾を得たことにならない。実コードのコピー/翻訳移植/再配布は保留し、許諾が得られるまで依存にしない。[固定tree](https://github.com/yukimomo/weekly-slideshow-engine/tree/d7b46bdb68f2d7d3f4afa0d3a5487aa36ea67d1d)
- 主要src全モジュールを読解/文字検索した範囲で外部upload/AI/telemetryは見つからない。しかしコピー不可の判断は安全性と独立する。依存MoviePy/imageio、FFmpeg等の配布条件・取得時通信も別途必要。
- Windows CI成功と安定的な全render検証を混同しない。`tests/conftest.py`とrender smokeに環境不備時のskipがあり、今回過去jobの詳細ログ/skip数は検証していない。

### 4.5 ReelGeek

[LICENSE](https://github.com/techygeekshome/ReelGeek/blob/6887abddcafac6ad0e87a1e587a2c59cefd82a85/LICENSE)はGPL-3.0。対象コードのversion指定を確認せず`or-later`を補わない。

| 確認ファイル・関数 | 確認できた動作 | Momentiaへの判断 |
|---|---|---|
| [`reelgeek/timeline.py`](https://github.com/techygeekshome/ReelGeek/blob/6887abddcafac6ad0e87a1e587a2c59cefd82a85/reelgeek/timeline.py): `build_beats`, `build`, `Shot`, `Timeline` | BPMとリズム句でショット長を決め、seed付き乱数、同演出の連続回避、短尺で演出の長さ制限 | フレーム整数・seed・演出長制限という設計のみ参考。写真の自動選別やイベント分散機能ではない |
| [`reelgeek/render.py`](https://github.com/techygeekshome/ReelGeek/blob/6887abddcafac6ad0e87a1e587a2c59cefd82a85/reelgeek/render.py): `prepare`, `_Cache`, `render` | PillowでEXIF orientationを反映し前処理、mtime/size/設定でキャッシュ、最大4画像キャッシュ、Python/NumPyで各RGBフレームを生成しstdinでFFmpegに渡す | 小さいRAM窓と再利用可能な前処理は参考。原寸全件展開を避ける。ただしmtime/sizeだけのキャッシュは内容変更検証には不足 |
| 同`render` | 引数配列で`subprocess.Popen`、`libx264` + AAC、`-y`、yuv420p、1080×1920既定 | shell文字列連結ではない点は良い。x264依存・上書き・プロセスの停止保証はそのまま採用しない |
| [`reelgeek/server.py`](https://github.com/techygeekshome/ReelGeek/blob/6887abddcafac6ad0e87a1e587a2c59cefd82a85/reelgeek/server.py): `serve`, `Handler.do_POST` | 127.0.0.1のみlisten、写真を専用uploadsへコピー、ローカルHTTPでrender job作成、clearは専用uploads削除 | 原本を扱うMomentiaはTauri commandsとbackendが所有するIDを使う。公開API範囲には認証/Origin/Host検証を確認できず、POST order/globや設定入力の制約も要強化。実証済み脆弱性とは断定しない |
| [`reelgeek/ui.html`](https://github.com/techygeekshome/ReelGeek/blob/6887abddcafac6ad0e87a1e587a2c59cefd82a85/reelgeek/ui.html): `checkUpdates` | GitHub releases APIへのfetchあり。発火箇所は更新確認ボタンのonclickのみ。外部サイトはユーザークリックでwindow.open | メディアの外部送信・解析AI・自動telemetryは確認範囲に見当たらない。ただし「外部通信なし」ではない。依存実行時やパケット未検証 |
| [`desktop.py`](https://github.com/techygeekshome/ReelGeek/blob/6887abddcafac6ad0e87a1e587a2c59cefd82a85/desktop.py) | Python+pywebview（Windows WebView2）、bundled FFmpegのディレクトリをPATH先頭へ、Python HTTPを起動 | Tauriへの直接組込みはPython runtime/localhost server/WebViewが重なる |

#### 依存・配布・テストで見つかった問題

- [`requirements.txt`](https://github.com/techygeekshome/ReelGeek/blob/6887abddcafac6ad0e87a1e587a2c59cefd82a85/requirements.txt)は`Pillow>=9.0`、`numpy>=1.22`。固定lockなし。Windows CIは別途`pyinstaller pywebview`をバージョン固定せず導入。依存全体のライセンス/CVEをこの調査で確定していない。
- [Windows workflow](https://github.com/techygeekshome/ReelGeek/blob/6887abddcafac6ad0e87a1e587a2c59cefd82a85/.github/workflows/build-windows.yml)は`windows-latest`でPyInstaller/Inno Setupを使用。2026-08-31の[成功run](https://github.com/techygeekshome/ReelGeek/actions/runs/33450895443)をAPIで確認したが、HEADを通した証拠ではない。
- `Check the build actually starts`というstep名でも、実際はexe/HTMLの存在と文字列等の確認であり、アプリ起動やMP4の映像検証はしていない。再帰treeとworkflowに単体/E2Eテストスイートを確認できなかった。
- 最重要: UIはFFmpegを「LGPL build」と表示する一方、workflowはGyanの`ffmpeg-release-essentials.zip`を固定version/checksumなしに取得し`ffmpeg.exe`だけを同梱する。Gyan公式は通常のessentialsを含め **GPLv3** と説明しlibx264を列挙している。renderもlibx264を指定しており、UI表記は採用判断の根拠にならない。[Gyan一次情報](https://www.gyan.dev/ffmpeg/builds/)参照。実リリースexeの構成・付属ソース義務の履行は未検証で、違反を断定していない。

### 4.6 photoTools

基準URL: https://github.com/rg422/photoTools/tree/05eb365cb9060dded9c6ff7ac8f5c85a5f87451c

| 項目 | 確認事項 |
|---|---|
| 実装/依存 | Python/Tkinter系Windowsアプリ。requirements.txtはPillow>=10、numpy>=1.24、Send2Trash>=1.8、コメントでopencv-python-headless optional。上限もlockもなく再現buildにならない。 |
| license | recursive treeにLICENSE/COPYINGなし、READMEの許諾記載なし、GitHub license=null。公開されていることはMomentiaへのコピー許可ではない。**コード流用不可**。 |
| grouping | imgdupe/grouping.pyのbuild_groupsはpHash/dHashとunion-find。16個×4bitのbandで候補ペア集合を構築。2,000件超bucketはskipする。 |
| 大規模リスク | 50,000件ならランダムな1bandでも平均3,125件/bucketになるため、bucket skipによるrecall低下があり得る。逆にskipを外せば巨大pair set。推移結合も代表写真用途に不向き。これはコード構造からの推論で性能実測ではない。 |
| 完全重複の問題 | hashing.signatureのcontent_md5はEXIF向き補正/縁除去後に縮小した64×64輝度画像のMD5。groupingではファイルサイズとこの値をキーにexact扱いする。file_md5関数はあるがこの経路では使われない。したがって**元ファイル全体のバイト同一を証明しない**。 |
| 品質 | quality.assessは解像度、固定縮小のLaplacian分散、lossless/bit-per-pixel、colorfulnessの加重。rankとexplain_choiceで理由表示。代表を人が直せる発想は参考。ただしPNG/鮮やかさ/ファイル容量を高評価する一般則は写真の好みと不一致。 |
| 安全性 | hashing.pyはLOAD_TRUNCATED_IMAGES=True、MAX_IMAGE_PIXELS=500,000,000。deleter.pyがゴミ箱/隔離移動、datestamp.pyがEXIF/日時変更、renamer.pyが改名を行う。本体全体利用は元ファイル不変要件と合わない。 |
| 通信 | 読んだPython全module/README/requirementsのnetwork/telemetry API検索で送信経路は見つからず。build.ps1はpip installするのでbuild時は通信。依存/生成exeは未監査。 |
| テスト | tests/test_pipeline.pyは6合成画像、似たexport/縁付きscan/別画像/一致/quality/cacheを試験。tests/test_datestamp.py・test_renamer.pyあり。大規模recallや「同じsizeと縮小画像でも元bytesが異なる」negative caseは読んだ範囲でなし。 |

一次ソース:
- [README](https://github.com/rg422/photoTools/blob/05eb365cb9060dded9c6ff7ac8f5c85a5f87451c/README.md)
- [requirements](https://github.com/rg422/photoTools/blob/05eb365cb9060dded9c6ff7ac8f5c85a5f87451c/requirements.txt)
- [hashing.py](https://github.com/rg422/photoTools/blob/05eb365cb9060dded9c6ff7ac8f5c85a5f87451c/imgdupe/hashing.py)
- [grouping.py](https://github.com/rg422/photoTools/blob/05eb365cb9060dded9c6ff7ac8f5c85a5f87451c/imgdupe/grouping.py)
- [quality.py](https://github.com/rg422/photoTools/blob/05eb365cb9060dded9c6ff7ac8f5c85a5f87451c/imgdupe/quality.py)
- [cache.py](https://github.com/rg422/photoTools/blob/05eb365cb9060dded9c6ff7ac8f5c85a5f87451c/imgdupe/cache.py)
- [engine.py](https://github.com/rg422/photoTools/blob/05eb365cb9060dded9c6ff7ac8f5c85a5f87451c/imgdupe/engine.py)
- [pipeline tests](https://github.com/rg422/photoTools/blob/05eb365cb9060dded9c6ff7ac8f5c85a5f87451c/tests/test_pipeline.py)
- [build.ps1](https://github.com/rg422/photoTools/blob/05eb365cb9060dded9c6ff7ac8f5c85a5f87451c/build.ps1)
- 許諾の一般原則: [GitHubのNo License解説](https://choosealicense.com/no-permission/)


## 5. 追加候補の探索と比較

指定6候補に加え、用途を小さく分割した11候補を比較した。次表の「採用」は設計としての採用であり、安定release/lock/配布物の最終監査を省略する意味ではない。Remotionは比較対象のsource-available製品であり、無料OSSとして数えない。

| 候補 | 役割 / 判定 | 監査HEAD / 最終commit（UTC） | release/保守・Windowsテストの確認 |
|---|---|---|---|
| image-rs/image | decode/resize。**採用候補** | [`e70e9fe5073f4b298a33b72993847241a8eaaca6`](https://github.com/image-rs/image/commit/e70e9fe5073f4b298a33b72993847241a8eaaca6) / 2026-11-11 10:56:23 | HEAD manifest0.25.9だが1.0開発中・publish=false。回帰/fuzz/cargo-deny CIあり。安定crate版をP0で再監査。latest-release API404を未保守と解釈しない |
| qarmin/img_hash（image_hasher） | dHash/DCT hash。**採用候補** | [`6d822fecd7bfa38d2bffde3d1d3cf935b0580a72`](https://github.com/qarmin/img_hash/commit/6d822fecd7bfa38d2bffde3d1d3cf935b0580a72) / 2026-02-21 16:40:11 | release [3.1.1](https://github.com/qarmin/img_hash/releases/tag/3.1.1)、2026-02-21。Windows/macOS/Linux CI定義、unit/bench。成功runは未確認 |
| kamadak/exif-rs | EXIF読取。**採用候補** | [`e81442a9673e2fba51b2b1d68c63ad779bae8cd2`](https://github.com/kamadak/exif-rs/commit/e81442a9673e2fba51b2b1d68c63ad779bae8cd2) / 2026-11-05 14:16:16 | manifest0.6.2。reader/platform等のtest。treeにGitHub CIなし。crate releaseは別途未確認 |
| image-rs/imageproc | Laplacian/pHash等。**必要時追加** | [`e825693df99237d9472fb06d8bfa3355ef51ef38`](https://github.com/image-rs/imageproc/commit/e825693df99237d9472fb06d8bfa3355ef51ef38) / 2026-10-31 22:17:11 | manifest0.28.0。unit/property test、Windows/macOS CI定義。latest-release API404。安定版を再確認 |
| OpenCV + contrib | CVの比較用。**PoCのみ** | contrib 4.x [`2f5266f0489c8d32f23ce6d564a67ea7b2278a35`](https://github.com/opencv/opencv_contrib/commit/2f5266f0489c8d32f23ce6d564a67ea7b2278a35) / 2026-11-05 06:33:50 | pHash moduleを静的確認。全OpenCV/バインディング/配布DLLは未監査 |
| arsenetar/dupeguru | 重複画像・SQLite cache。**設計参考** | [`7466154c23b823e51cd678eae2f94cf87356dc26`](https://github.com/arsenetar/dupeguru/commit/7466154c23b823e51cd678eae2f94cf87356dc26) / 2026-11-12 00:39:16 | release [4.3.1](https://github.com/arsenetar/dupeguru/releases/tag/4.3.1)は2022-07-09。ソース更新と配布版の古さを区別。Windows含むpytest workflow |
| FFmpeg / ffprobe | MP4生成。**採用・配布ゲートあり** | [`201bb8737db0f372f190893e3fe837630a302648`](https://github.com/FFmpeg/FFmpeg/commit/201bb8737db0f372f190893e3fe837630a302648) / 2026-11-23 06:27:39 | FATE/checkasm等あり。同梱安定版・Windowsビルドは未選定。HEADは監査基準点のみ |
| Remotion | React動画。**MVP不採用** | [`970849fc1921ed7e0c3175132fe9580e8875ab2f`](https://github.com/remotion-dev/remotion/commit/970849fc1921ed7e0c3175132fe9580e8875ab2f) / 2026-11-20 21:05:54 | package4.0.545。Slideshowが使う4.0.489も別SHAで監査。Node/native Windows構成・Bun/browser testあり。未実行 |
| strukturag/libheif | HEIC decode。**第2段階候補** | [`12a259a5882dd99d45ec5fc77e296a3b620d1e2e`](https://github.com/strukturag/libheif/commit/12a259a5882dd99d45ec5fc77e296a3b620d1e2e) / 2026-10-26 11:16:56 | decode plugin/security limits/fuzz方針確認。Windows配布codec版は未選定 |
| 0xnirlin/photo-slideshow-maker | 小規模FFmpeg合成。**設計参考/予備** | [`889af2ccabe8d17b1149af93b3aa1f15e14abc2a`](https://github.com/0xnirlin/photo-slideshow-maker/commit/889af2ccabe8d17b1149af93b3aa1f15e14abc2a) / 2026-10-31 06:56:59 | unittestの合成MP4試験あり。treeにテストCIなし。同SHA成功runは[Pages配信](https://github.com/0xnirlin/photo-slideshow-maker/actions/runs/41190592280) |
| PhantomAnas/Slideshow-Maker | Python/Qt動画。**設計参考** | [`9ba2b47fe33529d05f3109172d232c9cdff1e9f8`](https://github.com/PhantomAnas/Slideshow-Maker/commit/9ba2b47fe33529d05f3109172d232c9cdff1e9f8) / 2026-11-04 17:40:03 | Windows/Ubuntu×Python3.11/3.12 CI、FFmpeg導入とpytest、Windows GUI import。対象SHAの[CI成功](https://github.com/PhantomAnas/Slideshow-Maker/actions/runs/41879362299) |

### 5.1 画像・メタデータの小さなライブラリ

| 候補・判定 | code/依存/Windows/安全・licenseの確認 |
|---|---|
| **image: 採用候補** | [Cargo.toml](https://github.com/image-rs/image/blob/e70e9fe5073f4b298a33b72993847241a8eaaca6/Cargo.toml) と [MIT本文](https://github.com/image-rs/image/blob/e70e9fe5073f4b298a33b72993847241a8eaaca6/LICENSE-MIT)。MIT OR Apache-2.0。JPEG/PNGにfeatureを限定すればRust中心、全formatを無条件で入れない。read/decode/resizeだけを用いる。[Limits](https://github.com/image-rs/image/blob/e70e9fe5073f4b298a33b72993847241a8eaaca6/src/io/limits.rs)は画像寸法/割当制限を提供するが全processのRSS保証ではない。事前width×height上限＋worker数/予算が別途必要。HEADは未公開の1.0開発中なのでreleaseソースで再確認必須。 |
| **image_hasher: 採用候補** | [manifest](https://github.com/qarmin/img_hash/blob/6d822fecd7bfa38d2bffde3d1d3cf935b0580a72/Cargo.toml)、[lib.rs](https://github.com/qarmin/img_hash/blob/6d822fecd7bfa38d2bffde3d1d3cf935b0580a72/src/lib.rs)、[alg/mod.rs](https://github.com/qarmin/img_hash/blob/6d822fecd7bfa38d2bffde3d1d3cf935b0580a72/src/alg/mod.rs)、[MIT](https://github.com/qarmin/img_hash/blob/6d822fecd7bfa38d2bffde3d1d3cf935b0580a72/LICENSE-MIT)。MIT OR Apache-2.0。image0.25, rustdct, transpose, serde, base64。fast_resize_unstableは既定OFFのまま。HasherConfig既定はGradientでDCTなし、つまり既定をpHashと呼ばない。dHash=Gradient、pHash系=Median+DCT等を**明示的かつversion付き**で固定する。libのDCT docsとalg docsのpHash名称に定義差があるためMomentiaのgolden hash fixtureが必要。[CI](https://github.com/qarmin/img_hash/blob/6d822fecd7bfa38d2bffde3d1d3cf935b0580a72/.github/workflows/ci.yml)はWindowsを含む。 |
| **kamadak-exif: 採用候補** | [README](https://github.com/kamadak/exif-rs/blob/e81442a9673e2fba51b2b1d68c63ad779bae8cd2/README)、[manifest](https://github.com/kamadak/exif-rs/blob/e81442a9673e2fba51b2b1d68c63ad779bae8cd2/Cargo.toml)、[LICENSE](https://github.com/kamadak/exif-rs/blob/e81442a9673e2fba51b2b1d68c63ad779bae8cd2/LICENSE)、[reader.rs](https://github.com/kamadak/exif-rs/blob/e81442a9673e2fba51b2b1d68c63ad779bae8cd2/src/reader.rs)。BSD-2-Clause。純Rust、直接依存mutate_once。Read+BufRead+Seek入力から読める。HEIF/HEICメタデータ読取対応は**HEICピクセルdecode対応とは別**。日時offset未記録の場合はUTCと断定せず、local wall time/source/confidenceを保存。 |
| **imageproc: 必要時追加候補** | [manifest](https://github.com/image-rs/imageproc/blob/e825693df99237d9472fb06d8bfa3355ef51ef38/Cargo.toml)、[LICENSE](https://github.com/image-rs/imageproc/blob/e825693df99237d9472fb06d8bfa3355ef51ef38/LICENSE)、[filter/mod.rs](https://github.com/image-rs/imageproc/blob/e825693df99237d9472fb06d8bfa3355ef51ef38/src/filter/mod.rs)、[phash.rs](https://github.com/image-rs/imageproc/blob/e825693df99237d9472fb06d8bfa3355ef51ef38/src/image_hash/phash.rs)。MIT。Laplacian等でOpenCV回避が可能。ただしnalgebra/num/rand等も増える。default-features=falseを検討。display-windowを入れるとSDL2が増える。pHashは32×32DCT、特定8×8領域をmean thresholdし、他実装のhash値と互換とは限らない。「hashはversionで変わりうる」とソース記載あり。 |
| **OpenCV + contrib: 比較PoC、MVP同梱見送り** | [license公式](https://opencv.org/license/) は4.5以降Apache-2.0、旧版BSD-3-Clause。[pHash実装](https://github.com/opencv/opencv_contrib/blob/2f5266f0489c8d32f23ce6d564a67ea7b2278a35/modules/img_hash/src/phash.cpp)は32×32resize→gray→DCT→8×8低周波、DCを0にしmean threshold→Hamming。Rust binding/VC++/DLL/native dependencyの保守費用を負う。img_hashの[CMakeLists](https://github.com/opencv/opencv_contrib/blob/2f5266f0489c8d32f23ce6d564a67ea7b2278a35/modules/img_hash/CMakeLists.txt)はcore/imgproc依存。ORBは従来型でAIモデルではないがDNN/face学習モデルは使わない。必要モジュールだけに限定し、配布buildの第三者ライセンスを再監査。 |
| **dupeGuru: 設計参考のみ** | [LICENSE](https://github.com/arsenetar/dupeguru/blob/7466154c23b823e51cd678eae2f94cf87356dc26/LICENSE) GPLv3、[requirements](https://github.com/arsenetar/dupeguru/blob/7466154c23b823e51cd678eae2f94cf87356dc26/requirements.txt) Python/PyQt5/pywin32等、C extensionsも使う。[core/pe/matchblock.py](https://github.com/arsenetar/dupeguru/blob/7466154c23b823e51cd678eae2f94cf87356dc26/core/pe/matchblock.py)にブロック比較・並列化、[cache_sqlite.py](https://github.com/arsenetar/dupeguru/blob/7466154c23b823e51cd678eae2f94cf87356dc26/core/pe/cache_sqlite.py)に永続cache。Windows tests定義あり。Qt/Python同梱とGPL全体条件を増やすためMomentiaの直接code再利用を推奨しない。主要画像照合経路の通信は見つからないがGUI/全依存は未監査。 |

上記小ライブラリの読んだpixel/EXIF/hash経路にHTTP/AI/telemetry APIなし。ただし全dependencyの「通信なし」認定ではない。採用時にrelease+lockを固定し、cargo tree/deny/audit、ライセンス一覧/NOTICE、実行時ネットワーク観測を行う。

### 5.2 追加のSlideshow実装

#### 0xnirlin/photo-slideshow-maker

検索で発見しLICENSE/manifest/単一実装全体/テストを確認。MIT、Copyright2026 Ziztu。Python標準ライブラリと外部FFmpegのみ、Node/Chromium/Qt不要。

- [`slideshow.py`](https://github.com/0xnirlin/photo-slideshow-maker/blob/889af2ccabe8d17b1149af93b3aa1f15e14abc2a/slideshow.py)の`render_photo_clip`→`join_in_batches`→`add_music`は、素材ごとに処理して小さいgroupで結合するため巨大filter graphを避ける構造。`expected_frames`で遷移重複を整数frameとして計算。MomentiaのFFmpeg chunk設計の比較対象に適する。
- 同コードの外部processは引数配列、shellなし。`urllib/requests`等の外部通信呼出しやAI経路はこの単一実装に見つからない。README末尾のWebサービス紹介を、ローカル実装の通信とは混同しない。
- `read_exif_datetime`はJPEG/TIFFを独自に読む小規模実装で、EXIF回転を自前適用しない。メタデータの完全性/巨大画像/不正入力の堅牢性をMomentiaの基盤にするほどの証拠はない。
- libx264固定。単写真を中間MP4にしバッチの階層ごとに再encodeするため画質・時間損失がある。chunk方式を採用する場合は同一parameterのclipをstream copy concatする構成を検証する。今回のMVPは正規化した連番画像を単一の連続encodeで処理する。
- [LICENSE](https://github.com/0xnirlin/photo-slideshow-maker/blob/889af2ccabe8d17b1149af93b3aa1f15e14abc2a/LICENSE)、[package](https://github.com/0xnirlin/photo-slideshow-maker/blob/889af2ccabe8d17b1149af93b3aa1f15e14abc2a/pyproject.toml)。Windows手順はREADME上の記述。コードのWindows実機/CI検証はしていない。

#### PhantomAnas/Slideshow-Maker

MIT、Copyright2026 Anas。Python/PySide6/NumPy/Pillow/platformdirs、FFmpegを別install。各frameをPythonで合成しRGB pipeでFFmpegへ渡す。[package](https://github.com/PhantomAnas/Slideshow-Maker/blob/9ba2b47fe33529d05f3109172d232c9cdff1e9f8/pyproject.toml)、[LICENSE](https://github.com/PhantomAnas/Slideshow-Maker/blob/9ba2b47fe33529d05f3109172d232c9cdff1e9f8/LICENSE)

- [`render.py`](https://github.com/PhantomAnas/Slideshow-Maker/blob/9ba2b47fe33529d05f3109172d232c9cdff1e9f8/src/slideshow_maker/render.py): `Plan`, `FrameComposer.frame_at`, `preview`, `build_ffmpeg_command`, `render`。previewと出力に同じ描画計画を使う思想は参考。processは引数配列、cancel時kill、出力ファイル削除あり。Momentiaでは出力同一性検証と専用一時ファイル→完成後renameを必須にする。
- [`downloader.py`](https://github.com/PhantomAnas/Slideshow-Maker/blob/9ba2b47fe33529d05f3109172d232c9cdff1e9f8/src/slideshow_maker/downloader.py): ユーザーが指定したHTTP(S)画像をurllibで取得する明示的ネットワーク機能あり。メディアuploadではないがMomentiaではこの経路を採用しない。ダウンロード制限、redirect/private host等の扱いはこのレビューでは安全認定していない。
- [FFmpeg探索](https://github.com/PhantomAnas/Slideshow-Maker/blob/9ba2b47fe33529d05f3109172d232c9cdff1e9f8/src/slideshow_maker/ffmpeg.py): env/隣接exe/PATHを探索。Momentiaでは配布時に指定binary path/hashを固定し、意図しないPATH上の実行ファイルを起動しない。
- Windows CIとPyInstaller配布workflowがある点は他候補より具体的だが、Tauri/Rust構成へPython/Qtを増やすほどの独自機能ではない。PySide6は本体MITと別のLGPL/GPL/商用条件、FFmpeg buildも別なのでexeをMIT一式として扱わない。推移依存とバイナリSBOMは未監査。

### 5.3 HEIC / libheif

- [`strukturag/libheif`](https://github.com/strukturag/libheif/commit/12a259a5882dd99d45ec5fc77e296a3b620d1e2e)、HEAD `12a259a5882dd99d45ec5fc77e296a3b620d1e2e`、2026-10-26T11:16:56Z。
- [COPYING](https://github.com/strukturag/libheif/blob/12a259a5882dd99d45ec5fc77e296a3b620d1e2e/COPYING)はlibrary LGPLv3、sample apps/wrappers MITを区別。MIT CLIの下にLGPL libraryがある点に注意。
- [README](https://github.com/strukturag/libheif/blob/12a259a5882dd99d45ec5fc77e296a3b620d1e2e/README.md)はRust/C# bindings、decoder/encoder plugin、security limitsを説明。HEVC decodeだけの構成ならencoder依存を入れない。codec pluginごとのlicenseは別監査。
- [SECURITY.md](https://github.com/strukturag/libheif/blob/12a259a5882dd99d45ec5fc77e296a3b620d1e2e/SECURITY.md)は複雑なHEIF containerの入力検証・security limits・fuzzing・保守負担を明記。安全性を否定する根拠ではないが、新しいC/C++ codec層の更新・隔離コストを見込む。
- 結論: **第2段階で条件付き評価**。MVPはJPEG/PNG中心にし、HEIC件数は未対応として可視化。個人コレクションでHEICが主体なら価値が大きく変わるため、P0の形式内訳調査で優先度を上げる。Windows codec経由も、codecの導入有無/費用/配布と許諾を確認して比較する。

## 6. 動画生成の比較・配布判断

### 6.1 FFmpegのソース確認

- [FFmpeg HEAD](https://github.com/FFmpeg/FFmpeg/commit/201bb8737db0f372f190893e3fe837630a302648): `201bb8737db0f372f190893e3fe837630a302648`、committer日時 **2026-11-23T06:27:39Z**。これは監査固定点で、同梱versionの選定・安全認定ではない。
- [`LICENSE.md`](https://github.com/FFmpeg/FFmpeg/blob/201bb8737db0f372f190893e3fe837630a302648/LICENSE.md): 基本LGPL-2.1-or-later、optional GPL、libx264等の外部ライブラリと`--enable-nonfree`による再配布不可を確認。
- [`libavcodec/mfenc.c`](https://github.com/FFmpeg/FFmpeg/blob/201bb8737db0f372f190893e3fe837630a302648/libavcodec/mfenc.c): LGPL-2.1-or-later header、`MF_ENCODER(VIDEO,h264,...)`、`mf_init`/`mf_receive_packet`、`hw_encoding`既定0、NV12/YUV420P対応を確認。WindowsのMedia Foundationを利用するwrapperでAIモデルではない。
- [`configure`](https://github.com/FFmpeg/FFmpeg/blob/201bb8737db0f372f190893e3fe837630a302648/configure): `--disable-network`, `--disable-autodetect`, `--enable-mediafoundation`の存在を確認。カスタム構成で各機能を明示可能。ただし今回ビルドしていない。
- [`libavformat/concatdec.c`](https://github.com/FFmpeg/FFmpeg/blob/201bb8737db0f372f190893e3fe837630a302648/libavformat/concatdec.c): `safe_filename`で安全なファイル名を検査。Momentiaが生成したASCII相対名だけを渡し`safe=1`を維持する設計に使える。
- [`tests/fate`](https://github.com/FFmpeg/FFmpeg/tree/201bb8737db0f372f190893e3fe837630a302648/tests/fate)とcheckasm等を確認。FFmpeg自体のテスト基盤は存在するがMomentia向けWindows同梱物を検証したことにはならない。
- [公式security一覧](https://ffmpeg.org/security.html)は修正とversionを追跡できる。選定バイナリに適用済みかは配布時の個別確認事項。CVEがないとは主張しない。

### 6.2 配布候補と採用ゲート

`h264_mf`を使う構成では、GPL/nonfreeを有効化しないFFmpeg CLIを第一候補とする。対象Windows11・N版・CPU/GPUで2〜10秒の合成素材を実encodeし、列挙されるだけでなく動作・MP4互換性・色・fpsを確認する。ソフトウェア/ハードウェアの経路は分けて記録する。[Microsoft H.264 encoder](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder)、[Windows N追加機能](https://support.microsoft.com/en-us/windows/experience/platform-variants/media-feature-pack-for-windows-n)。

| 方式 | 判断 |
|---|---|
| LGPL-only FFmpeg CLI + h264_mf | 第一候補。実buildのsource/patch/build情報/依存license/hashを保管。OS codecを使ってもOS許諾や特許の論点が自動消滅するわけではない |
| GPL FFmpeg + libx264 | 無料利用可能だがGPL配布義務を伴う。別exe呼出だけでMomentia全体が必ずGPLになるとも、義務が消えるとも断定しない。無断fallbackはしない |
| nonfree有効FFmpeg | 公式LICENSE上、生成binaryの再配布不可。同梱不採用 |
| libav*を直接リンク | FFI/ABI/交換・再link条件が増えるためMVP不採用 |
| ユーザー管理の外部exe | 個人PoCなら利用可能だが、絶対パス・版・buildconf・hashを記録。配布版選定の代替にはしない |

具体的な義務は [oss-license-matrix.md](oss-license-matrix.md)。[FFmpeg公式legal](https://ffmpeg.org/legal.html)のライブラリlink向けchecklistを独立exeへ機械的に適用せず、配布するFFmpeg自身の条件を満たす。

MVPは正規化した連番画像の連続encodeを基本とし、1枚30frame/30fps、N枚=N秒。短いクリップを多段再encodeする方式は不要な画質劣化を増やす。将来chunk再利用を導入する場合はcodec/profile/timebase/PTSを揃えたconcatを別途検証する。写真不足を同じ画像の無断複製で水増ししない。

実行は固定exe・引数配列・ローカルstagingのASCII名・protocol制限・metadata除去とする。`-protocol_whitelist`はパス権限のsandboxではない。stderr/progressを別々にdrainし、Windowsのprocess tree停止、未完成MP4の検証後rename、入力/出力の同一性検査を必須にする。詳細は [MVPのMP4生成処理](mvp-plan.md#7-mp4生成処理)。


### 6.3 Remotionの版・許諾・通信を分けた判断

調査HEAD [`970849fc1921ed7e0c3175132fe9580e8875ab2f`](https://github.com/remotion-dev/remotion/commit/970849fc1921ed7e0c3175132fe9580e8875ab2f)、committer日時 **2026-11-20T21:05:54Z**。renderer/web-rendererのpackage versionは **4.0.545**。

- [HEAD LICENSE.md](https://github.com/remotion-dev/remotion/blob/970849fc1921ed7e0c3175132fe9580e8875ab2f/LICENSE.md)は独自Remotion License。個人、従業員3人以下の営利組織、非営利、評価等の無料条件と、対象外のCompany Licenseを定める。利用・派生物の条件があり、MIT/ApacheのOSSと同じ扱いにはしない。公式[FAQ](https://www.remotion.dev/docs/license/faq)もOSI OSSではないと説明。
- feliperun/slideshowが固定している **v4.0.489** も[同版LICENSE](https://github.com/remotion-dev/remotion/blob/69d5a16b3723eaca36036b7e7e0babbc3d6d34d6/LICENSE.md)を確認した。tagのcommitは`69d5a16b3723eaca36036b7e7e0babbc3d6d34d6`、2026-07-12T12:47:56Z。MITのslideshowアプリを利用できても、Remotion依存がMITになるわけではない。
- [現在の規約入口](https://www.remotion.dev/docs/terms)は**v5.0 Upcoming**と明示し、[現行v4規約](https://www.remotion.dev/docs/terms-4-0)へ案内する。5.0の新義務を4.0.489へ遡って適用しない。
- [v4.0.489 `render-media.ts`](https://github.com/remotion-dev/remotion/blob/69d5a16b3723eaca36036b7e7e0babbc3d6d34d6/packages/renderer/src/render-media.ts)には、`licenseKey === null`ならusage報告をskipする分岐がある。Node/local rendererが必ずtelemetryを送ると記載するのは誤り。
- 現行[web-renderer `send-telemetry-event.ts`](https://github.com/remotion-dev/remotion/blob/970849fc1921ed7e0c3175132fe9580e8875ab2f/packages/web-renderer/src/send-telemetry-event.ts)は`sendUsageEvent`から`LicensingInternals.internalRegisterUsageEvent`を呼ぶ。`free-license`でも送信し、[licensing実装](https://github.com/remotion-dev/remotion/blob/970849fc1921ed7e0c3175132fe9580e8875ab2f/packages/licensing/src/register-usage-event.ts)は`https://www.remotion.pro/api/track/register-usage-point`へPOSTする。host、成功状態、isStill等を送る経路を確認した。公式[telemetry](https://www.remotion.dev/docs/telemetry)では動画内容を送らないと説明しているが、無断telemetry禁止のMomentiaにこの経路は合わない。
- [`packages/renderer/package.json`](https://github.com/remotion-dev/remotion/blob/970849fc1921ed7e0c3175132fe9580e8875ab2f/packages/renderer/package.json)はNode/Bun、React、execa、ws、native compositor（win32-x64-msvc含む）。Bunテストが存在。web-renderer側にはVitest/Playwright browser testsもある。今回実行していない。
- 公式[renderMedia API](https://www.remotion.dev/docs/renderer/render-media)ではlocal bundle指定可能、ブラウザ未導入時のdownload、Chromium起動、FFmpeg利用が説明される。ローカル実行は可能だがTauriとは別にNode/Chromium/native dependencyを管理するため、静止画ハードカットだけのMVPには複雑さが大きい。

| 観点 | FFmpeg CLI | Remotion |
|---|---|---|
| MVPの静止画→MP4 | 専用manifest/引数で小さく構成可能 | React構成とbrowser frame描画が増える |
| 複雑な演出/プレビュー | filter設計が必要。単純UI previewは独立実装 | Reactで凝った演出・Playerと共有しやすい |
| 外部通信制御 | network無効build+protocol制限+ローカルパス | browser/assetのネットワークと使用するAPIのtelemetry確認が追加 |
| 配布条件 | LGPL/GPL/nonfreeを実buildごとに監査 | 独自license/無料対象/配布用途を確認。OSSと同一扱い不可 |
| 今回判定 | 条件付き採用 | MVP不採用、将来も明示的再評価 |

## 7. AIを使わない写真選別

| 手法 | 速度・計算対象 | 得意 | 弱点/誤判定 | 難易度と推奨 |
|---|---|---|---|---|
| サイズ→全体SHA-256/BLAKE3 | bytes読取O(total bytes)。hash比較は安い。HDD I/O支配 | バイト同一の複製 | EXIFだけ違う/再圧縮は別物。partial hash/mtimeだけでは完全同一でない | 低。MVP必須。衝突が許容できない用途では一致候補をbytes再比較。 |
| dHash(64bit) | decode後の小画像勾配。hash間XOR+popcount | 軽微なresize/明るさ変化・同構図連写 | 色を無視し、平坦画像/反復模様が衝突。回転/大cropに弱い | 低。主candidate指標の一つ。 |
| DCT pHash系(64bit) | decode後、小さなDCT。dHashより計算は増えるが原寸decode/I/Oが支配し得る | JPEG再圧縮/resize/小変更 | 別画像で低距離、crop/回転/人物移動に弱い。実装間threshold互換なし | 低～中。dHashとの併用PoC。 |
| SSIM | 正規化後の対応するpixel/windowをpairごと比較 | 位置が揃った同画像/類似frameの確認 | 単体写真の品質点ではない。位置ズレ/別構図で低下、意味的イベントは判定不可 | 中。今回は比較PoCのみ。導入効果を確認してもhashで絞った曖昧pairに限定し、全pair比較しない。 |
| ORB + 幾何検証 | 特徴点抽出/対応付け/幾何推定 | crop/回転/同じ背景の別変形 | 顔の表情を評価しない。反復背景だけ一致、低textureの失敗。背景一致だけで異なる瞬間を潰しうる | 高。MVP外、静止画像のvariant対策で必要なら追加。 |
| OpenCV | 上記などの実装ライブラリ | 多種CVを統一APIで使える | アルゴリズムそのものではない。native依存/配布増加 | MVPではimage系に優位性、OpenCVは対照実験用。 |
| Czkawka Core | hash/BK-tree/cache/探索まで統合 | 大量重複探索基盤と停止/進捗/テスト | 非画像依存、削除経路、Momentia独自のイベント/日配分が別途必要 | 直接組込みより設計参考を推奨。 |

一次資料: [SSIM作者の解説/論文](https://ece.uwaterloo.ca/~z70wang/research/ssim/)、[OpenCV pHash公式](https://docs.opencv.org/4.13.0/df/d4e/classcv_1_1img__hash_1_1PHash.html)、[ORB公式](https://docs.opencv.org/4.10.0/d1/d89/tutorial_py_orb.html)、image_hasher/imageproc/OpenCV各pinned source。

速度比較は原理とソースに基づく相対見積りであり、Momentia実測ではない。アルゴリズム名が同じでもresize filter、DCT領域、mean/median、bit order、EXIF向き処理が違う。hash signatureにlibrary/version/config/normalization versionを必ず保存し、異なる版を混ぜて距離計算しない。

### 7.1 組み合わせと達成できる品質

1. 索引: file identity/size/mtime、EXIF日時とoffset・source/confidence、向き、寸法を取得。known/source relative pathを利用し、端末のdrive letterだけをidentityにしない。
2. Exact: サイズが等しい候補を全体hashで確認。同じbytesでも複数source locationを保持し、元ファイルは一切消さない。partial hashは候補選別だけ。
3. Feature: EXIF向き補正、明示的color/alpha取扱い、長辺512程度の共通解析画像で一度decode→dHash/pHash/画質特徴を計算。quality用に上下左右を勝手にcropしない。
4. Event: ローカル撮影日と時間gapで「イベント候補」を作る。例: gap30分、最大span4時間、日跨ぎ分割は**PoC開始値**であり意味的なイベント認識ではない。日付なしはconfidence付きfallback bucketで、ユーザーが修正できる。
5. Burst: event内の近接時刻で候補を絞る。例: gap10秒・最大span2分、dHash/pHash複合判定。閾値は合成/許諾sampleのprecision/recallで決める。A≈B≈C連鎖を無制限unionせず、代表に対する距離とspan制約を満たす形にする。別アングルはevent quotaで抑え、hash閾値を緩めて同一写真扱いにしない。
6. Quality: 同じburst内を相対評価。Laplacian分散/gradient、黒潰れ・白飛び率、出力に十分な解像度を使う。鮮やかさ/PNG/ファイル容量に普遍的な優位点を与えない。夜景/浅い被写界深度/ノイズでブレ指標は誤るためhard delete/永久excludeをしない。
7. Quota: 目標clip数を空でない月/日/time binへ先に配分→各eventへround-robin→各burst上位から1枚。写真が多い日ほど選ばれる抽選にしない。不足枠を未選択day/eventへ再配分し、それでも不足なら短い動画にする（勝手な重複水増しはしない）。
8. Manual: include/exclude/pin/orderは自動計画と別テーブル。ユーザー固定を最優先し、枠超過は明示して長さ変更を選ばせる。再選別時も固定を保存。選択理由と除外グループを表示し「本当に良い表情」を人が選べる。

達成できること: 厳密な複製の除外、近接連写の間引き、画質不良候補の相対降格、日/イベント候補の偏り抑制、再現可能な代表選び。
保証できないこと: 子供の笑顔/目つぶり/重要人物/感情/一生に一度の瞬間、異なる場所/構図の意味的な同一イベント、意図したボケと手ブレの完全な区別。これらをAIなしでできるように表現しない。

## 8. 数万枚のメモリ・処理時間とPoC

- 50,000枚の全pairは1,249,975,000組。全pairのSSIMやPython pair set保持を禁止。
- 64bit hashを2つだけ持つなら50,000×16bytes=800,000bytes（約0.76MiB）。実際はDB・ID・撮影時刻・index構造等が加わるが、画像全量保持とは桁が違う。
- 12MP×RGBA8は1枚48MB（約45.8MiB）。decode buffer、orientation copy、RGB/gray conversionを並列に持てば倍増する。48MPなら1枚192MB。worker数だけでなく画像寸法×bytes/pxに基づくbyte budgetを設ける。
- 50,000枚×平均4MB=200GB。100MB/sの完全連続読取だけでも約33分、20MB/s相当なら約2.8時間。これは**理論的I/O例**でdecode/seek/Drive download/AV監査を含まない。初回「数分」と約束しない。
- HDDは順次読取1、decode1～2 workerからPoC。SSDでもCPU thread数をそのままdecode並列数にしない。disk queue、memory budget、キャンセルを優先。
- thumbnailは50,000×平均40KBなら約2GBという容量計画例。LRUと上限、既存項目のfeature再利用を設け、cacheは非同期領域へ保存。
- 比較候補はtime window/indexで絞り、画像は都度小batchで解放。BK-treeの平均改善を期待できても悪い分布では二乗に近づくので、低entropy画像/巨大burstのfallback（候補数上限、複数小batch、未判定表示）が必要。
- 同size/mtimeが維持された外部上書きは差分scanだけでは完全検知できない。full integrity rescan/再解析を手動実行可能にし、render前に採用素材を再照合。
- PoC dataset: 100/1,000/10,000/50,000枚の合成/再配布可能sample、byte duplicates、再圧縮、orientation、crop、明暗、blur、noise、連鎖A-B-C、低texture、同size別bytes、異日時同構図、mtime保持変更を含む。
- 測定: wall time、CPU、process tree peak working set、read bytes、cache cold/warm、候補pair数、false merge/false split、ユーザー修正率。Windows/CPU/RAM/HDD/SSD/Drive pin状態を併記。
- Gate案: exact false positive 0（byte検証dataset）、元素材bytes/mtime不変、AI/network送信なし、全期間coverage/quota、再選別でmanual pin保持、50k完走/上限内RAM。precision/recallの合格値はPoC datasetを定めてから設定。

## 9. セキュリティと保守性の判断

### 9.1 確認した事実と、それから導く方針

| 確認した事実 | Momentiaでの方針 |
|---|---|
| Czkawkaには削除/ゴミ箱/ハードリンク、photoToolsには改名/日時変更の経路がある | 写真整理アプリ全体を組み込まず、読み取り専用の小ライブラリへ限定する |
| 複数候補がmtime/sizeだけでcacheを再利用 | content revisionと版を保存し、採用素材をrender前に再照合する |
| local HTTPを使う候補があり、ReelGeekは手動更新通信もある | Tauriの限定IPC/asset protocolを使用。画像・任意path・shellをrendererへ公開しない |
| VinutesにWebView保護の無効化、Slideshowにcertificate error無視がある | 安全な既定値として継承しない。CSPと外部navigation拒否を実装する |
| 多くの候補がlibx264を固定指定、ReelGeekはUIのLGPL表示とbuild手順にずれがある | バイナリの実構成を版/hash/buildconfで確認。READMEやUIの宣伝だけでlicenseを決めない |
| native decoder/FFmpeg/WebViewの推移依存はある | 安定版+lock、SBOM、更新履歴/アドバイザリ、format/画素/RAM上限、worker分離を採用する |

AIモデルやHTTP送信コードが見当たらなかったという静的レビューは、全バイナリの安全認定ではない。画像形式parserの脆弱性、インストール時download、ブラウザruntimeの診断通信、OS/Driveの通信を分け、P0で個人写真を使わず確認する。

### 9.2 原本不変と回復

SQLite・サムネイル・manifest・stagingはアプリ専用のローカル領域に保存する。原本へsidecarを書かない。ファイルscanは世代単位で管理し、root全域の正常完了前に未観測項目を欠損確定しない。切断HDD・Drive停止・cancelを「削除された写真」と扱わない。ドライブ文字やpathだけでユーザーの固定写真を識別せず、安定IDと複数locationを保持する。

Drive streamingはファイルopen自体でdownloadが起こり得る。「解析がローカル」と「ネットワークを一切使わない」は同一ではない。MVPはDrive API/OAuthを導入せず、同期/streaming領域の可用性を確認し、オンライン専用/不明ファイルの読み込みを明示操作にする。[Google streaming/mirroring](https://support.google.com/drive/answer/13401938)、[offline](https://support.google.com/drive/answer/2375012)。

### 9.3 残る検証と優先順位

1. **配布・privacy・codecのP0**: WebView2診断/クラッシュ送信対策、安定dependency/FFmpegのlicense/SBOM、Windows h264_mf、個人写真なしの通信観測。
2. **索引と安全性のP0**: 100/1,000枚のreadonly scan、巨大/不正画像、差分、source切断、長い/日本語path、Drive placeholder、キャンセル/復旧。
3. **選別のP0**: exactの誤検出ゼロを確認するfixture、連写のfalse merge/split、低texture、noise、日時不足、日/イベント偏り、manual pinの保持。
4. **縦のMVP**: JPEG/PNG→候補編集→N秒MP4。入力変更/容量不足/部分失敗を説明し、原本bytesとmtimeが変わらないことを検証。
5. **規模と実用性**: 10,000/50,000枚、warm/cold cache、HDD/SSD、process tree RAM、ユーザーPC内の形式内訳。HEICが主体なら実用版前に対応を前倒しする。

PoC未実施である以上、採用候補の全依存脆弱性ゼロ、数万枚を特定の時間内に処理、笑顔の最適選択、すべてのWindows端末でH.264生成、といった保証はしていない。具体的な開発タスクと受入条件は [mvp-plan.md](mvp-plan.md) に整理する。

### 9.4 公開アドバイザリの一次スクリーニング

2026-11-23にTauri公式advisory、RustSecのimage一覧、FFmpeg公式securityを追加確認した。これは採用予定lockfile全体のSCAの代わりではない。

| 一次情報 | 確認内容 | 選定への反映 |
|---|---|---|
| [GHSA-w28w-mhc8-qvjv](https://github.com/tauri-apps/tauri/security/advisories/GHSA-w28w-mhc8-qvjv) | Tauri 2.0.0～2.11.5のchannel応答取得にアクセス制御問題。修正版2.11.6以降 | PoCでも2.11.6未満を使わない。公開安定版を固定し、その時点の追加advisoryも確認 |
| [GHSA-7gmj-67g7-phm9](https://github.com/tauri-apps/tauri/security/advisories/GHSA-7gmj-67g7-phm9) | Windows/Androidでremote originをlocalと誤認する問題。2.11.0以前が対象、2.11.1以降で修正 | version更新に加えremote navigationを禁止。独自scope検査の代わりにCSPだけを使わない |
| [RUSTSEC-2020-0073](https://rustsec.org/advisories/RUSTSEC-2020-0073.html)、[RUSTSEC-2019-0014](https://rustsec.org/advisories/RUSTSEC-2019-0014.html) | imageの過去の不健全性/HDRインターフェース問題。前者0.23.12以降、後者0.21.3以降で修正と記載 | 監査した0.25系manifestにこの旧影響範囲をそのまま適用しない。採用releaseとJPEG/PNG decoder等の推移依存を別途照合 |
| [FFmpeg security](https://ffmpeg.org/security.html) | release系列ごとの修正とcommit一覧を確認 | 「新しそうなexe」では判断しない。実配布buildの系列・backport・有効codecを突合する |

上記は全件一覧ではなく具体的な初期確認。アドバイザリ未掲載も安全の証明ではない。元候補の古い同梱バイナリや推移依存は流用せず、[Issue #1](https://github.com/KoheiKasahara/Momentia/issues/1) と [#10](https://github.com/KoheiKasahara/Momentia/issues/10) で実lock/成果物の照合を行う。

## 10. 基盤の一次情報

本節はデスクトップ・索引・保存元を選定した際の一次情報を集約する。画像/動画OSSの固定ソースは前節を参照。OS/runtimeや公式仕様ページは更新され得るため、PoC実施時に使用版・設定・確認日を追記する。

- [Tauri 2 Windows配布](https://v2.tauri.app/distribute/windows-installer/)、[capabilities](https://v2.tauri.app/security/capabilities/)、[scope](https://v2.tauri.app/security/scope/)
- [Microsoft WebView2 privacy](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/data-privacy)、[custom crash reporting API](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2environmentoptions3)
- [Electron process model](https://www.electronjs.org/docs/latest/tutorial/process-model)、[Electron security](https://www.electronjs.org/docs/latest/tutorial/security)
- [WPF概要](https://learn.microsoft.com/en-us/dotnet/desktop/wpf/overview/)
- [SQLite WAL](https://www.sqlite.org/wal.html)、[SQLite online backup](https://www.sqlite.org/backup.html)
- [Windows FILE_ID_INFO](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_info)
- [Google Drive streaming/mirroring](https://support.google.com/drive/answer/13401938)、[offline](https://support.google.com/drive/answer/2375012)

これらの基盤を採用する理由・変更条件・権限境界は [architecture-decision.md](architecture-decision.md) に記録する。

ソース側でも、Tauriの [監査HEAD](https://github.com/tauri-apps/tauri/commit/e6281849e559cc0ba76435f264d6a03801f3e5b8)（2026-11-23 03:37:33 UTC）の [manifest](https://github.com/tauri-apps/tauri/blob/e6281849e559cc0ba76435f264d6a03801f3e5b8/crates/tauri/Cargo.toml)、[Windowsを含むtest定義](https://github.com/tauri-apps/tauri/blob/e6281849e559cc0ba76435f264d6a03801f3e5b8/.github/workflows/test-core.yml)、[with_environment実装](https://github.com/tauri-apps/tauri/blob/e6281849e559cc0ba76435f264d6a03801f3e5b8/crates/tauri/src/webview/webview_window.rs) を確認した。manifestの2.12.7表示だけで全HEAD機能がその公開releaseに含まれるとは仮定しない。

rusqliteの [監査HEAD](https://github.com/rusqlite/rusqlite/commit/8bfc7a82bd0cba1d25ceae29abbf47c057b4285c)（2026-11-22 19:51:26 UTC）では [manifest](https://github.com/rusqlite/rusqlite/blob/8bfc7a82bd0cba1d25ceae29abbf47c057b4285c/Cargo.toml) のbundled/backup/limits等の機能と、[Windowsでbundled版をtestするCI](https://github.com/rusqlite/rusqlite/blob/8bfc7a82bd0cba1d25ceae29abbf47c057b4285c/.github/workflows/main.yml) を確認した。これらのCI定義の存在は、本アプリのWindows実測成功とは区別する。
