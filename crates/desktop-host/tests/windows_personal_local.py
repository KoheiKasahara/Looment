"""Run the real personal host policy with newly generated Windows fixtures only."""
import argparse
import base64
import os
from pathlib import Path
import sqlite3
import uuid

from windows_host import Host
from windows_local_analysis import analysis, analysis_prompt, asset, check_mp4, plan, png, rows, seed
from windows_local_source import absolute, confirm, identity, prepare, snapshot


def protected_attempt(host, project, revision, output, code, state="failed"):
    job = host.call("export_start", project_id=project, expected_revision=revision, output_path=str(output))
    host.wait(job, state, code)
    assert not output.exists()


def digests(namespace):
    db = (Path(os.environ["LOCALAPPDATA"]) / f"LoomentPersonalTestCatalog-{namespace}"
          / "catalog/looment-catalog.sqlite")
    with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as opened:
        return [value for value, in opened.execute("SELECT lower(hex(g.sha256)) FROM revisions r JOIN content_groups g ON g.id=r.group_id")]


def seed_removed_folders(db, parent):
    # Long-lived workspaces retain removed folders as protected output destinations.
    with sqlite3.connect(db) as opened:
        for i in range(600):
            source = f"00000000-0000-4000-8000-{i:012x}"
            root = str(parent / str(i)).encode("utf-16le")
            opened.execute("INSERT INTO sources(id,kind,root,identity) VALUES (?,0,?,?)",
                           (source, root, i.to_bytes(24, "big")))
            opened.execute("INSERT INTO metadata_only_sources VALUES (?)", (source,))
            opened.execute("INSERT INTO detached_sources VALUES (?)", (source,))
    retired = parent / "599"
    retired.mkdir(parents=True)
    return retired


