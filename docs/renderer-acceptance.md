# MP4 書き出しの Windows 受入

[Issue #9](https://github.com/KoheiKasahara/Looment/issues/9) の追加検証。製品の同じ `Renderer::render` に固定NTFS上の生成PNGを渡す。120枠の受入は書き出し順とエンコーダ異常停止時の復旧を対象とする。入力は小さな合成PNGを使うため、実写真の解析や転送性能には適用しない。書き出し中の一時PPMの画素データは約712MiB。実行前に空き3GiBを要求し、試行と合成原本はテスト専用の一時ディレクトリに置く。

## 試験手順

Windows GNU Rust 1.100.0 と [P0-B](archive/poc-encoder.md) のSHA-256一致済みFFmpeg・ffprobe・DLLを使う。既存のWindows GNUツールチェーン設定は [レンダラーの試験手順](renderer.md#ビルドと試験) を参照する。

```powershell
$env:LOOMENT_ENCODER_DIRECTORY = '<検証済みのP0-B一式>'
cargo +1.100.0-x86_64-pc-windows-gnu test --offline --locked --release --manifest-path crates/renderer/Cargo.toml release_acceptance -- --ignored --test-threads=1 --nocapture
```

1. 横1920×1080・30fpsの120枠を開始する。フレーム進捗を観測してから、監督スレッドが試験プロセスに属するFFmpegを特定し、試験用終了コードで終了させる。実際の終了ハンドル、レンダラーの異常終了応答、公開ファイルと子プロセスの状態を確認する。
2. 同じ固定計画を再試行する。原本のリゾルバーが呼ばれたら失敗とし、120個の派生画像を検証済みキャッシュから復元する。レンダラー内のffprobeと全編デコードを通す。完了後に別ジョブの出力衝突と同一ジョブの受領記録回復を試し、MP4のSHA-256と更新時刻を照合する。
3. 同じ生成MP4を別プロセスのWindows WPF `MediaPlayer` に渡す。画面や通常のプレイヤーアプリを開かず、ネイティブ再生による寸法・長さ・時間の進行と、終端付近へシークしてからの `MediaEnded` を確認する。入力と出力のSHA-256・更新時刻を再照合する。[WPFのメディア再生](https://learn.microsoft.com/ja-jp/dotnet/desktop/wpf/graphics-multimedia/multimedia-overview)
4. 短い別試行では実際のP0-B出力を一時ファイルへコピーし、1KiBの書込み後にWin32 `ERROR_DISK_FULL` を注入する。コピー中のファイル操作とエラー処理を通し、保存先に一時出力も完成品も残らず、公開記録が確定していないことを確認する。注入解除後は同じ計画で実際に再生成する。

## 2026-11-23の実測

Windows 11 Home x64、Rust 1.100.0 GNU、ハッシュ照合済みのP0-B一式で2件の受入試験が通過した。

| 確認 | 結果 |
| --- | --- |
| エンコーダーの異常終了 | 82フレーム時点で終了。開始から19.74秒でエンコーダー異常終了を返した。完成ファイルと出力先の一時ファイルは作られず、FFmpeg/ffprobeと停止したプロセスの子は残存しなかった。 |
| 固定計画の再試行 | 120個の派生画像を再利用し、原本リゾルバーを呼ばずに39.78秒で完了。1920×1080、30fps、3,600フレーム、120秒、1,042,600バイト。 |
| 既存出力と原本 | 別ジョブの衝突を拒否し、同一計画は受領記録から回復した。原本と完成MP4のSHA-256・更新時刻は一致した。 |
| Windowsネイティブ再生 | Windows PowerShellのWPF `MediaPlayer` が1920×1080と120秒を返し、334msまで再生位置が進んだ。終端付近へのシーク後に `MediaEnded` が発火した。 |
| 容量不足のエラー注入 | 出力用一時ファイルの1,024バイト書込み後に `StorageFull` を返した。完成品と公開記録は作られず、注入解除後に30フレームの書き出しが完了した。 |

## 実際の容量不足の範囲

NTFSのユーザー書込み上限を設定するにはボリュームのクォータ管理が必要。書込み可能なVHDを追加する方法では、Windowsのボリューム管理権限が必要になる。今回の環境では、システムドライブの空き領域を消費せず、ボリュームのマウントや設定変更を伴わない実際の容量不足の再現方法を確認できなかった。上記は出力転送経路へのエラー注入であり、実ボリューム枯渇は未測定。外付けHDD、Google Drive、Windows Nと別端末も今回の測定範囲外。[NTFS クォータ](https://learn.microsoft.com/en-us/windows/win32/fileio/managing-disk-quotas)・[AttachVirtualDisk](https://learn.microsoft.com/en-us/windows/win32/api/virtdisk/nf-virtdisk-attachvirtualdisk)
