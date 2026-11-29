"""Run bounded Windows PR checks with cached tools and generated test data."""

from __future__ import annotations

import argparse
import ctypes
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
import uuid

from collect import REPO, TARGETS, source_manifest
from inventory import AuditError, run, sha256


WPF = REPO / "desktop/windows/Looment.Desktop.csproj"
WPF_TESTS = WPF.parent / "tests/Looment.Desktop.Tests.csproj"
HOST = REPO / "crates/desktop-host"
MEDIA_TESTS = (
    "cuts_the_middle_of_an_imported_video_and_discards_its_audio",
    "zooms_and_pans_a_patterned_photo_in_the_published_movie",
    "repeats_joined_music_from_the_trimmed_start_in_the_published_audio",
)


class Checks:
    def __init__(self, timeout):
        self.timeout = timeout
        self.failures = []

    def step(self, label, argv, cwd=REPO, environment=None, expected_lines=()):
        print(f"{label} ...", flush=True)
        try:
            result = run(argv, cwd, timeout=self.timeout,
                         environment={"PYTHONOPTIMIZE": None, **(environment or {})})
            missing = set(expected_lines).difference(result.stdout.splitlines())
            if result.returncode == 0 and not missing:
                print(f"{label}: ok", flush=True)
                return True
            if missing:
                print("Missing test results: " + ", ".join(sorted(missing)), file=sys.stderr)
            print(result.stdout, end="", flush=True)
            print(result.stderr, end="", file=sys.stderr, flush=True)
        except (AuditError, OSError) as error:
            print(error, file=sys.stderr)
        print(f"{label}: failed", flush=True)
        self.failures.append(label)
        return False


def check_wpf(checks, jobs):
    project = str(WPF_TESTS)
    if not checks.step("WPF locked restore", ["dotnet", "restore", project, "--locked-mode",
                       "--configfile", str(REPO / "tools/dev/NuGet.offline.config"), "-p:NuGetAudit=false"]):
        return
    with tempfile.TemporaryDirectory(prefix="looment-wpf-") as output:
        if not checks.step("WPF acceptance build", ["dotnet", "build", project, "-c", "Release",
                           "--no-restore", "--output", output, f"-maxcpucount:{jobs}"]):
            return
        executable = str(Path(output) / "Looment.Desktop.Tests.exe")
        checks.step("WPF standard", [executable])
        checks.step("WPF welcome guide", [executable, "--welcome-guide"])
        checks.step("WPF simple mode", [executable, "--simple-mode"])
        checks.step("WPF about dialog", [executable, "--about"])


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
    mode = "personal" if personal else "synthetic"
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
        if not checks.step(f"{mode} worker build", worker, environment=build_env):
            return
        if not checks.step(f"{mode} host build", host, environment=build_env):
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
            checks.step(f"{mode} host integration", command, environment={"LOCALAPPDATA": str(local)})
        finally:
            for directory in directories:
                if directory.exists():
                    shutil.rmtree(directory)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", action="append", default=[], help="Limit Rust checks to this manifest")
    parser.add_argument("--dotnet-project", action="append", default=[])
    parser.add_argument("--encoder-directory", type=Path, help="Also test bundled BGM, video and zoom MP4 exports")
    parser.add_argument("--target", choices=sorted(TARGETS), default="x86_64-pc-windows-gnu")
    parser.add_argument("--toolchain", help="Explicit cached Rust toolchain name")
    parser.add_argument("--jobs", type=int, choices=range(1, 9), default=2)
    parser.add_argument("--step-timeout", type=int, default=180)
    args = parser.parse_args(argv)
    if not 30 <= args.step_timeout <= 900:
        parser.error("--step-timeout must be between 30 and 900 seconds")
    checks = Checks(args.step_timeout)
    checks.step("release tool tests", [sys.executable, "-B", "-m", "unittest", "discover",
                "-s", "tools/release", "-p", "test_*.py"])
    checks.step("protocol fixtures", [sys.executable, "-B", "desktop/protocol/check.py"])

    try:
        projects = [source_manifest(REPO, value, ".csproj") for value in args.dotnet_project]
        if not args.manifest or WPF in projects or WPF_TESTS in projects:
            check_wpf(checks, args.jobs)
        for project in projects:
            if project not in (WPF, WPF_TESTS):
                checks.step(f"{project.name} build", ["dotnet", "build", str(project), "-c", "Release",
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
        for manifest in manifests:
            name = manifest.relative_to(REPO).as_posix()
            select = ["--manifest-path", str(manifest)]
            checks.step(f"{name} fmt", [*cargo, "fmt", "--check", *select], manifest.parent)
            for command in ("test", "build"):
                checks.step(f"{name} {command}", [*cargo, command, *flags, *select], manifest.parent)
        if HOST / "Cargo.toml" in manifests:
            host_acceptance(checks, cargo, flags)
        if args.encoder_directory:
            encoder = args.encoder_directory.resolve(strict=True)
            checks.step("streaming MP4 acceptance", [*cargo, "test", *flags, "--release",
                        "--manifest-path", "crates/renderer/Cargo.toml", "streaming_acceptance",
                        "--", "--ignored", "--test-threads=1", "--format=pretty", "--color=never"],
                        environment={"LOOMENT_ENCODER_DIRECTORY": str(encoder)},
                        expected_lines=[f"test tests::streaming_acceptance::{name} ... ok" for name in MEDIA_TESTS])
            host_acceptance(checks, cargo, flags, encoder)
    except (AuditError, OSError) as error:
        print(f"Local checks stopped: {error}", file=sys.stderr)
        return 1
    if checks.failures:
        print("Failed checks: " + ", ".join(checks.failures), file=sys.stderr)
    return int(bool(checks.failures))


if __name__ == "__main__":
    sys.exit(main())
