"""Run local or hosted Windows checks using generated test data."""

from __future__ import annotations

import argparse
import ctypes
import json
import os
from pathlib import Path, PureWindowsPath
import re
import shutil
import sys
import tempfile
import time
import uuid
import xml.etree.ElementTree as ET

from collect import REPO, TARGETS, source_manifest
from inventory import AuditError, run, sha256


WPF = REPO / "desktop/windows/Looment.Desktop.csproj"
WPF_TESTS = WPF.parent / "tests/Looment.Desktop.Tests.csproj"
HOST = REPO / "crates/desktop-host"
MEDIA_TESTS = (
    "cuts_the_middle_of_an_imported_video_and_discards_its_audio",
    "zooms_and_pans_a_patterned_photo_in_the_published_movie",
    "repeats_joined_music_from_the_trimmed_start_in_the_published_audio",
    "shows_a_chapter_slide_before_a_moving_photo",
)


def rust_counts(stdout):
    # Publish only counts; the underlying tools can also print local paths and fixtures.
    rust = re.findall(r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;", stdout, re.M)
    if rust:
        return tuple(sum(map(int, column)) for column in zip(*rust))


def test_counts(stdout, stderr):
    if counts := rust_counts(stdout):
        passed, failed, ignored = counts
        return f"成功 {passed} 件、失敗 {failed} 件、スキップ {ignored} 件"
    if match := re.search(r"^Ran (\d+) tests? in [\d.]+s$", stderr, re.M):
        return f"テスト {match[1]} 件"
    if match := re.search(r"^(\d+) fixtures across (\d+) operations passed$", stdout, re.M):
        return f"{match[2]} 操作・{match[1]} 例"
    if match := re.search(r"^protocol_fixtures=(\d+)$", stdout, re.M):
        return f"通信例 {match[1]} 件"
    return ""


class Checks:
    def __init__(self, timeout, hosted=False):
        self.timeout = timeout
        self.failures = []
        self.hosted = hosted
        self.details = []
        self.rust_totals = [0, 0, 0]

    def summary(self, line):
        if self.hosted and (path := os.environ.get("GITHUB_STEP_SUMMARY")):
            with Path(path).open("a", encoding="utf-8") as report:
                report.write(line + "\n")

    def step(self, label, argv, cwd=REPO, environment=None, expected_lines=()):
        print(f"{label} ...", flush=True)
        started = time.monotonic()
        counts = ""
        try:
            result = run(argv, cwd, timeout=self.timeout,
                         environment={"PYTHONOPTIMIZE": None, **(environment or {})})
            missing = set(expected_lines).difference(result.stdout.splitlines())
            counts = test_counts(result.stdout, result.stderr)
            if totals := rust_counts(result.stdout):
                self.rust_totals = [a + b for a, b in zip(self.rust_totals, totals)]
            elif counts:
                self.details.append(counts)
            passed = result.returncode == 0 and not missing
            if missing:
                print("確認できなかったテスト結果: " + ", ".join(sorted(missing)), file=sys.stderr)
            if not passed:
                if self.hosted:
                    # Build messages, protocol exceptions and Python tracebacks can contain paths.
                    print(f"{Path(argv[0]).name} の終了コードは {result.returncode}", file=sys.stderr)
                    for name in re.findall(r"^test ([\w:]+) \.\.\. FAILED$", result.stdout, re.M):
                        print(f"失敗したテスト: {name}", file=sys.stderr)
                else:
                    print(result.stdout, end="", flush=True)
                    print(result.stderr, end="", file=sys.stderr, flush=True)
        except (AuditError, OSError) as error:
            print(type(error).__name__ if self.hosted else error, file=sys.stderr)
            passed = False
        status = "成功" if passed else "失敗"
        detail = f"（{counts}）" if counts else ""
        print(f"{label}　{status}{detail}", flush=True)
        self.summary(f"- {label} — **{status}**{detail} · {time.monotonic() - started:.1f} 秒")
        if not passed:
            self.failures.append(label)
        return passed


def protocol_coverage(report):
    # Cobertura repeats a source line for nested types/methods. Count each line only once.
    lines = {}
    for package in ET.parse(report).findall("packages/package"):
        if package.get("name") not in ("Looment.Desktop", "Looment.Desktop.dll"):
            continue
        for item in package.findall("classes/class"):
            if PureWindowsPath(item.attrib["filename"]).name != "Protocol.cs":
                continue
            for entry in item.findall("lines/line"):
                number, hits = int(entry.attrib["number"]), int(entry.attrib["hits"])
                if number < 1 or hits < 0:
                    raise AuditError("Invalid Protocol.cs line counts")
                lines[number] = lines.get(number, False) or hits > 0
    if not lines or not any(lines.values()):
        raise AuditError("No executed Protocol.cs lines in WPF coverage")
    return sum(lines.values()), len(lines)


def check_wpf(checks, jobs, protocol_only=False, coverage=None):
    project = str(WPF_TESTS)
    if not checks.step("WPF の依存関係をロックファイルから復元", ["dotnet", "restore", project, "--locked-mode",
                       "--configfile", str(REPO / "tools/dev/NuGet.offline.config"), "-p:NuGetAudit=false"]):
        return
    with tempfile.TemporaryDirectory(prefix="looment-wpf-") as output:
        if not checks.step("WPF アプリと受入テストのビルド", ["dotnet", "build", project, "-c", "Release",
                           "--no-restore", "--output", output, f"-maxcpucount:{jobs}"]):
            return
        executable = str(Path(output) / "Looment.Desktop.Tests.exe")
        if protocol_only:
            command = [executable, "--protocol"]
            report = Path(output) / "coverage.xml"
            if coverage:
                command = [str(coverage), "collect", "-f", "cobertura", "-o", str(report), *command]
            if checks.step("WPF の JSON Lines 通信例と改行境界の検査", command,
                           expected_lines=["protocol_framing=passed"]) and coverage:
                try:
                    covered, total = protocol_coverage(report)
                except (AuditError, ET.ParseError, OSError, KeyError, ValueError):
                    checks.failures.append("WPF 通信コードの行カバレッジ")
                    message = "WPF 通信コードの行カバレッジを集計できませんでした。Protocol.cs の行数を確認してください。"
                else:
                    message = (f"WPF 通信コードの行カバレッジは **{100 * covered / total:.2f}%** です。"
                               f"JSON Lines の通信例と改行境界のテストで、`desktop/windows/Protocol.cs` の"
                               f"計測対象 {total} 行のうち {covered} 行を実行しました。")
                print(message)
                checks.summary(f"\n{message}")
            return
        checks.step("WPF の標準画面", [executable])
        checks.step("WPF の初回ガイド", [executable, "--welcome-guide"])
        checks.step("WPF のかんたんモード", [executable, "--simple-mode"])
        checks.step("WPF のバージョン情報画面", [executable, "--about"])


def local_app_data():
    # Resolve FOLDERID_LocalAppData with the same API as the native catalog.
    folder = uuid.UUID("f1b32785-6fba-4fcf-9d55-7b8e7f157091").bytes_le
    path = ctypes.c_wchar_p()
    ctypes.OleDLL("shell32").SHGetKnownFolderPath(folder, 0, None, ctypes.byref(path))
    try:
        return Path(path.value)
    finally:
        ctypes.windll.ole32.CoTaskMemFree(path)


def host_acceptance(checks, cargo, flags, encoder=None):
    personal = encoder is not None
    mode = "通常構成の" if personal else "合成テスト用"
    namespace = str(uuid.uuid4())
    build_env = {key: None for key in ("LOOMENT_PERSONAL_TEST_NAMESPACE", "LOOMENT_SYNTHETIC_TEST_NAMESPACE",
                                       "LOOMENT_SYNTHETIC_TEST_WIDE", "LOOMENT_LOCAL_SOURCE_TEST_SCOPE_JSON")}
    build_env["LOOMENT_PERSONAL_TEST_NAMESPACE" if personal else "LOOMENT_SYNTHETIC_TEST_NAMESPACE"] = namespace
    with tempfile.TemporaryDirectory(prefix="looment-pr-") as temporary:
        stage = Path(temporary)
        # Install both fixed-name executables into this run's private directory.
        # Cargo can reuse compiled dependencies even when two PR checks overlap.
        cache = Path(os.environ.get("CARGO_TARGET_DIR", REPO / "out/pr-check/cargo")).resolve()
        install = [*cargo, "install", *flags, "--root", str(stage), "--target-dir", str(cache)]
        if not personal:
            install.append("--debug")
        worker = [*install, "--path", "crates/catalog", "--bin", "looment-media-worker"]
        host = [*install, "--path", "crates/desktop-host", "--bin", "looment-desktop-host"]
        if not personal:
            host += ["--features", "synthetic-test"]
        if not checks.step(f"{mode}ワーカーのビルド", worker, environment=build_env):
            return
        if not checks.step(f"{mode}ホストのビルド", host, environment=build_env):
            return

        executable = stage / "bin/looment-desktop-host.exe"
        script = "windows_personal_local.py" if personal else "windows_host.py"
        command = [sys.executable, "-B", str(HOST / "tests" / script),
                   "--host", str(executable), "--namespace", namespace]
        if personal:
            bundled = executable.parent / "encoder"
            bundled.mkdir()
            ledger = json.loads((REPO / "tools/encoder/binary-sha256-bgm.json").read_text(encoding="utf-8"))
            for name, digest in ledger.items():
                shutil.copyfile(encoder / name, bundled / name)
                if sha256(bundled / name) != digest:
                    raise AuditError(f"Bundled encoder hash mismatch: {name}")
            command.extend(["--scratch", str(stage / "fixtures")])
        # The host creates its per-run directories on first launch.
        prefixes = ("LoomentPersonalTestCatalog", "LoomentPersonalTestDesktop") if personal else (
            "LoomentCatalogSandbox", "LoomentDesktopDemo")
        local = local_app_data()
        directories = [local / f"{prefix}-{namespace}" for prefix in prefixes]
        if any(directory.exists() for directory in directories):
            raise AuditError("The generated test namespace is already in use")
        try:
            checks.step(f"{mode}ホストとワーカーの結合テスト", command, environment={"LOCALAPPDATA": str(local)})
        finally:
            for directory in directories:
                if directory.exists():
                    shutil.rmtree(directory)


def check_media(checks, cargo, flags, encoder):
    checks.step("合成素材による MP4 書き出しテスト", [*cargo, "test", *flags, "--release",
                "--manifest-path", "crates/renderer/Cargo.toml", "streaming_acceptance",
                "--", "--ignored", "--test-threads=1", "--format=pretty", "--color=never"],
                environment={"LOOMENT_ENCODER_DIRECTORY": str(encoder)},
                expected_lines=[f"test tests::streaming_acceptance::{name} ... ok" for name in MEDIA_TESTS])
    host_acceptance(checks, cargo, flags, encoder)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", action="append", default=[], help="Limit Rust checks to this manifest")
    parser.add_argument("--dotnet-project", action="append", default=[])
    parser.add_argument("--encoder-directory", type=Path, help="Also test bundled BGM, video and zoom MP4 exports")
    parser.add_argument("--target", choices=sorted(TARGETS), default="x86_64-pc-windows-gnu")
    parser.add_argument("--toolchain", help="Explicit cached Rust toolchain name")
    parser.add_argument("--jobs", type=int, choices=range(1, 9), default=2)
    parser.add_argument("--step-timeout", type=int, default=180)
    parser.add_argument("--ci-suite", choices=("desktop", "rust", "host", "media"),
                        help="Run one noninteractive Windows CI suite")
    parser.add_argument("--dotnet-coverage", type=Path, help="Collect desktop Protocol.cs line coverage")
    args = parser.parse_args(argv)
    if not 30 <= args.step_timeout <= 900:
        parser.error("--step-timeout must be between 30 and 900 seconds")
    if args.ci_suite and (args.manifest or args.dotnet_project):
        parser.error("CI suites select their own projects")
    if args.ci_suite and (args.ci_suite == "media") != bool(args.encoder_directory):
        parser.error("use --encoder-directory with the media CI suite")
    if args.dotnet_coverage and args.ci_suite != "desktop":
        parser.error("--dotnet-coverage requires --ci-suite desktop")
    checks = Checks(args.step_timeout, hosted=bool(args.ci_suite and os.environ.get("GITHUB_ACTIONS") == "true"))
    if args.ci_suite in (None, "desktop"):
        checks.step("リリースツールの単体テスト", [sys.executable, "-B", "-m", "unittest", "discover",
                    "-s", "tools/release", "-p", "test_*.py"])
        checks.step("JSON Lines v1 の通信例の検査", [sys.executable, "-B", "desktop/protocol/check.py"])

    try:
        projects = [source_manifest(REPO, value, ".csproj") for value in args.dotnet_project]
        if args.ci_suite == "desktop":
            check_wpf(checks, args.jobs, protocol_only=True, coverage=args.dotnet_coverage)
            return int(bool(checks.failures))
        if not args.ci_suite and (not args.manifest or WPF in projects or WPF_TESTS in projects):
            check_wpf(checks, args.jobs)
        for project in projects:
            if project not in (WPF, WPF_TESTS):
                checks.step(f"{project.name} のビルド", ["dotnet", "build", str(project), "-c", "Release",
                            "--no-restore", f"-maxcpucount:{args.jobs}"], project.parent)

        toolchain = [f"+{args.toolchain}"] if args.toolchain else []
        cargo = ["cargo", *toolchain]
        rustc = run(["rustc", *toolchain, "-vV"], REPO, timeout=30)
        host = next((line.removeprefix("host: ") for line in rustc.stdout.splitlines()
                     if line.startswith("host: ")), None)
        if rustc.returncode or not host:
            raise AuditError("Could not identify the Rust host")
        target = [] if host == args.target else ["--target", args.target]
        flags = ["--locked", "--offline", *target, "--jobs", str(args.jobs)]
        manifests = ([source_manifest(REPO, value, "Cargo.toml") for value in args.manifest]
                     if args.manifest else sorted(REPO.glob("crates/*/Cargo.toml")))
        if args.ci_suite:
            if args.ci_suite in ("host", "media"):
                manifests = [REPO / "crates/catalog/Cargo.toml", HOST / "Cargo.toml"]
                if args.ci_suite == "media":
                    manifests.append(REPO / "crates/renderer/Cargo.toml")
            for manifest in manifests:
                if not checks.step(f"{manifest.parent.name} の固定依存関係の取得", [*cargo, "fetch", "--locked",
                                   "--target", args.target, "--manifest-path", str(manifest)]):
                    return 1
        if args.ci_suite in ("host", "media"):
            if args.ci_suite == "host":
                host_acceptance(checks, cargo, flags)
            else:
                check_media(checks, cargo, flags, args.encoder_directory.resolve(strict=True))
            return int(bool(checks.failures))
        for manifest in manifests:
            name = manifest.relative_to(REPO).as_posix()
            select = ["--manifest-path", str(manifest)]
            checks.step(f"{name} の整形チェック", [*cargo, "fmt", "--check", *select], manifest.parent)
            for command, label in (("test", "テスト"), ("build", "ビルド")):
                test_flags = ["--", "--test-threads=1"] if args.ci_suite == "rust" and command == "test" else []
                checks.step(f"{name} の{label}", [*cargo, command, *flags, *select, *test_flags], manifest.parent)
        if not args.ci_suite and HOST / "Cargo.toml" in manifests:
            host_acceptance(checks, cargo, flags)
        if args.encoder_directory:
            check_media(checks, cargo, flags, args.encoder_directory.resolve(strict=True))
    except (AuditError, OSError) as error:
        message = f"検査を中断しました（{type(error).__name__ if checks.hosted else error}）。"
        print(message, file=sys.stderr)
        checks.summary(message)
        return 1
    finally:
        if checks.hosted and args.ci_suite in ("desktop", "rust", "host") and (output := os.getenv("GITHUB_OUTPUT")):
            details = checks.details
            if args.ci_suite == "rust" and any(checks.rust_totals):
                passed, failed, skipped = checks.rust_totals
                details = [f"成功 {passed} 件・失敗 {failed} 件・スキップ {skipped} 件"]
            if checks.failures:
                details = ["失敗工程 " + "、".join(checks.failures), *details]
            with Path(output).open("a", encoding="utf-8") as report:
                print(f"{args.ci_suite}={' / '.join(details)}", file=report)
    if checks.failures:
        print("失敗した検査: " + "、".join(checks.failures), file=sys.stderr)
    return int(bool(checks.failures))


if __name__ == "__main__":
    sys.exit(main())
