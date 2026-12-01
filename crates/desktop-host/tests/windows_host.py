"""Run the real host, worker and optional verified encoder on generated fixtures."""
import argparse
import base64
import ctypes
import hashlib
import json
import os
from pathlib import Path
import math
import queue
import sqlite3
import struct
import subprocess
import tempfile
import threading
import time


class Host:
    def __init__(self, executable, synchronized_fixture=None):
        self.id = 0
        flags = ctypes.WinDLL("kernel32").GetErrorMode()
        ctypes.WinDLL("kernel32").SetErrorMode(flags | 3)
        env = {
            name: os.environ[name]
            for name in ("SystemRoot", "SystemDrive", "WINDIR", "LOCALAPPDATA", "TEMP", "TMP")
            if name in os.environ
        }
        env["PATH"] = str(Path(env["SystemRoot"]) / "System32")
        if synchronized_fixture is not None:
            env["OneDrive"] = str(synchronized_fixture)
        self.proc = subprocess.Popen([executable], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=subprocess.PIPE, cwd=executable.parent, env=env)
        self.lines = queue.Queue()
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        try:
            while line := self.proc.stdout.readline(6 * 1024 * 1024 + 5):
                self.lines.put(line)
        finally:
            self.lines.put(None)

    def call(self, op, error=None, **args):
        self.id += 1
        self.proc.stdin.write(json.dumps({"v": 1, "id": self.id, "op": op, "args": args},
                                         ensure_ascii=False).encode("utf-8") + b"\n")
        self.proc.stdin.flush()
        line = self.lines.get(timeout=120)
        if line is None:
            raise RuntimeError("host closed: " + self.proc.stderr.read().decode())
        mib = 6 if op == "preview_frame" and args.get("view") == "detail" else 1
        assert len(line) <= mib * 1024 * 1024 + 1 and line.endswith(b"\n"), op
        reply = json.loads(line)
        assert reply["id"] == self.id and reply["v"] == 1, (op, reply)
        if error is not None:
            assert not reply["ok"] and reply["error"]["code"] == error, (op, reply)
            return reply["error"]
        assert reply["ok"], (op, reply)
        return reply["data"]

    def wait(self, job, want="succeeded", code=None):
        deadline = time.monotonic() + 260
        key = {key: job[key] for key in ("job_id", "kind")}
        completed = 0
        while time.monotonic() < deadline:
            job = self.call("job_get", **key)
            assert job["completed"] >= completed, job
            completed = job["completed"]
            if job["state"] not in {"queued", "running", "cancelling"}:
                assert job["state"] == want, job
                if code:
                    assert job["code"] == code, job
                elif want == "succeeded":
                    assert job["completed"] == job["total"] and job["code"] is None, job
                print(f"{key['kind']} {want}: {job['completed']}/{job['total']}", flush=True)
                return job
            time.sleep(0.04)
        raise TimeoutError(key)

    def cancel_during_encode(self, job, frames):
        deadline = time.monotonic() + 40
        key = {key: job[key] for key in ("job_id", "kind")}
        while time.monotonic() < deadline:
            status = self.call("job_get", **key)
            assert status["state"] in {"queued", "running"}, status
            if status["completed"] >= frames:
                assert self.call("job_cancel", **key)["state"] == "cancelling"
                return
            time.sleep(0.01)
        raise TimeoutError(key)

    def close(self, kill=False):
        if self.proc.poll() is None and kill:
            self.proc.kill()
        elif self.proc.poll() is None:
            self.proc.stdin.close()
        code = self.proc.wait(timeout=60)
        if not kill:
            assert code == 0, self.proc.stderr.read()
        self.proc.stdout.close()
        self.proc.stderr.close()


def all_pages(host, op, **args):
    result = []
    after = None
    for _ in range(50):
        page = host.call(op, after=after, limit=2, **args)
        result.extend(page["items"])
        next_after = page["next_after"]
        if next_after is None:
            return result
        assert after is None or next_after > after, page
        after = next_after
    raise AssertionError("pagination did not terminate")


