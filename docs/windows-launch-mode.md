# Windows のプロセスエラーモード観測

対象は Windows 11 x64 ビルド 26300、.NET 10.0.15 と合成素材のみ。通常版のコードは変更せず、[PR #42](https://github.com/KoheiKasahara/Looment/pull/42) の診断用コピーと、何もせず終了する合成子プロセスを観測した。

## 子プロセス起動の対照

`4e46cf2` の `ProcessPrivacy.ValidateDumpDestination` は 3 プロセスで各 600 回成功した。実行区間内の 1,182,679 点で `0x8003` からの変化はなかった。通常の Win32 読み取りと .NET P/Invoke の並行試験でも変化はなかった。試験プロセス自身が `SetThreadErrorMode(1)` を呼んだ場合はスレッドのみ `0x1` となり、プロセスは `0x8003` のままだった。対照としてプロセス自身を `0x8001` に変えたときは、別スレッドが 3 回とも検出した。[Win32 の読み取り仕様](https://learn.microsoft.com/en-us/windows/win32/api/errhandlingapi/nf-errhandlingapi-geterrormode)・[スレッド単位の変更](https://learn.microsoft.com/en-us/windows/win32/api/errhandlingapi/nf-errhandlingapi-setthreaderrormode)

約 600ms 待ってから、固定の合成子を同じ限定環境、作業フォルダーと標準入出力のリダイレクトで起動した。 `.NET Process.Start` と直接の `CreateProcessW` で、それぞれ 3 試行すべて、起動呼び出し中に `0x8001` を 1 区間観測した。観測時間は約 1.3〜2.0ms、平均サンプル間隔は約 0.2µs。終了待ちや破棄、同じ長さの無子の待機対照 3 試行では変化を観測しなかった。

同じ親から、同一バイトの子を未使用のパス A・B で A→B→A→B の順に起動した。各パスの初回だけ変化した。続いて新規の親 3 プロセスから使用済み B を起動しても、変化を観測しなかった。この結果から Windows 内部の判定キーや変更元は特定できない。直接 `CreateProcessW` に変更しても今回の変化は避けられなかった。[.NET 10.0.15 のプロセス起動コード](https://github.com/dotnet/runtime/blob/v10.0.15/src/libraries/System.Diagnostics.Process/src/System/Diagnostics/Process.Windows.cs#L394-L595)・[CreateProcessW の仕様](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-createprocessw)

## WPF の合成ワークフロー

`c7c0801` の複製に観測コードを加え、新規の合成領域とホストを用意して 3 試行した。実際の登録画面で取消・登録、メタデータ走査、ホスト再接続、保存元の再登録を行った。3 回とも機能操作は完了した。表の厳格結果は従来の 10ms タイマーを使った判定。高頻度観測は同じ試行で別スレッドがプロセスモードを読み取った結果。

| 試行 | 従来の厳格判定 | 高頻度で観測した `0x8001` 区間 | 初回ホスト起動と重複 | 再接続の実ホスト起動と重複 | パネル表示と重複 | 再接続操作全体と重複 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 通過。欠落 0 点 | 127 | 1（1.317ms） | 0 | 13 | 11 |
| 2 | 通過。欠落 0 点 | 131 | 1（1.419ms） | 0 | 12 | 11 |
| 3 | 失敗。パネル外の再接続で欠落 1 点 | 124 | 1（1.430ms） | 0 | 13 | 11 |

パネル表示と重複した区間には、WPF プロセスからの直接の子起動を観測しなかった。追跡した `ValidateDumpDestination` と `RegGetValueW` の区間にも重複はなかった。再接続全体には、ホスト終了や UI の更新も含まれる。起動対照が説明できるのは初回ホスト起動との重複までで、パネル中や再接続中の変更元は未特定。各区間は連続した変化サンプルのまとまりで、サンプルの間に起きた変化や他プロセスの動作は測定外。観測コードの追加はタイミングに影響し得る。

これらはプロセスモードの観測。PID 別の通信、Windows Error Reporting の送信、ネットワーク切断下での受入には別の証拠が必要。#42 の診断受入は未達で、通常版には含めていない。[隔離環境で残る検証](archive/poc-native-preview.md)

## 再現

対照試験は、Windows x64 で GCC、.NET 10 SDK、.NET 10.0.15 の検証済みランタイムを指定する。作成物は指定した固定ローカル作業フォルダーの新規サブフォルダーに置く。診断専用の標準入出力だけを使い、レジストリや OS の設定を変更しない。

```powershell
pwsh -NoProfile -File tools/diagnostics/windows-launch-mode/Run-Probe.ps1 `
  -WorkRoot $localScratch -Gcc $gcc -DotnetSdk $dotnet -RuntimeRoot $runtime
```

対照ツールの終了コード 0 はコマンドの完走を示す。モード変化の有無は出力の区間数とタイムスタンプを確認する。

WPF 側は、`git worktree add --detach <診断用コピー> c7c0801` で作ったクリーンなコピーに `Add-WpfTrace.ps1 -ReceiptCheckout <診断用コピー>` を実行する。コピー側の `desktop/windows/tests/Looment.Desktop.Tests.csproj` を lock 固定で Release ビルドする。[組込み許可付き合成ホストの生成手順](local-source-enrollment.md) に従い、試行ごとに新しい GUID、`external-fixture`、許可 JSON からホストを作る。同じリビジョンのワーカーとともにビルド済みハーネスの横へ置き、`Looment.Desktop.Tests.exe --local-source-dialogs-auto <新規生成したexternal-fixture>` を実行する。観測結果の公開には表のような件数と区間だけを使う。生成されたテスト用許可やハーネスを通常のステージに含めない。
