# P0-B FFmpeg の静的ランタイム照合

2026-11-23 に [P0-B の8ファイル](../pocs/encoder/binary-sha256.json) を照合した。Windows x64 の w64devkit v2.11.0 に同梱された GCC 16.2.0 と MinGW-w64 14.0.0 が対象。Momentia の Rust ホストとワーカーに静的に入る GCC 14.2.0／MinGW-w64 RT v12 は [製品側の監査](release-audit.md) に記録した。

## 実ファイルの照合

保存していた FFmpeg 9.1 のコンパイル済みオブジェクトと設定をコピーし、同じ w64devkit で GNU ld のマップを追加してリンクをやり直した。既存の検証済み8ファイルは全 SHA-256 が一致し、再リンク後も元の一式を保持した。新たにリンクした6 DLL は実ファイルとバイト単位で一致した。`ffmpeg.exe` と `ffprobe.exe` は全 PE セクションが一致し、ファイル全体で異なるバイトは COFF の `TimeDateStamp` と Optional Header の `CheckSum` に限られた。その後、元の PE 時刻を固定した手順で公式ソースから2回ビルドし、すべてのファイルで元の SHA-256 と一致した。[Microsoft の PE 仕様](https://learn.microsoft.com/en-us/windows/win32/debug/pe-format)・[新規ビルドの手順](poc-encoder.md#再現コマンド)

| 元のリンク入力 | 実ファイルで確認した範囲 |
| --- | --- |
| GCC 16.2.0 `libgcc.a`、`crtbegin.o`、`crtend.o` | 全8ファイル。スタック検査の `_chkstk_ms.o` と `_ctors.o` が全件。ffmpeg.exe に popcount、swscale-10.dll に64bit整数の除算・剰余の補助オブジェクトも入る。GCC の開始／終了コードを含む。 |
| MinGW-w64 14.0.0 `libmingw32.a`、`libmingwex.a` | 全8ファイル。CRT 初期化、TLS・再配置処理、C ライブラリ補助。2本の exe は `crt2.o`、6 DLL は `dllcrt2.o` を使用。 |
| MinGW-w64 14.0.0 winpthreads | `avutil-61.dll` に `libpthread.a` から9オブジェクト。mutex、condition variable、thread、clock などの実装を含む。ツール同梱の `libwinpthread.a` とバイト単位で一致した。 |
| MinGW-w64 14.0.0 `libstrmiids.a` | `avcodec-63.dll` に DirectShow GUID の `strmiids.o` を1件。 |

マップにある `libmsvcrt.a`、`libkernel32.a` などの Windows 用インポートライブラリも記録した。PE が参照する OS の DLL 本体と Media Foundation／ドライバーは Windows が提供する。リンク引数には `-latomic` があるが、今回の8ファイルのマップに `libatomic.a` の採用メンバーは現れなかった。スタック検査の `___chkstk_ms` の供給元は `libgcc.a` だった。対応ファイル・アーカイブのハッシュと取り込んだメンバー一覧は作業用フォルダーに保存した。

## 通知と対応ソース

- **GCC 16.2.0**。GNU 公式ソース `gcc-16.2.0.tar.xz` を受領し、w64devkit のビルド定義にある SHA-256 `e6738e29597f733270731aa90600f37ffdc045079dfc27ec7e8192cc81085c3e` と照合した。そこから `COPYING3` と `COPYING.RUNTIME` を取り出し、`libgcc/config/i386/cygming-crtbegin.c` と `cygming-crtend.c` の GCC Runtime Library Exception の表示を確認した。配布時には例外の条件と必要な通知を実際のビルドに照らして確認する。[GNU 公式ソース](https://ftp.gnu.org/gnu/gcc/gcc-16.2.0/)・[GCC Runtime Library Exception](https://www.gnu.org/licenses/gcc-exception.html)
- **MinGW-w64 14.0.0**。Gentoo のソースミラーからリリース tar.bz2（11,163,292バイト）を入手し、上流の公開値と w64devkit の定義が示す SHA-256 `6eaf921d9eb987d3820b364ea9775bc19b965ec81490b6fdd716526c28e1995c` に一致した。アーカイブ内の CRT 通知と winpthreads の `COPYING` は、上流 v14.0.0 タグの commit `9b3dd0125792fe94d16cacdc596dbd42fca1b369` の対応ファイルとバイト単位で一致した。w64devkit 内の `COPYING.MinGW-w64-runtime.txt` は、CRT の通知に winpthreads の本文を追記したものと照合できた。[MinGW-w64 の公式ソース案内](https://www.mingw-w64.org/source/)・[上流 SHA-256](https://sourceforge.net/projects/mingw-w64/files/mingw-w64/mingw-w64-release/mingw-w64-v14.0.0.tar.bz2/download)・[Gentoo ソースミラー](https://distfiles-cdn.gentoo.org/distfiles/21/mingw-w64-v14.0.0.tar.bz2)・[固定ソース](https://github.com/mingw-w64/mingw-w64/tree/9b3dd0125792fe94d16cacdc596dbd42fca1b369)・[winpthreads の通知](https://github.com/mingw-w64/mingw-w64/blob/v14.0.0/mingw-w64-libraries/winpthreads/COPYING)
- **w64devkit v2.11.0**。実際のアーカイブの SHA-256 を [P0-B の固定値](poc-encoder.md#ビルドの来歴) と照合し、同梱 Dockerfile が commit `b00934e5a47f4cb9c096d47c9eee488730994c67` の Dockerfile と一致することを確認した。対応ソースに使う差分と設定は同 commit の `src/gcc`、`src/gcc-final`、`src/mingw` のパッチ列と Dockerfile にある。FFmpeg 側の設定は [build.sh](../pocs/encoder/build.sh) に記録している。[w64devkit リリース](https://github.com/skeeto/w64devkit/releases/tag/v2.11.0)・[固定ビルド定義とパッチ](https://github.com/skeeto/w64devkit/tree/b00934e5a47f4cb9c096d47c9eee488730994c67)

## 再リンクを確認する

コンパイル済み FFmpeg 9.1 のコピーに移動する。検証済みの w64devkit の `bin` を PowerShell プロセスの PATH に入れる。下のリンクを実行し、生成された `.map` の採用メンバーと開始／終了オブジェクトを確認する。上書きされるのは検査用コピーの出力。元の8ファイルのハッシュを先に確認し、再リンクした6 DLL の SHA-256 と、両 exe の PE セクションおよびヘッダーの差を比較する。

```powershell
$flags = @('-j1', 'V=1', 'LN_S=cp -f', 'LD=gcc -Wl,-Map,$@.map')
foreach ($part in 'avcodec','avfilter','avformat','avutil','swresample','swscale') {
    $flags += @('-W', "lib$part/lib$part.ver")
}
& make.exe @flags
if ($LASTEXITCODE) { throw 'FFmpeg relink failed' }
```

将来、家族向けに同梱する候補では、固定 SHA-256 の正規 MinGW-w64 リリースと全パッチ、または同じコードを生成できる根拠のある対応ソースを揃える。配布する対応ソースと通知の内容、GCC の例外の適用、FFmpeg の LGPL 条件、対象 Windows の Media Foundation と H.264 の条件が残る。
