"""Generate synthetic inputs, render, and record Windows encoder evidence."""

import argparse
import errno
import json
import platform
import shutil
import tempfile
import time
from pathlib import Path
from unittest.mock import patch

from PIL import Image, ImageDraw, PngImagePlugin, __version__ as pillow_version

import encoder
from encoder import TALL, WIDE, EncodeCancelled, Encoder, extended_path, sha256


PALETTE = ((220, 25, 25), (35, 190, 35), (25, 50, 220), (230, 205, 35))
ORIENTATIONS = (
    (0, 1, 2, 3), (1, 0, 3, 2), (3, 2, 1, 0), (2, 3, 0, 1),
    (0, 2, 1, 3), (2, 0, 3, 1), (3, 1, 2, 0), (1, 3, 0, 2),
)


def fixtures(folder):
    folder.mkdir(parents=True)
    photos = []
    for index in range(30):
        jpg = index < 8 or index % 2 == 0
        photo = folder / f"写真 & {index:02d}.{'jpg' if jpg else 'png'}"
        image = Image.new("RGB" if jpg else "RGBA", (600, 400))
        draw = ImageDraw.Draw(image)
        for channel, color in enumerate(PALETTE):
            x, y = (channel % 2) * 300, (channel // 2) * 200
            draw.rectangle((x, y, x + 299, y + 199), fill=color)
        # Each file differs even when its orientation and shape are identical.
        draw.line((300, 200, 300, 212 + index), fill=(255, 255, 255), width=5)
        exif = Image.Exif()
        exif[274] = index + 1 if index < 8 else 1
        exif[270] = "synthetic-private-description"
        if jpg:
            image.save(photo, format="JPEG", quality=95, exif=exif)
        else:
            draw.rectangle((280, 180, 320, 220), fill=(255, 255, 255, 0))
            metadata = PngImagePlugin.PngInfo()
            metadata.add_text("Title", "synthetic-private-title")
            image.save(photo, format="PNG", exif=exif, pnginfo=metadata)
        photos.append(photo)
    return photos


def close_color(actual, expected):
    if max(abs(first - second) for first, second in zip(actual, expected)) > 35:
        raise AssertionError(f"pixel {actual} did not match expected color {expected}")


def source_state(photos):
    return [(sha256(photo), photo.stat().st_mtime_ns) for photo in photos]


def verify_pixels(renderer, video, size):
    with tempfile.TemporaryDirectory(prefix="pixel-", dir=renderer.work_root) as owned:
        job = Path(owned)
        shutil.copyfile(video, job / "sample.mp4")
        # Check all EXIF transforms, the first boundary, and PNG transparency.
        samples = [(f"{index}.5", index) for index in range(8)]
        samples += [("0.966", 0), ("1", 1), ("29.5", 0)]
        for timestamp, index in samples:
            (job / "frame.ppm").unlink(missing_ok=True)
            renderer.run(renderer.ffmpeg, [
                "-hide_banner", "-v", "error", "-xerror", "-nostdin", "-n",
                "-ss", timestamp, "-protocol_whitelist", "file", "-f", "mov", "-i", "sample.mp4",
                "-map", "0:v:0", "-frames:v", "1", "-c:v", "ppm", "-f", "image2", "-update", "1", "frame.ppm",
            ], job)
            width, height = size
            photo_width, photo_height = (600, 400) if index < 4 else (400, 600)
            scale = min(width / photo_width, height / photo_height)
            with Image.open(job / "frame.ppm") as frame:
                for position, color in enumerate(ORIENTATIONS[index]):
                    x = (-1 if position % 2 == 0 else 1) * photo_width * scale / 4
                    y = (-1 if position < 2 else 1) * photo_height * scale / 4
                    close_color(frame.getpixel((int(width / 2 + x), int(height / 2 + y))), PALETTE[color])
                corner = (5, height // 2) if photo_width * scale < width else (width // 2, 5)
                close_color(frame.getpixel(corner), (0, 0, 0))
                if timestamp == "29.5":
                    close_color(frame.getpixel((width // 2, height // 2)), (0, 0, 0))


def verify_failures(renderer, photos, destination, completed):
    def simulate_disk_full(source, output, *, length):
        output.write(source.read(min(length, 4096)))
        raise OSError(errno.ENOSPC, "synthetic disk-full error during output copy")

    def late_competitor(validated, target):
        shutil.copyfile(completed, target)
        real_publish(validated, target)

    original_state = source_state(photos)
    completed_hash = sha256(completed)
    try:
        renderer.render(photos, completed, WIDE)
    except FileExistsError:
        pass
    else:
        raise AssertionError("existing output was not protected")

    with patch.object(encoder.shutil, "copyfileobj", simulate_disk_full):
        try:
            renderer.render(photos[:1], destination, WIDE)
        except OSError as exc:
            if exc.errno != errno.ENOSPC:
                raise
        else:
            raise AssertionError("disk-full failure was not reported")
    if destination.exists() or list(destination.parent.glob("momentia-*")):
        raise AssertionError("disk-full left a published output or temporary candidate")

    try:
        renderer.render(photos, destination, WIDE, cancel=lambda job: (job / "partial.mp4").exists())
    except EncodeCancelled:
        pass
    else:
        raise AssertionError("the encoder completed before the cancellation check")
    if destination.exists() or list(renderer.work_root.glob("job-*")):
        raise AssertionError("cancellation left an output or job directory")

    real_publish = encoder.publish
    with patch.object(encoder, "publish", late_competitor):
        try:
            renderer.render(photos[:1], destination, WIDE)
        except FileExistsError:
            pass
        else:
            raise AssertionError("rename overwrote the competing output")
    if sha256(destination) != completed_hash or sha256(completed) != completed_hash:
        raise AssertionError("a completed output changed")
    if original_state != source_state(photos):
        raise AssertionError("a source photo changed")
    if list(destination.parent.glob("momentia-*")) or list(renderer.work_root.glob("job-*")):
        raise AssertionError("a temporary candidate or job directory remains")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, required=True, help="trusted local FFmpeg build")
    parser.add_argument("--scratch", type=Path, required=True, help="existing short local folder for synthetic data")
    parser.add_argument("--try-hardware", action="store_true", help="also require explicit hardware encoding")
    args = parser.parse_args()
    root = Path(tempfile.mkdtemp(prefix="run-", dir=args.scratch.resolve(strict=True)))
    renderer = Encoder(args.bin_dir, root)
    renderer.audit(root / "audit")

    # The Win32 extended path syntax is exercised even with LongPathsEnabled off.
    long_root = extended_path(root / "素材と出力" / ("入力用Ａ" * 20) / ("動画出力Ｂ" * 24))
    photos = fixtures(long_root / "写真")
    output = long_root / "書き出し"
    output.mkdir()
    original_state = source_state(photos)
    summary = {
        "fixture_tools": {"python": platform.python_version(), "pillow": pillow_version},
        "source_path_length": len(str(photos[0])) - 4,
        "output_path_length": len(str(output / "software-wide 確認.mp4")) - 4,
        "cases": {},
    }
    print(f"Evidence directory: {root}", flush=True)

    for hardware in ((False, True) if args.try_hardware else (False,)):
        mode = "hardware" if hardware else "software"
        for label, size in (("wide", WIDE), ("tall", TALL)):
            name = f"{mode}-{label}"
            video = output / f"{name} 確認.mp4"
            start = time.perf_counter()
            try:
                probe, mft_names = renderer.render(photos, video, size, hardware=hardware)
                elapsed = round(time.perf_counter() - start, 2)
                verify_pixels(renderer, video, size)
            except Exception as exc:
                if not hardware:
                    raise
                summary["cases"][name] = {"error": str(exc)}
                print(f"{name}: {exc}", flush=True)
                continue
            summary["cases"][name] = {
                "seconds_to_publish": elapsed, "bytes": video.stat().st_size,
                "size": size, "frame_count": int(probe["streams"][0]["nb_read_frames"]),
                "duration": probe["format"]["duration"], "sha256": sha256(video), "mft_names": mft_names,
            }
            (root / f"{name}-ffprobe.json").write_text(json.dumps(probe, indent=2) + "\n")
            print(f"{name}: passed ({elapsed:.2f} s)", flush=True)

    verify_failures(renderer, photos, output / "追加の確認.mp4", output / "software-wide 確認.mp4")
    if original_state != source_state(photos):
        raise AssertionError("the render modified a fixture")
    summary["failure_paths"] = ["existing output", "simulated ENOSPC", "active cancel", "rename collision"]
    summary["source_integrity"] = ["sha256", "mtime_ns"]
    (root / "results.json").write_text(json.dumps(summary, indent=2) + "\n")
    print("Failure paths passed", flush=True)
    return int(any("error" in case for case in summary["cases"].values()))


if __name__ == "__main__":
    raise SystemExit(main())
