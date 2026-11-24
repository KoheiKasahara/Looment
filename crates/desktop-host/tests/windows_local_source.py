"""Generate and exercise an isolated metadata-only local-source grant on Windows."""
import argparse
import base64
import ctypes
from ctypes import wintypes as win
import hashlib
import json
import os
from pathlib import Path
import sqlite3

from windows_host import Host

PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNwqD0EAAKAAYDllhXnAAAAAElFTkSuQmCC")
KERNEL = ctypes.WinDLL("kernel32", use_last_error=True)


class FileIdentity(ctypes.Structure):
    _fields_ = [("volume", ctypes.c_uint64), ("id", ctypes.c_ubyte * 16)]


def identity(path):
    open_file = KERNEL.CreateFileW
    open_file.argtypes = [win.LPCWSTR, win.DWORD, win.DWORD, win.LPVOID,
                          win.DWORD, win.DWORD, win.HANDLE]
    open_file.restype = win.HANDLE
    handle = open_file(str(path), 0x80, 7, None, 3, 0x02200000, None)
    if handle == ctypes.c_void_p(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    read = KERNEL.GetFileInformationByHandleEx
    read.argtypes = [win.HANDLE, ctypes.c_int, win.LPVOID, win.DWORD]
    read.restype = win.BOOL
    close = KERNEL.CloseHandle
    close.argtypes = [win.HANDLE]
    close.restype = win.BOOL
    try:
        actual = FileIdentity()
        if not read(handle, 18, ctypes.byref(actual), ctypes.sizeof(actual)):
            raise ctypes.WinError(ctypes.get_last_error())
        return list(actual.volume.to_bytes(8, "little") + bytes(actual.id))
    finally:
        close(handle)


def seed(container, grant_path):
    # Never inspect or modify a pre-existing source, even in this test helper.
    container.mkdir()
    root = container / "生成した選択元"
    nested = root / "撮影" / "春"
    nested.mkdir(parents=True)
    (container / "別の合成フォルダー").mkdir()
    files = []
    for i in range(70):
        path = (nested if i % 2 == 0 else root) / f"画像-{i:02}.png"
        with path.open("xb") as output:
            output.write(PNG)
        files.append(path)
    for name in ("未対応.webp", "未対応.avif"):
        path = nested / name
        with path.open("xb") as output:
            output.write(b"\x00\x00\x00\x18ftyp" + name[-4:].encode("ascii"))
        files.append(path)
    grant = {"container": str(container), "root": identity(root),
             "scope": {"container": identity(container), "files": [
                 {"identity": identity(path), "bytes": path.stat().st_size} for path in files
             ]}}
    with grant_path.open("x", encoding="utf-8") as output:
        json.dump(grant, output, ensure_ascii=False, separators=(",", ":"))
    print(f"seed files={len(files)} nested Unicode synthetic source")


def snapshot(root):
    return {tuple(identity(path)): (hashlib.sha256(path.read_bytes()).hexdigest(),
                                     path.stat().st_mtime_ns)
            for path in root.rglob("*") if path.is_file()}


def pages(host, operation, next_field=None, **params):
    after = None
    all_rows = []
    for _ in range(32):
        page = host.call(operation, after=after, limit=17, **params)
        rows = page["items"]
        assert len(rows) <= 17
        all_rows.extend(rows)
        following = page["next_after"]
        if following is None:
            break
        assert after is None or following > after
        if next_field is not None:
            assert following == rows[-1][next_field]
        after = following
    else:
        raise AssertionError(f"{operation} exceeded expected test page count")
    return all_rows


def available(host, source_id):
    rows = pages(host, "sources_page", "source_id")
    return next(row for row in rows if row["source_id"] == source_id)


def candidates(host, source_id, missing):
    rows = pages(host, "source_entries_page", "location_id", source_id=source_id)
    assert len(rows) == 72 + missing
    assert sum(row["status"] == "pending" for row in rows) == 70
    assert sum(row["status"] == "unsupported" for row in rows) == 2
    assert sum(row["status"] == "missing" for row in rows) == missing
    assert all(row["media_id"] is None and row["revision_id"] is None for row in rows)
    assert len({row["location_id"] for row in rows}) == len(rows)
    return rows


def prepare(host, path, source_id=None, error=None):
    return host.call("local_source_prepare", directory=str(path),
                     reconnect_source_id=source_id, error=error)


def confirm(host, prompt, error=None):
    return host.call("local_source_confirm", confirmation_id=prompt["confirmation_id"], error=error)


def locked(exe):
    host = Host(exe)
    try:
        assert host.call("local_sources_get") == {"state": "privacy_gate_pending", "source_id": None,
                                                  "source_ids": [], "max_sources": 1}
        # Syntactically valid wire input. No network lookup is part of prepare.
        prepare(host, r"\\invalid.invalid\scope\never-open", error="source_privacy_gate_pending")
        prepare(host, r"C:\MomentiaFixture\nonexisting", error="source_privacy_gate_pending")
        confirm(host, {"confirmation_id":"12345678-0000-4000-8000-000000000001"},
                error="source_privacy_gate_pending")
        assert pages(host, "sources_page") == []
        print("ordinary build refused directory/confirmation at the privacy gate")
    finally:
        host.close(kill=host.proc.poll() is not None)


def checked_db(namespace, source_id):
    path = (Path(os.environ["LOCALAPPDATA"]) / f"MomentiaCatalogSandbox-{namespace}"
            / "catalog" / "momentia-catalog.sqlite")
    db = sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)
    try:
        assert db.execute("PRAGMA user_version").fetchone()[0] == 4
        assert db.execute("SELECT source_id FROM metadata_only_sources").fetchone()[0] == source_id
        for table in ("revisions", "content_groups", "features", "cache"):
            assert db.execute(f"SELECT count(*) FROM {table}").fetchone() == (0,), table
        assert db.execute("SELECT count(*) FROM jobs WHERE kind=1").fetchone() == (0,)
        rows = db.execute("SELECT relative,missing FROM locations WHERE source_id=?", [source_id])
        stored = {path.decode("utf-16le"): bool(missing) for path, missing in rows}
        assert stored[r"撮影\春\画像-00.png"]
        assert not stored[r"撮影\春\改名した写真.png"]
        assert "追加未許可.png" not in stored
    finally:
        db.close()


