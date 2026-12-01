mod compose;
mod encoder;
mod guard;
mod probe;
mod soundtrack;
mod staging;
mod stream;
mod text;
mod winfs;
mod winjob;

use std::{
    ffi::OsStr,
    fmt,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub use encoder::{EncoderSuite, VerifiedEncoder};
pub use guard::{ProtectedRoot, RootKind};
use looment_images::{MAX_ENCODED_BYTES, RENDER_NORMALIZATION_VERSION, WorkerBudget};
use looment_windows_privacy::{Image, check_local_dumps};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
pub use soundtrack::{
    MAX_SOUNDTRACK_BYTES, Soundtrack, SoundtrackFormat, SoundtrackInfo, SoundtrackOptions,
};

use crate::{
    compose::{TimelineSegment, assemble_sequence, write_ppm_file},
    winfs::{Directory, check_name, move_same_volume, publish_handle},
    winjob::Runner,
};

const FPS: u32 = 30;
const MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
pub const DEFAULT_PHOTO_DURATION_MS: u32 = 1000;
pub const MIN_PHOTO_DURATION_MS: u32 = 500;
pub const MAX_PHOTO_DURATION_MS: u32 = 10_000;
pub const MIN_SLIDE_DURATION_MS: u32 = 1000;
pub const MAX_SLIDE_DURATION_MS: u32 = 10_000;
pub const DEFAULT_TRANSITION_DURATION_MS: u32 = 500;
pub const MIN_TRANSITION_DURATION_MS: u32 = 200;
pub const MAX_TRANSITION_DURATION_MS: u32 = 1500;
pub const DURATION_STEP_MS: u32 = 100;
pub const MAX_DURATION_MS: u32 = 600_000;

fn default_photo_duration_ms() -> u32 {
    DEFAULT_PHOTO_DURATION_MS
}

fn is_default_photo_duration_ms(value: &u32) -> bool {
    *value == DEFAULT_PHOTO_DURATION_MS
}

fn default_transition_duration_ms() -> u32 {
    DEFAULT_TRANSITION_DURATION_MS
}

fn is_default_transition_duration_ms(value: &u32) -> bool {
    *value == DEFAULT_TRANSITION_DURATION_MS
}

fn is_default_transition(value: &Transition) -> bool {
    *value == Transition::None
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum Transition {
    #[default]
    None,
    Crossfade,
    FadeBlack,
    SlideLeft,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum SlideTheme {
    #[default]
    Dark,
    Warm,
    Forest,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TitleSlide {
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
    pub duration_ms: u32,
    #[serde(default)]
    pub theme: SlideTheme,
}

impl TitleSlide {
    fn valid(&self) -> bool {
        !self.title.trim().is_empty()
            && !self.title.contains('\0')
            && self.title.chars().count() <= 80
            && !self.subtitle.contains('\0')
            && self.subtitle.chars().count() <= 120
            && (MIN_SLIDE_DURATION_MS..=MAX_SLIDE_DURATION_MS).contains(&self.duration_ms)
            && self.duration_ms.is_multiple_of(DURATION_STEP_MS)
    }
}

/// How a photo or clip whose shape differs from the frame is placed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum PhotoFit {
    #[default]
    Letterbox,
    BlurredBackground,
    Fill,
}

impl PhotoFit {
    pub(crate) fn image(self) -> looment_images::Fit {
        match self {
            Self::Letterbox => looment_images::Fit::Letterbox,
            Self::BlurredBackground => looment_images::Fit::BlurredBackground,
            Self::Fill => looment_images::Fit::Fill,
        }
    }
}

/// Size and bit rate of the encoded video. Frames are always composed at the
/// preset's 1080p size; `Light` scales them down to 720p for small files and
/// `High` spends twice the bits of `Standard` on the same frames.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum Quality {
    Light,
    #[default]
    Standard,
    High,
}

impl Quality {
    /// The encoded picture size for frames composed at `preset`.
    pub fn output_dimensions(self, preset: Preset) -> (u32, u32) {
        let (width, height) = preset.dimensions();
        match self {
            Self::Light => (width * 2 / 3, height * 2 / 3),
            Self::Standard | Self::High => (width, height),
        }
    }

    pub(crate) fn video_bitrate(self) -> &'static str {
        match self {
            Self::Light => "3M",
            Self::Standard => "6M",
            Self::High => "12M",
        }
    }
}

/// Slow zoom and pan over still photos.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum Motion {
    #[default]
    None,
    KenBurns,
}

/// What a slot's source file holds.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum SlotKind {
    #[default]
    Photo,
    /// An MP4/MOV video; a clip of the slot's length is cut from its middle.
    Video,
}

/// Music files per export: the main track and up to four more.
pub const MAX_SOUNDTRACK_TRACKS: usize = looment_frames::audio::MAX_TRACKS;

/// Largest video file copied for a clip.
pub const MAX_VIDEO_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Upper bound for all video files copied by one export.
pub const MAX_PLAN_VIDEO_BYTES: u64 = 24 * 1024 * 1024 * 1024;

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AssetKey {
    pub media_id: i64,
    pub revision_id: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    pub position: u32,
    pub selected: AssetKey,
    pub source: AssetKey,
    pub byte_length: u64,
    pub sha256: [u8; 32],
    pub byte_variant: u32,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_label: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub kind: SlotKind,
    /// A divider slide shown just before this slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapter: Option<TitleSlide>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Preset {
    Landscape1080p,
    Portrait1080p,
    Square1080p,
}

