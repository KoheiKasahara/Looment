use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fmt::Write as _,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{Control, Error, FPS, Phase, Preset, winfs::Directory, winjob::Runner};

pub(crate) const VERIFIED_BUILD: &str = "ffmpeg-9.1-74e4393595cf2b5857f0da925c4e0dd74ea306e5-p0-b";
const ENCODER_HASHES: &str = include_str!("../../../pocs/encoder/binary-sha256.json");
const STDOUT_LIMIT: usize = 2 * 1024 * 1024;

pub struct VerifiedEncoder {
    directory: Directory,
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
    provenance: [u8; 32],
    _binaries: Vec<File>,
}

impl VerifiedEncoder {
    /// Accept the exact native P0-B suite from a trusted, app-managed local directory.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let directory = Directory::open(path, false)?;
        let hashes: BTreeMap<String, String> =
            serde_json::from_str(ENCODER_HASHES).map_err(|_| Error::UnverifiedEncoder)?;
        // The Windows loader also checks the app directory for system imports.
        for entry in fs::read_dir(directory.path())? {
            let name = entry?.file_name();
            if Path::new(&name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
                && !hashes
                    .keys()
                    .any(|expected| OsStr::new(expected).eq_ignore_ascii_case(&name))
            {
                return Err(Error::UnverifiedEncoder);
            }
        }

        let mut binaries = Vec::new();
        for (name, expected) in &hashes {
            let mut file = directory.read(OsStr::new(name))?;
            let length = file.metadata()?.len();
            if length > 100_000_000 {
                return Err(Error::UnverifiedEncoder);
            }
            let digest = crate::transfer(&mut file, &mut std::io::sink(), length, || Ok(()))?;
            let mut observed = String::with_capacity(64);
            for byte in digest {
                write!(&mut observed, "{byte:02x}").expect("write to String");
            }
            if observed != *expected {
                return Err(Error::UnverifiedEncoder);
            }
            binaries.push(file);
        }
        Ok(Self {
            ffmpeg: directory.path().join("ffmpeg.exe"),
            ffprobe: directory.path().join("ffprobe.exe"),
            provenance: Sha256::digest(
                serde_json::to_vec(&hashes).map_err(|_| Error::UnverifiedEncoder)?,
            )
            .into(),
            directory,
            _binaries: binaries,
        })
    }

    pub(crate) fn provenance(&self) -> [u8; 32] {
        self.provenance
    }

    pub(crate) fn encode(
        &self,
        runner: &Runner<'_>,
        work: &Directory,
        preset: Preset,
        frames: u32,
        control: &Control,
    ) -> Result<(), Error> {
        // The handle-based suite remains pinned throughout the child runs.
        let (width, height) = preset.dimensions();
        let aspect = format!("{width}:{height}");
        let frames_arg = frames.to_string();
        let mut last_frame = 0;
        runner.run(
            &self.ffmpeg,
            work.path(),
            &[
                "-hide_banner",
                "-v",
                "error",
                "-xerror",
                "-nostdin",
                "-n",
                "-protocol_whitelist",
                "file",
                "-f",
                "image2",
                "-framerate",
                "1",
                "-start_number",
                "1",
                "-i",
                "%06d.ppm",
                "-map",
                "0:v:0",
                "-map_metadata",
                "-1",
                "-map_metadata:s:v",
                "-1",
                "-map_chapters",
                "-1",
                "-an",
                "-sn",
                "-dn",
                "-vf",
                "scale=out_color_matrix=bt709,format=nv12,fps=30",
                "-c:v",
                "h264_mf",
                "-hw_encoding",
                "0",
                "-b:v",
                "6M",
                "-frames:v",
                &frames_arg,
                "-aspect",
                &aspect,
                "-colorspace",
                "bt709",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "iec61966-2-1",
                "-color_range",
                "tv",
                "-progress",
                "progress.txt",
                "-movflags",
                "+faststart",
                "-f",
                "mp4",
                "partial.mp4",
            ],
            Phase::Encode,
            0,
            || {
                if let Some(frame) = progress_frame(work) {
                    last_frame = last_frame.max(frame.min(frames));
                }
                control.set(Phase::Encode, last_frame, frames);
            },
        )?;
        Ok(())
    }

