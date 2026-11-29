"""Run the real host's candidate review contract against the wide generated fixture."""
import argparse
from pathlib import Path
import time

from windows_host import Host


def key(row):
    return row["media_id"], row["revision_id"]


def pages(host, op, limit, durations=None, **args):
    items = []
    after = None
    for _ in range(100):
        before = time.perf_counter()
        page = host.call(op, limit=limit, after=after, **args)
        if durations is not None:
            durations.append((time.perf_counter() - before) * 1000)
        assert len(page["items"]) <= limit
        items.extend(page["items"])
        following = page["next_after"]
        if following is None:
            return items
        assert after is None or following > after
        after = following
    raise AssertionError(f"{op} did not terminate")


def candidates(host, project, revision, filter, limit, durations=None):
    return pages(host, "project_candidates_page", limit, durations,
                 project_id=project, selection_revision=revision, filter=filter)


def run(executable):
    host = Host(executable)
    elapsed = []
    try:
        demo = host.call("demo_create")["project"]
        project = demo["project"]
        source = host.call("sources_page", after=None, limit=1)["items"][0]["source_id"]
        host.wait(host.call("scan_start", source_id=source))
        counts = host.call("sources_page", after=None, limit=1)["items"][0]
        assert counts["observed"] == 61 and counts["unsupported"] == 2 and counts["skipped"] == 1
        assert host.call("people_prepare", project_id=project, expected_revision=demo["revision"],
                         after=None) == {"processed": 0, "next_after": None, "available": True}
        configured = host.call("project_settings", project_id=project,
                               expected_revision=demo["revision"],
                               settings={**demo["settings"], "target": 48, "prefer_people": True})
        args = {"project_id": project, "expected_revision": configured["project"]["revision"]}
        first = host.call("people_prepare", after=None, **args)
        if first["available"]:
            assert first["processed"] == 32 and first["next_after"] is not None, first
            last = host.call("people_prepare", after=first["next_after"], **args)
            assert 0 < last["processed"] <= 32 and last["next_after"] is None, last
            assert host.call("people_prepare", after=None, **args) == {
                "processed": 0, "next_after": None, "available": True,
            }
        else:
            assert first["processed"] == 0 and first["next_after"] is None, first
        ready = host.call("reselect", project_id=project,
                          expected_revision=configured["project"]["revision"])
        revision = ready["plan"]["revision"]
        slots = pages(host, "plan_page", 40, project_id=project, selection_revision=revision)
        expected = {key(slot["selected"]): slot["slot"] for slot in slots}
        assert len(expected) == 48 and max(expected.values()) == 47, ready["plan"]

        all_rows = candidates(host, project, revision, "all", 40, elapsed)
        accepted = candidates(host, project, revision, "selected", 7, elapsed)
        unselected = candidates(host, project, revision, "not_selected", 3, elapsed)
        assert len(all_rows) == len(accepted) + len(unselected) == 59
        ids = [row["media_id"] for row in all_rows]
        assert ids == sorted(set(ids))
        assert expected == {key(row): row["slot"] for row in accepted if row["selected"]}
        assert all(row["selected"] == (key(row) in expected)
                   and row["slot"] == expected.get(key(row)) for row in all_rows)
        assert any(row["selected"] and row["slot"] >= 40 for row in all_rows)
        assert all(row["slot"] is None and not row["selected"] for row in unselected)
        assert set(key(row) for row in unselected) == set(key(row) for row in all_rows) - expected.keys()
        assert any(row["reason"] for row in unselected)
        host.call("project_candidates_page", error="invalid_request", project_id=project,
                  selection_revision=revision, after=None, limit=101, filter="all")
        host.call("project_candidates_page", error="project_missing", project_id=project+1000,
                  selection_revision=revision, after=None, limit=40, filter="all")
        host.call("project_candidates_page", error="selection_plan_missing", project_id=project,
                  selection_revision=revision+1000, after=None, limit=40, filter="all")

        # Assign a dateless generated PNG a trusted user correction and event.
        # Frozen project membership changes only after a successful reselect.
        unresolved = next(row for row in unselected if row["format"] == "png")
        asset = {field: unresolved[field] for field in ("media_id", "revision_id")}
        corrected = {"day": {"year": 2025, "month": 6, "day": 10}, "millis": 455000,
                     "offset_minutes": None}
        edits = [{"Media": {"base": asset, "change": item}}
                 for item in ({"Capture": corrected}, {"Event": 271}, {"Decision": "Pin"})]
        changed = host.call("apply_edits", project_id=project, expected_revision=revision, edits=edits)
        selected = host.call("reselect", project_id=project,
                             expected_revision=changed["project"]["revision"])
        selected_rev = selected["plan"]["revision"]
        new_slots = pages(host, "plan_page", 40, project_id=project, selection_revision=selected_rev)
        corrected_slot = next(slot for slot in new_slots if slot["selected"] == asset)
        assert corrected_slot["capture"] == corrected and corrected_slot["event"] == {"Manual": 271}
        assert corrected_slot["manual"]["capture_overridden"] and corrected_slot["manual"]["event_overridden"]
        assert candidates(host, project, revision, "selected", 40, elapsed) == accepted
        assert key(asset) in {key(row) for row in candidates(host, project, selected_rev, "selected", 40, elapsed)}

        undone = host.call("undo", project_id=project, expected_revision=selected_rev)
        reverted = host.call("reselect", project_id=project, expected_revision=undone["project"]["revision"])
        end_rev = reverted["plan"]["revision"]
        assert candidates(host, project, end_rev, "selected", 40, elapsed) == accepted

        host.close()
        host = Host(executable)
        reopened = candidates(host, project, end_rev, "selected", 40, elapsed)
        assert all(not row["available"] for row in reopened)
        assert expected == {key(row): row["slot"] for row in reopened}
        measured = sorted(elapsed)[int((len(elapsed) - 1) * 0.95)]
        print(f"candidate pages {len(all_rows)} rows, 48 selected, 11 unselected, "
              f"p95 {measured:.2f}ms ({len(elapsed)} requests); date/event edit, undo and restart verified")
    finally:
        host.close(kill=host.proc.poll() is not None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", type=lambda path: Path(path).resolve(strict=True), required=True)
    run(parser.parse_args().host)
