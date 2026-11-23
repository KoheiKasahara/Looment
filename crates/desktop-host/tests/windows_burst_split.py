"""Check durable same-event burst splitting on a fresh generated demo."""
import argparse
import os
from pathlib import Path

from windows_host import Host, all_pages, photo_stats


def revision(view):
    return view["project"]["revision"]


def reselect(host, project, view):
    return host.call("reselect", project_id=project, expected_revision=revision(view))


def slots(host, project, view):
    return all_pages(host, "plan_page", project_id=project, selection_revision=revision(view))


def members(host, project, view, anchor):
    return all_pages(host, "burst_members_page", project_id=project,
                     selection_revision=revision(view), anchor=anchor)


def run(executable, namespace):
    host = Host(executable)
    try:
        demo = host.call("demo_create")
        project = demo["project"]["project"]
        root = Path(os.environ["LOCALAPPDATA"]) / f"MomentiaDesktopDemo-{namespace}"
        source, = [d for d in root.iterdir() if d.is_dir() and (d / "coast-a.jpg").is_file()]
        before = photo_stats(source)
        assert len(before) == 11
        source_id = host.call("sources_page", after=None, limit=1)["items"][0]["source_id"]
        host.wait(host.call("scan_start", source_id=source_id))
        day = {"year": 2025, "month": 4, "day": 2}
        settings = {**demo["project"]["settings"], "first": day, "last": day,
                    "target": 2, "per_day": 2, "per_event": 2}
        changed = host.call("project_settings", project_id=project, expected_revision=revision(demo),
                            settings=settings)
        grouped = reselect(host, project, changed)
        first, = slots(host, project, grouped)
        anchor = first["burst_anchor"]
        original = members(host, project, grouped, anchor)
        assert len(original) == 2, original
        alternate = next(member["asset"] for member in original if not member["selected"])
        unrelated = next(row for row in all_pages(host, "catalog_page")
                         if row["format"] == "png")
        outside = {key: unrelated[key] for key in ("media_id", "revision_id")}
        stale = {**alternate, "revision_id": alternate["revision_id"] + 1000}
        edit = lambda asset: [{"SplitBurst": {"anchor": anchor, "member": asset}}]
        current = host.call("apply_edits", error="selection_asset_changed", project_id=project,
                            expected_revision=revision(grouped), edits=edit(stale))
        assert current["current_asset"] == alternate
        host.call("apply_edits", error="selection_burst_split_invalid", project_id=project,
                  expected_revision=revision(grouped), edits=edit(outside))

        separated = host.call("apply_edits", project_id=project, expected_revision=revision(grouped),
                              edits=edit(alternate))
        selected = reselect(host, project, separated)
        result = slots(host, project, selected)
        assert len(result) == 2 and all(slot["event"] == first["event"] for slot in result)
        assert all(slot["selected"] == slot["burst_anchor"] for slot in result)
        detach = next(slot for slot in result if slot["selected"] == alternate)
        assert detach["manual"]["burst_separated"] and detach["manual"]["event_overridden"] is False
        assert members(host, project, grouped, anchor) == original
        host.call("apply_edits", error="selection_burst_split_invalid", project_id=project,
                  expected_revision=revision(selected), edits=edit(alternate))

        # Restart and scan to prove the manual split survives a fresh selection,
        # then lower the event quota without modifying the split itself.
        host.close()
        host = Host(executable)
        assert slots(host, project, selected) == result
        host.wait(host.call("scan_start", source_id=source_id))
        kept = reselect(host, project, selected)
        assert slots(host, project, kept) == result
        lowered = host.call("project_settings", project_id=project, expected_revision=revision(kept),
                            settings={**settings, "per_event": 1})
        limited = reselect(host, project, lowered)
        only, = slots(host, project, limited)
        assert only["event"] == first["event"] and only["selected"] == only["burst_anchor"]
        assert len(members(host, project, limited, only["burst_anchor"])) == 1

        undo = host.call("undo", project_id=project, expected_revision=revision(limited))
        regrouped = reselect(host, project, undo)
        only, = slots(host, project, regrouped)
        assert len(members(host, project, regrouped, only["burst_anchor"])) == 2
        redo = host.call("redo", project_id=project, expected_revision=revision(regrouped))
        detached_again = reselect(host, project, redo)
        only, = slots(host, project, detached_again)
        assert len(members(host, project, detached_again, only["burst_anchor"])) == 1
        assert photo_stats(source) == before
        print("burst 2 members -> 2 singleton slots in the same event; event cap, revision guards, "
              "restart/reselect, Undo/Redo and unchanged synthesized sources verified")
    finally:
        host.close(kill=host.proc.poll() is not None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", type=lambda path: Path(path).resolve(strict=True), required=True)
    parser.add_argument("--namespace", required=True)
    args = parser.parse_args()
    run(args.host, args.namespace)