    pub(crate) fn validate(
        &self,
        runner: &Runner<'_>,
        work: &Directory,
        preset: Preset,
        slots: u32,
        control: &Control,
    ) -> Result<(), Error> {
        control.set(Phase::Probe, 0, 0);
        let bytes = runner.run(
            &self.ffprobe,
            work.path(),
            &[
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-f",
                "mov",
                "-show_streams",
                "-show_format",
                "-show_chapters",
                "-count_frames",
                "-show_frames",
                "-show_entries",
                "frame=best_effort_timestamp:stream:format:chapter",
                "-of",
                "json",
                "partial.mp4",
            ],
            Phase::Probe,
            STDOUT_LIMIT,
            || {},
        )?;
        verify_probe(&bytes, preset, slots)?;

        control.set(Phase::Decode, 0, 0);
        runner.run(
            &self.ffmpeg,
            work.path(),
            &[
                "-hide_banner",
                "-v",
                "error",
                "-xerror",
                "-nostdin",
                "-err_detect",
                "explode",
                "-protocol_whitelist",
                "file",
                "-f",
                "mov",
                "-i",
                "partial.mp4",
                "-map",
                "0:v:0",
                "-c:v",
                "wrapped_avframe",
                "-f",
                "null",
                "-",
            ],
            Phase::Decode,
            0,
            || {},
        )?;
        Ok(())
    }

    pub(crate) fn directory(&self) -> &Path {
        self.directory.path()
    }
}

fn progress_frame(work: &Directory) -> Option<u32> {
    let mut file = work.read_shared(OsStr::new("progress.txt")).ok()?;
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(
        file.metadata().ok()?.len().saturating_sub(4096),
    ))
    .ok()?;
    file.take(4096).read_to_end(&mut bytes).ok()?;
    String::from_utf8_lossy(&bytes)
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("frame=")?.trim().parse().ok())
}

#[derive(Deserialize)]
struct Probe {
    frames: Vec<Frame>,
    streams: Vec<Stream>,
    chapters: Vec<serde_json::Value>,
    format: Container,
}

#[derive(Deserialize)]
struct Frame {
    best_effort_timestamp: i64,
}

#[derive(Deserialize)]
struct Stream {
    codec_type: String,
    codec_name: String,
    codec_tag_string: String,
    pix_fmt: String,
    width: u32,
    height: u32,
    sample_aspect_ratio: String,
    r_frame_rate: String,
    avg_frame_rate: String,
    time_base: String,
    nb_read_frames: String,
    duration: String,
    #[serde(default)]
    tags: BTreeMap<String, String>,
    #[serde(default)]
    side_data_list: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct Container {
    duration: String,
    #[serde(default)]
    tags: BTreeMap<String, String>,
}

fn verify_probe(bytes: &[u8], preset: Preset, slots: u32) -> Result<(), Error> {
    let probe: Probe = serde_json::from_slice(bytes).map_err(|_| Error::InvalidVideo)?;
    let [stream] = probe.streams.as_slice() else {
        return Err(Error::InvalidVideo);
    };
    let expected = slots * FPS;
    if !probe.chapters.is_empty()
        || stream.codec_type != "video"
        || stream.codec_name != "h264"
        || stream.codec_tag_string != "avc1"
        || stream.pix_fmt != "yuv420p"
        || (stream.width, stream.height) != preset.dimensions()
        || stream.sample_aspect_ratio != "1:1"
        || !rate_is_fps(&stream.r_frame_rate)
        || !rate_is_fps(&stream.avg_frame_rate)
        || stream.nb_read_frames.parse::<u32>().ok() != Some(expected)
        || probe.frames.len() != expected as usize
        || !within_one_frame(&stream.duration, slots)
        || !within_one_frame(&probe.format.duration, slots)
        || !stream.side_data_list.is_empty()
        || probe.format.tags.keys().any(|tag| {
            !matches!(
                tag.as_str(),
                "major_brand" | "minor_version" | "compatible_brands" | "encoder"
            )
        })
        || stream.tags.keys().any(|tag| {
            !matches!(
                tag.as_str(),
                "language" | "handler_name" | "vendor_id" | "encoder"
            )
        })
    {
        return Err(Error::InvalidVideo);
    }
    let (num, denom) = fraction(&stream.time_base).ok_or(Error::InvalidVideo)?;
    if probe.frames.iter().enumerate().any(|(index, frame)| {
        i128::from(frame.best_effort_timestamp) * i128::from(num) * i128::from(FPS)
            != index as i128 * i128::from(denom)
    }) {
        return Err(Error::InvalidVideo);
    }
    Ok(())
}

fn fraction(value: &str) -> Option<(u32, u32)> {
    let (num, denom) = value.split_once('/')?;
    let (num, denom): (u32, u32) = (num.parse().ok()?, denom.parse().ok()?);
    (num > 0 && denom > 0).then_some((num, denom))
}

fn rate_is_fps(value: &str) -> bool {
    fraction(value).is_some_and(|(num, denom)| u64::from(num) == u64::from(denom) * u64::from(FPS))
}

fn within_one_frame(value: &str, seconds: u32) -> bool {
    value
        .parse::<f64>()
        .is_ok_and(|value| (value - f64::from(seconds)).abs() <= 1.0 / f64::from(FPS))
}
