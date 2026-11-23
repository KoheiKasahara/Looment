"""Build local, scoped Momentia release evidence. No files are packaged or uploaded."""

from __future__ import annotations

import argparse
import json
import shutil
import sys
from datetime import datetime, timezone
from pathlib import Path

from inventory import AuditError, Inventory, checked, local_directory, npm_inventory, run, rust_inventory, sha256, write_json
from native import (
    artifact_inventory, dotnet_inventory, ffmpeg_inventory, gnu_link_evidence,
    record_rust_native_notices, sqlite_inventory,
)


REPO = Path(__file__).resolve().parents[2]
POC_CARGO = ("pocs/catalog", "pocs/images", "pocs/selection", "pocs/webview/src-tauri")
TARGETS = {"x86_64-pc-windows-gnu", "x86_64-pc-windows-msvc"}


def source_manifest(root, value, expected):
    path = checked(root, value)
    if expected.startswith("."):
        valid = path.suffix == expected
    else:
        valid = path.name == expected
    if not valid:
        raise AuditError("Unexpected project manifest type")
    return path


def command_version(command, root):
    result = run([*command, "--version"], root, timeout=20)
    if result.returncode != 0:
        raise AuditError(f"Could not read {Path(command[0]).name} version")
    return result.stdout.splitlines()[0].strip()


def cargo_advisories(tool, db, manifest, root):
    context = manifest.relative_to(root).as_posix()
    if not tool:
        return {"scope": "whole-lock", "project": context, "status": "not_requested"}
    if not db:
        raise AuditError("Supply --advisory-db with --cargo-audit")
    revision = run(["git", "-C", str(db), "rev-parse", "HEAD"], root, timeout=20)
    if revision.returncode != 0:
        raise AuditError("The RustSec DB must be a local Git checkout")
    result = run([str(tool), "audit", "--json", "--no-fetch", "--no-yanked", "--file",
                  str(manifest.with_name("Cargo.lock")), "--db", str(db)], manifest.parent)
    row = {"scope": "whole-lock", "project": context, "exit_code": result.returncode,
           "rustsec_commit": revision.stdout.strip(), "yanked_status": "not_checked_offline", "status": "failed"}
    try:
        response = json.loads(result.stdout)
        vulnerabilities = response["vulnerabilities"]["list"]
    except (ValueError, KeyError, TypeError):
        return row
    warnings = response.get("warnings", {})
    row["vulnerabilities"] = [
        {"id": issue["advisory"]["id"], "package": issue["package"]["name"],
         "version": issue["package"]["version"]}
        for issue in vulnerabilities
    ]
    row["warnings"] = [
        {"kind": kind, "id": (issue.get("advisory") or {}).get("id"),
         "package": (issue.get("package") or {}).get("name")}
        for kind, issues in warnings.items() for issue in issues
    ]
    row["status"] = ("findings" if row["vulnerabilities"] else
                     ("warnings" if row["warnings"] else "clear"))
    if result.returncode and not row["vulnerabilities"] and not row["warnings"]:
        row["status"] = "failed"
    return row


def deny_advisories(tool, manifest, root, target, toolchain):
    context = manifest.relative_to(root).as_posix()
    if not tool:
        return {"scope": "target-without-dev", "project": context, "status": "not_requested"}
    environment = {"RUSTUP_TOOLCHAIN": toolchain} if toolchain else None
    result = run([str(tool), "--format", "json", "--frozen", "--target", target, "--exclude-dev",
                  "--manifest-path", str(manifest), "check", "--show-stats", "advisories"],
                 manifest.parent, environment=environment)
    summary = []
    for line in result.stderr.splitlines():
        try:
            message = json.loads(line)
        except ValueError:
            continue
        fields = message.get("fields", {})
        if message.get("type") == "diagnostic":
            summary.append({"severity": fields.get("severity"), "code": fields.get("code")})
    return {
        "project": context, "scope": "target-without-dev", "target": target,
        "exit_code": result.returncode, "diagnostics": summary,
        "status": ("failed_or_findings" if result.returncode else ("warnings" if summary else "clear")),
    }


