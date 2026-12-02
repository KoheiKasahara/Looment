# 紹介ムービーと SNS 投稿案内

公開サイト（[`site/index.html`](../site/index.html)）の「30秒紹介ムービー」枠および X などの SNS 投稿に使う紹介動画（`site/images/promo-movie.mp4`）の構成・更新手順・投稿文テンプレートをまとめています。

## 動画の仕様と配置先

- **配置パス**：`site/images/promo-movie.mp4`（[`site/index.html`](../site/index.html) の `window.LOOMENT_MEDIA.promoVideo` から参照）
- **形式**：MP4（H.264 High / `yuv420p`・AAC LC、1920×1080、30 fps、約 31 秒、`+faststart` 付与）
- **方針**：SNS タイムライン上でのミュート自動再生でも内容が伝わるよう、全シーンの上部に高コントラストの日本語テロップを配置しています。配布 ZIP（`tools/release/Package.ps1`）には含めません。

## シーン構成（全 6 シーン・約 31 秒）

紹介ページ（[紹介ページ](site.md)）と同じ配色（和紙トーン `#F5F2EC` ／ 試写室ダークグリーン `#121915` ／ 左端の 35mm フィルムレール）で統一しています。

| シーン | 目安秒数 | 映像・背景 | 画面上部テロップ |
| --- | --- | --- | --- |
| **1. 課題フック** | 5.0 秒 | 木の机に散らばった写真と 35mm フィルムの実写風クリップ（Veo 生成） | **PCに眠る大量の写真、そのままになっていませんか？**<br>散らばった「あの日」を、1本のフィルムに織る — Looment |
| **2. 自動選別** | 約 6.2 秒 | 手振れ・ピンぼけ回避、連写集約、GPS 移動による場面分けの図解 | **連写・手振れ・ピンぼけを自動で選別**<br>撮影日時やGPS移動から場面を分け、ベストな1枚をピックアップ |
| **3. 2つのモード** | 約 6.1 秒 | かんたんモード（3 ステップ）と詳細モード（5 ステップ）の画面構成 | **かんたん3ステップ ＆ こだわり詳細モード**<br>BGMのビート同期・章タイトル・プレビュー中の右クリック編集まで |
| **4. 試写プレビュー** | 約 5.3 秒 | 紹介ページの試写室と同じ四季サンプル（約 1 秒切替・ゆっくりズーム・縦長ぼかし背景・クロスフェード・キャプション表示） | **ゆっくりズーム＆切替演出で、思い出が1本の映画に**<br>横長 16:9・縦長 9:16・正方形 1:1 の MP4 で高画質書き出し |
| **5. ローカル完結** | 4.0 秒 | 外部送信 `0 Bytes`・元の写真非破壊・検証済み FFmpeg 9.1 同梱の案内 | **完全ローカル処理・外部送信 0 Bytes の安心設計**<br>顔検出・GPS場面分け・書き出しまで手元のPC内だけで完結 |
| **6. 無料 DL 案内** | 約 5.0 秒 | Looment アプリアイコン・対応 OS・GitHub Releases 案内カード | **思い出を1本のフィルムに。今すぐ無料で。**<br>Windows 11 (x64) 対応・リプライ欄のリンクから無料ダウンロード |

## 使用音源とライセンス表記

- **BGM**：*"Gymnopedie No. 1"* — Kevin MacLeod（`https://incompetech.com/`、原曲：エリック・サティ『ジムノペディ 第1番』）
- **ライセンス**：Creative Commons: By Attribution 4.0 License（[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)）
- 紹介ページ上で動画を公開するにあたり、[`site/index.html`](../site/index.html) の動画枠下部・フッター、および [ライセンスと第三者ソフトウェア](licenses.md) にクレジットを明記しています。別の音源へ差し替える場合は、ライセンス条件を確認し両ファイルを合わせて更新してください。

## 動画の更新・再書き出し手順（Google Vids / Google Flow）

