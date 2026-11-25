"""Exercise real host keysets and access boundaries on the isolated 50k database."""

import argparse
from pathlib import Path
from time import perf_counter

from windows_host import Host

COUNT = 50_000
PICKS = [4, 25_000, 49_999]


def exhaust(host, operation, key, expected, **args):
    after = None
    count = 0
    durations = []
    for _ in range(1_251):
        started = perf_counter()
        page = host.call(operation, after=after, limit=100, **args)
        durations.append((perf_counter() - started) * 1000)
        rows = page["items"]
        assert len(rows) <= 100
        for row in rows:
            assert row[key] == next(expected)
            count += 1
        next_after = page["next_after"]
        if next_after is None:
            assert next(expected, None) is None
            p95 = sorted(durations)[int((len(durations) - 1) * 0.95)]
            print(f"{operation} rows={count} pages={len(durations)} p95_ms={p95:.3f}")
            return
        assert rows and rows[-1][key] == next_after and (after is None or next_after > after)
        after = next_after
    raise AssertionError(f"infinite keyset for {operation}")


def run(args):
    host = Host(args.host)
    try:
        assert host.call("hello") == {"mode": "synthetic_only", "can_export": False}
        assert host.call("local_sources_get") == {"state": "privacy_gate_pending", "source_id": None,
                                                  "source_ids": [], "max_sources": 1}
        project, = host.call("projects_page", after=None, limit=100)["items"]
        assert project["settings"]["name"] == "合成索引 50,000 件"
        project_id = project["project"]
        plan = host.call("project_get", project_id=project_id)["plan"]
        assert plan["slot_count"] == 3
        pinned = dict(project_id=project_id, selection_revision=plan["revision"])
        slots = host.call("plan_page", after=None, limit=100, **pinned)["items"]
        assert sorted(slot["selected"]["media_id"] for slot in slots) == PICKS

        source, = host.call("sources_page", after=None, limit=100)["items"]
        source_id = source["source_id"]
        assert source["observed"] == COUNT and not source["available"]
        exhaust(host, "source_entries_page", "location_id", iter(range(1, COUNT + 1)), source_id=source_id)
        exhaust(host, "catalog_page", "media_id", iter(range(1, COUNT + 1)))
        exhaust(host, "project_candidates_page", "media_id", iter(range(1, COUNT + 1)), filter="all", **pinned)
        exhaust(host, "project_candidates_page", "media_id", iter(PICKS), filter="selected", **pinned)
        exhaust(host, "project_candidates_page", "media_id",
                (key for key in range(1, COUNT + 1) if key not in PICKS), filter="not_selected", **pinned)
        host.call("source_entries_page", error="source_missing", source_id=args.other_source, after=None, limit=1)
        host.call("project_get", error="project_missing", project_id=args.other_project)
        host.call("project_candidates_page", error="project_missing", project_id=args.other_project,
                  selection_revision=plan["revision"], filter="all", after=None, limit=1)
        host.call("thumbnail", error="selection_asset_missing", asset={"media_id": COUNT + 1, "revision_id": COUNT + 1})
        host.call("thumbnail", error="thumbnail_unavailable", asset={"media_id": 4, "revision_id": 4})
        host.call("project_candidates_page", error="invalid_request", filter="all", after=None, limit=101, **pinned)
        host.call("scan_start", error="source_privacy_gate_pending", source_id=source_id)
        host.call("local_source_analysis_prepare", error="source_privacy_gate_pending", source_id=source_id)
        host.call("local_source_prepare", error="source_privacy_gate_pending",
                  directory=r"C:\MomentiaSyntheticUnknownScaleFixture", reconnect_source_id=None)
        host.call("export_start", error="source_privacy_gate_pending", project_id=project_id,
                  expected_revision=plan["revision"], output_path=r"C:\MomentiaSyntheticUnknownScaleFixture\output.mp4")
        print("scope=one_source_one_project foreign_rows_and_path_ops=denied")
    finally:
        host.close(kill=host.proc.poll() is not None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", type=lambda value: Path(value).resolve(strict=True), required=True)
    parser.add_argument("--other-source", required=True)
    parser.add_argument("--other-project", type=int, required=True)
    run(parser.parse_args())