impl Preset {
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Landscape1080p => (1920, 1080),
            Self::Portrait1080p => (1080, 1920),
            Self::Square1080p => (1080, 1080),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Versions {
    pub normalization: String,
    pub hash: String,
    pub metrics: String,
    pub selection: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RenderPlan {
    pub job_id: u64,
    pub project_id: i64,
    pub project_revision: i64,
    pub selection_revision: i64,
    pub settings_sha256: [u8; 32],
    pub versions: Versions,
    pub preset: Preset,
    pub slots: Vec<Slot>,
    /// Absent in silent plans, so their stored form and manifests stay unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soundtrack: Option<Soundtrack>,
    #[serde(
        default = "default_photo_duration_ms",
        skip_serializing_if = "is_default_photo_duration_ms"
    )]
    pub photo_duration_ms: u32,
    #[serde(default, skip_serializing_if = "is_default_transition")]
    pub transition: Transition,
    #[serde(
        default = "default_transition_duration_ms",
        skip_serializing_if = "is_default_transition_duration_ms"
    )]
    pub transition_duration_ms: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_slide: Option<TitleSlide>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ending_slide: Option<TitleSlide>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub photo_fit: PhotoFit,
    #[serde(default, skip_serializing_if = "is_default")]
    pub motion: Motion,
    /// Start, volume and repeat of the music.
    #[serde(default, skip_serializing_if = "is_default")]
    pub soundtrack_options: SoundtrackOptions,
    /// Tracks played after `soundtrack`, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_soundtracks: Vec<Soundtrack>,
    /// Encoded size and bit rate; absent (Standard) keeps earlier manifests.
    #[serde(default, skip_serializing_if = "is_default")]
    pub quality: Quality,
    /// Move the cuts between photos onto nearby beats of the soundtrack.
    /// Requires a soundtrack; absent keeps earlier manifests unchanged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub beat_sync: bool,
}

impl RenderPlan {
    /// Moving photos and video clips are composed frame by frame and piped to
    /// the extended encoder suite instead of using an image sequence.
    pub fn needs_streaming(&self) -> bool {
        self.motion != Motion::None
            || self.beat_sync
            || self.slots.iter().any(|slot| slot.kind == SlotKind::Video)
    }

    pub fn total_duration_ms(&self) -> u32 {
        let opening = self.opening_slide.as_ref().map_or(0, |s| s.duration_ms);
        let ending = self.ending_slide.as_ref().map_or(0, |s| s.duration_ms);
        let photos = (self.slots.len() as u32).saturating_mul(self.photo_duration_ms);
        let chapters = self
            .slots
            .iter()
            .filter_map(|slot| slot.chapter.as_ref())
            .fold(0_u32, |sum, slide| sum.saturating_add(slide.duration_ms));
        opening
            .saturating_add(photos)
            .saturating_add(chapters)
            .saturating_add(ending)
    }

    pub fn total_frames(&self) -> u32 {
        (self.total_duration_ms() / DURATION_STEP_MS) * 3
    }

    fn is_simple_one_second_cuts(&self) -> bool {
        self.photo_duration_ms == DEFAULT_PHOTO_DURATION_MS
            && self.transition == Transition::None
            && self.opening_slide.is_none()
            && self.ending_slide.is_none()
            && self.slots.iter().all(|slot| slot.chapter.is_none())
    }

    fn validate(&self) -> Result<(), Error> {
        if self.slots.is_empty()
            || !(MIN_PHOTO_DURATION_MS..=MAX_PHOTO_DURATION_MS).contains(&self.photo_duration_ms)
            || !self.photo_duration_ms.is_multiple_of(DURATION_STEP_MS)
            || !(MIN_TRANSITION_DURATION_MS..=MAX_TRANSITION_DURATION_MS)
                .contains(&self.transition_duration_ms)
            || !self.transition_duration_ms.is_multiple_of(DURATION_STEP_MS)
            || self.opening_slide.as_ref().is_some_and(|s| !s.valid())
            || self.ending_slide.as_ref().is_some_and(|s| !s.valid())
            || self.total_duration_ms() == 0
            || self.total_duration_ms() > MAX_DURATION_MS
            || self
                .soundtrack
                .iter()
                .chain(&self.extra_soundtracks)
                .any(|track| !(1..=MAX_SOUNDTRACK_BYTES).contains(&track.byte_length))
            || (self.soundtrack.is_none()
                && (!self.extra_soundtracks.is_empty()
                    || self.soundtrack_options != SoundtrackOptions::default()))
            || (self.beat_sync && self.soundtrack.is_none())
            || self.extra_soundtracks.len() + 1 > looment_frames::audio::MAX_TRACKS
            || !self.soundtrack_options.frames().valid()
            || self.slots.iter().enumerate().any(|(index, slot)| {
                slot.position as usize != index
                    || slot.reason.len() > 512
                    || !(1..=match slot.kind {
                        SlotKind::Photo => MAX_ENCODED_BYTES,
                        SlotKind::Video => MAX_VIDEO_BYTES,
                    })
                        .contains(&slot.byte_length)
                    || slot.caption.as_ref().is_some_and(|text| {
                        text.trim().is_empty() || text.contains('\0') || text.chars().count() > 80
                    })
                    || slot.capture_label.as_ref().is_some_and(|text| {
                        text.trim().is_empty() || text.contains('\0') || text.chars().count() > 40
                    })
                    || slot.chapter.as_ref().is_some_and(|slide| !slide.valid())
            })
            || [
                &self.versions.normalization,
                &self.versions.hash,
                &self.versions.metrics,
                &self.versions.selection,
            ]
            .iter()
            .any(|version| version.is_empty() || version.len() > 128)
            || self
                .slots
                .iter()
                .filter(|slot| slot.kind == SlotKind::Video)
                .map(|slot| slot.byte_length)
                .sum::<u64>()
                > MAX_PLAN_VIDEO_BYTES
        {
            return Err(Error::InvalidManifest);
        }
        Ok(())
    }
}

