use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fmt::Write as _,
    fs::{self, File},
    io::{BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use crate::{
    Control, Error, Phase, Preset, Quality, probe,
    soundtrack::{SAMPLE_RATE, SoundtrackFormat, fade_out_samples, samples_for_duration_ms},
    winfs::Directory,
    winjob::Runner,
};

pub(crate) const VERIFIED_BUILD: &str = "ffmpeg-9.1-74e4393595cf2b5857f0da925c4e0dd74ea306e5-p0-b";
pub(crate) const VERIFIED_SOUNDTRACK_BUILD: &str =
    "ffmpeg-9.1-74e4393595cf2b5857f0da925c4e0dd74ea306e5-bgm-2";
const ENCODER_HASHES: &str = include_str!("../../../tools/encoder/binary-sha256.json");
const SOUNDTRACK_ENCODER_HASHES: &str =
    include_str!("../../../tools/encoder/binary-sha256-bgm.json");
const STDOUT_LIMIT: usize = 2 * 1024 * 1024;
const SOUNDTRACK_STDOUT_LIMIT: usize = 6 * 1024 * 1024;
pub(crate) const SOUNDTRACK_BITRATE: &str = "192k";

/// Which registered FFmpeg configuration a directory holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EncoderSuite {
    /// The P0-B build: silent H.264 only.
    VideoOnly,
    /// The extended build: P0-B plus local audio decoding, `aac_mf`, raw
    /// frame input over a pipe and H.264/HEVC clip decoding.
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

    /// The extended suite also streams raw frames (zoom and pan) and decodes
    /// H.264/HEVC clips from phone videos.
    pub fn supports_extended(&self) -> bool {
        self.suite == EncoderSuite::Soundtrack
    }

    pub(crate) fn provenance(&self) -> [u8; 32] {
        self.provenance
    }

    /// Decode the snapshots to exactly `duration_ms` of 48 kHz stereo PCM:
    /// join the tracks, skip to the start, loop or trim, set the volume, pad
    /// with silence and fade out the end.
    pub(crate) fn prepare_soundtrack(
        &self,
        runner: &Runner<'_>,
        work: &Directory,
        inputs: &[(SoundtrackFormat, String)],
        options: looment_frames::audio::AudioOptions,
        duration_ms: u32,
    ) -> Result<(), Error> {
        let samples = samples_for_duration_ms(duration_ms);
        let fade = fade_out_samples(duration_ms);
        if inputs.len() > 1 && options.crossfade_ms > 0 {
            // Decode one track at a time and keep only the music the video
            // can play, so long tracks are not held in memory whole.
            let mut joiner = looment_frames::audio::PcmJoiner::new(options, samples)
                .ok_or(Error::InvalidManifest)?;
            let normalize =
                format!("aresample={SAMPLE_RATE},aformat=sample_fmts=s16:channel_layouts=stereo");
            for (index, (format, name)) in inputs.iter().enumerate() {
                let pcm_name = format!("track-{index}.pcm");
                let args: Vec<&str> = vec![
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
                    name.as_str(),
                    "-map",
                    "0:a:0",
                    "-af",
                    normalize.as_str(),
                    "-map_metadata",
                    "-1",
                    "-map_chapters",
                    "-1",
                    "-vn",
                    "-sn",
                    "-dn",
                    "-c:a",
                    "pcm_s16le",
                    "-f",
                    "s16le",
                    pcm_name.as_str(),
                ];
                runner.run(
                    &self.ffmpeg,
                    work.path(),
                    &args,
                    Phase::Soundtrack,
                    0,
                    || {},
                )?;
                let pcm_path = work.path().join(&pcm_name);
                let file = File::open(&pcm_path)?;
                let frames = usize::try_from(file.metadata()?.len() / 4)
                    .map_err(|_| Error::InvalidManifest)?;
                // The reader is dropped (and the file closed) before removal.
                let pushed = joiner.push_track(frames, BufReader::new(file));
                let _ = fs::remove_file(&pcm_path);
                pushed?;
            }
            let joined = joiner.finish(fade).ok_or(Error::InvalidManifest)?;
            fs::write(work.path().join("audio.pcm"), &joined)?;
            return Ok(());
        }
        let (filter, complex) =
            looment_frames::audio::soundtrack_filter(inputs.len(), options, samples, fade)
                .ok_or(Error::InvalidManifest)?;
        let mut args: Vec<&str> = vec![
            "-hide_banner",
            "-v",
            "error",
            "-xerror",
            "-nostdin",
            "-n",
            "-protocol_whitelist",
            "file",
        ];
        for (format, name) in inputs {
            args.extend(["-f", format.demuxer(), "-i", name.as_str()]);
        }
        if complex {
            args.extend(["-filter_complex", filter.as_str(), "-map", "[out]"]);
        } else {
            args.extend(["-map", "0:a:0", "-af", filter.as_str()]);
        }
        args.extend([
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-vn",
            "-sn",
            "-dn",
            "-c:a",
            "pcm_s16le",
            "-f",
            "s16le",
            "audio.pcm",
        ]);
        runner.run(
            &self.ffmpeg,
            work.path(),
            &args,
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
        quality: Quality,
        input_framerate: &str,
        frames: u32,
        soundtrack: bool,
        control: &Control,
    ) -> Result<(), Error> {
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
        let args = self.output_args(inputs, preset, quality, frames, soundtrack)?;
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut last_frame = 0;
        runner.run(&self.ffmpeg, work.path(), &args, Phase::Encode, 0, || {
            if let Some(frame) = progress_frame(work) {
                last_frame = last_frame.max(frame.min(frames));
            }
            control.set(Phase::Encode, last_frame, frames);
        })?;
        Ok(())
    }

    /// Encode raw RGB24 frames at 30 fps written by `feed` to the encoder's
    /// standard input. Only the extended suite reads pipes and raw video.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_stream(
        &self,
        runner: &Runner<'_>,
        work: &Directory,
        preset: Preset,
        quality: Quality,
        frames: u32,
        soundtrack: bool,
        feed: impl FnOnce(&mut File) -> Result<(), Error> + Send,
    ) -> Result<(), Error> {
        if !self.supports_extended() {
            return Err(Error::ExtendedEncoder);
        }
        let (width, height) = preset.dimensions();
        let size = format!("{width}x{height}");
        let inputs: &[&str] = &[
            "-hide_banner",
            "-v",
            "error",
            "-xerror",
            "-nostdin",
            "-n",
            "-protocol_whitelist",
            "file,pipe",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgb24",
            "-video_size",
            &size,
            "-framerate",
            "30",
            "-i",
            "pipe:0",
        ];
        let args = self.output_args(inputs, preset, quality, frames, soundtrack)?;
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        runner.run_with_input(&self.ffmpeg, work.path(), &args, Phase::Encode, || {}, feed)
    }

    fn output_args(
        &self,
        inputs: &[&str],
        preset: Preset,
        quality: Quality,
        frames: u32,
        soundtrack: bool,
    ) -> Result<Vec<String>, Error> {
        if soundtrack && !self.supports_soundtrack() {
            return Err(Error::UnverifiedEncoder);
        }
        let (width, height) = preset.dimensions();
        let aspect = format!("{width}:{height}");
        let filter = video_filter(preset, quality);
        let frames_arg = frames.to_string();
        let sample_rate = SAMPLE_RATE.to_string();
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
            &filter,
            "-c:v",
            "h264_mf",
            "-hw_encoding",
            "0",
            "-b:v",
            quality.video_bitrate(),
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
        Ok([inputs, streams, video]
            .concat()
            .into_iter()
            .map(str::to_owned)
            .collect())
    }

    /// Read a copied video clip's displayed size (after rotation) and length.
    pub(crate) fn probe_clip(
        &self,
        runner: &Runner<'_>,
        work: &Directory,
        input: &str,
    ) -> Result<probe::ClipInfo, Error> {
        if !self.supports_extended() {
            return Err(Error::ExtendedEncoder);
        }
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
                "-of",
                "json",
                input,
            ],
            Phase::Stage,
            256 * 1024,
            || {},
        )?;
        probe::clip_info(&bytes).ok_or(Error::VideoClip)
    }

    /// Decode `frames` frames of 30 fps RGB24 at exactly `size`, starting at
    /// `start_ms`, into `output` (raw, no header). Fewer frames are written
    /// when the clip ends early.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn decode_clip(
        &self,
        runner: &Runner<'_>,
        work: &Directory,
        input: &str,
        start_ms: u32,
        frames: u32,
        (width, height): (u32, u32),
        output: &str,
    ) -> Result<(), Error> {
        if !self.supports_extended() {
            return Err(Error::ExtendedEncoder);
        }
        let start = format!("{}.{:03}", start_ms / 1000, start_ms % 1000);
        let filter = format!("scale={width}:{height}:flags=area,fps=30,format=rgb24");
        let frames = frames.to_string();
        runner
            .run(
                &self.ffmpeg,
                work.path(),
                &[
                    "-hide_banner",
                    "-v",
                    "error",
                    "-nostdin",
                    "-n",
                    "-protocol_whitelist",
                    "file",
                    "-ss",
                    &start,
                    "-f",
                    "mov",
                    "-i",
                    input,
                    "-map",
                    "0:v:0",
                    "-map_metadata",
                    "-1",
                    "-an",
                    "-sn",
                    "-dn",
                    "-vf",
                    &filter,
                    "-frames:v",
                    &frames,
                    "-c:v",
                    "rawvideo",
                    "-f",
                    "rawvideo",
                    output,
                ],
                Phase::Stage,
                0,
                || {},
            )
            .map_err(|error| match error {
                Error::EncoderExit { .. } => Error::VideoClip,
                other => other,
            })?;
        Ok(())
    }

    /// Decode `samples` stereo 48 kHz s16le samples of the first audio stream
    /// of a copied video clip, starting at `start_ms`, into `output`.
    pub(crate) fn decode_clip_audio(
        &self,
        runner: &Runner<'_>,
        work: &Directory,
        input: &str,
        start_ms: u32,
        samples: u32,
        output: &str,
    ) -> Result<(), Error> {
        if !self.supports_extended() {
            return Err(Error::ExtendedEncoder);
        }
        let start = format!("{}.{:03}", start_ms / 1000, start_ms % 1000);
        let filter = format!(
            "aresample={SAMPLE_RATE},aformat=sample_fmts=s16:channel_layouts=stereo,\
             atrim=end_sample={samples},apad=whole_len={samples}"
        );
        runner
            .run(
                &self.ffmpeg,
                work.path(),
                &[
                    "-hide_banner",
                    "-v",
                    "error",
                    "-nostdin",
                    "-n",
                    "-protocol_whitelist",
                    "file",
                    "-ss",
                    &start,
                    "-f",
                    "mov",
                    "-i",
                    input,
                    "-map",
                    "0:a:0",
                    "-map_metadata",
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
                    output,
                ],
                Phase::Soundtrack,
                0,
                || {},
            )
            .map_err(|error| match error {
                Error::EncoderExit { .. } => Error::VideoClip,
                other => other,
            })?;
        Ok(())
    }

    /// Decode 1..5 music tracks at 8 kHz stereo s16le for fast waveform analysis.
    pub(crate) fn decode_waveform_pcm(
        &self,
        runner: &Runner<'_>,
        work: &Directory,
        inputs: &[(SoundtrackFormat, String)],
        output: &str,
    ) -> Result<(), Error> {
        if !self.supports_soundtrack() {
            return Err(Error::SoundtrackEncoder);
        }
        let normalize = "aresample=8000,aformat=sample_fmts=s16:channel_layouts=stereo";
        let mut args: Vec<String> = [
            "-hide_banner",
            "-v",
            "error",
            "-xerror",
            "-nostdin",
            "-n",
            "-protocol_whitelist",
            "file",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        for (format, name) in inputs {
            args.extend([
                "-f".to_owned(),
                format.demuxer().to_owned(),
                "-i".to_owned(),
                name.clone(),
            ]);
        }
        if inputs.len() == 1 {
            args.extend([
                "-map".to_owned(),
                "0:a:0".to_owned(),
                "-af".to_owned(),
                normalize.to_owned(),
            ]);
        } else {
            let mut graph = String::new();
            for i in 0..inputs.len() {
                let _ = write!(&mut graph, "[{i}:a:0]{normalize}[t{i}];");
            }
            for i in 0..inputs.len() {
                let _ = write!(&mut graph, "[t{i}]");
            }
            let _ = write!(&mut graph, "concat=n={}:v=0:a=1[out]", inputs.len());
            args.extend([
                "-filter_complex".to_owned(),
                graph,
                "-map".to_owned(),
                "[out]".to_owned(),
            ]);
        }
        args.extend(
            [
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-vn",
                "-sn",
                "-dn",
                "-c:a",
                "pcm_s16le",
                "-f",
                "s16le",
                output,
            ]
            .into_iter()
            .map(str::to_owned),
        );
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        runner.run(
            &self.ffmpeg,
            work.path(),
            &arg_refs,
            Phase::Soundtrack,
            0,
            || {},
        )?;
        Ok(())
    }

    pub(crate) fn validate(
        &self,
        runner: &Runner<'_>,
        work: &Directory,
        dimensions: (u32, u32),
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
                "-threads:v",
                "0",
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
        probe::verify(&bytes, dimensions, duration_ms, soundtrack)?;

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

/// The output filter: BT.709 4:2:0 at 30 fps, scaled down (Lanczos) for the
/// light quality. Standard and High keep the earlier filter exactly.
pub(crate) fn video_filter(preset: Preset, quality: Quality) -> String {
    let base = "out_color_matrix=bt709,format=nv12,fps=30";
    if quality.output_dimensions(preset) == preset.dimensions() {
        return format!("scale={base}");
    }
    let (width, height) = quality.output_dimensions(preset);
    format!("scale=w={width}:h={height}:flags=lanczos:{base}")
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
