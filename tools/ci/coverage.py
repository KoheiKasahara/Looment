"""Measure linked Rust function entries in synthetic tests on the Windows GNU target."""

import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


ROOT = Path(__file__).resolve().parents[2]
TOOLCHAIN = "1.100.0-x86_64-pc-windows-gnu"
# Package, Cargo target, in-scope source, libtest filter.
SUITES = (
    ("frames", ["--lib"], "src", []),
    ("selection", ["--test", "selection"], "src", []),
    ("desktop-host", ["--bin", "looment-desktop-host"], "src/protocol.rs", ["protocol::tests::"]),
)
REPORT = ROOT / "out/ci-coverage/coverage.json"
TEST_ARGS = ["--format=pretty", "--test-threads=1", "--color=never"]


def run(label, args, cwd=ROOT, stdin=None):
    try:
        result = subprocess.run(args, cwd=cwd, input=stdin, capture_output=True, text=True,
                                env={**os.environ, "LC_ALL": "C"}, encoding="utf-8",
                                errors="replace", timeout=900)
    except subprocess.TimeoutExpired:
        raise RuntimeError(f"{label}が制限時間を超えました。") from None
    except OSError:
        raise RuntimeError(f"{label}に必要なコマンドを起動できませんでした。") from None
    if result.returncode:
        # The raw compiler/debugger output embeds absolute source and runtime paths.
        raise RuntimeError(f"{label}に失敗しました（終了コード {result.returncode}）。")
    return result.stdout


def test_binary(crate, target):
    manifest = f"crates/{crate}/Cargo.toml"
    cargo = ["cargo", f"+{TOOLCHAIN}"]
    locked = ["--locked", "--manifest-path", manifest]
    run(f"{crate} の依存関係の取得", [*cargo, "fetch", *locked, "--target", "x86_64-pc-windows-gnu"])
    messages = run(f"{crate} のテストのビルド", [*cargo, "test", *locked, "--offline",
                   *target, "--no-run", "--message-format=json"])
    artifacts = [json.loads(line) for line in messages.splitlines()]
    binaries = [a["executable"] for a in artifacts if a["reason"] == "compiler-artifact"
                and a["profile"]["test"] and a["executable"]]
    if len(binaries) != 1:
        raise RuntimeError(f"{crate} のテスト実行ファイルを一つに特定できませんでした。")
    return binaries[0]


def function_entries(crate, scope, binary):
    source = ROOT / "crates" / crate / scope
    name = "looment_" + crate.replace("-", "_")
    symbols = {}
    main = None
    for line in run(f"{crate} のシンボル一覧の取得", ["nm", "-C", "--defined-only", binary]).splitlines():
        match = re.fullmatch(r"([0-9a-fA-F]+) [Tt] (.+)", line)
        if not match:
            continue
        address, symbol = match.groups()
        address = int(address, 16)
        if symbol == "main":
            main = address
        if not symbol.startswith((f"{name}::", f"<{name}::")):
            continue
        # A production generic may be instantiated with a test-local closure.
        if "::tests::" in symbol.partition("::<")[0] or symbol == f"{name}::main":
            continue
        # Aliases with the same entry point cannot be distinguished at runtime.
        symbols[address] = symbol
    entries = {}
    lines = run(f"{crate} のソース行の特定", ["addr2line", "-e", binary],
                stdin="".join(f"{a:x}\n" for a in symbols)).splitlines()
    for (address, symbol), location in zip(symbols.items(), lines, strict=True):
        filename, _, lineno = location.rpartition(":")
        path = Path(filename)
        if path.is_relative_to(source):
            entries[address] = {"file": path.relative_to(ROOT).as_posix(),
                                "line": int(lineno), "symbol": symbol}
    if main is None or not entries:
        raise RuntimeError(f"{crate} のデバッグシンボルから計測に必要な関数の入口を特定できませんでした。")
    return main, entries


def test_results(output):
    # Compare individual results, including ignored cases; GDB printing between
    # libtest's partial lines must not look like a passed test.
    results = dict(re.findall(r"^test ([\w:]+) \.\.\. (ok|ignored)(?:, [^\n]+)?$", output, re.M))
    summary = re.search(r"test result: ok\. (\d+) passed; 0 failed; (\d+) ignored;", output)
    if not summary or int(summary[1]) == 0 or list(results.values()).count("ok") != int(summary[1]) or (
            list(results.values()).count("ignored") != int(summary[2])):
        raise RuntimeError("Rust のテスト結果と件数を確認できませんでした。")
    return results


