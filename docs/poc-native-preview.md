# P0-A 追加検証: ネイティブ WPF プレビューと Windows Error Reporting

対象は [Issue #1](https://github.com/KoheiKasahara/Momentia/issues/1) と [ADR-001](architecture-decision.md) の WPF 代替案。Tauri／WebView2 では通常時とレンダラー強制クラッシュ時に NetLog 上の外部 HTTPS リクエストと送信イベントが観測された。その発生元と内容の判定に必要な連続観測が未完了なので、ネイティブのプレビューも合成データで比較した。[WebView2 PoC の検証結果](poc-webview.md)

## 実機で確認できたこと

Windows 11 Home x64、OS ビルド 26300、既存の .NET SDK 10.0.401 と Windows Desktop Runtime 10.0.12。追加インストールや Windows のネットワーク・レジストリ設定の変更は行っていない。SDK は `global.json` に固定し、`NuGet.Config` の配信元は空、`packages.lock.json` の外部パッケージは0件。PoC はフレームワーク依存の Release ビルドで、Windows Desktop Runtime は同梱しない。[.NET 10 ダウンロード](https://dotnet.microsoft.com/en-us/download/dotnet/10.0)、[WPF の Desktop SDK](https://learn.microsoft.com/en-us/dotnet/core/project-sdk/msbuild-props-desktop)、[WPF の MIT ライセンス](https://github.com/dotnet/wpf/blob/main/LICENSE.TXT)

| 試験 | 結果 |
| --- | --- |
| lock 固定 restore と Windows x64 Release build | 成功。エラー・警告0件。インストール済み SDK と参照パックを使用 |
| WPF ウィンドウと子プロセス | 96×64 のメモリ内合成画像を描画し、`ContentRendered` を確認。起動から確認までは計測例で約1.1〜3.6秒。終了コード0 |
| exe の直接起動 | 試験ラッパーや診断用環境変数を追加せずにウィンドウを開閉し、終了コード0 |
| プロセスの WER モード | ウィンドウ前に設定と読み返しに成功。固定 exe の子は修正前の継承値も照合し、検証済みの終了コード0を親へ返した |
| 既存の WER LocalDumps | 全体キーは存在し、対象 exe に専用キーと有効な `DumpFolder` 上書きはなかった。既定のプロファイル内出力先を確認して起動 |
| 否定試験 | 未許可の UNC ダンプ先を合成して、ディレクトリにアクセスする前に終了コード20を確認。子起動と描画に進まない。オンライン端末のオフライン要求、合成試験の明示指定を欠くクラッシュ要求も拒否 |
| 合成データでの managed クラッシュ | worker は未処理例外の目印とコード `0xE0434352` を確認後、親が描画を完了し終了コード0。UI は描画後に未処理例外を起こし、同じコードで終了。両方とも接続中の現ホストで実施 |
| ローカルダンプの限定確認 | 既定フォルダーで試験した3件のクラッシュ PID に対応する定名 `.dmp` は0件。この確認は他の保存先、WER キュー、送信の有無を判定しない |
| 端末全体のオフライン・PID 別連続通信 | 未実施。ホストには非ループバックの有効インターフェースがあり、隔離ゲストと管理者権限のある観測環境を使用できなかった |

## 実装と管理境界

- WPF の `Image` へ `BitmapSource.Create` の合成画素を直接渡す。ユーザー指定ファイル、HTTP、ブラウザー、更新機構、任意コマンドの入口は設けない。固定 apphost の子プロセスは合成画素とポリシーを試すためのもので、製品の Rust worker、FFmpeg、コーデックをまだ起動しない。
- `Main` の冒頭で既存の `GetErrorMode` を保持して `SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX` を設定し、再取得する。`SetErrorMode` の後者について Microsoft は OS が WER を呼び出さないと説明している。通常の `CreateProcess` ではモードが継承される。子は継承値も検証し、親・子のどちらかで適用できなければ描画しない。`WerSetFlags(WER_FAULT_REPORTING_NO_UI)` は UI の制御であり、同じ対策として扱わない。`WerAddExcludedApplication` も使わない。除外リストはレジストリに残る。[SetErrorMode](https://learn.microsoft.com/en-us/windows/win32/api/errhandlingapi/nf-errhandlingapi-seterrormode)、[CreateProcess のフラグ](https://learn.microsoft.com/en-us/windows/win32/procthread/process-creation-flags)、[WER 除外リストの保存場所](https://learn.microsoft.com/en-us/windows/win32/api/werapi/nf-werapi-werremoveexcludedapplication)
- `LocalDumps` は WER の報告・アップロード設定と独立している。対象 exe 名の `DumpFolder` と全体の同名値のみ読み、未設定なら `%LOCALAPPDATA%\CrashDumps` を評価する。PoC が許可するのは、固定ローカルボリュームのユーザー `LocalApplicationData` 配下で、既存の親・パス部分に再解析点や offline 属性がなく、環境から分かる OneDrive ルートと重ならない場所。UNC、相対パス、指定の解釈不能、読み取り失敗は拒否する。標準プロファイルのローカル保存先でダンプが作られることは不合格としない。変更された ACL や第三者同期ルートを一般に検出できる保証はなく、製品検証では対象プロファイルの ACL と同期対象を別に確認する。[WER LocalDumps の仕様](https://learn.microsoft.com/en-us/windows/win32/wer/collecting-user-mode-dumps)
- この設定は CLR が `Main` に入る前の障害、ランタイムやコーデック独自の報告、OS ブローカー、Defender や Drive を一律に制御しない。`Environment.FailFast` の Windows 仕様にはダンプ生成と WER 報告が明記されている。固定ランタイムの CoreCLR では通常の未処理例外を OS の処理に渡す分岐があるため、通常の managed 例外だけを合成画素で試験した。FailFast・スタックオーバーフロー・ネイティブ障害・実際の Rust/FFmpeg 子は製品ゲートに残る。[Environment.FailFast](https://learn.microsoft.com/en-us/dotnet/api/system.environment.failfast?view=net-10.0)、[CoreCLR 10.0.12 の例外処理](https://github.com/dotnet/runtime/blob/v10.0.12/src/coreclr/vm/excep.cpp)、[.NET Diagnostics ポート](https://learn.microsoft.com/en-us/dotnet/core/diagnostics/diagnostic-port)
- このホストで非管理者のまま実行できる、対象 exe と別プロセスの WER をともに覆う強制的な通信遮断・連続計測は確認できなかった。特殊なプロキシや一時的なソケット表示で代用しない。対応エディションの Windows Sandbox なら試験単位で `Networking=Disable` を選択できる。オンライン観測と隣接 OS プロセスの確認は、個人データのない専用ゲストで行う。[Windows Sandbox の対応エディション](https://learn.microsoft.com/en-us/windows/security/threat-protection/windows-sandbox/windows-sandbox-overview)、[Sandbox のネットワーク設定](https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/windows-sandbox-configure-using-wsb-file)

## 再現手順

### 製品の LocalDumps 起動検査

x64 の WPF、Rust ホスト、メディアワーカー、`ffmpeg.exe`、`ffprobe.exe` それぞれについて、Windows の64ビットレジストリビューの `DumpFolder` を確認する。exe 別の値を優先し、値がなければ全体値、両方なければ既定の `CrashDumps` を評価する。固定ローカルボリュームの `LocalApplicationData` 配下の絶対パスを許可する。展開型の設定では、プロセスの値が Windows の同じユーザーの既知フォルダーと一致する `%LOCALAPPDATA%` と `%USERPROFILE%` を先頭で解決する。それ以外の変数は、検査側と WER 側で展開結果が一致すると確認できないため拒否する。許可先が既知の OneDrive ルートと重なる場合や、既存のパスに再解析点・offline・recall 属性がある場合も拒否する。[WER の設定](https://learn.microsoft.com/en-us/windows/win32/wer/wer-settings)・[ファイル属性](https://learn.microsoft.com/en-us/windows/win32/fileio/file-attribute-constants)

WPF は自身とホストの起動前に確認し、直接起動された Rust ホストはカタログを開く前、直接起動されたワーカーは入力を受け取る前に再確認する。ホストは必要な処理でワーカーを生成する直前、レンダラーは元画像のステージ前と FFmpeg／ffprobe それぞれの生成直前に確認する。エンコーダの設定による拒否は新規の書き出しに適用されるため、保存済みプロジェクトの閲覧や、子を使わない公開済み MP4 の受領記録回復は続けられる。

拒否の試験は合成キーと属性を注入し、OS の設定は書き換えない。起動検査の後で変わる構成、任意の同期ソフト、WER の別プロセスや転送経路は検査範囲外。個人素材の受入には下記の隔離試験が残る。

### 合成プレビュー

PowerShell 7 を使う。SDK／ランタイムは事前に導入し、CLI のテレメトリー停止はこのシェルに限る。exe 直接起動と試験ラッパーは別経路。ラッパーは Windows の必要変数だけを渡し、ビルド済み exe の横に試行専用の作業・一時フォルダーを作る。子も含めて .NET Diagnostics ポートとランタイムの明示ダンプ設定を起動前に無効化する。PID、描画確認までの時間、終了コード、合成例外の有無を出力する。スタックトレースは出力しない。

```powershell
Set-Location pocs/native-preview
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
dotnet restore --locked-mode --configfile NuGet.Config --no-cache
dotnet build -c Release --no-restore
& .\bin\Release\net10.0-windows\Momentia.NativePreview.Poc.exe
.\Test-NativePreview.ps1 -Mode Normal
.\Test-NativePreview.ps1 -Mode Deny
```

### 独立端末での受入

1. Windows 11 の隔離ゲストにテスト専用の新規ローカルプロファイルを用意する。個人データと同期クライアントは置かない。ビルド済みファイルとスクリプトだけを持ち込み、OS ビルド・ランタイム・有効なダンプ先の分類を記録する。
2. ゲストへの通信経路を切断する。Sandbox なら `Networking=Disable` とし、共有が必要なら PoC ファイルのフォルダーだけを読み取り専用で渡す。`-RequireOffline` は非ループバックインターフェースが有効なら試験を中止する。クラッシュを許可する `-AllowSyntheticCrash` はエグレス遮断や隔離を示すものではない。
3. 別の新規ゲストをオンラインにして、試行前から PID 別の TCP／UDP イベントを連続観測する。Sysinternals Process Monitor を使う場合はキャプチャ開始前に `Process Name is Momentia.NativePreview.Poc.exe` と、検証対象の WER 実行名（`WerFault.exe`、`WerFaultSecure.exe`、`wermgr.exe`）を Include にし、観測対象外のクラスを無効化して `Drop Filtered Events` を有効にする。開始前に同じ観測設定で合成ループバック通信の TCP／UDP を拾えることを確認し、試験本番から確認用プロセスを除く。親、子、関連 WER の PID を開始時刻とプロセス起動情報で照合する。終了直後の送信と遅延キューの再試行にも観測窓を設ける。共有するのは試行別の件数・状態だけ。生ログやダンプはゲスト内で扱う。[Process Monitor](https://learn.microsoft.com/en-us/sysinternals/downloads/procmon)、[Drop Filtered Events の説明](https://learn.microsoft.com/en-us/shows/defrag-tools/3-process-monitor)
4. 各クラッシュの終了コード、対象 exe の WER の記録、必要ならローカルダンプの有無、実際の送信やキューの有無を分けて記録する。WER ホストの PID を特定できない場合や、未知の外部転送を説明できない場合は未検証とする。実際の製品 exe と worker、FFmpeg にも同じ受入を行う。

最終開発ビルドの通常動作では、実際の `Momentia.Desktop.exe` の起動・終了に加え、同じビルドの WPF DLL、Rust ホストとメディアワーカーを隣接配置したテストハーネスの `Momentia.Desktop.Tests.exe --native-export <検証済みFFmpegフォルダー>` で合成索引・書き出しを実行する。Procmon の Network と Process and Thread を有効にし、本体とテスト exe、`momentia-desktop-host.exe`、`momentia-media-worker.exe`、`ffmpeg.exe`、`ffprobe.exe`、関連 WER を観測する。短時間で終了する子もプロセス開始・終了イベントから親 PID と開始時刻で対応づけ、通信イベントを同じ試行に集計する。ハーネスの通常終了・取消と、この PoC の managed クラッシュはそれぞれ別の証拠。最終製品 exe やネイティブ子のクラッシュに伴う送信の判定には、隔離環境で実際の障害と関連 WER の観測が必要になる。[統合デモのビルド・起動](release-offline.md)・[Windows テストハーネス](desktop.md)

統合WPFで以前使用した標準フォルダー／保存先ダイアログでは、表示中に `SEM_NOGPFAULTERRORBOX` が外れることを観測した。現在の選択・確認はメインウィンドウ内のパネルに表示し、前後にモードとダンプ先を再検証する。クラッシュ時の表示とWERの挙動は受入の対象に残る。[モーダル表示中の測定](desktop-acceptance.md#現在のウィンドウ内パネルの診断モード)

```powershell
# 通信経路を切断した専用ゲスト
.\Test-NativePreview.ps1 -Mode Normal -RequireOffline
.\Test-NativePreview.ps1 -Mode CrashUi -AllowSyntheticCrash -RequireOffline
.\Test-NativePreview.ps1 -Mode CrashWorker -AllowSyntheticCrash -RequireOffline

# 連続観測を開始した別のオンライン専用ゲスト
.\Test-NativePreview.ps1 -Mode Normal -DwellSeconds 15
.\Test-NativePreview.ps1 -Mode CrashUi -AllowSyntheticCrash
.\Test-NativePreview.ps1 -Mode CrashWorker -AllowSyntheticCrash
```

## #8 の判断

ネイティブ WPF はブラウザー／Crashpad／ブラウザー由来の通信面を構成から外せる。既存の Windows 環境で起動・描画し、子のエラーモード継承と合成試験の異常終了も検証できたため、**#8 の合成素材の UI 検証では WPF を第一候補とする**。製品への変更は別途判断し、Rust の選別・索引と固定 FFmpeg worker の設計を使う場合は、UI からの境界とデータ契約を先に検証する。Issue #1 の通信・異常系ゲートが通るまでは個人写真を扱わない。
