# Looment ドキュメント一覧

## 設計・アーキテクチャ

- [アーキテクチャ決定](architecture-decision.md) — WPF + Rust ホスト + SQLite + FFmpeg 構成の決定理由
- [デスクトップ UI (`desktop/windows`)](desktop.md) — WPF クライアントの画面構成と操作フロー
- [デスクトップホスト (`crates/desktop-host`)](desktop-host.md) — JSON Lines v1 ホストとプロセス境界（[プロトコル仕様](../desktop/protocol/README.md)）
- [カタログ・メディアワーカー (`crates/catalog`)](catalog-runtime.md) — SQLite 索引、NTFS ガード、隔離ワーカー
- [ローカル保存元の登録境界](local-source-enrollment.md) — ローカル NTFS 検証と同期フォルダー境界
- [プロジェクト・選別履歴 (`crates/projects`)](projects.md) — プロジェクト設定、手動編集、Undo/Redo、再選別
- [MP4 レンダラー (`crates/renderer`)](renderer.md) — フレーム合成、BGM 処理、安全な MP4 公開
- [エンコーダー（FFmpeg）の準備](encoder.md) — 検証済み FFmpeg 9.1 のビルドレシピとハッシュ台帳

## 検証・リリース監査

- [オフライン導入と受入](release-offline.md) — Windows x64 でのオフライン導入・受入チェックリスト
- [公開リリース手順](release-offline.md#公開リリース手順) — 版の更新、`Package.ps1` による配布 ZIP の作成、タグと GitHub Releases への添付
- [利用者向けの案内](../packaging/はじめにお読みください.txt) — 配布 ZIP に入れる「はじめにお読みください.txt」（動作環境・展開・更新・アンインストール）
- [配布前監査](release-audit.md) — SBOM・第三者ライセンス通知・ネイティブリンク監査手順
- [OSS ライセンス・配布条件](oss-license-matrix.md) — 主要 OSS のライセンスと配布時の確認事項
- [デスクトップ書き出し受入](desktop-acceptance.md) — WPF 統合書き出し受入の記録
- [実索引と候補ページの 5 万件試験](desktop-index-scale.md) — 大規模カタログのページング検証
- [レンダラー Windows 受入](renderer-acceptance.md) — 120 枠・異常停止復旧・ネイティブ再生検証
- [Windows プロセスエラーモード観測](windows-launch-mode.md) — 子プロセスへのエラーモード継承検証

## アーカイブ (`docs/archive/`)

初期の技術調査、設計仮案、各 PoC（P0-A〜P0-E）の検証記録は `docs/archive/` に整理して保管しています。

- 初期構想・調査：`product-requirements.md`, `architecture-draft.md`, `research-brief.md`, `research-report.md`, `oss-candidates.md`, `mvp-plan.md`, `open-questions.md`
- PoC 記録：`poc-webview.md`, `poc-native-preview.md`, `poc-encoder.md`, `poc-encoder-native.md`, `poc-images.md`, `poc-selection.md`, `poc-catalog.md`
