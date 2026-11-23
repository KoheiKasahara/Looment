"""Windows-only renderer for the synthetic Phase 0 encoder suite."""

import hashlib
import json
import os
import shutil
import subprocess
import tempfile
from fractions import Fraction
from pathlib import Path

from PIL import Image, ImageOps


FPS = 30
WIDE = (1920, 1080)
TALL = (1080, 1920)
MAX_PIXELS = 20_000_000


class EncodeCancelled(Exception):
    pass


def extended_path(path):
    """Use Win32 extended-length syntax for local test data, including output."""
    path = path.absolute()
    if str(path).startswith("\\\\?\\"):
        return path
    if len(path.drive) != 2 or path.drive[1] != ":":
        raise ValueError("the PoC expects a local drive path")
    return Path("\\\\?\\" + str(path))


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


class Encoder:
    def __init__(self, bin_dir, work_root):
        if os.name != "nt":
            raise RuntimeError("Windows is required for Media Foundation")
        bin_dir = bin_dir.resolve(strict=True)
        self.ffmpeg = (bin_dir / "ffmpeg.exe").resolve(strict=True)
        self.ffprobe = (bin_dir / "ffprobe.exe").resolve(strict=True)
        self.work_root = work_root.resolve(strict=True)
        # CreateProcessW has a separate cwd limit even when file I/O supports
        # extended paths. Never use the destination or source as the child cwd.
        if len(str(self.work_root)) >= 200 or len(self.work_root.drive) != 2:
            raise ValueError("use a short local path for the work root")

    def run(self, exe, args, job, *, cancel=None):
        system_root = os.environ["SystemRoot"]
        env = {
            "SystemRoot": system_root,
            "PATH": str(Path(system_root) / "System32"),
            "TMP": str(job),
            "TEMP": str(job),
        }
        with subprocess.Popen(
            [str(exe), *args],
            executable=str(exe),
            shell=False,
            cwd=job,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        ) as process:
            try:
                while True:
                    if cancel is not None and process.poll() is None and cancel(job):
                        raise EncodeCancelled("cancelled while FFmpeg was active")
                    try:
                        stdout, stderr = process.communicate(timeout=0.02 if cancel else None)
                        break
                    except subprocess.TimeoutExpired:
                        continue
            except BaseException:
                process.kill()
                process.communicate()
                raise
        if process.returncode:
            message = stderr.decode("utf-8", errors="replace").strip()
            raise RuntimeError(f"{exe.name} exited with {process.returncode}: {message}")
        return stdout, stderr

    def audit(self, evidence):
        evidence.mkdir()
        binaries = sorted(self.ffmpeg.parent.glob("*.dll"))
        hashes = {path.name: sha256(path) for path in [self.ffmpeg, self.ffprobe, *binaries]}
        (evidence / "binary-sha256.json").write_text(json.dumps(hashes, indent=2) + "\n")
        for exe in (self.ffmpeg, self.ffprobe):
            outputs = {}
            for flag in ("version", "buildconf", "L", "encoders", "protocols"):
                stdout, stderr = self.run(exe, [f"-{flag}"], evidence)
                outputs[flag] = stdout
                (evidence / f"{exe.stem}-{flag}.txt").write_bytes(stdout + stderr)
            config = outputs["buildconf"]
            protocol_list = outputs["protocols"].split(b"Supported file protocols:", 1)[-1].split()
            if b"--disable-network" not in config or protocol_list != [
                b"Input:", b"file", b"Output:", b"file",
            ]:
                raise RuntimeError("expected a network-disabled FFmpeg with only file protocol")
            if any(flag in config for flag in (b"--enable-gpl", b"--enable-nonfree", b"--enable-version3")):
                raise RuntimeError("unexpected FFmpeg license configuration")
        stdout, stderr = self.run(self.ffmpeg, ["-h", "encoder=h264_mf"], evidence)
        (evidence / "ffmpeg-h264_mf.txt").write_bytes(stdout + stderr)

    def validate(self, job, size, photos):
        stdout, _ = self.run(self.ffprobe, [
            "-v", "error", "-protocol_whitelist", "file", "-f", "mov",
            "-show_streams", "-show_format", "-show_chapters", "-count_frames",
            "-show_frames", "-show_entries", "frame=best_effort_timestamp:stream:format:chapter",
            "-of", "json", "partial.mp4",
        ], job)
        probe = json.loads(stdout)
        if len(probe["streams"]) != 1 or probe["chapters"]:
            raise RuntimeError("expected one video stream and no chapters")
        stream = probe["streams"][0]
        container = probe["format"]
        if (
            stream["codec_type"] != "video" or stream["codec_name"] != "h264"
            or stream["codec_tag_string"] != "avc1" or stream["pix_fmt"] != "yuv420p"
            or (stream["width"], stream["height"]) != size
            or stream["sample_aspect_ratio"] != "1:1"
            or Fraction(stream["r_frame_rate"]) != FPS
            or Fraction(stream["avg_frame_rate"]) != FPS
            or int(stream["nb_read_frames"]) != FPS * photos
            or any(abs(Fraction(entry["duration"]) - photos) > Fraction(1, FPS)
                   for entry in (container, stream))
        ):
            raise RuntimeError(f"unexpected video properties: {stream}")
        time_base = Fraction(stream["time_base"])
        frames = probe.pop("frames")
        if len(frames) != FPS * photos or any(
            frame["best_effort_timestamp"] * time_base != Fraction(index, FPS)
            for index, frame in enumerate(frames)
        ):
            raise RuntimeError("video frames are not spaced at 30 fps from time zero")
        if (
            set(container.get("tags", {})) - {"major_brand", "minor_version", "compatible_brands", "encoder"}
            or set(stream.get("tags", {})) - {"language", "handler_name", "vendor_id", "encoder"}
            or stream.get("side_data_list")
        ):
            raise RuntimeError("unexpected MP4 metadata or stream side data")
        self.run(self.ffmpeg, [
            "-hide_banner", "-v", "error", "-xerror", "-nostdin", "-err_detect", "explode",
            "-protocol_whitelist", "file", "-f", "mov", "-i", "partial.mp4",
            "-map", "0:v:0", "-c:v", "wrapped_avframe", "-f", "null", "-",
        ], job)
        return probe

    def render(self, sources, destination, size, *, hardware=False, cancel=None):
        if size not in (WIDE, TALL) or not 1 <= len(sources) <= 30:
            raise ValueError("expected 1–30 photos and either 1080p preset")
        destination = extended_path(destination)
        if destination.exists():
            raise FileExistsError("the output already exists")
        with tempfile.TemporaryDirectory(prefix="job-", dir=self.work_root) as owned:
            job = Path(owned)
            for index, source in enumerate(sources, start=1):
                stage(extended_path(source), job / f"{index:06d}.ppm", size)
            _, log = self.run(self.ffmpeg, [
                "-hide_banner", "-v", "info", "-xerror", "-nostdin", "-n",
                "-protocol_whitelist", "file", "-f", "image2", "-framerate", "1",
                "-start_number", "1", "-i", "%06d.ppm", "-map", "0:v:0",
                "-map_metadata", "-1", "-map_metadata:s:v", "-1", "-map_chapters", "-1",
                "-an", "-sn", "-dn", "-vf", "scale=out_color_matrix=bt709,format=nv12,fps=30",
                "-c:v", "h264_mf", "-hw_encoding", "1" if hardware else "0", "-b:v", "6M",
                "-aspect", f"{size[0]}:{size[1]}",
                "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "iec61966-2-1",
                "-color_range", "tv", "-movflags", "+faststart", "-f", "mp4", "partial.mp4",
            ], job, cancel=cancel)
            probe = self.validate(job, size, len(sources))
            publish(job / "partial.mp4", destination)
            mft_names = [line.split("MFT name: ", 1)[1] for line in log.decode(errors="replace").splitlines()
                         if "MFT name: " in line]
            return probe, mft_names


