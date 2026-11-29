from contextlib import redirect_stdout
from io import StringIO
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch
from urllib.error import HTTPError

import ci_audit


class CiAuditTests(unittest.TestCase):
    @patch("ci_audit.report")
    def test_pr_diff_selects_changed_locks_and_fails_for_a_missing_parent(self, report):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            output = root / "actions-output"
            command = ["git", "-c", "commit.gpgsign=false", "-c", "user.name=CI", "-c", "user.email=ci@example.invalid"]
            def git(*arguments):
                subprocess.run([*command, *arguments], cwd=root, capture_output=True, check=True)

            git("init", "--quiet")
            git("commit", "--allow-empty", "-m", "base")
            with patch.object(ci_audit, "REPO", root), patch("ci_audit.os.environ", {
                **os.environ, "GITHUB_EVENT_NAME": "pull_request", "GITHUB_OUTPUT": str(output),
            }):
                with self.assertRaises(ci_audit.AuditError):
                    ci_audit.scopes()
                (root / "README.md").write_text("docs", encoding="utf-8")
                git("add", "README.md")
                git("commit", "-m", "docs")
                ci_audit.scopes()
                self.assertNotIn("=true", output.read_text())
                for name in ("crates/frames/Cargo.lock", "desktop/windows/tests/packages.lock.json"):
                    path = root / name
                    path.parent.mkdir(parents=True)
                    path.touch()
                    git("add", name)
                git("commit", "-m", "locks")
                output.unlink()
                ci_audit.scopes()
                self.assertEqual(set(output.read_text().splitlines()),
                                 {"rust=true", "nuget=true", "ffmpeg=false", "runtime=false"})
                with patch("ci_audit.cargo_advisories", return_value={"status": "clear", "rustsec_commit": "abc"}) as scan:
                    self.assertEqual(ci_audit.rust(SimpleNamespace(cargo_audit=root, db=root)), 0)
                    self.assertEqual([call.args[2].parent.name for call in scan.call_args_list],
                                     ["desktop-host", "catalog", "frames"])

    @patch("ci_audit.read_json")
    def test_ffmpeg_pagination_keeps_findings_and_service_failure_is_distinct(self, fetch):
        with tempfile.TemporaryDirectory() as directory, patch("sys.argv", ["ci_audit.py", "ffmpeg"]), redirect_stdout(StringIO()):
            summary = Path(directory) / "summary.md"
            fetch.side_effect = [
                {"results": [{"next_page_token": "next"}]},
                {"results": [{"vulns": [{"id": "OSV-example"}]}]},
            ]
            with patch("ci_audit.os.environ", {**os.environ, "GITHUB_STEP_SUMMARY": str(summary)}):
                self.assertEqual(ci_audit.main(), 2)
                self.assertEqual(fetch.call_args.args[1]["queries"][0]["page_token"], "next")
                text = summary.read_text(encoding="utf-8")
                self.assertIn("依存関係の監査 — FFmpeg の脆弱性", text)
                self.assertIn("OSV の該当情報 1 件", text)
                self.assertIn("[OSV-example]", text)
                fetch.side_effect = HTTPError("https://example.invalid", 503, "unavailable", None, None)
                self.assertEqual(ci_audit.main(), 1)
                self.assertIn("**監査未完了** — 照会先のサービスが HTTP 503", summary.read_text(encoding="utf-8"))

    @patch("ci_audit.report")
    @patch("ci_audit.ElementTree.parse")
    @patch("ci_audit.read_json")
    def test_runtime_review_uses_newer_security_patches_in_the_same_series(self, fetch, parse, report):
        parse.return_value.findtext.side_effect = lambda key, default="": (
            "LatestPatch" if key.endswith("RollForward") else "10.0.9")
        def release(version, security):
            return {"runtime": {"version": version}, "windowsdesktop": {"version": version}, "security": security}

        releases = [release("10.0.9", True), release("10.0.10", False), release("11.0.0", True)]
        fetch.return_value = {"releases": releases}
        self.assertEqual(ci_audit.runtime(), 0)
        releases.append(release("10.0.11", True))
        self.assertEqual(ci_audit.runtime(), 2)

    @patch("ci_audit.report")
    @patch("ci_audit.cargo_advisories")
    @patch("ci_audit.os.environ", {**os.environ, "GITHUB_EVENT_NAME": "schedule"})
    def test_rust_scans_both_shipping_locks_and_preserves_incomplete_status(self, scan, report):
        scan.side_effect = [
            {"status": "findings", "rustsec_commit": "abc", "vulnerabilities": [
                {"id": "RUSTSEC-example", "package": "example", "version": "1.0.0"}]},
            {"status": "failed", "rustsec_commit": "abc"},
        ]
        self.assertEqual(ci_audit.rust(SimpleNamespace(cargo_audit=ci_audit.REPO, db=ci_audit.REPO)), 1)
        self.assertEqual([call.args[2].parent.name for call in scan.call_args_list], ["desktop-host", "catalog"])