def photo_stats(source):
    return {p.name: (hashlib.sha256(p.read_bytes()).hexdigest(), p.stat().st_mtime_ns)
            for p in source.iterdir() if p.is_file()}


def verify_mp4(encoder, output, slots):
    probe = subprocess.run(
        [encoder / "ffprobe.exe", "-v", "error", "-show_streams", "-show_format",
         "-of", "json", output], check=True, capture_output=True, timeout=40)
    report = json.loads(probe.stdout)
    assert len(report["streams"]) == 1, report
    stream = report["streams"][0]
    assert (stream["codec_name"], stream["width"], stream["height"], stream["r_frame_rate"],
            stream["pix_fmt"], int(stream["nb_frames"])) == ("h264", 1920, 1080, "30/1", "yuv420p", slots * 30)
    assert float(report["format"]["duration"]) == slots, report
    subprocess.run([encoder / "ffmpeg.exe", "-v", "error", "-xerror", "-nostdin",
                    "-i", output, "-f", "null", "-"], check=True, timeout=70)
    # Independently decode frames around the first join and compare their bytes.
    with tempfile.TemporaryDirectory(dir=output.parent) as frame_dir:
        frames = Path(frame_dir)
        subprocess.run(
            [encoder / "ffmpeg.exe", "-v", "error", "-xerror", "-nostdin", "-i", output,
             "-vf", "scale=64:36", "-frames:v", "31", "-c:v", "ppm", "-f", "image2",
             frames / "%03d.ppm"], check=True, timeout=70)
        assert (frames / "030.ppm").read_bytes() != (frames / "031.ppm").read_bytes()
    print(f"MP4 {stream['codec_name']} {stream['width']}x{stream['height']} {slots * 30} frames; decoded join",
          flush=True)


def synthetic_wav(rate=44100, channels=1, seconds=1):
    frames = rate * seconds
    data = b"".join(struct.pack("<h", int(math.sin(i * 440 * math.tau / rate) * 8000)) * channels
                    for i in range(frames))
    return (b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " +
            struct.pack("<IHHIIHH", 16, 1, channels, rate, rate * channels * 2, channels * 2, 16) +
            b"data" + struct.pack("<I", len(data)) + data)


def verify_music_mp4(encoder, output, slots):
    probe = subprocess.run(
        [encoder / "ffprobe.exe", "-v", "error", "-show_streams", "-show_format",
         "-of", "json", output], check=True, capture_output=True, timeout=40)
    report = json.loads(probe.stdout)
    video, audio = report["streams"]
    assert (video["codec_name"], int(video["nb_frames"])) == ("h264", slots * 30), report
    assert (audio["codec_name"], audio["sample_rate"], audio["channels"]) == ("aac", "48000", 2), report
    assert abs(float(audio["duration"]) - slots) <= 0.1, report
    assert not audio.get("tags", {}).keys() - {"language", "handler_name", "vendor_id", "encoder"}, report
    decoded = subprocess.run(
        [encoder / "ffmpeg.exe", "-v", "error", "-xerror", "-nostdin", "-i", output,
         "-map", "0:a:0", "-c:a", "pcm_s16le", "-f", "s16le", "pipe:1"],
        check=True, capture_output=True, timeout=70)
    assert any(abs(sample) > 500 for sample, in struct.iter_unpack("<h", decoded.stdout)), "silent BGM"
    print(f"MP4 with AAC {audio['sample_rate']} Hz x{audio['channels']} for {slots} s", flush=True)