def stage(source, destination, size):
    with source.open("rb") as stream, Image.open(stream, formats=("JPEG", "PNG")) as image:
        if image.width * image.height > MAX_PIXELS or image.info.get("icc_profile"):
            raise ValueError("the PoC accepts bounded SDR images without embedded ICC profiles")
        oriented = ImageOps.exif_transpose(image)
        rgba = oriented.convert("RGBA")
        fitted = ImageOps.contain(rgba, size, Image.Resampling.LANCZOS)
        canvas = Image.new("RGB", size)
        offset = ((size[0] - fitted.width) // 2, (size[1] - fitted.height) // 2)
        canvas.paste(fitted, offset, fitted.getchannel("A"))
        # PPM staging contains only the RGB raster. Original paths and EXIF
        # data never become part of an FFmpeg argument or input container.
        with destination.open("xb") as output:
            canvas.save(output, format="PPM")


def publish(validated, destination):
    # Only this directory is owned by the job. A failed rename may mean
    # another exporter just published to the requested destination.
    with tempfile.TemporaryDirectory(prefix="momentia-", dir=destination.parent) as owned:
        pending = Path(owned) / "partial.mp4"
        with validated.open("rb") as source, pending.open("xb") as output:
            shutil.copyfileobj(source, output, length=1024 * 1024)
            output.flush()
            os.fsync(output.fileno())
        if sha256(pending) != sha256(validated):
            raise RuntimeError("temporary MP4 does not match the validated video")
        # os.rename on Windows raises FileExistsError for existing targets.
        pending.rename(destination)
