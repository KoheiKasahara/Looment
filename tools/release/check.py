"""Run bounded local checks for a normal PR, using dependencies already cached."""

from __future__ import annotations

import argparse
import sys

from collect import REPO, TARGETS, source_manifest
from inventory import AuditError, run


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", action="append", default=[])
    parser.add_argument("--dotnet-project", action="append", default=[])
    parser.add_argument("--target", choices=sorted(TARGETS), default="x86_64-pc-windows-gnu")
    parser.add_argument("--toolchain", help="Explicit cached Rust toolchain name")
    parser.add_argument("--jobs", type=int, choices=range(1, 9), default=2)
    parser.add_argument("--step-timeout", type=int, default=180)
    args = parser.parse_args()
    if not 30 <= args.step_timeout <= 900:
        parser.error("--step-timeout must be between 30 and 900 seconds")

    cargo = ["cargo"] + ([f"+{args.toolchain}"] if args.toolchain else [])
    steps = [("release tool tests", [sys.executable, "-m", "unittest", "discover",
                                     "-s", "tools/release", "-p", "test_*.py"], REPO)]
    try:
        rustc = run(["rustc", *cargo[1:], "-vV"], REPO, timeout=30)
        host = next((line.removeprefix("host: ") for line in rustc.stdout.splitlines()
                     if line.startswith("host: ")), None)
        if rustc.returncode or not host:
            raise AuditError("Could not identify the Rust host")
        # An explicit --target separates host build scripts from target RUSTFLAGS.
        # Keep the native build on one toolchain/linker configuration.
        target = [] if host == args.target else ["--target", args.target]
        manifests = (
            [source_manifest(REPO, value, "Cargo.toml") for value in args.manifest]
            if args.manifest else sorted(REPO.glob("crates/*/Cargo.toml"))
        )
        for manifest in manifests:
            name = manifest.relative_to(REPO).as_posix()
            select = ["--manifest-path", str(manifest)]
            steps.append((f"{name} fmt", [*cargo, "fmt", "--check", *select], manifest.parent))
            for command in ("test", "build"):
                steps.append((
                    f"{name} {command}",
                    [*cargo, command, "--locked", "--offline", *target,
                     "--jobs", str(args.jobs), *select],
                    manifest.parent,
                ))

        for value in args.dotnet_project:
            project = source_manifest(REPO, value, ".csproj")
            steps.append((
                f"{project.relative_to(REPO).as_posix()} build",
                ["dotnet", "build", str(project), "--configuration", "Release",
                 "--no-restore", f"-maxcpucount:{args.jobs}"],
                project.parent,
            ))
        for label, argv, cwd in steps:
            status = run(argv, cwd, timeout=args.step_timeout)
            print(f"{label}: {'ok' if status.returncode == 0 else 'failed'}", flush=True)
            if status.returncode:
                if status.stdout:
                    print(status.stdout, end="")
                if status.stderr:
                    print(status.stderr, end="", file=sys.stderr)
                return 1
    except (AuditError, OSError) as error:
        message = str(error) if isinstance(error, AuditError) else type(error).__name__
        print(f"Local checks stopped: {message}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