def export_music(host, args, project, rev, slots, output_dir, suite):
    music = output_dir / "合成 BGM" / "tone.wav"
    music.parent.mkdir()
    music.write_bytes(synthetic_wav())
    output = output_dir / "合成試験 music.mp4"
    if not suite["soundtrack"]:
        host.call("export_start", error="encoder_soundtrack_required", project_id=project,
                  expected_revision=rev, output_path=str(output), music_path=str(music))
        print("P0-B suite refuses music; supply the BGM suite to render it", flush=True)
        return
    notes = music.with_name("notes.mp3")
    notes.write_bytes(b"synthetic text, not audio")
    host.call("export_start", error="export_music_unsupported", project_id=project,
              expected_revision=rev, output_path=str(output), music_path=str(notes))
    host.call("export_start", error="export_music_unavailable", project_id=project,
              expected_revision=rev, output_path=str(output), music_path=str(music.with_name("missing.wav")))
    job = host.call("export_start", project_id=project, expected_revision=rev,
                    output_path=str(output), music_path=str(music))
    host.wait(job)
    verify_music_mp4(args.encoder, output, slots)
    # Cancel after the music is decoded, then retry with the file gone.
    cancelled_output = output_dir / "cancelled music.mp4"
    cancelled = host.call("export_start", project_id=project, expected_revision=rev,
                          output_path=str(cancelled_output), music_path=str(music))
    host.cancel_during_encode(cancelled, slots * 30)
    host.wait(cancelled, "cancelled", "job_cancelled")
    original = music.read_bytes()
    music.unlink()
    host.wait(host.call("job_retry", kind="export", job_id=cancelled["job_id"]))
    verify_music_mp4(args.encoder, cancelled_output, slots)
    music.write_bytes(original)


