mod encoder;
mod guard;
mod probe;
mod soundtrack;
mod staging;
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
use momentia_image_poc::{MAX_ENCODED_BYTES, RENDER_NORMALIZATION_VERSION, WorkerBudget};
use momentia_windows_privacy::{Image, check_local_dumps};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
pub use soundtrack::{MAX_SOUNDTRACK_BYTES, Soundtrack, SoundtrackFormat};

use crate::{
    winfs::{Directory, check_name, move_same_volume, publish_handle},
    winjob::Runner,
};

const FPS: u32 = 30;
const MAX_SLOTS: usize = 120;
const MANIFEST_BYTES: u64 = 256 * 1024;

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
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Preset {
    Landscape1080p,
    Portrait1080p,
}

impl Preset {
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Landscape1080p => (1920, 1080),
            Self::Portrait1080p => (1080, 1920),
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
}

impl RenderPlan {
    fn validate(&self) -> Result<(), Error> {
        if !(1..=MAX_SLOTS).contains(&self.slots.len())
            || self
                .soundtrack
                .as_ref()
                .is_some_and(|track| !(1..=MAX_SOUNDTRACK_BYTES).contains(&track.byte_length))
            || self.slots.iter().enumerate().any(|(index, slot)| {
                slot.position as usize != index
                    || slot.reason.len() > 512
                    || !(1..=MAX_ENCODED_BYTES).contains(&slot.byte_length)
            })
            || [
                &self.versions.normalization,
                &self.versions.hash,
                &self.versions.metrics,
                &self.versions.selection,
            ]
            .iter()
            .any(|version| version.is_empty() || version.len() > 128)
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
        reason: momentia_image_poc::Skip,
    },
    InvalidVideo,
    /// The plan has music but the configured suite is the silent P0-B build.
    SoundtrackEncoder,
    SoundtrackUnavailable,
    SoundtrackChanged,
    SoundtrackUnsafePath,
    /// Not a recognized container, too large, or FFmpeg could not decode it.
    SoundtrackUnsupported,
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
    dump_policy: Option<fn(Image) -> io::Result<momentia_windows_privacy::DumpEnvironment>>,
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
        self.render_with_soundtrack(
            plan,
            output,
            None,
            protected_roots,
            timeout,
            control,
            locate,
        )
    }

    /// As `render`, with the backend-approved music file for `plan.soundtrack`.
    /// The file is only opened when the job holds no verified decoded PCM.
    #[allow(clippy::too_many_arguments)]
    pub fn render_with_soundtrack(
        &self,
        plan: RenderPlan,
        output: &Path,
        soundtrack: Option<&Path>,
        protected_roots: &[ProtectedRoot],
        timeout: Duration,
        control: &Control,
        mut locate: impl FnMut(AssetKey) -> Option<SourceLocation>,
    ) -> Result<Rendered, Error> {
        plan.validate()?;
        if plan.soundtrack.is_some() && !self.encoder.supports_soundtrack() {
            return Err(Error::SoundtrackEncoder);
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
        let mut destination = Sha256::new();
        for code in output.as_os_str().encode_wide() {
            destination.update(code.to_le_bytes());
        }
        let manifest = Manifest {
            version: 1,
            encoder_build: self.encoder.suite().build().into(),
            encoder_suite_sha256: self.encoder.provenance(),
            renderer_normalization: RENDER_NORMALIZATION_VERSION.into(),
            frame_count: slots * FPS,
            fps: FPS,
            dimensions: plan.preset.dimensions(),
            destination_id: destination.finalize().into(),
            soundtrack: plan
                .soundtrack
                .as_ref()
                .map(|_| soundtrack::SoundtrackOutput::new(slots, encoder::SOUNDTRACK_BITRATE)),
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
        for slot in &manifest.plan.slots {
            runner.check()?;
            control.set(Phase::Stage, slot.position, slots);
            let reused = stage.process(slot, &mut locate)?;
            reused_frames += usize::from(reused);
        }
        let mut reused_soundtrack = false;
        if let Some(track) = &manifest.plan.soundtrack {
            runner.check()?;
            control.set(Phase::Soundtrack, 0, 1);
            reused_soundtrack = stage.soundtrack(track, soundtrack, &self.encoder)?;
        }
        let with_soundtrack = manifest.plan.soundtrack.is_some();

        self.encoder.encode(
            &runner,
            &attempt,
            manifest.plan.preset,
            manifest.frame_count,
            with_soundtrack,
            control,
        )?;

        // Stage the exact encoded bytes on the destination volume. Keep the
        // encoder file pinned for validation from the private, short work path.
        let pending = tempfile::Builder::new()
            .prefix("momentia-")
            .tempdir_in(parent.path())?;
        let pending_directory = Directory::open(pending.path(), true)?;
        let pending_file = pending_directory.path().join("partial.mp4");
        let finished = attempt.read(OsStr::new("partial.mp4"))?;
        let bytes = finished.metadata()?.len();
        let max_output = maximum_output_bytes(slots);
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
            manifest.plan.preset,
            slots,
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
            duration_seconds: slots,
            sha256,
            reused_frames,
            reused_soundtrack,
            recovered_publication: false,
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
    if output.metadata()?.len() != saved.byte_length
        || !(1..=maximum_output_bytes(manifest.plan.slots.len() as u32))
            .contains(&saved.byte_length)
        || transfer(&mut output, &mut io::sink(), saved.byte_length, || {
            runner.check()
        })? != saved.sha256
    {
        return Err(Error::OutputExists);
    }
    Ok(Rendered {
        frame_count: manifest.frame_count,
        duration_seconds: manifest.plan.slots.len() as u32,
        sha256: saved.sha256,
        reused_frames: 0,
        reused_soundtrack: false,
        recovered_publication: true,
    })
}

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn maximum_output_bytes(slots: u32) -> u64 {
    u64::from(slots) * 4 * 1024 * 1024 + 16 * 1024 * 1024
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
