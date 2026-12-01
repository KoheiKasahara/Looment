"""Exercise an explicitly approved external synthetic image collection end to end."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import struct
import subprocess
import tempfile
import zlib

from windows_host import Host
from windows_local_source import absolute, confirm, identity, pages, prepare, snapshot


def exif(date):
    # Little-endian TIFF contains DateTimeOriginal and OffsetTimeOriginal.
    return (b"II\x2a\0\x08\0\0\0"
            b"\x01\0\x69\x87\x04\0\x01\0\0\0\x1a\0\0\0\0\0\0\0"
            b"\x02\0\x03\x90\x02\0\x14\0\0\0\x38\0\0\0"
            b"\x11\x90\x02\0\x07\0\0\0\x4c\0\0\0\0\0\0\0"
            + date.encode("ascii") + b"\0+09:00\0")


def jpg(date):
    fixture = Path(__file__).parents[3] / "crates/images/tests/fixtures/progressive-420.jpg"
    data = fixture.read_bytes()
    app1 = b"Exif\0\0" + exif(date)
    assert data.startswith(b"\xff\xd8")
    return data[:2] + b"\xff\xe1" + struct.pack(">H", len(app1)+2) + app1 + data[2:]


def png(date, width=80, height=64, *, noise=False):
    def chunk(code, data):
        return struct.pack(">I", len(data)) + code + data + struct.pack(">I", zlib.crc32(code + data))
    if noise:
        import random
        rng = random.Random(42)
        pixels = b"".join(b"\0" + rng.randbytes(width * 3) for _ in range(height))
    else:
        pixels = b"".join(b"\0" + bytes([r % 256, 80, 160]) * width for r in range(height))
    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB",width,height,8,2,0,0,0))
            + chunk(b"eXIf", exif(date)) + chunk(b"IDAT", zlib.compress(pixels))
            + chunk(b"IEND", b""))


def seed(container, grant):
    container.mkdir()
    root = container / "画像を選ぶ"
    nested = root / "記念日"
    nested.mkdir(parents=True)
    dusk = jpg("2025:04:12 10:00:00")
    files = {"記念日/色.png": png("2025:05:15 12:00:00"),
             "photo-a.jpg": dusk, "photo-copy.jpg": dusk,
             "記念日/写真b.jpg": jpg("2025:06:20 18:30:00"),
             "未対応.webp":b"RIFF\x0c\0\0\0WEBPVP8 "}
    permits = []
    for relative, data in files.items():
        path = root / relative
        with path.open("xb") as output:
            output.write(data)
        permits.append({"identity":identity(path), "bytes":len(data),
                        "sha256":list(hashlib.sha256(data).digest())})
    with grant.open("x", encoding="utf-8") as output:
        json.dump({"container":str(container),"root":identity(root),
                   "scope":{"container":identity(container),"files":permits}},
                  output, ensure_ascii=False, separators=(",",":"))
    print("generated 3 JPEG, 1 PNG, 1 unsupported HEIC; identity, length and SHA-256 pinned")


def analysis_prompt(host, source, error=None):
    return host.call("local_source_analysis_prepare", source_id=source, error=error)


def analysis_confirm(host, proposal, error=None):
    return host.call("local_source_analysis_confirm", confirmation_id=proposal["confirmation_id"], error=error)


def analysis(host, source):
    proposal = analysis_prompt(host, source)
    assert proposal["eligible_count"] == 4
    job = analysis_confirm(host, proposal)
    assert job["kind"] == "scan" and job["action"] == "image_analysis"
    status = host.wait(job)
    assert status["action"] == "image_analysis" and status["completed"] == 4
    analysis_confirm(host, proposal, "source_confirmation_invalid")
    return job


def rows(host, source):
    return pages(host,"source_entries_page","location_id",source_id=source)


def asset(row):
    return {key:row[key] for key in ("media_id", "revision_id")}


def plan(host, project, revision):
    view = host.call("reselect",project_id=project,expected_revision=revision)
    current = view["plan"]["revision"]
    slots = pages(host,"plan_page","slot",project_id=project,selection_revision=current)
    return current,slots


def views(host, project, revision):
    return pages(host,"project_candidates_page","media_id",project_id=project,
                 selection_revision=revision,filter="selected")


def database_counts(namespace):
    database = (Path(os.environ["LOCALAPPDATA"]) / f"LoomentCatalogSandbox-{namespace}"
                / "catalog/looment-catalog.sqlite")
    with sqlite3.connect(database.resolve().as_uri()+"?mode=ro",uri=True) as db:
        return tuple(db.execute(f"SELECT count(*) FROM {name}").fetchone()[0]
                     for name in ("revisions","content_groups","features"))


def check_mp4(path, encoder):
    output = subprocess.run([encoder/"ffprobe.exe","-v","error","-show_streams","-show_format",
                             "-of","json",path],capture_output=True,check=True,timeout=25)
    found = json.loads(output.stdout)
    stream, = found["streams"]
    assert (stream["codec_name"], stream["width"],stream["height"],int(stream["nb_frames"]),
            float(found["format"]["duration"])) == ("h264",1920,1080,90,3)
    subprocess.run([encoder/"ffmpeg.exe","-v","error","-xerror","-nostdin","-i",path,
                    "-f","null","-"],check=True,timeout=30)


def locked(host):
    analysis_prompt(host,"synthetic-unapproved","source_privacy_gate_pending")
    analysis_confirm(host,{"confirmation_id":"12345678-0000-4000-8000-000000000001"},
                     "source_privacy_gate_pending")
    print("normal build refused analysis prepare/confirm at the privacy gate")


def run(args, output_dir):
    root = args.container / "画像を選ぶ"
    before = snapshot(root)
    host = Host(args.host)
    try:
        demo = host.call("demo_create")["project"]
        project = demo["project"]
        source = confirm(host,prepare(host,root))["source_id"]
        analysis_prompt(host,source,"source_unavailable")
        host.wait(host.call("scan_start",source_id=source))
        metadata = rows(host,source)
        assert len(metadata) == 5 and len([r for r in metadata if r["status"]=="pending"]) == 4
        assert database_counts(args.namespace) == (0,0,0)
        forgotten = analysis_prompt(host,source)
        host.wait(host.call("scan_start",source_id=source))
        analysis_confirm(host,forgotten,"source_confirmation_invalid")
        approved_job = analysis(host,source)
        assert database_counts(args.namespace) == (4,3,4), database_counts(args.namespace)
        ready = rows(host,source)
        assert sum(row["status"]=="ready" for row in ready)==4
        assert any(row["format"]=="other" and row["status"]=="unsupported" for row in ready)
        png_entry = next(row for row in ready if row["format"] == "png")
        key = asset(png_entry)
        thumb = host.call("thumbnail",asset=key)
        assert base64.b64decode(thumb["bytes"],validate=True).startswith(b"\x89PNG\r\n\x1a\n")
        pinned = host.call("apply_edits", project_id=project, expected_revision=demo["revision"],
                           edits=[{"Media":{"base":key,"change":{"Decision":"Pin"}}}])
        revision, slots = plan(host,project,pinned["project"]["revision"])
        assert len(slots)==3 and key in [slot["selected"] for slot in slots], slots
        assert any(slot["selected"]==key and slot["reason"]=="Pinned" for slot in slots)
        assert {row["slot"] for row in views(host,project,revision)} == {0,1,2}
        assert host.call("encoder_configure",directory=str(args.encoder))["state"]=="verified"
        output = output_dir / "外部合成.mp4"
        guarded = host.call("export_start",project_id=project,expected_revision=revision,
                            output_path=str(root/"保護.mp4"))
        host.wait(guarded,"failed","export_path_unsafe")
        host.wait(host.call("export_start",project_id=project,expected_revision=revision,
                            output_path=str(output)))
        check_mp4(output,args.encoder)
        assert snapshot(root) == before

        target = root / "記念日/改名した色.png"
        (root / "記念日/色.png").rename(target)
        host.wait(host.call("scan_start",source_id=source))
        assert any(row["format"]=="png" and row["status"]=="missing" for row in rows(host,source))
        analysis(host,source)
        renamed, = [row for row in rows(host,source) if row["format"]=="png" and row["status"]=="ready"]
        assert asset(renamed)==key
        original = target.read_bytes()
        stat = target.stat()
        native_id = identity(target)
        target.write_bytes(original[:-1]+bytes([original[-1]^1]))
        os.utime(target,ns=(stat.st_atime_ns,stat.st_mtime_ns))
        try:
            assert identity(target) == native_id and target.stat().st_mtime_ns == stat.st_mtime_ns
            stale_output = output_dir / "古い計画の拒否.mp4"
            # Independently exercise the renderer's own hash check before catalog invalidation.
            host.wait(host.call("export_start",project_id=project,expected_revision=revision,
                                output_path=str(stale_output)), "blocked","source_unavailable")
            assert not stale_output.exists()
            host.wait(host.call("scan_start",source_id=source))
            assert database_counts(args.namespace)==(4,3,4)
            analysis(host,source)
            changed = next(row for row in rows(host,source) if row["format"]=="png" and row["status"]!="missing")
            assert changed["status"]=="skipped" and changed["reason"]=="source_changed", changed
            assert asset(changed)==key and database_counts(args.namespace)==(4,3,4)
            host.wait(host.call("export_start",project_id=project,expected_revision=revision,
                                output_path=str(stale_output)), "blocked","source_unavailable")
            assert not stale_output.exists()
            newest, remaining = plan(host,project,revision)
            assert len(remaining)==2 and key not in [slot["selected"] for slot in remaining]
            notices = pages(host,"notices_page","index",project_id=project,selection_revision=newest)
            assert any(n["notice"]["target"]==key and n["notice"]["blocks_export"] for n in notices)
            host.call("export_start",error="selection_plan_needs_review",project_id=project,
                      expected_revision=newest,output_path=str(stale_output))
            old = pages(host,"plan_page","slot",project_id=project,selection_revision=revision)
            assert old == slots
        finally:
            target.write_bytes(original)
            os.utime(target,ns=(stat.st_atime_ns,stat.st_mtime_ns))

        host.wait(host.call("scan_start",source_id=source))
        analysis(host,source)
        final_revision, restored = plan(host,project,newest)
        assert key == asset(next(row for row in rows(host,source) if row["format"]=="png" and row["status"]=="ready"))
        assert restored == slots and snapshot(root)==before
        host.close()
        host = Host(args.host)
        assert host.call("local_sources_get")["source_id"]==source
        saved = host.call("job_get",kind="scan",job_id=approved_job["job_id"])
        assert saved["action"]=="image_analysis" and saved["state"]=="succeeded"
        host.call("job_retry",kind="scan",job_id=approved_job["job_id"],
                  error="source_analysis_confirmation_required")
        assert pages(host,"plan_page","slot",project_id=project,selection_revision=revision)==slots
        assert pages(host,"plan_page","slot",project_id=project,selection_revision=final_revision)==restored
        print("external decode/thumbnail/selection/reselection and one verified 3-second MP4")
        print("rename/recovery kept the ID and revision; same-stat changed pin required review and blocked both old and new plans")
    finally:
        host.close(kill=host.proc.poll() is not None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    modes = parser.add_subparsers(dest="mode",required=True)
    gen = modes.add_parser("seed")
    gen.add_argument("--container",type=absolute,required=True)
    gen.add_argument("--grant",type=absolute,required=True)
    for mode in ("run","locked"):
        sub = modes.add_parser(mode)
        sub.add_argument("--host",type=absolute,required=True)
        if mode == "run":
            sub.add_argument("--container",type=absolute,required=True)
            sub.add_argument("--encoder",type=absolute,required=True)
            sub.add_argument("--namespace",required=True)
    opts = parser.parse_args()
    if opts.mode == "seed":
        seed(opts.container,opts.grant)
    elif opts.mode == "locked":
        channel = Host(opts.host)
        try:
            locked(channel)
        finally:
            channel.close(kill=channel.proc.poll() is not None)
    else:
        with tempfile.TemporaryDirectory(prefix="looment-local-analysis-output-") as out:
            run(opts,Path(out))
