# デスクトップの書き出し受入

Windows x64のWPF Release、SDK 10.0.404、Core／Windows Desktop 10.0.15で、実RustホストとP0-Bで検証したFFmpeg一式を使用した。試験は合成専用のホストを新しいGUIDでビルドし、生成素材と出力を個別のローカル領域に置く。通常の合成デモや個人素材にはアクセスしない。

試験は900×620 DIPのWPFウィンドウを開き、製品と同じコントロールのイベントを実行する。保存ダイアログの返り値だけを、専用フォルダーのファイル名またはキャンセルに置き換える。エンコーダは試験の開始時に既存の検証処理で設定する。Windowsのファイル選択ダイアログとエンコーダ設定ボタンの操作はこの試験の対象外。

- レビューの固定、タイムラインの書き出し、完了・回復のキャンセルと再試行のボタンについて、最小ウィンドウで表示、フォーカス可能、クリック位置のヒットテストを確認した。
- タイムラインから書き出しを開始し、完了・回復に移動した。キャンセル済みの表示まで647.59msかかり、MP4は公開されなかった。再試行は別ジョブで完了し、進捗100%とMP4のファイル形式を確認した。
- 同じ名前で再度書き出すと失敗を表示した。「同名の出力があります。別のファイル名を選んでください。」と表示し、元のMP4のSHA-256が一致した。タイムラインに戻って別名を選ぶと完了し、2本目のMP4を確認した。

| 実ホストに接続した操作 | 計測回数 | p95 |
|---|---:|---:|
| 候補レビューからタイムライン、書き出しボタンが使用可能になるまで | 20 | 40.13ms |
| タイムラインから候補レビュー、固定ボタンが使用可能になるまで | 20 | 52.78ms |

画面の選択から実ホストへの読込・復号、対象ボタンが有効になった後のWPFレイアウトと描画ディスパッチまでを測定した。各方向2回のウォームアップを除いた。索引走査、全サムネイルの取得、動画の書き出し完了はこのp95に含めていない。

## 再現

[Rustホストの手順](desktop-host.md)どおり、新しい `MOMENTIA_SYNTHETIC_TEST_NAMESPACE` でReleaseホストをビルドする。そのホストと同じ版のworkerをテスト実行ファイルの隣に置く。`$verifiedEncoderDirectory` にはP0-Bで検証したFFmpeg一式のフォルダーを指定する。

```powershell
dotnet build desktop/windows/tests/Momentia.Desktop.Tests.csproj -c Release -p:RestoreLockedMode=true
$test = 'desktop/windows/tests/bin/Release/net10.0-windows'
# GUID指定でビルドしたホストと同じ版のworkerを $test に配置
& "$test/Momentia.Desktop.Tests.exe" --native-export $verifiedEncoderDirectory
```

試験で作った合成MP4は `%LOCALAPPDATA%\MomentiaDesktopSmokeExport-<GUID>` に残る。

## 標準ダイアログ

別の実ウィンドウ試験 `--dialogs $verifiedEncoderDirectory` では、開始フォルダーを検証済みエンコーダのフォルダーと空の合成出力フォルダーに指定した。製品のフォルダー選択と保存ダイアログを実際に操作し、選択したエンコーダの検証、保存前のドライブ空き容量と同期不明の案内、完了画面のMP4の場所を確認した。既知のOneDriveルートの判定は設定値を使ったテストで確認した。
