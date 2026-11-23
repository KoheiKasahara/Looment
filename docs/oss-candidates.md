# OSS調査候補（採用未決定）

調査日: 2026-11-23。公開リポジトリの存在および一部LICENSEを確認した初期スクリーニングであり、**コード監査・Windows実機検証・依存ライブラリ監査は未実施**。

## 候補リスト

| OSS | URL | 参考にする機能 | 2026-11-23時点の初期ライセンス確認 | 現時点の扱い |
|---|---|---|---|---|
| Vinutes | https://github.com/danielroehrig/vinutes | 1日1秒の体験/タイムライン/UI | リポジトリのLICENSEはMIT | 設計参考、機能/更新日を再調査 |
| Slideshow | https://github.com/feliperun/slideshow | ローカルの自動タイムライン・画面効果・動画生成 | LICENSEはMIT | 有力候補、Windows対応はCI未確認 |
| weekly-slideshow-engine | https://github.com/yukimomo/weekly-slideshow-engine | 週単位自動生成・ジョブ設計 | ルートLICENSEは確認できず | **採用/コード流用を保留** |
| ReelGeek | https://github.com/techygeekshome/ReelGeek | Windows向けレンダリング・トランジション | LICENSEはGPL-3.0 | まず動作/設計参考。コード再利用の配布条件に要注意 |
| Czkawka | https://github.com/qarmin/czkawka | 画像重複・類似判定 | **czkawka_coreはMIT**。別GUIの完成バイナリにはGPL条件あり | Coreを重点調査 |
| photoTools | https://github.com/rg422/photoTools | 類似写真クラスタリング・代表選択 | ルートLICENSEは確認できず | **採用/コード流用を保留** |

## 採用判定の原則
- 「GitHubで公開」「無料で使える」だけではソースコードをコピー/改変/再配布できるとは限らない。正確なライセンス本文・パス単位の例外を確認する。
- MIT等の許諾を利用する場合でも必要な著作権表示・ライセンス文を保持する。
- GPLのコードを組み込む場合は配布物全体への義務を確認。ライセンス上の負担を回避したい場合、**コードを流用せずアイデアやアルゴリズムを独自実装**する。
- FFmpegはビルド・同梱コーデック・外部ライブラリによって LGPL/GPL 等の条件が変わる。採用時は利用するバイナリと構成で判定する。
- OSSのREADMEに「ローカル処理」「外部送信なし」と書いてあっても、依存関係、更新確認、テレメトリー、クラッシュレポート、画像処理APIの挙動をコードで検証する。
- インストールスクリプトや未知の外部コードは無条件に実行しない。まず静的に調査し、PoCは隔離した環境で、著作権を侵害しない合成素材で行う。
- 似た画像を削除するためのOSSを利用しても Momentia は **元写真を削除しない**。「採用候補のグルーピング」に限定する。

## 重点調査事項
1. Czkawka CoreをTauriのRust側へ組み込んだ際のコード量、ライセンス、メモリ消費、類似判定の精度。
2. Slideshowの決定論的マニフェストとFFmpeg連携、Remotion導入の費用・依存/Windowsリスク。Windowsは同プロジェクトのCI対象外という記載あり。
3. Vinutesやweekly-slideshow-engineの入力データモデル、時系列生成・定期実行の設計。
4. photoToolsの代表写真選択ロジックと、公開されたライセンスの有無。無ければコードコピー禁止。
5. ReelGeekはUI/レンダリング発想を参考にし、GPL条件を確認するまでコードの直接流用をしない。
6. 自前のpHash/dHash + OpenCVなどの方が低コスト/低依存で済むか比較する。

## 注意
このファイルは著作権・ライセンスの専門的な法的意見ではない。実際の再利用・配布前に最新の各プロジェクトのライセンスと依存条件を再確認する。
