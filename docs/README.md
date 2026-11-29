# Looment ドキュメント

ダウンロード・動作環境・使い方は [リポジトリの README](../README.md) を参照してください。配布 ZIP に入れている利用者向けの案内は [`packaging/はじめにお読みください.txt`](../packaging/はじめにお読みください.txt) です。

## 設計

- [アーキテクチャ](architecture.md) — プロセス構成、処理の流れ、データの保存場所、プライバシーと安全性の設計、既知の制限
- [デスクトップ UI](desktop.md) — かんたんモードと詳細モードの画面、プレビュー、キーボード操作、ホストとの接続
- [デスクトップホスト](desktop-host.md) — ビルドの種類、扱う範囲、ジョブ、書き出し
- [通信プロトコル v1](../desktop/protocol/README.md) — WPF とホストの JSON Lines の約束
- [カタログとメディアワーカー](catalog-runtime.md) — SQLite のカタログ、走査、解析、ワーカー、サムネイル
- [写真フォルダーの登録と解析の承認](local-source-enrollment.md) — 確認画面を経た登録と解析の流れ
- [写真の自動選別](selection.md) — 3 種類の選び方、場面の中の時間分散、連写・ファイル名の連番・人物優先の扱い
- [プロジェクトと編集履歴](projects.md) — 設定、手動編集、Undo/Redo、選別結果の保存
- [MP4 レンダラー](renderer.md) — 画面の作り方、BGM、書き出しの検査と保存
- [エンコーダー（FFmpeg）](encoder.md) — 同梱する FFmpeg の構成、再現ビルド、対応ソース

## 開発とリリース

- [テストと検証](testing.md) — `check.py`、クレートのテスト、WPF の受入テスト、実ホストの結合テスト
- [公開リリース手順](release.md) — 版の更新、配布 ZIP の作成、リリースごとの確認、GitHub Releases への公開
- [配布前監査](release-audit.md) — SBOM、第三者表示、ネイティブコードの監査
- [ライセンスと第三者ソフトウェア](licenses.md) — 同梱物のライセンスと考え方

## 記録

- [開発の経緯](history.md) — v1.0.0 までの初期調査・PoC・受入試験の記録（現在の仕様ではありません）
