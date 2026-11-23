"""Generate local synthetic catalog fixtures and check Windows benchmark results."""

import argparse
import hashlib
import io
import json
import os
import random
import subprocess
import tempfile
from pathlib import Path

from PIL import Image


def jpeg(size, *, rgb=False):
    width, height = size
    pixels = random.Random(5401).randbytes(width * height * (3 if rgb else 1))
    image = Image.frombytes("RGB" if rgb else "L", size, pixels).point(lambda value: 70 + value // 2)
    data = io.BytesIO()
    image.save(data, "JPEG", quality=86)
    return data.getvalue()


def write_fixture(folder, data, count):
    folder.mkdir()
    (folder / "momentia-generated-fixtures").touch()
    for start in range(0, count, 250):
        batch = folder / f"{start // 250:03d}"
        batch.mkdir()
        for index in range(start, min(start + 250, count)):
            with (batch / f"synthetic-{index:05d}.jpg").open("xb") as output:
                output.write(data)


def snapshot(folder, *, verify_payload):
    digest = hashlib.sha256()
    for path in sorted(folder.glob("*/*.jpg")):
        stat = path.stat()
        digest.update(f"{path.name}:{stat.st_size}:{stat.st_mtime_ns}\n".encode("ascii"))
        if verify_payload:
            with path.open("rb") as stream:
                digest.update(hashlib.file_digest(stream, "sha256").digest())
    return digest.digest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True)
    parser.add_argument("--only-12mp", action="store_true", help="skip the tiny-file size ladder")
    args = parser.parse_args()
    exe = str(args.exe.resolve(strict=True))
    root = Path(tempfile.mkdtemp(prefix="catalog-benchmark-", dir=os.environ["LOCALAPPDATA"]))
    print(f"Evidence directory: {root}", flush=True)
    results = []
    cases = []
    if not args.only_12mp:
        tiny = jpeg((16, 12))
        cases.extend((f"tiny-{count}", count, tiny) for count in (100, 1000, 10000, 50000))
    cases.append(("12mp-100", 100, jpeg((4000, 3000), rgb=True)))
    for name, count, data in cases:
        folder = root / name
        write_fixture(folder, data, count)
        verify_payload = name == "12mp-100"
        baseline = snapshot(folder, verify_payload=verify_payload)
        run = subprocess.run([exe, "benchmark", str(folder), name], text=True, capture_output=True, check=True, shell=False)
        initial, warm = (json.loads(line) for line in run.stdout.splitlines())
        if (initial["changed"], initial["candidates"], warm["changed"], warm["candidates"], warm["decode_calls"],
                warm["scanner_payload_bytes"]) != (count, count, 0, count, 0, 0):
            raise RuntimeError(f"unexpected candidate or warm-scan values for {name}")
        if initial["decode_calls"] != (count if verify_payload else 0):
            raise RuntimeError(f"unexpected decode count for {name}")
        if baseline != snapshot(folder, verify_payload=verify_payload):
            raise RuntimeError(f"scanner modified the fixture for {name}")
        results.append({"fixture_bytes_each": len(data), "initial": initial, "warm": warm})
        print(f"{name}: {initial['wall_seconds']:.3f} s initial / {warm['wall_seconds']:.3f} s warm", flush=True)
        print(run.stderr.rstrip(), flush=True)
    (root / "results.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()