/// A location returned by the trusted catalog adapter. The UI never sends paths here.
pub struct SourceLocation {
    pub approved_root: PathBuf,
    pub relative_file: PathBuf,
    pub identity: Option<SourceIdentity>,
}

/// Native volume and file IDs supplied by the catalog for a selected revision.
pub struct SourceIdentity {
    pub root: [u8; 24],
    pub file: [u8; 24],
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Phase {
    #[default]
    Ready,
    Stage,
    Soundtrack,
    Encode,
    Probe,
    Decode,
    Publish,
    Completed,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Progress {
    pub phase: Phase,
    pub completed: u32,
    pub total: u32,
}

/// Use one instance per invocation; read progress or cancel from another thread.
#[derive(Default)]
pub struct Control {
    cancelled: AtomicBool,
    progress: Mutex<Progress>,
}

impl Control {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn progress(&self) -> Progress {
        *self
            .progress
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn set(&self, phase: Phase, completed: u32, total: u32) {
        *self
            .progress
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Progress {
            phase,
            completed,
            total,
        };
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error {
    Io(io::ErrorKind),
    UnsafePath,
    InvalidManifest,
    ManifestConflict,
    Busy,
    UnverifiedEncoder,
    DumpPolicy,
    SourceUnavailable {
        position: u32,
    },
    SourceChanged {
        position: u32,
    },
    Image {
        position: u32,
        reason: looment_images::Skip,
    },
    InvalidVideo,
    /// The plan has music but the configured suite is the silent P0-B build.
    SoundtrackEncoder,
    SoundtrackUnavailable,
    SoundtrackChanged,
    SoundtrackUnsafePath,
    /// Not a recognized container, too large, or FFmpeg could not decode it.
    SoundtrackUnsupported,
    /// Zoom and pan or video clips need the extended encoder suite.
    ExtendedEncoder,
    /// A video clip could not be read or decoded.
    VideoClip,
    OutputExists,
    Cancelled,
    TimedOut,
    Runner,
    EncoderExit {
        phase: Phase,
        status: u32,
    },
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error.kind())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, format: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(format, "{self:?}")
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Eq, PartialEq)]
pub struct Rendered {
    pub frame_count: u32,
    pub duration_seconds: u32,
    pub sha256: [u8; 32],
    pub reused_frames: usize,
    pub reused_soundtrack: bool,
    pub recovered_publication: bool,
}

#[derive(Serialize, Deserialize, Eq, PartialEq)]
struct Manifest {
    version: u32,
    plan: RenderPlan,
    encoder_build: String,
    encoder_suite_sha256: [u8; 32],
    renderer_normalization: String,
    destination_id: [u8; 32],
    fps: u32,
    frame_count: u32,
    dimensions: (u32, u32),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    soundtrack: Option<soundtrack::SoundtrackOutput>,
}

#[derive(Serialize, Deserialize)]
struct PreparedPublication {
    sha256: [u8; 32],
    byte_length: u64,
}

pub struct Renderer {
    work_root: PathBuf,
    encoder: VerifiedEncoder,
    budget: WorkerBudget,
    #[cfg(test)]
    destination_write_limit: Option<usize>,
    #[cfg(test)]
    dump_policy: Option<fn(Image) -> io::Result<looment_windows_privacy::DumpEnvironment>>,
}

impl Renderer {
    /// Storage must be a dedicated application-owned, local directory. The suite
    /// path and publication paths come from trusted backend decisions.
    pub fn new(work_root: &Path, encoder: VerifiedEncoder) -> Result<Self, Error> {
        guard::validate_lexical(work_root, encoder.directory(), &[])?;
        Ok(Self {
            work_root: work_root.into(),
            encoder,
            budget: WorkerBudget::default(),
            #[cfg(test)]
            destination_write_limit: None,
            #[cfg(test)]
            dump_policy: None,
        })
    }

    /// Render from immutable selection evidence. The catalog resolver is only
    /// asked for an asset when its validated, complete staging is unavailable.
    pub fn render(
        &self,
        plan: RenderPlan,
        output: &Path,
        protected_roots: &[ProtectedRoot],
        timeout: Duration,
        control: &Control,
        locate: impl FnMut(AssetKey) -> Option<SourceLocation>,
    ) -> Result<Rendered, Error> {
        self.render_with_soundtrack(plan, output, &[], protected_roots, timeout, control, locate)
    }

    /// As `render`, with the backend-approved music files for
    /// `plan.soundtrack` followed by `plan.extra_soundtracks`. The files are
    /// only opened when the job holds no verified decoded PCM.
    #[allow(clippy::too_many_arguments)]
    pub fn render_with_soundtrack(
        &self,
        plan: RenderPlan,
        output: &Path,
        soundtrack: &[&Path],
        protected_roots: &[ProtectedRoot],
        timeout: Duration,
        control: &Control,
        mut locate: impl FnMut(AssetKey) -> Option<SourceLocation>,
    ) -> Result<Rendered, Error> {
        plan.validate()?;
        if plan.soundtrack.is_some() && !self.encoder.supports_soundtrack() {
            return Err(Error::SoundtrackEncoder);
        }
        if plan.needs_streaming() && !self.encoder.supports_extended() {
            return Err(Error::ExtendedEncoder);
        }
        let runner = Runner {
            cancel: &control.cancelled,
            deadline: Instant::now().checked_add(timeout).ok_or(Error::TimedOut)?,
        };
        runner.check()?;
        let output_name = output.file_name().ok_or(Error::UnsafePath)?;
        check_name(output_name)?;
        if !output
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
        {
            return Err(Error::UnsafePath);
        }
        let requested_parent = output.parent().ok_or(Error::UnsafePath)?;
        guard::validate_lexical(&self.work_root, requested_parent, protected_roots)?;

        let work = Directory::open(&self.work_root, false)?;
        let parent = Directory::open(requested_parent, true)?;
        guard::validate(&work, &parent, protected_roots)?;
        if overlaps(work.path(), self.encoder.directory())
            || parent.path().starts_with(work.path())
            || parent.path().starts_with(self.encoder.directory())
        {
            return Err(Error::UnsafePath);
        }
        let output = parent.path().join(output_name);
        let already_exists = match fs::symlink_metadata(&output) {
            Ok(_) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error.into()),
        };

        let _renderer_lock = work.lock()?;
        let slots = plan.slots.len() as u32;
        let total_duration_ms = plan.total_duration_ms();
        let total_frames = plan.total_frames();
        let mut destination = Sha256::new();
        for code in output.as_os_str().encode_wide() {
            destination.update(code.to_le_bytes());
        }
        let manifest = Manifest {
            version: 1,
            encoder_build: self.encoder.suite().build().into(),
            encoder_suite_sha256: self.encoder.provenance(),
            renderer_normalization: RENDER_NORMALIZATION_VERSION.into(),
            frame_count: total_frames,
            fps: FPS,
            dimensions: plan.preset.dimensions(),
            destination_id: destination.finalize().into(),
            soundtrack: plan.soundtrack.as_ref().map(|_| {
                soundtrack::SoundtrackOutput::new(total_duration_ms, encoder::SOUNDTRACK_BITRATE)
            }),
            plan,
        };
        let job_name = format!("job-{:016x}", manifest.plan.job_id);
        if already_exists {
            let completed =
                recover_publication(&work, &job_name, &manifest, &parent, output_name, &runner)?;
            control.set(Phase::Completed, manifest.frame_count, manifest.frame_count);
            return Ok(completed);
        }
        let check = check_local_dumps;
        #[cfg(test)]
        let check = self.dump_policy.unwrap_or(check);
        for image in [Image::Ffmpeg, Image::Ffprobe] {
            check(image).map_err(|_| Error::DumpPolicy)?;
        }
        let job = work.create_child(&job_name)?;
        let _lock = job.lock()?;
        freeze(&job, &manifest)?;

        let run = tempfile::Builder::new()
            .prefix("run-")
            .tempdir_in(job.path())?;
        let attempt = Directory::open(run.path(), false)?;
        let stage = staging::Stage {
            job: &job,
            attempt: &attempt,
            manifest: &manifest,
            budget: &self.budget,
            runner: &runner,
            output: parent.path(),
            work_root: work.path(),
            encoder_root: self.encoder.directory(),
        };
        let mut reused_frames = 0;
        let with_soundtrack = manifest.plan.soundtrack.is_some();
        let mut reused_soundtrack = false;
        if manifest.plan.needs_streaming() {
            let mut sources = Vec::with_capacity(manifest.plan.slots.len() + 2);
            let mut lengths = Vec::with_capacity(manifest.plan.slots.len() + 2);
            if let Some(opening) = &manifest.plan.opening_slide {
                sources.push(stream::Source::Slide(opening.clone()));
                lengths.push((opening.duration_ms / DURATION_STEP_MS) * 3);
            }
            let photo_frames = (manifest.plan.photo_duration_ms / DURATION_STEP_MS) * 3;
            // Where each slot's own segment sits among the slides.
            let mut photo_segments = Vec::with_capacity(manifest.plan.slots.len());
            for slot in &manifest.plan.slots {
                runner.check()?;
                control.set(Phase::Stage, slot.position, slots);
                if let Some(chapter) = &slot.chapter {
                    sources.push(stream::Source::Slide(chapter.clone()));
                    lengths.push((chapter.duration_ms / DURATION_STEP_MS) * 3);
                }
                photo_segments.push(lengths.len());
                let stem = format!("seg-{:06}", slot.position + 1);
                let text = stream::Text {
                    caption: slot.caption.clone(),
                    capture_label: slot.capture_label.clone(),
                };
                match slot.kind {
                    SlotKind::Photo => {
                        let reused = stage.process_base(slot, &stem, &mut locate)?;
                        reused_frames += usize::from(reused);
                        sources.push(stream::Source::Photo {
                            ppm: attempt.path().join(format!("{stem}.ppm")),
                            text,
                            motion: (manifest.plan.motion == Motion::KenBurns)
                                .then(|| looment_frames::KenBurns::for_position(slot.position)),
                        });
                    }
                    SlotKind::Video => {
                        let name = format!("clip-{:06}", slot.position + 1);
                        stage.snapshot_clip(slot, &format!("{name}.bin"), &mut locate)?;
                        sources.push(stream::Source::Clip { name, text });
                    }
                }
                lengths.push(photo_frames);
            }
            if let Some(ending) = &manifest.plan.ending_slide {
                sources.push(stream::Source::Slide(ending.clone()));
                lengths.push((ending.duration_ms / DURATION_STEP_MS) * 3);
            }
            if let Some(track) = &manifest.plan.soundtrack {
                runner.check()?;
                control.set(Phase::Soundtrack, 0, 1);
                reused_soundtrack = stage.soundtrack(track, soundtrack, &self.encoder)?;
            }
            if manifest.plan.beat_sync {
                // The verified PCM is the same for every attempt of this
                // plan, so the cuts are too.
                runner.check()?;
                let beats = staging::pcm_beats(&attempt)?;
                let aligned = align_to_beats(&manifest.plan, &beats.frames);
                for (&segment, length) in photo_segments.iter().zip(aligned.lengths) {
                    lengths[segment] = length;
                }
            }
            stream::render(
                &stream::Job {
                    encoder: &self.encoder,
                    runner: &runner,
                    attempt: &attempt,
                    preset: manifest.plan.preset,
                    quality: manifest.plan.quality,
                    fit: manifest.plan.photo_fit,
                    transition: manifest.plan.transition,
                    transition_duration_ms: manifest.plan.transition_duration_ms,
                    has_opening: manifest.plan.opening_slide.is_some(),
                    has_ending: manifest.plan.ending_slide.is_some(),
                    soundtrack: with_soundtrack,
                    control,
                },
                sources,
                &lengths,
            )?;
        } else {
            let input_framerate = if manifest.plan.is_simple_one_second_cuts() {
                for slot in &manifest.plan.slots {
                    runner.check()?;
                    control.set(Phase::Stage, slot.position, slots);
                    let stem = format!("{:06}", slot.position + 1);
                    let reused = stage.process(slot, &stem, &mut locate)?;
                    reused_frames += usize::from(reused);
                }
                "1".to_owned()
            } else {
                let mut segments = Vec::with_capacity(manifest.plan.slots.len() + 2);
                if let Some(opening) = &manifest.plan.opening_slide {
                    runner.check()?;
                    let pixels = text::render_title_slide(opening, manifest.dimensions)?;
                    let path = attempt.path().join("seg-opening.ppm");
                    write_ppm_file(&path, &pixels, manifest.dimensions)?;
                    segments.push(TimelineSegment {
                        base_ppm: path,
                        duration_frames: (opening.duration_ms / DURATION_STEP_MS) * 3,
                    });
                }
                let photo_frames = (manifest.plan.photo_duration_ms / DURATION_STEP_MS) * 3;
                for slot in &manifest.plan.slots {
                    runner.check()?;
                    control.set(Phase::Stage, slot.position, slots);
                    if let Some(chapter) = &slot.chapter {
                        let pixels = text::render_title_slide(chapter, manifest.dimensions)?;
                        let path = attempt
                            .path()
                            .join(format!("seg-{:06}-chapter.ppm", slot.position + 1));
                        write_ppm_file(&path, &pixels, manifest.dimensions)?;
                        segments.push(TimelineSegment {
                            base_ppm: path,
                            duration_frames: (chapter.duration_ms / DURATION_STEP_MS) * 3,
                        });
                    }
                    let stem = format!("seg-{:06}", slot.position + 1);
                    let reused = stage.process(slot, &stem, &mut locate)?;
                    reused_frames += usize::from(reused);
                    segments.push(TimelineSegment {
                        base_ppm: attempt.path().join(format!("{stem}.ppm")),
                        duration_frames: photo_frames,
                    });
                }
                if let Some(ending) = &manifest.plan.ending_slide {
                    runner.check()?;
                    let pixels = text::render_title_slide(ending, manifest.dimensions)?;
                    let path = attempt.path().join("seg-ending.ppm");
                    write_ppm_file(&path, &pixels, manifest.dimensions)?;
                    segments.push(TimelineSegment {
                        base_ppm: path,
                        duration_frames: (ending.duration_ms / DURATION_STEP_MS) * 3,
                    });
                }
                assemble_sequence(
                    &attempt,
                    &segments,
                    manifest.dimensions,
                    manifest.plan.transition,
                    manifest.plan.transition_duration_ms,
                    manifest.plan.opening_slide.is_some(),
                    manifest.plan.ending_slide.is_some(),
                    &runner,
                    control,
                )?
            };
            if let Some(track) = &manifest.plan.soundtrack {
                runner.check()?;
                control.set(Phase::Soundtrack, 0, 1);
                reused_soundtrack = stage.soundtrack(track, soundtrack, &self.encoder)?;
            }

            self.encoder.encode(
                &runner,
                &attempt,
                manifest.plan.preset,
                manifest.plan.quality,
                &input_framerate,
                manifest.frame_count,
                with_soundtrack,
                control,
            )?;
        }

        // Stage the exact encoded bytes on the destination volume. Keep the
        // encoder file pinned for validation from the private, short work path.
        let pending = tempfile::Builder::new()
            .prefix("looment-")
            .tempdir_in(parent.path())?;
        let pending_directory = Directory::open(pending.path(), true)?;
        let pending_file = pending_directory.path().join("partial.mp4");
        let finished = attempt.read(OsStr::new("partial.mp4"))?;
        let bytes = finished.metadata()?.len();
        let max_output = maximum_output_bytes(total_duration_ms);
        if bytes == 0 || bytes > max_output {
            return Err(Error::InvalidVideo);
        }
        let mut copy = File::create_new(&pending_file)?;
        let mut finished = finished;
        #[cfg(test)]
        let mut destination =
            tests::DestinationWriter::new(&mut copy, self.destination_write_limit);
        #[cfg(not(test))]
        let mut destination = &mut copy;
        let sha256 = transfer(&mut finished, &mut destination, bytes, || runner.check())?;
        copy.sync_all()?;
        drop(copy);
        self.encoder.validate(
            &runner,
            &attempt,
            manifest
                .plan
                .quality
                .output_dimensions(manifest.plan.preset),
            total_duration_ms,
            with_soundtrack,
            control,
        )?;

        runner.check()?;
        control.set(Phase::Publish, 0, 0);
        // Reopen with DELETE permission, re-verify its contents, and publish
        // via this exact handle. Windows will refuse an existing target name.
        drop(finished);
        let mut publish = pending_directory.read_for_publication(OsStr::new("partial.mp4"))?;
        if transfer(&mut publish, &mut io::sink(), bytes, || runner.check())? != sha256 {
            return Err(Error::InvalidVideo);
        }
        runner.check()?;
        let prepared = PreparedPublication {
            sha256,
            byte_length: bytes,
        };
        let receipt = serde_json::to_vec(&prepared).map_err(|_| Error::InvalidManifest)?;
        // Durable before the atomic rename. Successful recovery relies on the
        // prepared hash and a matching destination, not a second metadata write.
        write_atomic(&job, "publication.json", &receipt, true)?;
        runner.check()?;
        publish_handle(&publish, &output)?;

        control.set(Phase::Completed, manifest.frame_count, manifest.frame_count);
        Ok(Rendered {
            frame_count: manifest.frame_count,
            duration_seconds: total_duration_ms.div_ceil(1000),
            sha256,
            reused_frames,
            reused_soundtrack,
            recovered_publication: false,
        })
    }
}

/// Where the cuts between photos fall when a plan moves them onto beats.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BeatCuts {
    /// Each photo's length in 30 fps frames, in plan order.
    pub photo_frames: Vec<u32>,
    pub tempo_bpm: Option<u32>,
    /// Cuts placed on a beat.
    pub on_beat: u32,
}

fn opening_frames(plan: &RenderPlan) -> u32 {
    plan.opening_slide
        .as_ref()
        .map_or(0, |slide| (slide.duration_ms / DURATION_STEP_MS) * 3)
}

/// Each photo's length with the cuts moved onto beats. Chapter slides keep
/// their place and length, so every run of photos between them is aligned on
/// its own and keeps its total length.
fn align_to_beats(plan: &RenderPlan, beats: &[f64]) -> looment_frames::beats::Aligned {
    let photo_frames = (plan.photo_duration_ms / DURATION_STEP_MS) * 3;
    let mut lengths = Vec::with_capacity(plan.slots.len());
    let mut on_beat = 0;
    let mut start = opening_frames(plan);
    let mut index = 0;
    while index < plan.slots.len() {
        if let Some(chapter) = &plan.slots[index].chapter {
            start += (chapter.duration_ms / DURATION_STEP_MS) * 3;
        }
        let run = 1 + plan.slots[index + 1..]
            .iter()
            .take_while(|slot| slot.chapter.is_none())
            .count();
        let aligned = looment_frames::beats::align(photo_frames, run, start, beats);
        start += photo_frames * run as u32;
        on_beat += aligned.on_beat;
        lengths.extend(aligned.lengths);
        index += run;
    }
    looment_frames::beats::Aligned { lengths, on_beat }
}

impl Renderer {
    /// Decode the plan's music exactly as an export would and report where
    /// beat sync puts the cuts, so a preview can show the same timing. The
    /// music is copied and verified first; nothing is kept afterwards.
    pub fn beat_cuts(
        &self,
        plan: &RenderPlan,
        soundtrack: &[&Path],
        timeout: Duration,
        control: &Control,
    ) -> Result<BeatCuts, Error> {
        plan.validate()?;
        let track = plan.soundtrack.as_ref().ok_or(Error::InvalidManifest)?;
        if !self.encoder.supports_soundtrack() {
            return Err(Error::SoundtrackEncoder);
        }
        let tracks: Vec<&Soundtrack> = std::iter::once(track)
            .chain(plan.extra_soundtracks.iter())
            .collect();
        if soundtrack.len() != tracks.len() {
            return Err(Error::SoundtrackUnavailable);
        }
        let runner = Runner {
            cancel: &control.cancelled,
            deadline: Instant::now().checked_add(timeout).ok_or(Error::TimedOut)?,
        };
        let work = Directory::open(&self.work_root, false)?;
        let _renderer_lock = work.lock()?;
        let check = check_local_dumps;
        #[cfg(test)]
        let check = self.dump_policy.unwrap_or(check);
        check(Image::Ffmpeg).map_err(|_| Error::DumpPolicy)?;
        let scratch = tempfile::Builder::new()
            .prefix("beats-")
            .tempdir_in(work.path())?;
        let attempt = Directory::open(scratch.path(), false)?;
        let mut inputs = Vec::with_capacity(tracks.len());
        for (index, (track, path)) in tracks.iter().zip(soundtrack).enumerate() {
            let name = staging::soundtrack_input(index);
            staging::snapshot_music(
                &runner,
                &attempt,
                [work.path(), self.encoder.directory()],
                track,
                path,
                &name,
            )?;
            inputs.push((track.format, name));
        }
        control.set(Phase::Soundtrack, 0, 1);
        self.encoder
            .prepare_soundtrack(
                &runner,
                &attempt,
                &inputs,
                plan.soundtrack_options.frames(),
                plan.total_duration_ms(),
            )
            .map_err(|error| match error {
                Error::EncoderExit { .. } => Error::SoundtrackUnsupported,
                other => other,
            })?;
        let beats = staging::pcm_beats(&attempt)?;
        let aligned = align_to_beats(plan, &beats.frames);
        control.set(Phase::Completed, 1, 1);
        Ok(BeatCuts {
            photo_frames: aligned.lengths,
            tempo_bpm: beats.tempo_bpm,
            on_beat: aligned.on_beat,
        })
    }
}

impl Soundtrack {
    /// Record the exact bytes of a backend-approved local music file. The
    /// path must name a regular file on a fixed or removable local drive; the
    /// same handle checks as the photo snapshots reject links and online-only
    /// files. The path is not retained.
    pub fn inspect(path: &Path) -> Result<Self, Error> {
        let unavailable = |error| match error {
            Error::Io(_) => Error::SoundtrackUnavailable,
            Error::UnsafePath => Error::SoundtrackUnsafePath,
            other => other,
        };
        let name = path.file_name().ok_or(Error::SoundtrackUnsafePath)?;
        let parent = Directory::open(path.parent().ok_or(Error::SoundtrackUnsafePath)?, true)
            .map_err(unavailable)?;
        let mut file = parent.read(name).map_err(unavailable)?;
        let byte_length = file.metadata()?.len();
        if !(12..=MAX_SOUNDTRACK_BYTES).contains(&byte_length) {
            return Err(Error::SoundtrackUnsupported);
        }
        let mut head = [0; 12];
        file.read_exact(&mut head)?;
        let format = SoundtrackFormat::sniff(&head).ok_or(Error::SoundtrackUnsupported)?;
        file.seek(SeekFrom::Start(0))?;
        let sha256 =
            transfer(&mut file, &mut io::sink(), byte_length, || Ok(())).map_err(|error| {
                match error {
                    Error::InvalidManifest => Error::SoundtrackChanged,
                    other => other,
                }
            })?;
        Ok(Self {
            byte_length,
            sha256,
            format,
        })
    }

