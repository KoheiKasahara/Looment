"""Run the real personal host policy with newly generated Windows fixtures only."""
import argparse
import base64
import os
from pathlib import Path
import sqlite3
import subprocess
import uuid

from windows_host import Host, synthetic_wav, verify_music_mp4
from windows_local_analysis import analysis, analysis_prompt, asset, check_mp4, plan, png, rows, seed
from windows_local_source import absolute, confirm, identity, prepare, snapshot


def protected_attempt(host, project, revision, output, code, state="failed"):
    job = host.call("export_start", project_id=project, expected_revision=revision, output_path=str(output))
    host.wait(job, state, code)
    assert not output.exists()


def check_photo_preview(host, key, dimensions, **options):
    reply = host.call("preview_frame", asset=key, output="Landscape1080p", photo_fit="Letterbox", **options)
    assert reply["asset"] == key and reply["mime"] == "image/jpeg"
    assert (reply["width"], reply["height"]) == dimensions
    jpeg = base64.b64decode(reply["bytes"], validate=True)
    assert jpeg.startswith(b"\xff\xd8") and jpeg.endswith(b"\xff\xd9")
    powershell = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    decode = """
        $ErrorActionPreference = 'Stop'
        Add-Type -AssemblyName PresentationCore
        $bytes = [Convert]::FromBase64String([Console]::In.ReadToEnd())
        $inputImage = [IO.MemoryStream]::new($bytes)
        $decoder = [Windows.Media.Imaging.JpegBitmapDecoder]::new($inputImage, 'IgnoreColorProfile', 'OnLoad')
        $frame = $decoder.Frames[0]
        [Console]::Write(('{0}x{1}' -f $frame.PixelWidth, $frame.PixelHeight))
    """
    result = subprocess.run([powershell, "-NoProfile", "-NonInteractive", "-Command", decode],
                            input=reply["bytes"], capture_output=True, text=True, check=True, timeout=30)
    assert result.stdout == f"{dimensions[0]}x{dimensions[1]}", result.stdout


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
            opened.execute("INSERT INTO metadata_only_sources(source_id) VALUES (?)", (source,))
            opened.execute("INSERT INTO detached_sources VALUES (?)", (source,))
    retired = parent / "599"
    retired.mkdir(parents=True)
    return retired


