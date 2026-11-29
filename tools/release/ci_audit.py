"""Report public dependency identifiers in CI. Exit 1 for incomplete scans, 2 for findings/review."""

import argparse
import json
import os
import re
import sys
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen
from xml.etree import ElementTree

from collect import REPO, cargo_advisories
from inventory import AuditError, Inventory, run
from native import FFMPEG_COMMIT, FFMPEG_VERSION, ffmpeg_inventory


WPF = REPO / "desktop/windows"
DEPENDENCY_INPUTS = {
    "rust": ["crates/*/Cargo.toml", "crates/*/Cargo.lock", "crates/*/rust-toolchain.toml", ".cargo", "rust-toolchain.toml"],
    "nuget": ["desktop/windows/*.csproj", "desktop/windows/*packages.lock.json", "NuGet.Config",
              "tools/dev/NuGet.offline.config", "Directory.Packages.props", "Directory.Build.props", "global.json"],
    "runtime": ["desktop/windows/Looment.Desktop.csproj", "Directory.Build.props", "global.json"],
    "ffmpeg": ["tools/encoder", "tools/release/Package.ps1", "tools/dev/Build.ps1"],
}


def report(line):
    print(line, flush=True)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as stream:
            print(line, file=stream)


def scopes():
    selected = set()
    event = os.environ["GITHUB_EVENT_NAME"]
    if event == "pull_request":
        # Actions checks out the proposed merge. Its first parent is the exact PR base.
        audit_inputs = [".github/workflows/audit.yml", "tools/release/ci_audit.py",
                        "tools/release/collect.py", "tools/release/native.py", "tools/release/inventory.py"]
        for scope, paths in DEPENDENCY_INPUTS.items():
            diff = run(["git", "diff", "--quiet", "--no-ext-diff", "HEAD^1", "HEAD", "--",
                        *audit_inputs, *paths], REPO)
            if diff.returncode not in (0, 1):
                raise AuditError("Could not compare the proposed merge with its first parent")
            if diff.returncode:
                selected.add(scope)
    elif event in ("schedule", "workflow_dispatch"):
        selected.update(DEPENDENCY_INPUTS)
    else:
        raise AuditError("Unknown audit event")
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
        for scope in DEPENDENCY_INPUTS:
            print(f"{scope}={str(scope in selected).lower()}", file=output)
    if selected:
        report("- Scanning " + ", ".join(sorted(selected)))
    else:
        report("- No changes to audited dependency inputs in this PR.")
    return 0


def rust(args):
    if not args.cargo_audit or not args.db:
        raise AuditError("Supply the verified cargo-audit executable and fresh RustSec database")
    incomplete = False
    findings = False
    projects = ["desktop-host", "catalog"]
    if os.environ.get("GITHUB_EVENT_NAME") == "pull_request":
        # CI also executes the dependencies locked by the individual test crates.
        diff = run(["git", "diff", "--name-only", "-z", "--diff-filter=ACMRT", "HEAD^1", "HEAD",
                    "--", "crates/*/Cargo.lock"], REPO)
        if diff.returncode:
            raise AuditError("Could not select changed Rust lockfiles")
        changed = set(diff.stdout.split("\0"))
        for lock in sorted(REPO.glob("crates/*/Cargo.lock")):
            if lock.relative_to(REPO).as_posix() in changed and lock.parent.name not in projects:
                projects.append(lock.parent.name)
    for project in projects:
        manifest = REPO / "crates" / project / "Cargo.toml"
        scan = cargo_advisories(args.cargo_audit.resolve(), args.db.resolve(), manifest, REPO)
        report(f"- `crates/{project}/Cargo.lock` (whole lock, RustSec `{scan['rustsec_commit'][:12]}`) - {scan['status']}")
        for item in scan.get("vulnerabilities", []):
            advisory = item["id"]
            report(f"  - {item['package']} {item['version']} - [{advisory}](https://rustsec.org/advisories/{advisory}.html)")
        for warning in scan.get("warnings", []):
            report(f"  - {warning['kind']} - {warning['package']} {warning['id'] or ''}")
        incomplete |= scan["status"] == "failed"
        findings |= scan["status"] == "findings"
    return 1 if incomplete else 2 if findings else 0


def read_json(url, body=None):
    data = json.dumps(body).encode("utf-8") if body is not None else None
    request = Request(url, data=data, headers={"Content-Type": "application/json"})
    with urlopen(request, timeout=30) as response:
        return json.load(response)


def osv(label, query):
    # querybatch returns just advisory IDs. A query can continue on a second page.
    found = set()
    while True:
        response = read_json("https://api.osv.dev/v1/querybatch", {"queries": [query]})
        page, = response["results"]
        found.update(item["id"] for item in page.get("vulns", []))
        if not page.get("next_page_token"):
            break
        query = {**query, "page_token": page["next_page_token"]}
    report(f"- {label} - {len(found)} OSV matches")
    for advisory in sorted(found):
        report(f"  - [{advisory}](https://osv.dev/vulnerability/{advisory})")
    return bool(found)


