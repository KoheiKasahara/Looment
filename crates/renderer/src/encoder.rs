use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fmt::Write as _,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use crate::{
    Control, Error, Phase, Preset, probe,
    soundtrack::{SAMPLE_RATE, SoundtrackFormat, fade_out_samples, samples_for_duration_ms},
    winfs::Directory,
    winjob::Runner,
};

pub(crate) const VERIFIED_BUILD: &str = "ffmpeg-9.1-74e4393595cf2b5857f0da925c4e0dd74ea306e5-p0-b";
pub(crate) const VERIFIED_SOUNDTRACK_BUILD: &str =
    "ffmpeg-9.1-74e4393595cf2b5857f0da925c4e0dd74ea306e5-bgm-1";
const ENCODER_HASHES: &str = include_str!("../../../pocs/encoder/binary-sha256.json");
// Empty until a reproduced Windows build of build-bgm.sh is registered.
const SOUNDTRACK_ENCODER_HASHES: &str =
    include_str!("../../../pocs/encoder/binary-sha256-bgm.json");
const STDOUT_LIMIT: usize = 2 * 1024 * 1024;
const SOUNDTRACK_STDOUT_LIMIT: usize = 6 * 1024 * 1024;
pub(crate) const SOUNDTRACK_BITRATE: &str = "192k";

/// Which registered FFmpeg configuration a directory holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EncoderSuite {
    /// The P0-B build: silent H.264 only.
    VideoOnly,
    /// The BGM build: P0-B plus local audio decoding and `aac_mf`.
    Soundtrack,
}

impl EncoderSuite {
    fn ledger(self) -> &'static str {
        match self {
            Self::VideoOnly => ENCODER_HASHES,
            Self::Soundtrack => SOUNDTRACK_ENCODER_HASHES,
        }
    }

    pub(crate) fn build(self) -> &'static str {
        match self {
            Self::VideoOnly => VERIFIED_BUILD,
            Self::Soundtrack => VERIFIED_SOUNDTRACK_BUILD,
        }
    }
}

pub struct VerifiedEncoder {
    directory: Directory,
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
    suite: EncoderSuite,
    provenance: [u8; 32],
    _binaries: Vec<File>,
}

/// A ledger counts only with the eight P0-B file names and lowercase SHA-256
/// values. An empty or partial ledger never verifies a directory.
pub(crate) fn registered(suite: EncoderSuite) -> Option<BTreeMap<String, String>> {
    let parse = |text| serde_json::from_str::<BTreeMap<String, String>>(text).ok();
    let reference = parse(ENCODER_HASHES)?;
    let ledger = parse(suite.ledger())?;
    (ledger.len() == 8
        && ledger.keys().eq(reference.keys())
        && ledger.values().all(|value| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        }))
    .then_some(ledger)
}

