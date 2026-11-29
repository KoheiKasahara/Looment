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
SCOPE_NAMES = {
    "scopes": "監査対象の選定",
    "rust": "Rust の依存クレート",
    "nuget": "NuGet パッケージ",
    "runtime": ".NET ランタイム",
    "ffmpeg": "FFmpeg の脆弱性",
    "ffmpeg-files": "FFmpeg の配布ファイルと対応ソース",
}
DEPENDENCY_INPUTS = {
    "rust": ["crates/*/Cargo.toml", "crates/*/Cargo.lock", "crates/*/rust-toolchain.toml", ".cargo", "rust-toolchain.toml"],
    "nuget": ["desktop/windows/*.csproj", "desktop/windows/*packages.lock.json", "NuGet.Config",
              "tools/dev/NuGet.offline.config", "Directory.Packages.props", "Directory.Build.props", "global.json"],
    "runtime": ["desktop/windows/Looment.Desktop.csproj", "Directory.Build.props", "global.json"],
    "ffmpeg": ["tools/encoder", "tools/release/Package.ps1", "tools/dev/Build.ps1"],
}


class AuditSummaryError(AuditError):
    """An audit error with a message for the Japanese job summary."""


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
                raise AuditSummaryError("PR のマージ結果とベースコミットを比較できませんでした")
            if diff.returncode:
                selected.add(scope)
    elif event in ("schedule", "workflow_dispatch"):
        selected.update(DEPENDENCY_INPUTS)
    else:
        raise AuditSummaryError("未対応の監査イベントです")
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
        for scope in DEPENDENCY_INPUTS:
            print(f"{scope}={str(scope in selected).lower()}", file=output)
    if selected:
        names = [SCOPE_NAMES[scope] for scope in DEPENDENCY_INPUTS if scope in selected]
        report(f"- 今回の監査対象は{'、'.join(names)}です。")
    else:
        report("- この PR には監査対象となる依存関係の変更がありません。")
    return 0


def rust(args):
    if not args.cargo_audit or not args.db:
        raise AuditSummaryError("検証済みの cargo-audit と最新の RustSec データベースを指定してください")
    incomplete = False
    findings = False
    projects = ["desktop-host", "catalog"]
    if os.environ.get("GITHUB_EVENT_NAME") == "pull_request":
        # CI also executes the dependencies locked by the individual test crates.
        diff = run(["git", "diff", "--name-only", "-z", "--diff-filter=ACMRT", "HEAD^1", "HEAD",
                    "--", "crates/*/Cargo.lock"], REPO)
        if diff.returncode:
            raise AuditSummaryError("変更された Cargo.lock を特定できませんでした")
        changed = set(diff.stdout.split("\0"))
        for lock in sorted(REPO.glob("crates/*/Cargo.lock")):
            if lock.relative_to(REPO).as_posix() in changed and lock.parent.name not in projects:
                projects.append(lock.parent.name)
    for project in projects:
        manifest = REPO / "crates" / project / "Cargo.toml"
        scan = cargo_advisories(args.cargo_audit.resolve(), args.db.resolve(), manifest, REPO)
        status = {"clear": "指摘なし", "warnings": "警告あり", "findings": "脆弱性の指摘あり", "failed": "監査未完了"}[scan["status"]]
        report(f"- `crates/{project}/Cargo.lock` の全依存を照合（RustSec `{scan['rustsec_commit'][:12]}`） — {status}")
        for item in scan.get("vulnerabilities", []):
            advisory = item["id"]
            report(f"  - {item['package']} {item['version']} - [{advisory}](https://rustsec.org/advisories/{advisory}.html)")
        for warning in scan.get("warnings", []):
            report(f"  - 警告（{warning['kind']}） {warning['package']} {warning['id'] or ''}")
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
    report(f"- {label} — OSV の該当情報 {len(found)} 件")
    for advisory in sorted(found):
        report(f"  - [{advisory}](https://osv.dev/vulnerability/{advisory})")
    return bool(found)


def nuget():
    packages = set()
    for lock in (WPF / "packages.lock.json", WPF / "tests/packages.lock.json"):
        dependencies = json.loads(lock.read_text(encoding="utf-8"))["dependencies"]
        locked = {(name, info["resolved"]) for framework in dependencies.values()
                  for name, info in framework.items() if info["type"].lower() != "project"}
        report(f"- `{lock.relative_to(REPO).as_posix()}` — 外部パッケージ {len(locked)} 件（名前とバージョンの組み合わせ）")
        packages.update(locked)
    findings = False
    for name, version in sorted(packages):
        findings |= osv(f"NuGet {name} {version}", {"package": {"ecosystem": "NuGet", "name": name}, "version": version})
    return 2 if findings else 0