版数の更新や画面デザインの変更に合わせて紹介動画を作り直す場合は、次の手順で更新します。

1. **Google Vids プロジェクトの編集**：
   - Google ドライブ上のプロジェクト（`Looment（ルーメント）紹介ムービー（X投稿用・30秒）`、16:9）を開きます。
   - 各シーンの上部テロップは Google Vids のテキストボックスとして配置してあるため、文言や版数（`v1.3.0` など）をそのまま編集できます。
   - 重要な仕様注意点として、対応 OS は **Windows 11（64 ビット / x64）のみ** です（Windows 10 はサポート対象外のため記載しないこと）。
2. **MP4 の書き出しとメタデータ整理**：
   - Google Vids の `ファイル` → `ダウンロード` → `MP4 動画（.mp4）` から書き出します。
   - リポジトリへ反映する前に、不要なメタデータの除去と Web ストリーミング最適化（`+faststart`）を無劣化で行います。

```powershell
& "out\encoder\ffmpeg.exe" -y -i "<書き出したMP4>" -map_metadata -1 -c copy -movflags +faststart "site\images\promo-movie.mp4"
```

3. **冒頭クリップを Google Flow（Veo）で新規生成する場合のプロンプト例**：
   - **机の上の写真と 35mm フィルム（現行テイスト）**：
     > `Warm afternoon sunlight streaming onto a cozy wooden desk covered with scattered printed travel and family photographs and a classic 35mm film strip, gentle slow camera push-in, shallow depth of field, warm editorial film grain, nostalgic cinema mood, 16:9, no text`
   - **四季のアルバム案**：
     > `Cinematic overhead shot of a warm sunlit wooden desk, scattered printed photographs of cherry blossoms, summer sea, autumn leaves, and winter snow gently illuminated by golden hour light, a vintage 35mm film strip unrolling across the table, shallow depth of field, subtle film grain, slow smooth push-in, 16:9, no text`

## X（旧 Twitter）投稿文テンプレート

X では 1 投稿目に外部リンクを含めるとタイムライン表示が抑えられやすいため、**1 投稿目は動画と本文のみ** とし、**直後のセルフリプライに配布先と紹介ページの URL を載せる** 構成を基本としています（シーン 6 のテロップもリプライ欄への誘導に合わせています）。

### パターン A：機能・安心感の総合紹介（標準）

**1 投稿目（`site/images/promo-movie.mp4` を添付）**

```text
PCに眠る大量の写真・動画から、思い出の振り返りムービー（MP4）を編めるWindows 11向け無料アプリ「Looment（ルーメント）」を公開しています🎞️

✅ 連写の統合・手振れ／ピンぼけ回避でベスト選出
✅ 迷わない「かんたん3ステップ」＆「詳細モード」
✅ BGMのビート同期・章タイトル・ゆっくりズーム
✅ クラウド送信0バイト（顔検出も書き出しも完全PC内完結）

ダウンロード・紹介ページはリプライ欄へ👇
```

**2 投稿目（セルフリプライ）**

```text
📦 無料ダウンロード（GitHub Releases / MIT License）
https://github.com/KoheiKasahara/Looment/releases/latest

📖 アプリ紹介ページ（30秒紹介ムービー＆試写デモ公開中）
https://looment.kasapg.com/

※ Windows 11 (x64) 対応・FFmpeg 9.1 同梱でZIPを展開するだけですぐ使えます。
```

### パターン B：プライバシー重視・開発背景フォーカス

**1 投稿目（`site/images/promo-movie.mp4` を添付）**

```text
「子どもの写真や旅行の思い出をムービーにしたいけど、外部クラウドやAIサービスにはアップロードしたくない…」

そんな思いから、ネット通信ゼロ・PCの中だけで完結する振り返りムービー作成アプリ「Looment」を作りました📷

撮影日時やGPSの移動から場面を自動で分け、BGMの長さに合わせてベストショットを選出します。Windows 11向けに無料配布中です👇
```