def npm_advisories(lock, online):
    row = {"scope": "webview-poc-lock", "status": "not_requested"}
    if not online:
        return row
    launcher = shutil.which("npm.cmd")
    node = shutil.which("node")
    if not launcher or not node:
        return {**row, "status": "tool_unavailable"}
    cli = Path(launcher).parent / "node_modules" / "npm" / "bin" / "npm-cli.js"
    if not cli.is_file():
        return {**row, "status": "tool_unavailable"}
    result = run([node, str(cli), "audit", "--json"], lock.parent, timeout=90)
    row.update({"exit_code": result.returncode, "status": "failed"})
    try:
        counts = json.loads(result.stdout)["metadata"]["vulnerabilities"]
    except (ValueError, KeyError, TypeError):
        return row
    row["counts"] = counts
    row["status"] = "findings" if counts["total"] else ("failed" if result.returncode else "clear")
    return row


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", choices=sorted(TARGETS), default="x86_64-pc-windows-gnu")
    parser.add_argument("--toolchain", help="Optional rustup toolchain, e.g. 1.100.0-x86_64-pc-windows-gnu")
    parser.add_argument("--manifest", action="append", default=[], help="Candidate Cargo.toml below the repo")
    parser.add_argument("--dotnet-project", action="append", default=[], help="Candidate .csproj below the repo")
    parser.add_argument("--dotnet-runtime", type=Path, help="Verified task-local dotnet.exe for runtime observation")
    parser.add_argument("--include-pocs", action="store_true")
    parser.add_argument("--cargo-audit", type=Path)
    parser.add_argument("--advisory-db", type=Path)
    parser.add_argument("--cargo-deny", type=Path)
    parser.add_argument("--npm-online-audit", action="store_true", help="Send public PoC package/version metadata to npm")
    parser.add_argument("--encoder-dir", type=Path, help="Local external P0-B suite to compare with versioned hashes")
    parser.add_argument("--encoder-nm", type=Path, help="Local GNU nm to inspect the existing P0-B debug siblings")
    parser.add_argument("--ffmpeg-source-archive", type=Path, help="Exact upstream ffmpeg 9.1 tar.xz")
    parser.add_argument("--artifact-dir", type=Path, help="Explicit candidate staging folder")
    parser.add_argument("--artifact-manifest", type=Path, help="Explicit artifact membership and provenance JSON")
    parser.add_argument("--gnu-link-map", type=Path, action="append", default=[],
                        help="Build.ps1 -LinkMaps GNU native link receipt; repeat per executable")
    parser.add_argument("--gnu-notice-dir", type=Path, help="Local pinned Rust 1.100.0 GNU runtime notices")
    parser.add_argument("--report", default=datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ"))
    args = parser.parse_args()
    if bool(args.artifact_dir) != bool(args.artifact_manifest):
        parser.error("--artifact-dir and --artifact-manifest must be supplied together")
    if args.gnu_link_map and (not args.artifact_dir or args.target != "x86_64-pc-windows-gnu"):
        parser.error("--gnu-link-map requires the matching GNU artifact stage")
    if args.gnu_notice_dir and not args.gnu_link_map:
        parser.error("--gnu-notice-dir requires --gnu-link-map evidence")
    if args.encoder_nm and not args.encoder_dir:
        parser.error("--encoder-nm requires --encoder-dir")
    if args.npm_online_audit and not args.include_pocs:
        parser.error("--npm-online-audit applies only with --include-pocs")
    if not args.report or len(args.report) > 80 or any(c not in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_" for c in args.report):
        parser.error("--report must be a short ASCII name")
    return args


def collect(root, output, args):
    cargo = ["cargo"] + ([f"+{args.toolchain}"] if args.toolchain else [])
    revision = run(["git", "rev-parse", "HEAD"], root, timeout=20)
    if revision.returncode != 0:
        raise AuditError("The evidence collector must run in a Git checkout")
    revision = revision.stdout.strip()
    dirty = run(["git", "status", "--porcelain", "--untracked-files=normal"], root, timeout=20)
    if dirty.returncode != 0:
        raise AuditError("Could not read the Git checkout state")
    metadata = {
        "status": "source_evidence_not_release_approval",
        "revision": revision, "working_tree_changes": bool(dirty.stdout.strip()),
        "target": args.target,
        "rustc": command_version(["rustc"] + cargo[1:], root),
        "cargo": command_version(cargo, root),
    }
    if args.cargo_audit:
        metadata["cargo_audit"] = command_version([str(args.cargo_audit)], root)
    if args.cargo_deny:
        metadata["cargo_deny"] = command_version([str(args.cargo_deny)], root)

    candidate = Inventory("candidate")
    pocs = Inventory("pocs")
    source = {
        "candidate": sorted({
            source_manifest(root, value, "Cargo.toml")
            for value in args.manifest
        } or set(root.glob("crates/*/Cargo.toml"))),
        "pocs": [source_manifest(root, path + "/Cargo.toml", "Cargo.toml") for path in POC_CARGO]
                if args.include_pocs else [],
    }
    rust_checks = []
    sqlite = []
    project_locks = []
    for inventory in (candidate, pocs):
        requests = []
        for manifest in source[inventory.label]:
            requests.extend(rust_inventory(inventory, root, manifest, cargo, args.target))
            project_locks.append({"path": manifest.with_name("Cargo.lock").relative_to(root).as_posix(),
                                  "sha256": sha256(manifest.with_name("Cargo.lock")),
                                  "scope": inventory.label})
            rust_checks.append({
                "lock_scan": cargo_advisories(args.cargo_audit, args.advisory_db, manifest, root),
                "target_scan": deny_advisories(args.cargo_deny, manifest, root, args.target, args.toolchain),
            })
        sqlite.extend(sqlite_inventory(inventory, requests))

    dotnet = "dotnet"
    if args.dotnet_runtime:
        if args.dotnet_runtime.name.casefold() != "dotnet.exe":
            raise AuditError("The task-local runtime host must be dotnet.exe")
        dotnet = str(checked(args.dotnet_runtime.absolute().parent, args.dotnet_runtime.name))
    metadata["candidate_dotnet"] = dotnet_inventory(
        candidate, root, [source_manifest(root, value, ".csproj") for value in args.dotnet_project], dotnet
    )
    lock = root / "pocs" / "webview" / "package-lock.json"
    if args.include_pocs:
        npm_inventory(pocs, root, lock)
        metadata["npm_lock_sha256"] = sha256(lock)
        metadata["poc_dotnet"] = dotnet_inventory(
            pocs, root, sorted((root / "pocs/native-preview").glob("*.csproj")), dotnet
        )
        metadata["npm_advisories"] = npm_advisories(lock, args.npm_online_audit)
    if args.include_pocs or args.encoder_dir or args.ffmpeg_source_archive:
        inventory = candidate if args.encoder_dir else pocs
        metadata["ffmpeg"] = ffmpeg_inventory(
            root, inventory, args.encoder_dir, args.ffmpeg_source_archive, args.encoder_nm
        )
    metadata["cargo_locks"] = project_locks
    metadata["rust_advisories"] = rust_checks
    metadata["sqlite"] = sqlite
    metadata["artifact"] = {"status": "not_supplied"}
    if args.artifact_dir:
        manifest_path = checked(args.artifact_manifest.parent, args.artifact_manifest.name)
        description = json.loads(manifest_path.read_text(encoding="utf-8"))
        metadata["artifact"] = artifact_inventory(args.artifact_dir.absolute(), description)
    if args.gnu_link_map:
        rustc = ["rustc"] + cargo[1:]
        result = run([*rustc, "--print", "sysroot"], root, timeout=20)
        if result.returncode or not result.stdout.strip():
            raise AuditError("Could not identify the selected Rust sysroot")
        rust_root = Path(result.stdout.strip())
        maps = gnu_link_evidence(args.gnu_link_map, metadata["artifact"], rust_root)
        metadata["artifact"]["gnu_link_maps"] = maps
        record_rust_native_notices(candidate, maps, rust_root, metadata["rustc"].split()[1], args.gnu_notice_dir)
    candidate.write(output, revision, args.target)
    if pocs.components:
        pocs.write(output, revision, args.target)
    write_json(output / "evidence.json", metadata)
    return metadata


def main():
    args = arguments()
    output = REPO / "tools" / "release" / "out" / args.report
    try:
        output.parent.mkdir(parents=True, exist_ok=True)
        local_directory(output.parent)
        output.mkdir(exist_ok=False)
        result = collect(REPO, output, args)
    except (AuditError, FileNotFoundError, KeyError, ValueError, OSError) as error:
        message = str(error) if isinstance(error, AuditError) else type(error).__name__
        print(f"Evidence failed: {message}", file=sys.stderr)
        return 1
    print(f"Evidence written to tools/release/out/{args.report}; release approval remains open.")
    checks = [
        scan["status"]
        for project in result["rust_advisories"] for scan in project.values()
    ]
    if "npm_advisories" in result:
        checks.append(result["npm_advisories"]["status"])
    return 2 if any(state in {"failed", "findings", "failed_or_findings", "tool_unavailable"} for state in checks) else 0


if __name__ == "__main__":
    sys.exit(main())
