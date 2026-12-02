# 公開リリース手順

Looment の配布物は GitHub Releases の ZIP だけです。アプリは更新を確認する通信をせず、「バージョン情報」→「最新版を確認」で `https://github.com/KoheiKasahara/Looment/releases/latest` をブラウザーで開くだけです。.NET 10 Desktop Runtime は同梱せず（framework-dependent）、電子署名もしません。利用者向けの導入手順は [`packaging/はじめにお読みください.txt`](../packaging/はじめにお読みください.txt) に書いています。

## 配布 ZIP の中身

ZIP を展開すると、`Looment-v<版>-win-x64/` の直下に次のものが並びます。

| パス | 内容 |
| --- | --- |
| `Looment.Desktop.exe` ほか 5 ファイル | `Build.ps1` が作る 6 ファイル（WPF の exe・dll・deps.json・runtimeconfig.json、`looment-desktop-host.exe`、`looment-media-worker.exe`）。`build.json` の SHA-256 と照合する |
| `encoder/` | 登録済みの BGM 構成の FFmpeg 9.1 の 8 ファイルだけ。レンダラーが内容を厳密に照合するため、ここには何も足さない |
| `LICENSE.txt` | ルートの `LICENSE`（MIT） |
| `はじめにお読みください.txt` | `packaging/` の案内文。UTF-8（BOM 付き）・CRLF |
| `THIRD_PARTY_NOTICES.txt` | 冒頭に FFmpeg の節、続いて Looment 本体の MIT、`collect.py` が集めた第三者表示 |
| `licenses/` | `collect.py` が保存したライセンス本文（`<SHA-256>/notice.txt`）、`ffmpeg/` に FFmpeg ソースの `COPYING.LGPLv2.1`・`LICENSE.md`・`CREDITS`、`ffmpeg-runtime/` に FFmpeg の DLL に静的に入る GCC 16.2.0・MinGW-w64 14.0.0・winpthreads の通知 |

同じ Release に、FFmpeg の対応ソース `ffmpeg-9.1.tar.xz` と `SHA256SUMS.txt` も添付します。

## 準備