def run(args, output_dir):
    host = Host(args.host)
    try:
        assert host.call("hello")["mode"] == "synthetic_only"
        host.call("demo_create", error="invalid_request", source_path=str(output_dir))
        host.call("scan_start", error="source_missing", source_id="forged")
        host.call("project_get", error="project_missing", project_id=900000)
        demo = host.call("demo_create")
        project = demo["project"]["project"]
        assert host.call("demo_create")["project"]["project"] == project
        app = Path(os.environ["LOCALAPPDATA"]) / f"LoomentDesktopDemo-{args.namespace}"
        dirs = [p for p in app.iterdir() if p.is_dir() and (p / "coast-a.jpg").is_file()]
        assert len(dirs) == 1, dirs
        source = dirs[0]
        before = photo_stats(source)
        assert len(before) == 11
        source_id = host.call("sources_page", after=None, limit=1)["items"][0]["source_id"]
        interrupted = host.call("scan_start", source_id=source_id)
        host.close(kill=True)
        host = Host(args.host)
        host.wait(interrupted, "interrupted", "host_restarted")
        host.wait(host.call("job_retry", kind="scan", job_id=interrupted["job_id"]))
        status = host.call("sources_page", after=None, limit=1)["items"][0]
        assert (status["observed"], status["pending"], status["unsupported"], status["skipped"]) == (11, 0, 2, 1), status
        entries = all_pages(host, "source_entries_page", source_id=source_id)
        assert {r["format"] for r in entries if r["status"] == "unsupported"} == {"other"}
        assert any(r["status"] == "skipped" and r["reason"] for r in entries)
        assert any(r["capture"]["provenance"] == "file_mtime" for r in entries)
        assert any(r["capture"]["provenance"] == "original_exif" for r in entries)
        catalog = all_pages(host, "catalog_page")
        assert any(row["reason"] for row in catalog)
        ready = next(row for row in catalog if row["thumbnail_ready"] and row["capture"])
        key = {k: ready[k] for k in ("media_id", "revision_id")}
        preview = host.call("thumbnail", asset=key)
        assert base64.b64decode(preview["bytes"]).startswith(b"\x89PNG\r\n\x1a\n")
        host.call("thumbnail", error="selection_asset_missing", asset={**key, "media_id": 900000})
        current = host.call("thumbnail", error="selection_asset_changed", asset={**key, "revision_id": 900000})
        assert current["current_asset"] == key
        base = demo["project"]["revision"]
        selected = host.call("reselect", project_id=project, expected_revision=base)
        rev = selected["project"]["revision"]
        assert selected["plan"]["slot_count"] >= 3, selected
        plan = all_pages(host, "plan_page", project_id=project, selection_revision=rev)
        notices = all_pages(host, "notices_page", project_id=project, selection_revision=rev)
        assert [slot["slot"] for slot in plan] == list(range(len(plan)))
        assert any(notice["notice"]["kind"] == "UnresolvedDate" for notice in notices)
        for grouped in (slot for slot in plan if slot["burst_anchor"]):
            members = all_pages(host, "burst_members_page", project_id=project,
                                selection_revision=rev, anchor=grouped["burst_anchor"])
            alternate = next((member for member in members if not member["selected"]), None)
            if alternate:
                break
        else:
            raise AssertionError("the generated fixtures did not form a reviewable burst")
        assert len(members) >= 2
        host.call("thumbnail", asset=alternate["source"])
        swap = host.call("apply_edits", project_id=project, expected_revision=rev, edits=[
            {"Media": {"base": grouped["selected"], "change": {"Decision": "Exclude"}}},
            {"Media": {"base": alternate["asset"], "change": {"Decision": "Pin"}}},
        ])
        swapped = host.call("reselect", project_id=project, expected_revision=swap["project"]["revision"])
        swap_rev = swapped["project"]["revision"]
        swap_plan = all_pages(host, "plan_page", project_id=project, selection_revision=swap_rev)
        assert alternate["asset"] in [slot["selected"] for slot in swap_plan] and grouped["selected"] not in [
            slot["selected"] for slot in swap_plan
        ]
        print(f"burst members {len(members)}; alternate selected in persisted plan", flush=True)
        undone = host.call("undo", project_id=project, expected_revision=swap_rev)
        rev = undone["project"]["revision"]
        changed = host.call("apply_edits", error="project_revision_changed", project_id=project, expected_revision=base,
                            edits=[{"Media": {"base": key, "change": {"Decision": "Exclude"}}}])
        assert changed["current_revision"] == rev
        edited = host.call("apply_edits", project_id=project, expected_revision=rev,
                           edits=[{"Media": {"base": key, "change": {"Decision": "Exclude"}}}])
        rev = edited["project"]["revision"]
        assert edited["project"]["can_undo"]
        host.close()
        host = Host(args.host)
        assert host.call("project_get", project_id=project)["project"]["revision"] == rev
        assert all_pages(host, "projects_page")[0]["project"] == project
        undone = host.call("undo", project_id=project, expected_revision=rev)
        assert undone["project"]["can_redo"]
        redone = host.call("redo", project_id=project, expected_revision=undone["project"]["revision"])
        assert redone["project"]["can_undo"]
        undone = host.call("undo", project_id=project, expected_revision=redone["project"]["revision"])
        # An unapproved filename in the generated directory must not be enumerated.
        intruder = source / "surrogate-private.jpg"
        intruder.write_bytes((source / "garden.jpg").read_bytes())
        host.wait(host.call("scan_start", source_id=source_id))
        assert len(all_pages(host, "source_entries_page", source_id=source_id)) == len(entries)
        intruder.unlink()
        assert before == photo_stats(source)
        selected = host.call("reselect", project_id=project, expected_revision=undone["project"]["revision"])
        rev = selected["project"]["revision"]
        # A divider before the second photo is saved with the plan, shown by plan_page and undone.
        plan = all_pages(host, "plan_page", project_id=project, selection_revision=rev)
        target = plan[1]["selected"]
        host.call("apply_edits", error="project_edit_invalid", project_id=project, expected_revision=rev,
                  edits=[{"Media": {"base": target, "change": {"Chapter": {"Title": {"title": " "}}}}}])
        chaptered = host.call("apply_edits", project_id=project, expected_revision=rev, reselect=True, edits=[
            {"Media": {"base": target, "change": {"Chapter": {"Title": {"title": "2日目", "subtitle": "合成"}}}}}])
        assert chaptered["plan"]["chapter_count"] >= 1, chaptered["plan"]
        chapter_plan = all_pages(host, "plan_page", project_id=project,
                                 selection_revision=chaptered["project"]["revision"])
        marked = next(slot for slot in chapter_plan if slot["selected"] == target)
        assert marked["chapter"] == {"title": "2日目", "subtitle": "合成"}, marked
        assert marked["manual"]["chapter_overridden"]
        last = chapter_plan[-1]
        assert last.get("chapters_before", 0) + ("chapter" in last) == chaptered["plan"]["chapter_count"]
        selected = host.call("undo", project_id=project, expected_revision=chaptered["project"]["revision"],
                             reselect=True)
        rev = selected["project"]["revision"]
        assert "chapter_count" not in selected["plan"]
        slots = selected["plan"]["slot_count"]
        if args.encoder:
            assert host.call("encoder_configure", directory=str(output_dir))["state"] == "unavailable"
            suite = host.call("encoder_configure", directory=str(args.encoder))
            assert suite["state"] == "verified"
            host.call("export_start", error="export_path_unsafe", project_id=project,
                      expected_revision=rev, output_path="\\\\server\\share\\output.mp4")
            guarded = host.call("export_start", project_id=project, expected_revision=rev,
                                output_path=str(source / "guarded.mp4"))
            host.wait(guarded, "failed", "export_path_unsafe")
            output = output_dir / "合成試験 clip.mp4"
            job = host.call("export_start", project_id=project, expected_revision=rev, output_path=str(output))
            host.wait(job)
            verify_mp4(args.encoder, output, slots)
            published = (hashlib.sha256(output.read_bytes()).hexdigest(), output.stat().st_mtime_ns)
            collision = host.call("export_start", project_id=project, expected_revision=rev, output_path=str(output))
            host.wait(collision, "failed", "export_output_exists")
            assert published == (hashlib.sha256(output.read_bytes()).hexdigest(), output.stat().st_mtime_ns)
            # Model a crash after renderer publication and before the host
            # records the terminal state. All paths and rows belong to this test.
            host.close()
            db = Path(os.environ["LOCALAPPDATA"]) / f"LoomentCatalogSandbox-{args.namespace}" / "catalog" / "looment-catalog.sqlite"
            with sqlite3.connect(db) as connection:
                connection.execute("UPDATE desktop_jobs SET state='running',completed=0 WHERE id=?",
                                   (job["job_id"],))
            connection.close()
            host = Host(args.host)
            host.wait(job, "interrupted", "host_restarted")
            recovered = host.call("job_retry", kind="export", job_id=job["job_id"])
            host.wait(recovered)
            assert published == (hashlib.sha256(output.read_bytes()).hexdigest(), output.stat().st_mtime_ns)
            host.wait(host.call("scan_start", source_id=source_id))
            cancelled_output = output_dir / "cancelled.mp4"
            cancelled = host.call("export_start", project_id=project,expected_revision=rev,output_path=str(cancelled_output))
            host.cancel_during_encode(cancelled, slots * 30)
            host.wait(cancelled, "cancelled", "job_cancelled")
            assert not cancelled_output.exists()
            recovered = host.call("job_retry",kind="export",job_id=cancelled["job_id"])
            assert recovered["job_id"] != cancelled["job_id"]
            host.wait(recovered)
            assert cancelled_output.is_file()
            export_music(host, args, project, rev, slots, output_dir, suite)
        assert before == photo_stats(source)

        # Same NTFS object and length, changed bytes, with its original last-write time.
        # The worker's actual snapshot hash must refuse the generated surrogate.
        altered = source / "coast-a.jpg"
        content = altered.read_bytes()
        stat = altered.stat()
        altered.write_bytes(content[:-1] + bytes([content[-1] ^ 1]))
        os.utime(altered, ns=(stat.st_atime_ns, stat.st_mtime_ns))
        assert altered.stat().st_mtime_ns == stat.st_mtime_ns
        host.wait(host.call("scan_start", source_id=source_id), "blocked", "source_unavailable")
        assert host.call("thumbnail", asset=key)["bytes"] == preview["bytes"]
        altered.write_bytes(content)
        os.utime(altered, ns=(stat.st_atime_ns, stat.st_mtime_ns))
        assert before == photo_stats(source)
        print("synthetic scope, paging, preview, edit conflict, restart, undo/redo and tamper checks passed",
              flush=True)
    finally:
        host.close(kill=host.proc.poll() is not None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", type=lambda path: Path(path).resolve(strict=True), required=True)
    parser.add_argument("--namespace", required=True, help="Exact compile-time synthetic test namespace")
    parser.add_argument("--encoder", type=lambda path: Path(path).resolve(strict=True))
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="looment-host-test-") as temp:
        run(args, Path(temp))