def run(args):
    encoder = args.host.parent / "encoder"
    if args.encoder and not args.encoder.samefile(encoder):
        raise ValueError("Stage the verified BGM suite in encoder/ beside the host and worker.")
    local = Path(os.environ["LOCALAPPDATA"])
    catalog = local / f"LoomentPersonalTestCatalog-{args.namespace}"
    internal = local / f"LoomentPersonalTestDesktop-{args.namespace}"
    if catalog.exists() or internal.exists():
        raise ValueError("Build the personal test host with a fresh test namespace.")
    db = catalog / "catalog/looment-catalog.sqlite"
    args.scratch.mkdir()
    fixture = args.scratch / "external-fixture"
    seed(fixture, args.scratch / "synthetic-proof.json")
    root = fixture / "画像を選ぶ"
    synchronized = args.scratch / "合成の同期先"
    synchronized.mkdir()
    before = snapshot(root)
    host = Host(args.host, synchronized_fixture=synchronized)
    try:
        assert host.call("hello") == {"mode": "personal_local", "can_export": True}
        # Check the compiled-in sandbox before issuing any mutating command.
        assert internal.is_dir()
        with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as opened:
            assert opened.execute("SELECT COUNT(*) FROM sources").fetchone() == (0,)
            assert opened.execute("SELECT COUNT(*) FROM desktop_encoder").fetchone() == (0,)
            assert opened.execute("SELECT COUNT(*) FROM desktop_demo").fetchone() == (0,)
        assert host.call("encoder_get") == {"state": "verified", "code": None,
                                             "soundtrack": True, "extended": True}
        assert host.call("local_sources_get") == {"state": "personal_local", "source_id": None,
                                                  "source_ids": [], "max_sources": 8}
        host.call("demo_create", error="unknown_operation")
        demo = host.call("project_create", name=None)["project"]
        project = demo["project"]
        assert host.call("sources_page", after=None, limit=10)["items"] == []
        host.call("local_source_prepare", directory=root.anchor, reconnect_source_id=None,
                  error="source_eligibility_unverified")
        host.call("local_source_prepare", directory=r"\\invalid.invalid\synthetic", reconnect_source_id=None,
                  error="source_eligibility_unverified")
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
        check_photo_preview(host, key, (960, 540))
        check_photo_preview(host, key, (1280, 720), view="movie")
        check_photo_preview(host, key, (80, 64), view="photo")
        pinned = host.call("apply_edits", project_id=project, expected_revision=demo["revision"],
                           edits=[{"Media": {"base": key, "change": {"Decision": "Pin"}}}])
        revision, slots = plan(host, project, pinned["project"]["revision"])
        assert len(slots) == 3 and any(slot["selected"] == key and slot["reason"] == "Pinned" for slot in slots)
        music = args.scratch / "合成音楽.wav"
        music.write_bytes(synthetic_wav())
        with_music = args.scratch / "初回BGM付き.mp4"
        host.wait(host.call("export_start", project_id=project, expected_revision=revision,
                            output_path=str(with_music), music_path=str(music)))
        verify_music_mp4(encoder, with_music, len(slots))
        host.close()
        retired = seed_removed_folders(db, args.scratch / "外したフォルダー")
        host = Host(args.host, synchronized_fixture=synchronized)
        restored, = host.call("sources_page", after=None, limit=10)["items"]
        assert restored["source_id"] == source and not restored["available"]
        assert host.call("thumbnail", asset=key) == thumb
        check_photo_preview(host, key, (80, 64), view="detail")
        assert restored["has_analyzed_photos"]
        disconnected = root.with_name("temporarily-offline")
        root.rename(disconnected)
        try:
            revision, reopened_slots = plan(host, project, revision)
        finally:
            disconnected.rename(root)
        assert [slot["selected"] for slot in reopened_slots] == [slot["selected"] for slot in slots]
        with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as opened:
            selected_ids = {slot["selected"]["media_id"] for slot in reopened_slots}
            unused, = [root / relative.decode("utf-16le") for media, relative in opened.execute(
                "SELECT media_id,relative FROM locations WHERE source_id=? AND media_id IS NOT NULL", (source,)
            ) if media not in selected_ids]
        offline_file = args.scratch / unused.name
        unused.rename(offline_file)
        output = args.scratch / "再確認なし.mp4"
        try:
            host.wait(host.call("export_start", project_id=project, expected_revision=revision, output_path=str(output)))
        finally:
            offline_file.rename(unused)
        check_mp4(output, encoder)
        assert not host.call("sources_page", after=None, limit=10)["items"][0]["available"]
        host.wait(host.call("scan_start", source_id=source))
        analysis(host, source)
        refreshed, = host.call("sources_page", after=None, limit=10)["items"]
        assert refreshed["source_id"] == source and refreshed["available"]
        protected_attempt(host, project, revision, root / "保護.mp4", "export_path_unsafe")
        protected_attempt(host, project, revision, retired / "保護.mp4", "export_path_unsafe")
        output = args.scratch / "合成出力.mp4"
        host.wait(host.call("export_start", project_id=project, expected_revision=revision, output_path=str(output)))
        check_mp4(output, encoder)
        assert snapshot(root) == before

        image = root / "記念日/色.png"
        original = image.read_bytes()
        replacement = png("2025:05:16 12:00:00")
        stat = image.stat()
        original_id = identity(image)
        assert len(original) == len(replacement) and original != replacement
        photo_options = {"asset": key, "output": "Landscape1080p", "photo_fit": "Letterbox", "view": "photo"}
        first_photo = host.call("preview_frame", **photo_options)
        assert host.call("preview_frame", **photo_options) == first_photo
        try:
            image.write_bytes(replacement)
            os.utime(image, ns=(stat.st_atime_ns, stat.st_mtime_ns))
            assert identity(image) == original_id and image.stat().st_mtime_ns == stat.st_mtime_ns
            host.call("preview_frame", **photo_options, error="preview_unavailable")
            host.call("preview_frame", **(photo_options | {"view": "detail"}), error="preview_unavailable")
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
        second_root = fixture / "もうひとつの保存元"
        second_root.mkdir()
        (second_root / "second.png").write_bytes(png("2025:07:01 11:30:00", 2400, 600, noise=True))
        second = confirm(host, prepare(host, second_root))["source_id"]
        assert second != source
        assert host.call("local_sources_get")["source_ids"] == [source, second]
        host.wait(host.call("scan_start", source_id=second))
        proposal = analysis_prompt(host, second)
        assert proposal["eligible_count"] == 1
        host.wait(host.call("local_source_analysis_confirm", confirmation_id=proposal["confirmation_id"]))
        second_key = asset(rows(host, second)[0])
        check_photo_preview(host, second_key, (2400, 600), view="detail")
        candidates = host.call("project_candidates_page", project_id=project, selection_revision=revision,
                               after=None, limit=10, filter="all")["items"]
        candidate_keys = [asset(row) for row in candidates]
        assert asset(changed) in candidate_keys and second_key in candidate_keys
        movie = host.call("project_create", select_folders=True)["project"]
        assert movie["settings"]["source_ids"] == []
        def select_folders(movie, folders):
            return host.call("project_settings", project_id=movie["project"], expected_revision=movie["revision"],
                             settings=movie["settings"] | {"source_ids": folders}, reselect=True)

        only_second = select_folders(movie, [second])
        scoped = host.call("project_candidates_page", project_id=movie["project"],
                           selection_revision=only_second["plan"]["revision"], after=None, limit=10, filter="all")
        assert [asset(row) for row in scoped["items"]] == [second_key]
        assert only_second["plan"]["slot_count"] == 1
        both_folders = select_folders(only_second["project"], [source, second])
        scoped = host.call("project_candidates_page", project_id=movie["project"],
                           selection_revision=both_folders["plan"]["revision"], after=None, limit=10, filter="all")
        assert [asset(row) for row in scoped["items"]] == candidate_keys
        first_movie = host.call("project_get", project_id=project)["project"]
        first_only = select_folders(first_movie, [source])
        assert second_key not in [asset(row) for row in host.call(
            "catalog_page", project_id=project, after=None, limit=10)["items"]]
        without_pin = select_folders(first_only["project"], [second])
        assert without_pin["plan"]["blocking_notices"] == 0
        assert without_pin["plan"]["slot_count"] == 1
        child = root / "記念日"
        confirm(host, prepare(host, child), "source_eligibility_unverified")
        host.call("local_source_remove", source_id=source)
        nested = confirm(host, prepare(host, child))["source_id"]
        confirm(host, prepare(host, root), "source_eligibility_unverified")
        host.call("local_source_remove", source_id=nested)
        assert confirm(host, prepare(host, root))["source_id"] == source
        both = {"state": "personal_local", "source_id": second,
                "source_ids": [second, source], "max_sources": 8}
        assert host.call("local_sources_get") == both
        host.close()
        host = Host(args.host, synchronized_fixture=synchronized)
        assert host.call("local_sources_get") == both
        assert host.call("project_get", project_id=project)["project"]["settings"]["source_ids"] == [second]
        assert host.call("project_get", project_id=movie["project"])["project"]["settings"]["source_ids"] == [source, second]
        assert snapshot(root) == before
        print("first-launch bundled BGM export, personal consent, verified MP4, stale-file refusal and multi-folder persistence passed")
    finally:
        host.close(kill=host.proc.poll() is not None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", type=absolute, required=True)
    parser.add_argument("--scratch", type=absolute, required=True)
    parser.add_argument("--namespace", type=lambda value: str(uuid.UUID(value)), required=True)
    parser.add_argument("--encoder", type=absolute, help="Optional check of the bundled encoder directory")
    run(parser.parse_args())