def exercised(exe, container, namespace):
    root = container / "生成した選択元"
    sibling = container / "別の合成フォルダー"
    revived = container / "移動後の選択元"
    originals = snapshot(root)
    with (root / "追加未許可.png").open("xb") as output:
        output.write(PNG)      # Same bytes, different native file identity.
    host = Host(exe)
    try:
        assert host.call("hello")["mode"] == "synthetic_only"
        assert host.call("local_sources_get") == {"state": "synthetic_test", "source_id": None,
                                                  "source_ids": [], "max_sources": 1}
        host.call("demo_create")
        before = pages(host, "sources_page")
        assert len(before) == 1
        nonexistent = prepare(host, container / "未作成")
        confirm(host, nonexistent, "source_unavailable")
        confirm(host, prepare(host, sibling), "source_unavailable")
        prepare(host, Path("C:/forged-outside-source/test"), error="source_eligibility_unverified")
        first = prepare(host, root)
        latest = prepare(host, root)
        assert latest["display_name"] == root.name and latest["intent"] == "register"
        assert pages(host, "sources_page") == before
        confirm(host, first, "source_confirmation_invalid")
        source_id = confirm(host, latest)["source_id"]
        assert host.call("local_sources_get")["source_id"] == source_id
        confirm(host, latest, "source_confirmation_invalid")
        assert not available(host, source_id)["available"]

        initial_job = host.wait(host.call("scan_start", source_id=source_id))
        current = available(host, source_id)
        assert (current["available"], current["observed"], current["pending"], current["unsupported"]) == (
            True, 72, 70, 2)
        candidates(host, source_id, 0)
        assert pages(host, "catalog_page") == []

        (root / "撮影" / "春" / "画像-00.png").rename(root / "撮影" / "春" / "改名した写真.png")
        host.wait(host.call("scan_start", source_id=source_id))
        entries = candidates(host, source_id, 1)
        root.rename(revived)
        host.wait(host.call("scan_start", source_id=source_id), "blocked", "source_unavailable")
        offline = available(host, source_id)
        assert not offline["available"] and offline["observed"] == 72
        preserved = pages(host, "source_entries_page", "location_id", source_id=source_id)
        assert preserved == entries
        confirm(host, prepare(host, sibling, source_id), "source_unavailable")
        pending = prepare(host, revived, source_id)
        checked = available(host, source_id)
        assert checked == offline

        host.close()
        host = Host(exe)
        assert host.call("local_sources_get")["source_id"] == source_id
        assert available(host, source_id) == offline
        assert host.call("job_get", kind="scan", job_id=initial_job["job_id"])["state"] == "succeeded"
        history = host.call("jobs_page", before=None, limit=10)["items"]
        assert any(row["kind"] == "scan" and row["job_id"] == initial_job["job_id"] for row in history)
        confirm(host, pending, "source_confirmation_invalid")
        rebind = prepare(host, revived, source_id)
        assert rebind["intent"] == "reconnect"
        assert confirm(host, rebind)["source_id"] == source_id
        assert not available(host, source_id)["available"]
        host.wait(host.call("scan_start", source_id=source_id))
        assert available(host, source_id)["available"]
        assert candidates(host, source_id, 1) == entries
        generated = snapshot(revived)
        assert all(generated[id] == files for id, files in originals.items())
        assert len(generated) == 73
        checked_db(namespace, source_id)
        print("72 allowlisted entries, nested Unicode and rename; UUID survived disconnect/restart/rebind")
        print("no unapproved entries, no payload-derived asset IDs, no decode/hashes/cache rows; source stamps match")
    finally:
        host.close(kill=host.proc.poll() is not None)


def absolute(path):
    output = Path(path)
    if not output.is_absolute() or len(output.drive) != 2:
        raise argparse.ArgumentTypeError("provide an explicit local drive path")
    return output


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    modes = parser.add_subparsers(dest="mode", required=True)
    create = modes.add_parser("seed")
    create.add_argument("--container", type=absolute, required=True)
    create.add_argument("--grant", type=absolute, required=True)
    guarded = modes.add_parser("locked")
    guarded.add_argument("--host", type=absolute, required=True)
    run = modes.add_parser("run")
    run.add_argument("--host", type=absolute, required=True)
    run.add_argument("--container", type=absolute, required=True)
    run.add_argument("--namespace", required=True)
    opts = parser.parse_args()
    if opts.mode == "seed":
        seed(opts.container, opts.grant)
    elif opts.mode == "locked":
        locked(opts.host)
    else:
        exercised(opts.host, opts.container, opts.namespace)