def runtime():
    project = ElementTree.parse(WPF / "Looment.Desktop.csproj")
    minimum = project.findtext(".//RuntimeFrameworkVersion", "")
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", minimum) or project.findtext(".//RollForward") != "LatestPatch":
        raise AuditSummaryError("WPF のランタイムバージョンとロールフォワード設定を確認してください")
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
            raise AuditSummaryError(f"{label} の公開情報に設定済みの最低版 {minimum} が見つかりません")
        newer = [v for v, security in published.items()
                 if security and int(v.split(".")[-1]) > int(minimum.split(".")[-1])]
        report(f"- {label} x64（最低版 {minimum}、LatestPatch） — 最低版より新しいセキュリティ更新 {len(newer)} 件。"
               f"[Microsoft のリリース情報]({url})")
        if newer:
            report(f"  - 対象バージョン {', '.join(newer)}。セキュリティ更新の表示はリリース全体に適用されるため、"
                   "Windows x64 が対象か確認してください。")
            review = True
    return 2 if review else 0


def ffmpeg_files(args):
    if not args.encoder_directory or not args.source_archive:
        raise AuditSummaryError("BGM 構成のエンコーダーディレクトリと公式ソースアーカイブを指定してください")
    inventory = Inventory("candidate")
    evidence = ffmpeg_inventory(REPO, inventory, args.encoder_directory.absolute(), args.source_archive.absolute())
    binaries = evidence["verified_local_files"]
    if evidence["profile"] != "BGM" or len(binaries) != 8:
        raise AuditSummaryError("配布台帳に登録した BGM 構成の 8 ファイルが必要です")
    if set(binaries) != {path.name for path in args.encoder_directory.iterdir()}:
        raise AuditSummaryError("エンコーダーディレクトリに未登録の項目があります")
    if any(row.get("pe", {}).get("machine") != "0x8664" for row in binaries.values()):
        raise AuditSummaryError("一部のエンコーダーファイルで x64 PE ヘッダーとインポート表を検証できませんでした")
    report(f"- FFmpeg {evidence['version']} BGM 構成の 8 ファイルすべてで SHA-256 が一致し、x64 PE のインポート表も確認しました。")
    report(f"- 対応ソース（登録コミット `{evidence['source_commit']}`）の SHA-256 は `{evidence['source_archive_sha256']}` です。"
           "`COPYING.LGPLv2.1`、`LICENSE.md`、`CREDITS` を確認しました。")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scope", choices=("scopes", "ffmpeg-files", *DEPENDENCY_INPUTS))
    parser.add_argument("--cargo-audit", type=Path)
    parser.add_argument("--db", type=Path)
    parser.add_argument("--encoder-directory", type=Path)
    parser.add_argument("--source-archive", type=Path)
    args = parser.parse_args()
    report(f"### 依存関係の監査 — {SCOPE_NAMES[args.scope]}")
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
        report("- 配布前に、BGM 構成で有効なコーデックに該当する修正を確認してください。[FFmpeg のセキュリティ情報](https://ffmpeg.org/security.html)")
        return 2 if osv(f"FFmpeg {FFMPEG_VERSION} のソース `{FFMPEG_COMMIT}`", {"commit": FFMPEG_COMMIT}) else 0
    except HTTPError as error:
        reason = f"照会先のサービスが HTTP {error.code} を返しました"
        error.close()
    except (URLError, TimeoutError):
        reason = "照会先のサービスに接続できないか、応答がタイムアウトしました"
    except AuditSummaryError as error:
        reason = str(error)
    except AuditError as error:
        print(error, file=sys.stderr)
        reason = f"{SCOPE_NAMES[args.scope]}を検証できませんでした。詳細はステップのログを確認してください"
    except (KeyError, ValueError, TypeError, OSError, ElementTree.ParseError) as error:
        reason = f"入力またはサービスの応答を読み取れませんでした（{type(error).__name__}）"
    report(f"- **監査未完了** — {reason}。入力を確認し、一時的なエラーの場合はジョブを再実行してください。")
    return 1


if __name__ == "__main__":
    sys.exit(main())