- [README のビルド前提](../README.md#ビルド前提) をそろえ、BGM 構成の FFmpeg を `out/encoder/` に置く（[エンコーダー](encoder.md)）。
- FFmpeg の公式ソース `ffmpeg-9.1.tar.xz`（SHA-256 `1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433`）。
- Rust 1.100.0 の GNU 向けランタイムの通知（`GCC-COPYING3`、`GCC-COPYING.RUNTIME`、`COPYING.MinGW-w64-runtime.txt`）を置いたフォルダー（[配布前監査](release-audit.md#準備)）。

手順は PowerShell 7.2 以降でリポジトリのルートから実行します。`Build.ps1` のツールチェーンの指定（`-CargoHome` など）は README のとおりです。

## 手順

1. **版を決める。** `desktop/windows/Looment.Desktop.csproj` の `<Version>` と、`crates/*/Cargo.toml` の `[package]` の `version` を同じ値にし、`site/index.html` 内の `window.LOOMENT_MEDIA`（`version` と `zipName`）も同じ版に更新します（[紹介ページ](site.md#版の更新手順)）。各クレートの `Cargo.lock` は次のコマンドで自クレートの版だけを更新し、コミットします（依存の版は変わりません）。

   ```powershell
   Get-ChildItem crates/*/Cargo.toml | ForEach-Object {
       cargo +1.100.0-x86_64-pc-windows-gnu update --offline --workspace --manifest-path $_.FullName
   }
   ```

2. **ビルドする。** 作業ツリーに変更がない状態で `pwsh -NoProfile -File tools/dev/Build.ps1 -LinkMaps` を実行します。`out/local-demo/<ビルド>/` に `app/`、`artifact-manifest.json`、`build.json`、2 本の `.map` ができます。

3. **第三者表示の根拠を集める。** 同じコミットのまま `collect.py` を実行します。

   ```powershell
   $stage = 'out/local-demo/<ビルド>'
   py -3.14 tools/release/collect.py --toolchain 1.100.0-x86_64-pc-windows-gnu `
     --manifest crates/catalog/Cargo.toml --manifest crates/desktop-host/Cargo.toml `
     --dotnet-project desktop/windows/Looment.Desktop.csproj `
     --artifact-dir "$stage/app" --artifact-manifest "$stage/artifact-manifest.json" `
     --gnu-link-map "$stage/looment-desktop-host.map" --gnu-link-map "$stage/looment-media-worker.map" `
     --gnu-notice-dir 'C:\path\to\rust-1.100.0-gnu-notices' `
     --encoder-dir "$stage/app/encoder" --ffmpeg-source-archive 'C:\path\to\ffmpeg-9.1.tar.xz' `
     --report release-v1-0-0
   ```

   `--manifest` は配布する 2 つの実行ファイル（ホストとメディアワーカー）のクレートに絞ります。レポート名に使えるのは英数字・`-`・`_` だけです（`.` は不可）。`--dotnet-runtime` に検証済みの .NET 10.0.15 以降の `dotnet.exe` を渡すと、記録する .NET ランタイムをその版に限れます。終了コード 2 は RustSec の監査に指摘がある場合で、内容を確認してから進めます。

4. **ZIP を作る。** `-Build` を省くと最新のビルドを使います。

   ```powershell
   pwsh -NoProfile -File tools/release/Package.ps1 `
     -NoticesReport tools/release/out/release-v1-0-0 -FfmpegSourceArchive 'C:\path\to\ffmpeg-9.1.tar.xz'
   ```

   作成の前に、次のことを確かめます。どれかが合わなければ止まります。

   - `build.json` の `purpose` と `workingTreeChanges`、作業ツリーがビルドと同じコミットで変更がないこと
   - 6 ファイルの SHA-256、`encoder/` が `binary-sha256-bgm.json` と一致すること
   - FFmpeg ソースの SHA-256（`Build-VerifiedSuite.ps1` と同じ値）
   - csproj と各 `Cargo.toml` の版が一致し、ビルドした DLL の版とも一致すること
   - `collect.py` の結果が同じビルドのファイルとリンクマップを指していること。レビュー待ちの通知が残っていないこと（同梱しない .NET ランタイムの記録だけは許す）

   `out/release/` に `Looment-v<版>-win-x64.zip`、`ffmpeg-9.1.tar.xz`、`SHA256SUMS.txt` を書き出します。同じ名前のファイルがあれば上書きせずに止まります。ZIP は .NET の `ZipFile` で作り、ファイル名は UTF-8 で記録します。

5. **展開して確かめる。** 下の「リリースごとの確認」を行います。

6. **タグを付ける。** ビルドしたコミットに `v<版>` を付けて push します。

   ```powershell
   git tag v<版> <コミット>
   git push origin v<版>
   ```

7. **Release を作る。** タグ `v<版>` の Release に、`out/release/` の `Looment-v<版>-win-x64.zip`、`ffmpeg-9.1.tar.xz`、`SHA256SUMS.txt` の 3 つを添付します。本文には動作環境（Windows 11 64 ビット、.NET 10 Desktop Runtime x64 10.0.15 以降）と、FFmpeg の対応ソースが同じ Release にあることを書きます。

## リリースごとの確認

配布 ZIP そのものを使って確かめます。

- [ ] エクスプローラーの「すべて展開」で「ダウンロード」に展開し、日本語のファイル名が化けないこと
- [ ] `Looment.Desktop.exe` が起動すること
- [ ] 「バージョン情報」の版と、「最新版を確認」「ライセンス・第三者表示」のボタン
- [ ] 展開した場所から、合成の写真で BGM 付きの MP4 を書き出して再生できること
- [ ] 詳細モードで選出の優先度を変更して選び直し、新しい採用順でプレビューできること。人物優先をオンにして準備し、再起動後も設定と準備済みの結果を使えること。顔検出は Windows の機能を利用し、配布 ZIP にモデルファイルを追加する必要はありません。
- [ ] 撮影場所（GPS）付きの合成写真で、1 km 以上離れた撮影が別の場面になり、「再生順・写真文字」の一覧に選んだ理由（「撮影場所が変わった場面」など）が表示されること。似た構図を数分おきに撮った写真が 1 枚にまとまり、「連写・類似」で入れ替えられること
- [ ] BGM を選んで「ビートに合わせて写真を切り替える」を有効にし、プレビューと書き出した MP4 の両方で、切り替えが曲のビートに合い、動画の長さが変わらないこと
- [ ] 書き出しの画質を「軽量」にすると 1280×720（縦長は 720×1280）、「高画質」にすると 1080p で、どちらも再生できること
- [ ] プレビューの右クリックで「使わない」「必ず入れる」・文字入れを保存すると、同じ位置からプレビューが開き直り、詳細モードの Undo で戻せること
- [ ] .NET を入れていない Windows 11（Windows サンドボックスなど）で、英語の案内 → ランタイムの導入 → 起動の流れ
- [ ] OneDrive で同期しているデスクトップに展開したとき、「アプリの保存場所を確認できません」と表示されること
- [ ] 電子署名がないことによる SmartScreen の警告と、「詳細情報」→「実行」で起動できること

配布版は開発用ビルドと同じ `%LOCALAPPDATA%` のカタログを使い、登録した写真フォルダーはすべてのプロジェクトで共有されます。書き出しの確認は別の Windows ユーザーで行うか、`LoomentCatalogSandbox-…` と `LoomentDesktopDemo-…`（と `Looment\ui-preferences.json`）を一時的に退避して、合成素材で行ってください（[データの保存場所](architecture.md#データの保存場所)）。

ネットワークを切断した状態でも、フォルダーの登録から書き出しまで同じように操作できることを確かめておくと安心です。