    /// Safely open a local music file and parse its format and playback
    /// duration in milliseconds without invoking external binaries.
    pub fn inspect_duration(path: &Path) -> Result<SoundtrackInfo, Error> {
        let unavailable = |error| match error {
            Error::Io(_) => Error::SoundtrackUnavailable,
            Error::UnsafePath => Error::SoundtrackUnsafePath,
            other => other,
        };
        let name = path.file_name().ok_or(Error::SoundtrackUnsafePath)?;
        let parent = Directory::open(path.parent().ok_or(Error::SoundtrackUnsafePath)?, true)
            .map_err(unavailable)?;
        let mut file = parent.read(name).map_err(unavailable)?;
        let byte_length = file.metadata()?.len();
        if !(12..=MAX_SOUNDTRACK_BYTES).contains(&byte_length) {
            return Err(Error::SoundtrackUnsupported);
        }
        let mut head = [0; 12];
        file.read_exact(&mut head)?;
        let format = SoundtrackFormat::sniff(&head).ok_or(Error::SoundtrackUnsupported)?;
        let duration_ms = soundtrack::parse_duration_ms(&mut file, byte_length, format)?;
        Ok(SoundtrackInfo {
            format,
            duration_ms,
        })
    }
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PreviewView {
    /// The size expected by v1 clients that omit the view.
    #[default]
    Standard,
    Movie,
    Photo,
    Detail,
}

/// A reduced JPEG of one approved photo for the in-app preview.
#[derive(Clone)]
pub struct PreviewFrame {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Only stand-alone photo views use this LRU. Their output depends on the
/// source bytes and orientation, not the current project's movie settings.
#[derive(Default)]
pub struct PhotoPreviewCache {
    entries: std::collections::VecDeque<(([u8; 32], PreviewView), PreviewFrame)>,
}

impl PhotoPreviewCache {
    pub fn photo(
        &mut self,
        work_root: &Path,
        location: &SourceLocation,
        byte_length: u64,
        sha256: [u8; 32],
        view: PreviewView,
    ) -> Result<PreviewFrame, Error> {
        let (mut file, _parent) = open_preview(work_root, location, byte_length)?;
        if let Some(i) = self
            .entries
            .iter()
            .position(|(key, _)| *key == (sha256, view))
        {
            // A file can be replaced or edited without changing its mtime and
            // length. Verify the approved handle even on a cache hit.
            if transfer(&mut file, &mut io::sink(), byte_length, || Ok(()))? != sha256 {
                return Err(Error::SourceChanged { position: 0 });
            }
            let entry = self.entries.remove(i).expect("existing cache entry");
            let frame = entry.1.clone();
            self.entries.push_back(entry);
            return Ok(frame);
        }
        let frame = encode_preview(file, sha256, None, view)?;
        // Bound both total compressed bytes and entry count.
        while self.entries.len() >= 8
            || self
                .entries
                .iter()
                .map(|(_, f)| f.jpeg.len())
                .sum::<usize>()
                + frame.jpeg.len()
                > 12_000_000
        {
            self.entries.pop_front();
        }
        self.entries.push_back(((sha256, view), frame.clone()));
        Ok(frame)
    }
}

fn open_preview(
    work_root: &Path,
    location: &SourceLocation,
    byte_length: u64,
) -> Result<(File, Directory), Error> {
    if !(1..=MAX_ENCODED_BYTES).contains(&byte_length) {
        return Err(Error::InvalidManifest);
    }
    let work = Directory::open(work_root, false)?;
    staging::open_approved_source(location, 0, byte_length, &[], &[work.path()])
}

pub fn preview_frame(
    work_root: &Path,
    location: &SourceLocation,
    byte_length: u64,
    sha256: [u8; 32],
    preset: Preset,
    fit: PhotoFit,
    view: PreviewView,
) -> Result<PreviewFrame, Error> {
    let (file, _parent) = open_preview(work_root, location, byte_length)?;
    let movie = Some((preset.dimensions(), fit.image()));
    let layout = match view {
        PreviewView::Standard | PreviewView::Movie => movie,
        PreviewView::Photo | PreviewView::Detail => None,
    };
    encode_preview(file, sha256, layout, view)
}

fn encode_preview(
    file: File,
    sha256: [u8; 32],
    layout: Option<((u32, u32), looment_images::Fit)>,
    view: PreviewView,
) -> Result<PreviewFrame, Error> {
    let (long_side, quality, max_bytes) = match view {
        PreviewView::Standard => (960, 85, 750_000),
        PreviewView::Movie => (1280, 85, 750_000),
        PreviewView::Photo => (1600, 85, 750_000),
        PreviewView::Detail => (3200, 93, 4_500_000),
    };
    let budget = WorkerBudget::default();
    let mut image = looment_images::decode_verified_file(file, sha256, &budget)
        .and_then(|image| image.into_preview(layout, long_side))
        .map_err(|reason| Error::Image {
            position: 0,
            reason,
        })?
        .into_image();
    // Keep the aspect ratio when a detailed frame exceeds its transport budget.
    loop {
        let (width, height) = image.dimensions();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality)
            .encode_image(&image)
            .map_err(|_| Error::InvalidVideo)?;
        if jpeg.len() <= max_bytes {
            return Ok(PreviewFrame {
                jpeg,
                width,
                height,
            });
        }
        image = image::imageops::resize(
            &image,
            (width * 3 / 4).max(1),
            (height * 3 / 4).max(1),
            image::imageops::FilterType::Triangle,
        );
    }
}

fn recover_publication(
    work: &Directory,
    job_name: &str,
    manifest: &Manifest,
    destination: &Directory,
    name: &OsStr,
    runner: &Runner<'_>,
) -> Result<Rendered, Error> {
    let job = match Directory::open(&work.path().join(job_name), false) {
        Ok(job) => job,
        Err(Error::Io(io::ErrorKind::NotFound)) => return Err(Error::OutputExists),
        Err(error) => return Err(error),
    };
    let _lock = job.lock()?;
    let old = read_json::<Manifest>(&job, "manifest.json", MANIFEST_BYTES)?;
    if old.as_ref() != Some(manifest) {
        return Err(Error::OutputExists);
    }
    let saved = read_json::<PreparedPublication>(&job, "publication.json", 4096)?
        .ok_or(Error::OutputExists)?;
    let mut output = destination.read(name).map_err(|error| match error {
        Error::UnsafePath => Error::OutputExists,
        _ => error,
    })?;
    let total_duration_ms = manifest.plan.total_duration_ms();
    if output.metadata()?.len() != saved.byte_length
        || !(1..=maximum_output_bytes(total_duration_ms)).contains(&saved.byte_length)
        || transfer(&mut output, &mut io::sink(), saved.byte_length, || {
            runner.check()
        })? != saved.sha256
    {
        return Err(Error::OutputExists);
    }
    Ok(Rendered {
        frame_count: manifest.frame_count,
        duration_seconds: total_duration_ms.div_ceil(1000),
        sha256: saved.sha256,
        reused_frames: 0,
        reused_soundtrack: false,
        recovered_publication: true,
    })
}

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn maximum_output_bytes(duration_ms: u32) -> u64 {
    u64::from(duration_ms.div_ceil(1000)) * 4 * 1024 * 1024 + 16 * 1024 * 1024
}

fn freeze(job: &Directory, manifest: &Manifest) -> Result<(), Error> {
    if let Some(existing) = read_json::<Manifest>(job, "manifest.json", MANIFEST_BYTES)? {
        if existing != *manifest {
            return Err(Error::ManifestConflict);
        }
        return Ok(());
    }
    let bytes = serde_json::to_vec(manifest).map_err(|_| Error::InvalidManifest)?;
    if bytes.len() as u64 > MANIFEST_BYTES {
        return Err(Error::InvalidManifest);
    }
    write_atomic(job, "manifest.json", &bytes, false)
}

fn read_json<T: DeserializeOwned>(
    job: &Directory,
    name: &str,
    limit: u64,
) -> Result<Option<T>, Error> {
    let file = match job.read(OsStr::new(name)) {
        Ok(file) => file,
        Err(Error::Io(io::ErrorKind::NotFound)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(Error::InvalidManifest);
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| Error::InvalidManifest)
}

fn write_atomic(
    dir: &Directory,
    name: &str,
    bytes: &[u8],
    replace_cache: bool,
) -> Result<(), Error> {
    let mut file = tempfile::NamedTempFile::new_in(dir.path())?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    let path = file.into_temp_path();
    move_same_volume(path.as_ref(), &dir.path().join(name), replace_cache)
}

fn transfer(
    read: &mut impl Read,
    write: &mut impl Write,
    expected_len: u64,
    mut check: impl FnMut() -> Result<(), Error>,
) -> Result<[u8; 32], Error> {
    let mut buf = [0; 64 * 1024];
    let mut total = 0_u64;
    let mut hash = Sha256::new();
    loop {
        check()?;
        let count = read.read(&mut buf)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > expected_len {
            return Err(Error::InvalidManifest);
        }
        hash.update(&buf[..count]);
        write.write_all(&buf[..count])?;
    }
    if total != expected_len {
        return Err(Error::InvalidManifest);
    }
    Ok(hash.finalize().into())
}

#[cfg(test)]
mod tests;