impl VerifiedEncoder {
    /// Accept an exact registered native suite from a trusted, app-managed local directory.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let directory = Directory::open(path, false)?;
        let hashes = registered(EncoderSuite::VideoOnly).ok_or(Error::UnverifiedEncoder)?;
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
        let mut observed = BTreeMap::new();
        for name in hashes.keys() {
            let mut file = directory.read(OsStr::new(name))?;
            let length = file.metadata()?.len();
            if length > 100_000_000 {
                return Err(Error::UnverifiedEncoder);
            }
            let digest = crate::transfer(&mut file, &mut std::io::sink(), length, || Ok(()))?;
            let mut hex = String::with_capacity(64);
            for byte in digest {
                write!(&mut hex, "{byte:02x}").expect("write to String");
            }
            observed.insert(name.clone(), hex);
            binaries.push(file);
        }
        let (suite, hashes) = [EncoderSuite::VideoOnly, EncoderSuite::Soundtrack]
            .into_iter()
            .find_map(|suite| {
                registered(suite)
                    .filter(|ledger| *ledger == observed)
                    .map(|ledger| (suite, ledger))
            })
            .ok_or(Error::UnverifiedEncoder)?;
        Ok(Self {
            ffmpeg: directory.path().join("ffmpeg.exe"),
            ffprobe: directory.path().join("ffprobe.exe"),
            suite,
            provenance: Sha256::digest(
                serde_json::to_vec(&hashes).map_err(|_| Error::UnverifiedEncoder)?,
            )
            .into(),
            directory,
            _binaries: binaries,
        })
    }

    pub fn suite(&self) -> EncoderSuite {
        self.suite
    }

    pub fn supports_soundtrack(&self) -> bool {
        self.suite == EncoderSuite::Soundtrack
    }

    pub(crate) fn provenance(&self) -> [u8; 32] {
        self.provenance
    }

    /// Decode the snapshot to exactly `duration_ms` of 48 kHz stereo PCM: trim a
    /// longer track, pad a shorter one with silence and fade out the end.
    pub(crate) fn prepare_soundtrack(
        &self,
        runner: &Runner<'_>,
        work: &Directory,
        format: SoundtrackFormat,
        duration_ms: u32,
    ) -> Result<(), Error> {
        let samples = samples_for_duration_ms(duration_ms);
        let fade = fade_out_samples(duration_ms);
        let filter = format!(
            "aresample={SAMPLE_RATE},aformat=sample_fmts=s16:channel_layouts=stereo,\
             atrim=end_sample={samples},apad=whole_len={samples},\
             afade=t=out:start_sample={}:nb_samples={fade}",
            samples - fade
        );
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
                format.demuxer(),
                "-i",
                "soundtrack.bin",
                "-map",
                "0:a:0",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-vn",
                "-sn",
                "-dn",
                "-af",
                &filter,
                "-c:a",
                "pcm_s16le",
                "-f",
                "s16le",
                "audio.pcm",
            ],
            Phase::Soundtrack,
            0,
            || {},
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(
        &self,
        runner: &Runner<'_>,
        work: &Directory,
        preset: Preset,
        input_framerate: &str,
        frames: u32,
        soundtrack: bool,
        control: &Control,
    ) -> Result<(), Error> {
        if soundtrack && !self.supports_soundtrack() {
            return Err(Error::UnverifiedEncoder);
        }
        // The handle-based suite remains pinned throughout the child runs.
        let (width, height) = preset.dimensions();
        let aspect = format!("{width}:{height}");
        let frames_arg = frames.to_string();
        let sample_rate = SAMPLE_RATE.to_string();
        let mut last_frame = 0;
        let inputs: &[&str] = &[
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
            input_framerate,
            "-start_number",
            "1",
            "-i",
            "%06d.ppm",
        ];
        let streams: &[&str] = if soundtrack {
            &[
                "-f",
                "s16le",
                "-sample_rate",
                &sample_rate,
                "-ch_layout",
                "stereo",
                "-i",
                "audio.pcm",
                "-map",
                "0:v:0",
                "-map",
                "1:a:0",
                "-map_metadata",
                "-1",
                "-map_metadata:s:v",
                "-1",
                "-map_metadata:s:a",
                "-1",
                "-map_chapters",
                "-1",
                "-c:a",
                "aac_mf",
                "-b:a",
                SOUNDTRACK_BITRATE,
                "-sn",
                "-dn",
            ]
        } else {
            &[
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
            ]
        };
        let video: &[&str] = &[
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
        ];
        let args: Vec<&str> = [inputs, streams, video].concat();
        runner.run(&self.ffmpeg, work.path(), &args, Phase::Encode, 0, || {
            if let Some(frame) = progress_frame(work) {
                last_frame = last_frame.max(frame.min(frames));
            }
            control.set(Phase::Encode, last_frame, frames);
        })?;
        Ok(())
    }

    pub(crate) fn validate(
        &self,
        runner: &Runner<'_>,
        work: &Directory,
        preset: Preset,
        duration_ms: u32,
        soundtrack: bool,
        control: &Control,
    ) -> Result<(), Error> {
        control.set(Phase::Probe, 0, 0);
        let (frames, limit) = if soundtrack {
            (
                "frame=stream_index,best_effort_timestamp,nb_samples:stream:format:chapter",
                SOUNDTRACK_STDOUT_LIMIT,
            )
        } else {
            (
                "frame=best_effort_timestamp:stream:format:chapter",
                STDOUT_LIMIT,
            )
        };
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
                frames,
                "-of",
                "json",
                "partial.mp4",
            ],
            Phase::Probe,
            limit,
            || {},
        )?;
        probe::verify(&bytes, preset, duration_ms, soundtrack)?;

        control.set(Phase::Decode, 0, 0);
        let streams: &[&str] = if soundtrack {
            &[
                "-map",
                "0:v:0",
                "-map",
                "0:a:0",
                "-c:v",
                "wrapped_avframe",
                "-c:a",
                "pcm_s16le",
            ]
        } else {
            &["-map", "0:v:0", "-c:v", "wrapped_avframe"]
        };
        let args: Vec<&str> = [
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
            ][..],
            streams,
            &["-f", "null", "-"],
        ]
        .concat();
        runner.run(&self.ffmpeg, work.path(), &args, Phase::Decode, 0, || {})?;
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