def nuget():
    packages = set()
    for lock in (WPF / "packages.lock.json", WPF / "tests/packages.lock.json"):
        dependencies = json.loads(lock.read_text(encoding="utf-8"))["dependencies"]
        locked = {(name, info["resolved"]) for framework in dependencies.values()
                  for name, info in framework.items() if info["type"].lower() != "project"}
        report(f"- `{lock.relative_to(REPO).as_posix()}` - {len(locked)} external package versions")
        packages.update(locked)
    findings = False
    for name, version in sorted(packages):
        findings |= osv(f"NuGet {name} {version}", {"package": {"ecosystem": "NuGet", "name": name}, "version": version})
    return 2 if findings else 0


def runtime():
    project = ElementTree.parse(WPF / "Looment.Desktop.csproj")
    minimum = project.findtext(".//RuntimeFrameworkVersion", "")
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", minimum) or project.findtext(".//RollForward") != "LatestPatch":
        raise AuditError("Review the WPF runtime version and roll-forward policy")
    series = minimum.rsplit(".", 1)[0]
    url = f"https://builds.dotnet.microsoft.com/dotnet/release-metadata/{series}/releases.json"
    releases = read_json(url)["releases"]
    review = False
    for key, label in (("runtime", ".NET Core"), ("windowsdesktop", "Windows Desktop")):
        published = {}
        for release in releases:
            version = (release.get(key) or {}).get("version", "")
            if re.fullmatch(re.escape(series) + r"\.[0-9]+", version):
                published[version] = release["security"] or published.get(version, False)
        if minimum not in published:
            raise AuditError(f"The configured minimum was not found for {label}")
        newer = [v for v, security in published.items()
                 if security and int(v.split(".")[-1]) > int(minimum.split(".")[-1])]
        report(f"- {label} x64, minimum {minimum}, LatestPatch - {len(newer)} newer security releases"
               f" in [Microsoft's channel metadata]({url})")
        if newer:
            report(f"  - Review Windows x64 applicability for {', '.join(newer)}. The security flag covers the entire release.")
            review = True
    return 2 if review else 0


def ffmpeg_files(args):
    if not args.encoder_directory or not args.source_archive:
        raise AuditError("Supply the BGM encoder directory and official source archive")
    inventory = Inventory("candidate")
    evidence = ffmpeg_inventory(REPO, inventory, args.encoder_directory.absolute(), args.source_archive.absolute())
    binaries = evidence["verified_local_files"]
    if evidence["profile"] != "BGM" or len(binaries) != 8:
        raise AuditError("The release requires the eight registered BGM binaries")
    if set(binaries) != {path.name for path in args.encoder_directory.iterdir()}:
        raise AuditError("The encoder directory contains unregistered entries")
    if any(row.get("pe", {}).get("machine") != "0x8664" for row in binaries.values()):
        raise AuditError("Could not verify x64 PE headers and imports for every encoder binary")
    report(f"- FFmpeg {evidence['version']} BGM - 8 SHA-256 matches, 8 x64 PE import tables checked.")
    report(f"- Source archive SHA-256 `{evidence['source_archive_sha256']}` for registered commit "
           f"`{evidence['source_commit']}`. Verified COPYING.LGPLv2.1, LICENSE.md and CREDITS.")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scope", choices=("scopes", "ffmpeg-files", *DEPENDENCY_INPUTS))
    parser.add_argument("--cargo-audit", type=Path)
    parser.add_argument("--db", type=Path)
    parser.add_argument("--encoder-directory", type=Path)
    parser.add_argument("--source-archive", type=Path)
    args = parser.parse_args()
    report(f"### Dependency audit - {args.scope}")
    report("")
    try:
        if args.scope == "scopes":
            return scopes()
        if args.scope == "ffmpeg-files":
            return ffmpeg_files(args)
        if args.scope == "rust":
            return rust(args)
        if args.scope == "nuget":
            return nuget()
        if args.scope == "runtime":
            return runtime()
        report("- [FFmpeg upstream security notices](https://ffmpeg.org/security.html) and the enabled BGM codecs require release review.")
        return 2 if osv(f"FFmpeg {FFMPEG_VERSION} source `{FFMPEG_COMMIT}`", {"commit": FFMPEG_COMMIT}) else 0
    except HTTPError as error:
        reason = f"advisory service HTTP {error.code}"
        error.close()
    except (URLError, TimeoutError):
        reason = "advisory service unavailable or timed out"
    except AuditError as error:
        reason = str(error)
    except (KeyError, ValueError, TypeError, OSError, ElementTree.ParseError) as error:
        reason = f"invalid or unreadable input/response ({type(error).__name__})"
    report(f"- Audit incomplete - {reason}. Check inputs or rerun the job.")
    return 1


if __name__ == "__main__":
    sys.exit(main())
