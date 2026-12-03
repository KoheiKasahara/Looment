# 紹介ページ（GitHub Pages）

リポジトリの [`site/`](../site/) には、GitHub Pages（`https://looment.kasapg.com/`）で公開する単一ページの紹介サイトを置いています。開発用の設計・運用文書がある `docs/` とは分離し、[`.github/workflows/pages.yml`](../.github/workflows/pages.yml) で `site/` のみを公開します。

## 構成とプライバシー方針

```text
site/
  index.html                     紹介ページ本体（CSS・JS・CC0 サンプル縮小画像を内蔵）
  robots.txt                     クローラー向けのサイトマップ案内
  sitemap.xml                    紹介ページの正規URL
  images/
    promo-movie.mp4              30秒の紹介ムービー（H.264 / AAC、X 投稿用と共通）
    promo-poster.jpg             紹介ムービーのサムネイル画像（poster 属性用）
  fonts/
    shippori-mincho-700.woff2    Shippori Mincho Bold サブセット
    zen-kaku-gothic-new-*.woff2  Zen Kaku Gothic New (400 / 500 / 700) サブセット
    jetbrains-mono-*.woff2       JetBrains Mono (400 / 600) サブセット
    OFL-*.txt                    各フォントの SIL Open Font License 1.1 全文
```

- **外部へのサブリソース通信ゼロ**：閲覧者の IP アドレスや閲覧履歴が Google Fonts などの第三者サーバーへ送信されないよう、Web フォントはすべて `site/fonts/` にサブセット化して同梱しています。
- **Content Security Policy（CSP）**：`site/index.html` の `<meta http-equiv="Content-Security-Policy">` で `default-src 'none'` を基本とし、フォント・画像・メディアの読み込み元を同一オリジン（`'self'`）・`data:`・`blob:` のみに制限しています。
- **配布 ZIP との分離**：`site/` のファイルは GitHub Pages 専用であり、`tools/release/Package.ps1` が作成する配布 ZIP には含まれません。また、内部向けの Markdown メモや未参照の画像ファイルは `site/` に置かない運用とし、ワークフローでも検査しています。

## 版の更新手順

新しい版をリリースするときは、`site/index.html` 先頭付近にある `window.LOOMENT_MEDIA` の 2 箇所を新しい版に合わせます。

```js
window.LOOMENT_MEDIA = {
  version: "v1.3.0",
  releaseUrl: "https://github.com/KoheiKasahara/Looment/releases/latest",
  zipName: "Looment-v1.3.0-win-x64.zip",
  // ...
};
```

- ページ内のバッジ、ダウンロードボタン、ZIP ファイル名表示はすべてこの設定値から自動で書き換わります。
- `.github/workflows/pages.yml` の `verify` ジョブが、`desktop/windows/Looment.Desktop.csproj` の `<Version>` と `site/index.html` の `version` / `zipName` が一致しているかを自動で確認します。

## 実画面スクリーンショット・サンプル動画への差し替え

初期状態では、アプリ画面の紹介枠（4 枚）は CSS による画面イメージ、試写室は埋め込み写真によるインタラクティブ再生で動作します。実際のスクリーンショットや書き出し済みの MP4 に差し替える場合は、`site/images/` にファイルを配置して `window.LOOMENT_MEDIA` のパスを指定します。

| 設定キー | 推奨ファイルパス | 用途・推奨サイズ |
| --- | --- | --- |
| `promoVideo` | `./images/promo-movie.mp4` | 30秒紹介ムービー枠で再生する紹介 MP4（H.264 / AAC、1920×1080・約 30 秒） |
| `sampleVideo` | `./images/sample-movie.mp4` | 試写室で再生するサンプル MP4（H.264、15〜25 秒程度） |
| `screenSimple` | `./images/screen-simple.png` | かんたんモード「ステップ 3/3 確認して保存」（約 1280×800） |
| `screenReview` | `./images/screen-review.png` | 詳細モード「ステップ 4/5 写真を選ぶ」（約 1280×800） |
| `screenBurst` | `./images/screen-burst.png` | 詳細モード「連写・類似の比較と入れ替え」（約 1280×800） |
| `screenEditor` | `./images/screen-editor.png` | 詳細モード「ステップ 5/5 動画を作る」（約 1280×800） |

- 使わない枠は空文字列（`""`）のままにしておくと不要な通信（404）が発生せず、内蔵の画面イメージが表示されます。
- `./` で始まる相対パスを設定した場合、`pages.yml` の `verify` ジョブが対象ファイルの存在を自動で検査します。
- 紹介ムービー（`site/images/promo-movie.mp4`）のシーン構成・再書き出し手順・SNS 投稿文テンプレートは [紹介ムービーと SNS 投稿案内](promo-video.md) を参照してください。

## 公開とデプロイの仕組み

- `main` ブランチで `site/**` または `.github/workflows/pages.yml` が更新されると（または手動で `workflow_dispatch` を実行すると）、`verify` ジョブ通過後に GitHub Actions から GitHub Pages へ自動デプロイされます。
- プルリクエストでは `verify` ジョブ（版の整合・UTF-8 BOM なし・CSP・外部 URL 混入なし・相対アセット存在確認）のみが実行され、本番の Pages 環境は書き換えません。
