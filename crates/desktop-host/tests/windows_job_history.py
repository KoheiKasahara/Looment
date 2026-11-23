"""Exercise the saved history using old/new isolated hosts and the native WPF UI."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import uuid

from windows_host import Host


def output_evidence(path):
    return hashlib.sha256(path.read_bytes()).hexdigest(), path.stat().st_mtime_ns


def job_key(job):
    return {"kind": job["kind"], "job_id": job["job_id"]}


def prepare_old_history(args, directory):
    host = Host(args.old_host)
    try:
        assert host.call("hello")["mode"] == "synthetic_only"
        host.call("jobs_page", error="unknown_operation", before=None, limit=2)
        project = host.call("demo_create")["project"]
        source = host.call("sources_page", after=None, limit=10)["items"][0]["source_id"]
        host.wait(host.call("scan_start", source_id=source))
        version = host.call("reselect", project_id=project["project"],
                            expected_revision=project["revision"])
        assert version["plan"]["slot_count"] > 0 and version["plan"]["blocking_notices"] == 0
        export = {"project_id": project["project"], "expected_revision": version["project"]["revision"]}
        assert host.call("encoder_configure", directory=str(args.encoder))["state"] == "verified"
        completed_file = directory / "old-completed.mp4"
        receipt_file = directory / "old-receipt.mp4"
        interrupted_file = directory / "old-interrupted.mp4"
        completed = host.wait(host.call("export_start", **export, output_path=str(completed_file)))
        receipt = host.wait(host.call("export_start", **export, output_path=str(receipt_file)))
        interrupted = host.call("export_start", **export, output_path=str(interrupted_file))
        host.close(kill=True)
        assert not interrupted_file.exists(), "expected a real forced stop before publication"
        return export, (completed, completed_file), (receipt, receipt_file), (interrupted, interrupted_file)
    finally:
        if not host.proc.stdout.closed:
            host.close(kill=host.proc.poll() is not None)


def check_scoped_history(host, inaccessible, completed, receipt, interrupted):
    host.call("jobs_page", error="invalid_request", before=0, limit=2)
    host.call("jobs_page", error="invalid_request", before=None, limit=101)
    host.call("jobs_page", error="invalid_request", before=None, limit=2, directory="unused")
    expected_fields = {"kind", "job_id", "state", "completed", "total", "code"}
    before = None
    seen = {}
    for _ in range(100):
        page = host.call("jobs_page", before=before, limit=2)
        assert set(page) == {"items", "next_before"} and len(page["items"]) <= 2
        for item in page["items"]:
            assert set(item) == expected_fields and (before is None or item["job_id"] < before)
            assert item["job_id"] not in seen
            seen[item["job_id"]] = item
            before = item["job_id"]
        if page["next_before"] is None:
            break
        assert page["next_before"] == before
    else:
        raise AssertionError("job history did not terminate")
    for key in inaccessible:
        assert key["job_id"] not in seen
        for op in ("job_get", "job_cancel", "job_retry"):
            host.call(op, error="job_missing", **key)
    assert seen[completed["job_id"]]["state"] == "succeeded"
    for job in (receipt, interrupted):
        assert seen[job["job_id"]]["state"] == "interrupted"
        assert seen[job["job_id"]]["code"] == "host_restarted"
    assert host.call("job_get", **job_key(completed)) == seen[completed["job_id"]]
    host.call("job_retry", error="job_not_retryable", **job_key(completed))


def run(args, directory):
    # The namespace is a compile-time test setting, never a runtime path.
    namespace = str(uuid.UUID(args.namespace))
    marker = namespace.encode("ascii")
    assert marker in args.old_host.read_bytes() and marker in args.host.read_bytes(), "isolated test builds required"
    db = Path(os.environ["LOCALAPPDATA"]) / f"MomentiaCatalogSandbox-{namespace}" / "catalog" / "momentia-catalog.sqlite"
    export, (completed, completed_file), (receipt, receipt_file), (interrupted, interrupted_file) = prepare_old_history(args, directory)
    completed_evidence = output_evidence(completed_file)
    receipt_evidence = output_evidence(receipt_file)
    with sqlite3.connect(db) as connection:
        original_scope = connection.execute("SELECT scope FROM desktop_demo WHERE id=1").fetchone()[0]
        persisted = connection.execute("SELECT state FROM desktop_jobs WHERE id=?", (interrupted["job_id"],)).fetchone()[0]
        assert persisted in {"queued", "running", "cancelling"}, persisted
        # A real prior renderer receipt, with the narrow crash window modelled
        # by reverting only the host's terminal status in this test database.
        connection.execute("UPDATE desktop_jobs SET state='running',completed=0 WHERE id=?", (receipt["job_id"],))
        foreign_scan = connection.execute(
            "INSERT INTO desktop_jobs(kind,state,source_id) VALUES('scan','running','foreign-synthetic-source')"
        ).lastrowid
        foreign_export = connection.execute(
            "INSERT INTO desktop_jobs(kind,state,target,plan) VALUES('export','running',?,?)",
            (str(directory / "foreign-synthetic.mp4"), json.dumps({"project_id": export["project_id"] + 1}).encode()),
        ).lastrowid
    connection.close()

    host = Host(args.host)
    try:
        check_scoped_history(host, [{"kind": "scan", "job_id": foreign_scan}, {"kind": "export", "job_id": foreign_export}],
                             completed, receipt, interrupted)
    finally:
        host.close()
    assert not interrupted_file.exists(), "opening history must not run a recovered job"
    subprocess.run([args.desktop_test, "--job-history"], check=True, timeout=90)
    assert interrupted_file.is_file(), "explicit WPF retry produced the output"

    host = Host(args.host)
    try:
        recovered = host.wait(host.call("job_retry", **job_key(receipt)))
        assert recovered["job_id"] > receipt["job_id"]
        assert output_evidence(receipt_file) == receipt_evidence
        collision = host.call("export_start", **export, output_path=str(receipt_file))
        host.wait(collision, "failed", "export_output_exists")
        assert output_evidence(receipt_file) == receipt_evidence
        assert output_evidence(completed_file) == completed_evidence
        assert host.call("project_get", project_id=export["project_id"])["project"]["revision"] == export["expected_revision"]
    finally:
        host.close()
    with sqlite3.connect(db) as connection:
        assert connection.execute("SELECT scope FROM desktop_demo WHERE id=1").fetchone()[0] == original_scope
        assert connection.execute("SELECT COUNT(*) FROM desktop_jobs WHERE id IN (?,?) AND state='running'",
                                  (foreign_scan, foreign_export)).fetchone()[0] == 2
    connection.close()
    print("legacy history, scope isolation, real forced stop/retry and published receipt preserved", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    existing = lambda path: Path(path).resolve(strict=True)
    parser.add_argument("--old-host", required=True, type=existing)
    parser.add_argument("--host", required=True, type=existing)
    parser.add_argument("--desktop-test", required=True, type=existing)
    parser.add_argument("--encoder", required=True, type=existing)
    parser.add_argument("--namespace", required=True)
    args = parser.parse_args()
    assert args.desktop_test.with_name("momentia-desktop-host.exe").read_bytes() == args.host.read_bytes()
    with tempfile.TemporaryDirectory(prefix="momentia-job-history-") as scratch:
        run(args, Path(scratch))