def run(args):
    args.scratch.mkdir()
    fixture = args.scratch / "external-fixture"
    seed(fixture, args.scratch / "synthetic-proof.json")
    root = fixture / "画像を選ぶ"
    synchronized = args.scratch / "合成の同期先"
    synchronized.mkdir()
    before = snapshot(root)
    host = Host(args.host, synchronized_fixture=synchronized)
    try:
        assert host.call("hello")["mode"] == "personal_local"
        assert host.call("local_sources_get") == {"state": "personal_local", "source_id": None,
                                                  "source_ids": [], "max_sources": 8}
        host.call("demo_create", error="unknown_operation")
        demo = host.call("project_create", name=None)["project"]
        db = Path(os.environ["LOCALAPPDATA"]) / f"LoomentPersonalTestCatalog-{args.namespace}" / "catalog/looment-catalog.sqlite"
        with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as opened:
            assert opened.execute("SELECT COUNT(*) FROM sources").fetchone() == (0,)
            assert opened.execute("SELECT COUNT(*) FROM desktop_demo").fetchone() == (0,)
        host.close()
        retired = seed_removed_folders(db, args.scratch / "外したフォルダー")
        host = Host(args.host, synchronized_fixture=synchronized)
        project = demo["project"]
        assert host.call("sources_page", after=None, limit=10)["items"] == []
        host.call("local_source_prepare", directory=root.anchor, reconnect_source_id=None,
                  error="source_eligibility_unverified")
        host.call("local_source_prepare", directory=r"\\invalid.invalid\synthetic", reconnect_source_id=None,
                  error="source_eligibility_unverified")
        internal = Path(os.environ["LOCALAPPDATA"]) / f"LoomentPersonalTestDesktop-{args.namespace}"
        for denied in (synchronized, internal):
            proposed = prepare(host, denied)
            confirm(host, proposed, "source_eligibility_unverified")

        old = prepare(host, root)
        assert host.call("sources_page", after=None, limit=10)["items"] == []
        proposal = prepare(host, root)
        confirm(host, old, "source_confirmation_invalid")
        source = confirm(host, proposal)["source_id"]
        source_page = host.call("sources_page", after=None, limit=10)
        assert [row["source_id"] for row in source_page["items"]] == [source]
        confirm(host, proposal, "source_confirmation_invalid")
        analysis_prompt(host, source, "source_unavailable")
        host.wait(host.call("scan_start", source_id=source))
        assert len(rows(host, source)) == 5 and digests(args.namespace) == []
        analysis(host, source)
        unsupported = tuple(identity(root / "未対応.webp"))
        expected_digests = [file_hash for key, (file_hash, _) in before.items() if key != unsupported]
        assert sorted(digests(args.namespace)) == sorted(expected_digests)
        png_row = next(row for row in rows(host, source) if row["format"] == "png")
        key = asset(png_row)
        thumb = host.call("thumbnail", asset=key)
        assert base64.b64decode(thumb["bytes"], validate=True).startswith(b"\x89PNG\r\n\x1a\n")
        pinned = host.call("apply_edits", project_id=project, expected_revision=demo["revision"],
                           edits=[{"Media": {"base": key, "change": {"Decision": "Pin"}}}])
        revision, slots = plan(host, project, pinned["project"]["revision"])
        assert len(slots) == 3 and any(slot["selected"] == key and slot["reason"] == "Pinned" for slot in slots)
        assert host.call("encoder_configure", directory=str(args.encoder))["state"] == "verified"
        protected_attempt(host, project, revision, root / "保護.mp4", "export_path_unsafe")
        protected_attempt(host, project, revision, retired / "保護.mp4", "export_path_unsafe")
        output = args.scratch / "合成出力.mp4"
        host.wait(host.call("export_start", project_id=project, expected_revision=revision, output_path=str(output)))
        check_mp4(output, args.encoder)
        assert snapshot(root) == before

        image = root / "記念日/色.png"
        original = image.read_bytes()
        replacement = png("2025:05:16 12:00:00")
        stat = image.stat()
        original_id = identity(image)
        assert len(original) == len(replacement) and original != replacement
        try:
            image.write_bytes(replacement)
            os.utime(image, ns=(stat.st_atime_ns, stat.st_mtime_ns))
            assert identity(image) == original_id and image.stat().st_mtime_ns == stat.st_mtime_ns
            protected_attempt(host, project, revision, args.scratch / "古い計画.mp4", "source_unavailable", "blocked")
            host.wait(host.call("scan_start", source_id=source))
            analysis(host, source)
            changed = next(row for row in rows(host, source) if row["format"] == "png")
            assert changed["media_id"] == key["media_id"] and changed["revision_id"] != key["revision_id"]
            page = host.call("project_candidates_page", project_id=project, selection_revision=revision,
                             after=None, limit=10, filter="all")
            changed_card = next(row for row in page["items"] if row["media_id"] == key["media_id"])
            assert changed_card["revision_id"] == changed["revision_id"]
            assert changed_card["has_manual_edit"] is False and changed_card["manual_decision"] is None
            protected_attempt(host, project, revision, args.scratch / "再解析後の古い計画.mp4",
                              "source_unavailable", "blocked")
        finally:
            image.write_bytes(original)
            os.utime(image, ns=(stat.st_atime_ns, stat.st_mtime_ns))
        assert snapshot(root) == before
        host.close()
        host = Host(args.host, synchronized_fixture=synchronized)
        assert host.call("local_sources_get") == {"state": "personal_local", "source_id": source,
                                                  "source_ids": [source], "max_sources": 8}
        child = root / "記念日"
        confirm(host, prepare(host, child), "source_eligibility_unverified")
        host.call("local_source_remove", source_id=source)
        nested = confirm(host, prepare(host, child))["source_id"]
        confirm(host, prepare(host, root), "source_eligibility_unverified")
        host.call("local_source_remove", source_id=nested)
        assert confirm(host, prepare(host, root))["source_id"] == source
        assert host.call("local_sources_get")["source_ids"] == [source]
        assert snapshot(root) == before
        print("personal consent, actual SHA-256 and thumbnail, verified 90-frame MP4, stale-file refusal and persistence passed")
    finally:
        host.close(kill=host.proc.poll() is not None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", type=absolute, required=True)
    parser.add_argument("--scratch", type=absolute, required=True)
    parser.add_argument("--namespace", type=lambda value: str(uuid.UUID(value)), required=True)
    parser.add_argument("--encoder", type=absolute, required=True)
    run(parser.parse_args())
