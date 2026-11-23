# Momentia デスクトップ

[Issue #8](https://github.com/KoheiKasahara/Momentia/issues/8) の日本語WPFクライアント。プロジェクト、保存元・索引、期間・仕上がり、候補レビュー、タイムライン、完了・回復の6画面を提供する。実行時の写真はホストが登録する合成素材に限定する。

## Windowsで起動

.NET 10 SDKとWindows Desktop Runtimeが必要。受入ではx64のSDK 10.0.404とCore／Windows Desktop 10.0.15を使用した。[Rustホストの手順](desktop-host.md)に沿って作成した同じ版のホストとworkerを、WPFクライアントの出力フォルダーに配置する。

```powershell
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:DOTNET_GENERATE_ASPNET_CERTIFICATE = 'false'
dotnet build desktop/windows/Momentia.Desktop.csproj -c Release -p:RestoreLockedMode=true
$desktop = 'desktop/windows/bin/Release/net10.0-windows'
# momentia-desktop-host.exe と momentia-media-worker.exe を $desktop に配置
& "$desktop/Momentia.Desktop.exe"
```

配備済みの検証用ランタイムを使う場合は、起動シェルの `DOTNET_ROOT_X64` をCoreとWindows Desktopを含むルートに設定する。ホストが見つからない場合は接続待ちを表示し、合成デモの作成や選別は行わない。起動先やコマンド引数を変更するUIはない。

## 操作

1. プロジェクト画面で合成デモを作るか、保存済みプロジェクトを開く。
2. 保存元を選び、索引を更新する。完了・回復画面で処理状態を確認する。未対応のHEIC／動画、破損、未接続や未取得は索引の状態から確認できる。
3. 期間・仕上がりで、開始／終了日、目標枚数、日・月・イベントの上限、連写のまとめ方と縦横を設定して選別する。
4. 候補レビューで採用理由と品質、撮影日時不明や要確認を確認する。「同じ連写」では保存済み選別版が判定した候補を表示する。採用枠と別のフレームを選び、入れ替えを適用する。移行前に作った計画の連写内訳が必要な場合は再選別する。
5. タイムラインで採用順を調整する。書き出しが使える端末では検証済みエンコーダを選び、保存先を指定してMP4を作る。同期フォルダーを指定すると、保存後に同期サービスが転送する場合がある。書き出しは120枚までで、競合や既存ファイルの上書きはホストが拒否する。
6. 完了・回復で進捗、キャンセル、再試行を操作する。過去のジョブは表示したジョブ番号と種類で確認できる。

| キーボード | 操作 |
|---|---|
| Alt+1〜6 | 画面を切り替える |
| Tab、矢印、Enter | コントロール、一覧、ページを移動して操作する |
| 素材一覧で F／I／E | 固定／採用／除外 |
| 連写の候補一覧で Enter | 選択中の候補に入れ替える |
| Ctrl+Z／Ctrl+Y | 手動編集を元に戻す／やり直す |
| タイムラインで Ctrl+↑／Ctrl+↓ | 採用枠を前／後に移す |

## 境界と検証

- ホストは同じフォルダーの `momentia-desktop-host.exe` だけを絶対パスで起動。引数とshellを使わず、子プロセスの環境はOS情報・System32・確認済みローカル一時ディレクトリに限定する。WPFとホストのクラッシュ報告ポリシーには [ネイティブPoC](poc-native-preview.md) の起動時検査を共用する。
- 通信は [デスクトップ契約v1](../desktop/protocol/README.md) の有界JSON-lines。同期I/OでUIを待たせず、入力の版が変わったときは最新の状態を読み直す。手動編集を自動で再送しない。子のstderrは表示や保存をせず排出し、画面には型付きの状態と固定のエラーを表示する。
- 通常の一覧表示は40件ずつとし、WPFの表示領域を仮想化する。サムネイルは合成限定のhandshake後、表示対象の承認済みキーでのみ取得する。受信後にPNGサイズと画像寸法を確認する。転送と画像の処理を制限し、プロジェクトを切り替えたときは前の画像要求を取り消す。

```powershell
dotnet build desktop/windows/tests/Momentia.Desktop.Tests.csproj -c Release -p:RestoreLockedMode=true
$test = 'desktop/windows/tests/bin/Release/net10.0-windows'
& "$test/Momentia.Desktop.Tests.exe"
# 実ホストとworkerを $test に配置すると、永続化と連写入れ替えも検証可能
& "$test/Momentia.Desktop.Tests.exe" --host
# 検証対象のFFmpeg一式を明示して、書き出し中止と再試行を検証
& "$test/Momentia.Desktop.Tests.exe" --host-export $verifiedEncoderDirectory
# 実ウィンドウから合成デモを編集し、候補レビューのクライアント領域だけをローカル保存
& "$test/Momentia.Desktop.Tests.exe" --capture
```

契約fixtureの全26例、行上限・文字コード・応答IDの拒否、2ページ目の終了後に操作が再開できることを確認した。実ウィンドウで起動時の接続待ちとAlt+4の画面切替を確認し、ロードされたCore CLRとWPFグラフィックスの両方が10.0.15であることを確認した。

実ホスト `5483953` との合成検証では、索引更新、5枚の選別と承認済みサムネイル、実ウィンドウからの固定・連写入れ替えと各Undo、再起動後の入れ替えの永続化を確認した。書き出しは中止した時点でMP4が公開されず、別ジョブで再試行してMP4を生成した。各実ホストテストは合成専用の保存領域を使い、追加した手動編集は検証後にUndoする。書き出しテストでは検証済みエンコーダの設定を保存し、合成MP4はローカルの専用フォルダーに残す。

ローカルfixtureを使ってネイティブ画面切替からレイアウトと描画ディスパッチまで36回測定し、p95は20.76msだった。実ホストの保存済みプロジェクト読込は要求送信から応答の復号までを30回測定し、p95は0.32msだった。いずれもこの端末のRelease x64での測定で、索引走査、書き出し、実素材の操作は測定範囲外。個人素材のUI利用と配布版の受入は残っている。

最小ウィンドウでの書き出し操作、キャンセルと再試行、同名ファイルの保護、実ホストに接続した画面操作の計測は[書き出し受入](desktop-acceptance.md)を参照。