def measure(crate, target, scope, filters, temp):
    binary = test_binary(crate, target)
    cwd = ROOT / "crates" / crate
    # Cargo runs integration tests from the package root.
    test_args = [*filters, *TEST_ARGS]
    reference = test_results(run(f"{crate} のテスト実行", [binary, *test_args], cwd))
    main, entries = function_entries(crate, scope, binary)
    addresses = sorted(entries)
    hits = temp / "hits"
    commands = temp / "commands.gdb"
    # Start first so Windows has relocated the image. Record hit numbers separately
    # from libtest stdout. Each temporary breakpoint fires once.
    commands.write_text("\n".join([
        "set confirm off", "set pagination off", "set language c", "set print thread-events off",
        "set print frame-arguments none",
        "set breakpoint always-inserted on", "starti", f"set $slide = (char *)&main - {main:#x}",
        *(f"tbreak *($slide + {address:#x})" for address in addresses),
        f"set logging file {hits.as_posix()}", "set logging redirect on", "set logging enabled on",
        "continue", "while $_isvoid($_exitcode)", "if !$_isvoid($_exitsignal)", "quit 1", "end",
        "continue", "end", "quit $_exitcode", "",
    ]), encoding="utf-8")
    observed = run(f"GDB での {crate} のテスト実行",
                   ["gdb", "-nx", "-batch", "-iex", "set auto-load off", "-x", str(commands),
                    "--args", binary, *test_args], cwd)
    log = hits.read_text(encoding="utf-8", errors="replace")
    hits.unlink()
    if test_results(observed) != reference:
        raise RuntimeError(f"{crate} のテスト結果が通常実行と GDB での実行で一致しませんでした。")
    installed = {int(n) for n in re.findall(r"^Temporary breakpoint (\d+) at ", observed, re.M)}
    fired = {int(n) for n in re.findall(r"(?:hit Temporary breakpoint |^Temporary breakpoint )(\d+),", log, re.M)}
    if installed != set(range(1, len(addresses) + 1)) or not fired or not fired <= installed:
        raise RuntimeError(f"{crate} の関数に設定したブレークポイントと到達記録を照合できませんでした。")
    return {"tests_passed": list(reference.values()).count("ok"),
            "tests_ignored": list(reference.values()).count("ignored"),
            "covered": len(fired), "total": len(addresses),
            "entries": [dict(entries[a], hit=i in fired) for i, a in enumerate(addresses, 1)]}


def summary(message):
    if output := os.getenv("GITHUB_STEP_SUMMARY"):
        with open(output, "a", encoding="utf-8") as stream:
            print(message, file=stream)


def main():
    REPORT.parent.mkdir(parents=True, exist_ok=True)
    REPORT.unlink(missing_ok=True)
    if sys.platform != "win32" or not run("GDB のバージョン確認", ["gdb", "--version"]).startswith("GNU gdb (GDB) 18.1\n"):
        raise RuntimeError("Windows x64 で w64devkit 2.11.0 に含まれる GDB 18.1 を使用してください。")
    suites = {}
    rows = ["## Rust の関数カバレッジ", "",
            "| 合成テストの対象 | 成功（件） | 実行対象外（件） | 到達した関数 / 計測対象の関数（到達率） |",
            "| --- | ---: | ---: | ---: |"]
    with tempfile.TemporaryDirectory() as directory:
        for crate, target, scope, filters in SUITES:
            print(f"crates/{crate}/{scope} のカバレッジを計測しています。", flush=True)
            try:
                stats = measure(crate, target, scope, filters, Path(directory))
            except ValueError:
                raise RuntimeError(f"{crate}/{scope} の計測データを読み取れませんでした。") from None
            except OSError:
                raise RuntimeError(f"{crate}/{scope} の計測ファイルにアクセスできませんでした。") from None
            suites[crate] = stats
            percent = 100 * stats["covered"] / stats["total"]
            row = (f'| {crate}/{scope} | {stats["tests_passed"]} | {stats["tests_ignored"]} | '
                   f'{stats["covered"]}/{stats["total"]} ({percent:.1f}%) |')
            print(row, flush=True)
            rows.append(row)
    rows.extend(["", f"Rust `{TOOLCHAIN}` のデバッグビルドを GDB 18.1 で計測しました。"
                 "対象クレートの関数・メソッド・クロージャーのうち、テスト実行ファイルにリンクされ、"
                 "実行時に入口を通ったものを到達数に数えます。",
                 "", "リンクされていないコード、インライン展開のみのコード、テスト補助コード、"
                 "別プロセス、OS、WPF、FFmpeg は計測範囲外です。到達率は比較用の基準値として記録します。"])
    REPORT.write_text(json.dumps({"toolchain": TOOLCHAIN, "suites": suites}, indent=2) + "\n",
                      encoding="utf-8")
    summary("\n".join(rows))


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError) as error:
        reason = str(error) if isinstance(error, RuntimeError) else "計測ファイルにアクセスできませんでした。"
        message = f"**Rust の関数カバレッジを記録できませんでした。** {reason}"
        summary(message)
        sys.exit(message)
