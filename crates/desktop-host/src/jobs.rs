use crate::{
    core::{Core, RevisionArgs},
    protocol::{Fault, Request, Result},
};
use looment_catalog::{
    ExactContent, JobId, JobState, MediaId, MediaWorker, RevisionId, SourceId, SourceKind,
};
use looment_projects as projects;
use looment_renderer as renderer;
use projects::{ManifestSeed, OutputLayout};
use renderer::{
    Control, Phase, ProtectedRoot, RenderPlan, Renderer, RootKind, Soundtrack, SoundtrackOptions,
    VerifiedEncoder,
};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

mod import_preview;
use import_preview::{Gallery, PageRequest};

const SCAN_TIME: Duration = Duration::from_secs(90);
// Listing a large personal folder (thousands of files) on a slow disk. One
// listing is one worker request, which the worker caps at five minutes.
const FOLDER_SCAN_TIME: Duration = Duration::from_secs(5 * 60);
const WORKER_REQUEST_TIME: Duration = Duration::from_secs(300);
// Upper bound per photo or video for one approved analysis run.
const ANALYSIS_TIME_PER_ITEM: Duration = Duration::from_secs(3);
const EXPORT_TIME: Duration = Duration::from_secs(360);
/// Copying and decoding up to five tracks for the beat preview.
const BEAT_TIME: Duration = Duration::from_secs(120);
const JOBS_PAGE_LIMIT: u32 = 100;
// Old scan jobs were pinned to the single demo source. Old exports already
// stored their owning project in the immutable render plan.
const JOB_SCOPE: &str = "COALESCE(
    (SELECT project_id FROM desktop_job_projects WHERE job_id=desktop_jobs.id),
    CASE
        WHEN kind='scan' AND source_id=?1 THEN ?2
        WHEN kind='export' AND json_valid(CAST(plan AS TEXT))
            THEN json_extract(CAST(plan AS TEXT),'$.project_id')
    END)=?2";
const JOB_COLUMNS: &str = "kind,id,state,completed,total,code,
    EXISTS(SELECT 1 FROM desktop_job_analysis WHERE job_id=desktop_jobs.id)";

pub struct Host {
    core: Option<Core>,
    worker: Arc<MediaWorker>,
    protected: Vec<ProtectedRoot>,
    encoder: Encoder,
    active: Option<Active>,
    // Set when a job thread panicked and took the Core with it.
    failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Scan,
    Export,
}

impl Kind {
    fn code(self) -> &'static str {
        match self {
            Self::Scan => "scan",
            Self::Export => "export",
        }
    }
}

#[derive(Deserialize)]
struct JobKey {
    kind: Kind,
    job_id: i64,
}

#[derive(Deserialize)]
struct JobsPageArg {
    before: Option<i64>,
    limit: u32,
}

struct JobScope {
    source: Option<String>,
    project: i64,
}

impl JobScope {
    fn current(core: &Core) -> Option<Self> {
        Some(Self {
            source: core.scope.as_ref().map(|scope| scope.source.clone()),
            project: core.workspace_project()?,
        })
    }
}

#[derive(Serialize, Clone)]
struct Job {
    kind: Kind,
    job_id: i64,
    state: &'static str,
    completed: u32,
    total: Option<u32>,
    code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<JobAction>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum JobAction {
    ImageAnalysis,
}

#[derive(Serialize)]
struct JobsPage {
    items: Vec<Job>,
    next_before: Option<i64>,
}

struct Encoder {
    directory: Option<PathBuf>,
    verified: bool,
    // The registered BGM suite can also decode music and encode AAC.
    soundtrack: bool,
    // The same extended suite streams moving photos and decodes video clips.
    extended: bool,
}

impl Encoder {
    fn check(directory: Option<PathBuf>) -> Self {
        let suite = directory
            .as_deref()
            .and_then(|path| VerifiedEncoder::open(path).ok());
        Self {
            directory,
            verified: suite.is_some(),
            soundtrack: suite
                .as_ref()
                .is_some_and(VerifiedEncoder::supports_soundtrack),
            extended: suite
                .as_ref()
                .is_some_and(VerifiedEncoder::supports_extended),
        }
    }

    fn state(&self) -> Value {
        let soundtrack = self.verified && self.soundtrack;
        let extended = self.verified && self.extended;
        match (&self.directory, self.verified) {
            (None, _) => {
                json!({"state":"unconfigured","code":null,"soundtrack":false,"extended":false})
            }
            (Some(_), true) => json!({"state":"verified","code":null,"soundtrack":soundtrack,
                "extended":extended}),
            _ => json!({"state":"unavailable","code":"encoder_unverified","soundtrack":false,
                "extended":false}),
        }
    }

    /// Reject a plan this suite cannot render, before it is queued.
    fn admit(&self, plan: &RenderPlan) -> Result<()> {
        if !self.verified {
            return Err(Fault::new("encoder_unverified"));
        }
        if plan.has_audio() && !self.soundtrack {
            return Err(Fault::new("encoder_soundtrack_required"));
        }
        if plan.needs_streaming() && !self.extended {
            return Err(Fault::new("encoder_extended_required"));
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct DirectoryArg {
    directory: PathBuf,
}
#[derive(Deserialize)]
struct ScanArg {
    source_id: String,
}
#[derive(Deserialize)]
struct ExportArg {
    #[serde(flatten)]
    project: RevisionArgs,
    output_path: PathBuf,
    // A local music file chosen in the native dialog. Absent or null is silent.
    #[serde(default)]
    music_path: Option<PathBuf>,
    // Further tracks played after `music_path`, in order.
    #[serde(default)]
    extra_music_paths: Vec<PathBuf>,
    // Start, volume and repeat of the music; absent keeps the defaults.
    #[serde(default)]
    music_options: Option<SoundtrackOptions>,
}
#[derive(Deserialize)]
struct BeatCutsArg {
    #[serde(flatten)]
    project: RevisionArgs,
    music_path: PathBuf,
    #[serde(default)]
    extra_music_paths: Vec<PathBuf>,
    #[serde(default)]
    music_options: Option<SoundtrackOptions>,
}

#[derive(Deserialize)]
struct MusicInspectArg {
    music_path: PathBuf,
}

#[derive(Deserialize)]
struct MusicWaveformArg {
    music_path: PathBuf,
    #[serde(default)]
    extra_music_paths: Vec<PathBuf>,
    #[serde(default)]
    bars: Option<u32>,
}

#[derive(Deserialize)]
struct ExportPhotosArg {
    #[serde(flatten)]
    project: RevisionArgs,
    output_directory: PathBuf,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CoverMode {
    OpeningSlide,
    PhotoWithTitle,
    PhotoOnly,
}

#[derive(Deserialize)]
struct ExportCoverArg {
    #[serde(flatten)]
    project: RevisionArgs,
    output_path: PathBuf,
    mode: CoverMode,
    #[serde(default)]
    slot: Option<u32>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    subtitle: Option<String>,
    #[serde(default)]
    theme: Option<projects::SlideTheme>,
}

enum Work {
    Scan {
        source: SourceId,
    },
    Analyze(looment_catalog::LocalAnalysisApproval),
    Export {
        output: PathBuf,
        plan: Box<RenderPlan>,
        // Kept out of the plan, which the renderer copies into its manifest.
        // The first entry is `plan.soundtrack`, then `plan.extra_soundtracks`.
        music: Vec<PathBuf>,
    },
}

impl Work {
    fn kind(&self) -> Kind {
        match self {
            Self::Scan { .. } | Self::Analyze(_) => Kind::Scan,
            Self::Export { .. } => Kind::Export,
        }
    }
}

#[derive(Default)]
struct Signal {
    cancel: AtomicBool,
    render: Control,
    scan: Mutex<ScanProgress>,
    gallery: Gallery,
}

#[derive(Default, Clone, Copy)]
struct ScanProgress {
    completed: u32,
    total: Option<u32>,
}

impl Signal {
    fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.render.cancel();
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn scan_status(&self) -> ScanProgress {
        *self.scan.lock().expect("scan progress mutex")
    }

    fn set_scan(&self, completed: u32, total: Option<u32>) {
        *self.scan.lock().expect("scan progress mutex") = ScanProgress { completed, total };
    }
}

struct Active {
    job: Job,
    signal: Arc<Signal>,
    thread: JoinHandle<(Core, Job, Result<()>)>,
}

impl Active {
    fn status(&self) -> Job {
        let mut job = self.job.clone();
        job.state = if self.signal.cancelled() {
            "cancelling"
        } else {
            "running"
        };
        set_job_progress(&mut job, &self.signal);
        job
    }
}

fn set_job_progress(job: &mut Job, signal: &Signal) {
    match job.kind {
        Kind::Scan => {
            let progress = signal.scan_status();
            job.completed = progress.completed;
            job.total = progress.total;
        }
        Kind::Export => {
            let p = signal.render.progress();
            let frames = job.total.unwrap_or_default() / 2;
            job.completed = match p.phase {
                Phase::Ready => 0,
                Phase::Stage => {
                    let denom = u64::from(p.total.max(1));
                    ((u64::from(p.completed) * u64::from(frames)) / denom) as u32
                }
                // Music staging finishes the staging half of the progress.
                Phase::Soundtrack => frames.saturating_sub(1),
                Phase::Encode => frames + p.completed,
                _ => frames * 2,
            }
            .min(frames.saturating_mul(2).saturating_sub(1));
        }
    }
}

impl Host {
    pub fn open(namespace: &str) -> Result<Self> {
        let mut core = Core::open(namespace)?;
        let worker = Arc::new(MediaWorker::installed()?);
        let scope = JobScope::current(&core);
        let directory = core.catalog.project_transaction(|tx| -> Result<_> {
            if let Some(scope) = scope {
                tx.execute(
                    &format!(
                        "UPDATE desktop_jobs SET state='interrupted',code='host_restarted'
                        WHERE state IN ('queued','running','cancelling') AND {JOB_SCOPE}"
                    ),
                    params![scope.source, scope.project],
                )?;
            }
            Ok(tx
                .query_row(
                    "SELECT directory FROM desktop_encoder WHERE id=1",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .map(PathBuf::from))
        })?;
        let encoder = Encoder::check(if crate::PERSONAL_LOCAL {
            Some(
                std::env::current_exe()
                    .map_err(|_| Fault::new("encoder_unverified"))?
                    .with_file_name("encoder"),
            )
        } else {
            directory
        });
        let protected = vec![
            ProtectedRoot {
                path: core.workspace.live_catalog_path()?,
                kind: RootKind::DeclaredProvider,
            },
            ProtectedRoot {
                path: core.workspace.catalog_sandbox_path(namespace)?,
                kind: RootKind::DeclaredProvider,
            },
        ];
        Ok(Self {
            core: Some(core),
            worker,
            protected,
            encoder,
            active: None,
            failed: false,
        })
    }

    fn core(&mut self) -> Result<&mut Core> {
        self.core.as_mut().ok_or_else(|| Fault::new("host_busy"))
    }

    /// The render plan of the project's saved selection at `project`'s
    /// revision, with the chosen music frozen by its exact bytes. Shared by
    /// the export and its beat preview so both decode the same soundtrack.
    fn music_plan(
        &mut self,
        project: &RevisionArgs,
        music_path: Option<&PathBuf>,
        extra_music_paths: &[PathBuf],
        music_options: Option<SoundtrackOptions>,
    ) -> Result<(RenderPlan, Vec<PathBuf>)> {
        let core = self.core()?;
        core.require_project(project.project_id)?;
        let seed = core
            .catalog
            .project_transaction(|tx| -> Result<ManifestSeed> {
                let current = projects::current_project(tx, project.project_id)?;
                if current.revision != project.expected_revision {
                    return Err(projects::Error::ProjectChanged {
                        current: current.revision,
                    }
                    .into());
                }
                let _ = projects::plan_header(tx, current.project, current.revision)?;
                Ok(projects::manifest_seed(
                    tx,
                    current.project,
                    current.revision,
                )?)
            })?;
        if !self.encoder.verified {
            return Err(Fault::new("encoder_unverified"));
        }
        let beat_sync = seed.beat_sync;
        let smart_crop = seed.smart_crop;
        let mut plan = render_plan(seed);
        for slot in &mut plan.slots {
            let rev = RevisionId(slot.source.revision_id);
            let core = self.core()?;
            if core.catalog.revision_format(rev)? == Some(looment_catalog::MediaFormat::Video) {
                slot.kind = renderer::SlotKind::Video;
            } else {
                if let Some((w, h)) = core.catalog.revision_dimensions(rev)?
                    && h > w
                {
                    slot.is_portrait = true;
                }
                if smart_crop && plan.photo_fit == renderer::PhotoFit::Fill && slot.focus.is_none()
                {
                    slot.focus = crate::people::face_focus(&mut core.catalog, rev)
                        .ok()
                        .flatten();
                }
            }
        }
        if plan.total_duration_ms() > renderer::MAX_DURATION_MS {
            return Err(Fault::new("export_duration_limit"));
        }
        let mut music = Vec::new();
        if let Some(first) = music_path {
            if extra_music_paths.len() + 1 > renderer::MAX_SOUNDTRACK_TRACKS {
                return Err(Fault::new("export_music_track_limit"));
            }
            for path in std::iter::once(first).chain(extra_music_paths) {
                validate_native_path(path).map_err(|_| Fault::new("export_music_path_unsafe"))?;
            }
            if !self.encoder.soundtrack {
                return Err(Fault::new("encoder_soundtrack_required"));
            }
            // Freeze the exact bytes now; a retry must use the same music.
            plan.soundtrack = Some(Soundtrack::inspect(first).map_err(render_fault)?);
            for path in extra_music_paths {
                plan.extra_soundtracks
                    .push(Soundtrack::inspect(path).map_err(render_fault)?);
            }
            plan.soundtrack_options = music_options.unwrap_or_default();
            // Cuts follow the beat only when there is music to follow.
            plan.beat_sync = beat_sync;
            music.push(first.clone());
            music.extend(extra_music_paths.iter().cloned());
        } else if !extra_music_paths.is_empty() || music_options.is_some() {
            return Err(Fault::new("export_music_missing"));
        }
        Ok((plan, music))
    }

    fn job_transaction<T>(
        &mut self,
        operation: impl FnOnce(&Transaction<'_>, Option<&JobScope>) -> Result<T>,
    ) -> Result<T> {
        let core = self.core()?;
        let scope = JobScope::current(core);
        core.catalog
            .project_transaction(|tx| operation(tx, scope.as_ref()))
    }

    fn reap(&mut self) -> Result<()> {
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.thread.is_finished())
        {
            self.join()?;
        }
        Ok(())
    }

    pub fn shutdown(&mut self) -> Result<()> {
        if let Some(active) = &self.active {
            active.signal.cancel();
            self.join()?;
        }
        Ok(())
    }

    fn join(&mut self) -> Result<()> {
        let active = self.active.take().expect("job is active");
        let Ok((core, job, saved)) = active.thread.join() else {
            // The Core went down with the thread. Refuse every later request with a
            // connection fault so the client restarts the host, which marks the job
            // interrupted, instead of answering host_busy for the rest of the session.
            self.failed = true;
            return Err(Fault::new("host_job_failed"));
        };
        if job.code.as_deref() == Some("encoder_unverified") {
            self.encoder.verified = false;
            self.encoder.soundtrack = false;
        }
        self.core = Some(core);
        saved.or_else(|_| save_job(self.core()?, &job))
    }

    pub fn dispatch(&mut self, request: Request) -> Result<Value> {
        #[cfg(feature = "catalog-scale-test")]
        if !crate::catalog_scale::read_operation(&request.op) {
            return Err(Fault::new("source_privacy_gate_pending"));
        }
        if self.failed {
            return Err(Fault::new("host_job_failed"));
        }
        self.reap()?;
        match request.op.as_str() {
            "hello" => Ok(
                json!({"mode":if crate::PERSONAL_LOCAL { "personal_local" } else { "synthetic_only" },
                "can_export":self.encoder.verified}),
            ),
            "encoder_get" => Ok(self.encoder.state()),
            "encoder_configure" => {
                if crate::PERSONAL_LOCAL {
                    return Ok(self.encoder.state());
                }
                let arg: DirectoryArg = request.decode()?;
                self.core()?;
                validate_native_path(&arg.directory)?;
                let checked = Encoder::check(Some(arg.directory.clone()));
                if !checked.verified {
                    return Ok(checked.state());
                }
                let directory = arg
                    .directory
                    .to_str()
                    .ok_or_else(|| Fault::new("export_path_unsafe"))?;
                self.core()?
                    .catalog
                    .project_transaction(|tx| -> Result<()> {
                        tx.execute(
                            "INSERT INTO desktop_encoder(id,directory) VALUES(1,?1)
                                ON CONFLICT(id) DO UPDATE SET directory=excluded.directory",
                            [directory],
                        )?;
                        Ok(())
                    })?;
                self.encoder = checked;
                Ok(self.encoder.state())
            }
            "scan_start" => {
                let arg: ScanArg = request.decode()?;
                self.core()?.require_scan_source(&arg.source_id)?;
                self.queue(
                    Work::Scan {
                        source: SourceId(arg.source_id),
                    },
                    None,
                )
            }
            "local_source_analysis_confirm" => {
                #[derive(Deserialize)]
                struct Args {
                    confirmation_id: String,
                }
                let args: Args = request.decode()?;
                let approval = self.core()?.confirm_analysis(&args.confirmation_id)?;
                self.queue(Work::Analyze(approval), None)
            }
            "music_inspect" => {
                let arg: MusicInspectArg = request.decode()?;
                self.core()?;
                validate_native_path(&arg.music_path)
                    .map_err(|_| Fault::new("export_music_path_unsafe"))?;
                let info = Soundtrack::inspect_duration(&arg.music_path).map_err(render_fault)?;
                Ok(json!({
                    "format": info.format.code(),
                    "duration_ms": info.duration_ms
                }))
            }
            "music_waveform" => {
                let arg: MusicWaveformArg = request.decode()?;
                if self.active.is_some() {
                    return Err(Fault::new("host_busy"));
                }
                if arg.extra_music_paths.len() + 1 > renderer::MAX_SOUNDTRACK_TRACKS {
                    return Err(Fault::new("export_music_track_limit"));
                }
                let mut paths = Vec::with_capacity(arg.extra_music_paths.len() + 1);
                paths.push(arg.music_path);
                paths.extend(arg.extra_music_paths);
                for path in &paths {
                    validate_native_path(path)
                        .map_err(|_| Fault::new("export_music_path_unsafe"))?;
                }
                if !self.encoder.verified {
                    return Err(Fault::new("encoder_unverified"));
                }
                if !self.encoder.soundtrack {
                    return Err(Fault::new("encoder_soundtrack_required"));
                }
                let mut tracks = Vec::with_capacity(paths.len());
                for path in &paths {
                    tracks.push(Soundtrack::inspect(path).map_err(render_fault)?);
                }
                let encoder = VerifiedEncoder::open(
                    self.encoder
                        .directory
                        .as_deref()
                        .ok_or_else(|| Fault::new("encoder_unverified"))?,
                )
                .map_err(|_| Fault::new("encoder_unverified"))?;
                let core = self.core()?;
                let renderer =
                    Renderer::new(core.workspace.render_path(), encoder).map_err(render_fault)?;
                let path_refs: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
                let wave = renderer
                    .soundtrack_waveform(
                        &path_refs,
                        &tracks,
                        arg.bars.unwrap_or(120),
                        BEAT_TIME,
                        &renderer::Control::default(),
                    )
                    .map_err(render_fault)?;
                Ok(json!({
                    "duration_ms": wave.duration_ms,
                    "peaks": wave.peaks
                }))
            }
            "export_start" => {
                let arg: ExportArg = request.decode()?;
                validate_output(&arg.output_path)?;
                let (plan, music) = self.music_plan(
                    &arg.project,
                    arg.music_path.as_ref(),
                    &arg.extra_music_paths,
                    arg.music_options,
                )?;
                self.encoder.admit(&plan)?;
                self.queue(
                    Work::Export {
                        output: arg.output_path,
                        plan: Box::new(plan),
                        music,
                    },
                    None,
                )
            }
            "export_photos" => {
                let arg: ExportPhotosArg = request.decode()?;
                if self.active.is_some() {
                    return Err(Fault::new("host_busy"));
                }
                validate_native_path(&arg.output_directory)?;
                let worker = Arc::clone(&self.worker);
                let base_protected = self.protected.clone();
                let core = self.core()?;
                export_selected_photos(core, &worker, base_protected, &arg)
            }
            "export_cover" => {
                let arg: ExportCoverArg = request.decode()?;
                if self.active.is_some() {
                    return Err(Fault::new("host_busy"));
                }
                validate_cover_output(&arg.output_path)?;
                let worker = Arc::clone(&self.worker);
                let base_protected = self.protected.clone();
                let core = self.core()?;
                export_cover(core, &worker, base_protected, &arg)
            }
            "beat_cuts" => {
                let arg: BeatCutsArg = request.decode()?;
                if self.active.is_some() {
                    return Err(Fault::new("host_busy"));
                }
                let (mut plan, music) = self.music_plan(
                    &arg.project,
                    Some(&arg.music_path),
                    &arg.extra_music_paths,
                    arg.music_options,
                )?;
                plan.beat_sync = true;
                self.encoder.admit(&plan)?;
                let encoder = VerifiedEncoder::open(
                    self.encoder
                        .directory
                        .as_deref()
                        .ok_or_else(|| Fault::new("encoder_unverified"))?,
                )
                .map_err(|_| Fault::new("encoder_unverified"))?;
                let core = self.core()?;
                let renderer =
                    Renderer::new(core.workspace.render_path(), encoder).map_err(render_fault)?;
                let music: Vec<&Path> = music.iter().map(PathBuf::as_path).collect();
                let cuts = renderer
                    .beat_cuts(&plan, &music, BEAT_TIME, &renderer::Control::default())
                    .map_err(render_fault)?;
                Ok(json!({
                    "photo_frames": cuts.photo_frames,
                    "tempo_bpm": cuts.tempo_bpm,
                    "on_beat": cuts.on_beat
                }))
            }
            "jobs_page" => {
                let page = request.decode()?;
                self.job_transaction(|tx, scope| Ok(json!(read_jobs_page(tx, scope, page)?)))
            }
            "job_get" | "job_cancel" => {
                let key: JobKey = request.decode()?;
                if let Some(active) = self
                    .active
                    .as_ref()
                    .filter(|active| active.job.kind == key.kind && active.job.job_id == key.job_id)
                {
                    if request.op == "job_cancel" {
                        active.signal.cancel();
                    }
                    let job = active.status();
                    let mut reply = json!(&job);
                    if request.op == "job_get" && job.action.is_some() && job.state == "running" {
                        let page: PageRequest = request.decode()?;
                        if let (Some(offset), Some(total)) = (page.preview_offset, job.total) {
                            reply["preview"] =
                                active
                                    .signal
                                    .gallery
                                    .page(offset, total, page.preview_mask)?;
                        }
                    }
                    return Ok(reply);
                }
                self.job_transaction(|tx, scope| Ok(json!(read_job(tx, scope, &key)?)))
            }
            "job_retry" => {
                let key: JobKey = request.decode()?;
                let work = self.job_transaction(|tx, scope| {
                    let job = read_job(tx, scope, &key)?;
                    if job.action.is_some() {
                        return Err(Fault::new("source_analysis_confirmation_required"));
                    }
                    if !matches!(
                        job.state,
                        "blocked" | "cancelled" | "failed" | "interrupted"
                    ) {
                        return Err(Fault::new("job_not_retryable"));
                    }
                    load_work(tx, &key)
                })?;
                match &work {
                    Work::Scan { source } => {
                        self.core()?.require_scan_source(&source.0)?;
                    }
                    Work::Export { plan, .. } => self.encoder.admit(plan)?,
                    Work::Analyze(_) => unreachable!("image analysis needs a fresh confirmation"),
                }
                self.queue(work, Some(key.job_id))
            }
            _ => {
                let worker = Arc::clone(&self.worker);
                self.core()?.dispatch(&request, &worker)
            }
        }
    }

    fn queue(&mut self, mut work: Work, previous: Option<i64>) -> Result<Value> {
        let project = self
            .core()?
            .workspace_project()
            .ok_or_else(|| Fault::new("project_missing"))?;
        let job = self
            .core()?
            .catalog
            .project_transaction(|tx| -> Result<_> {
                let kind = work.kind();
                let total = match &work {
                    Work::Scan { .. } => None,
                    Work::Analyze(approval) => Some(approval.count()),
                    Work::Export { plan, .. } => Some(plan.total_frames().saturating_mul(2)),
                };
                let (source, target) = match &work {
                    Work::Scan { source } => (Some(source.0.as_str()), None),
                    Work::Analyze(approval) => (Some(approval.source().0.as_str()), None),
                    Work::Export { output, .. } => (None, output.to_str()),
                };
                let id: i64 = tx.query_row(
                    "INSERT INTO desktop_jobs(kind,state,total,source_id,target)
                VALUES (?1,'queued',?2,?3,?4) RETURNING id",
                    params![kind.code(), total, source, target],
                    |row| row.get(0),
                )?;
                tx.execute(
                    "INSERT INTO desktop_job_projects(job_id,project_id) VALUES (?1,?2)",
                    params![id, project],
                )?;
                let action = if matches!(work, Work::Analyze(_)) {
                    tx.execute("INSERT INTO desktop_job_analysis(job_id) VALUES (?1)", [id])?;
                    Some(JobAction::ImageAnalysis)
                } else {
                    None
                };
                if let Work::Export { plan, music, .. } = &mut work {
                    if previous.is_none() {
                        plan.job_id =
                            u64::try_from(id).map_err(|_| Fault::new("host_data_invalid"))?;
                    }
                    let bytes = serde_json::to_vec(plan)?;
                    tx.execute(
                        "INSERT INTO desktop_export_plans(job_id,plan) VALUES (?1,?2)",
                        params![id, bytes],
                    )?;
                    for (position, music) in music.iter().enumerate() {
                        let path = music
                            .to_str()
                            .ok_or_else(|| Fault::new("export_music_path_unsafe"))?;
                        if position == 0 {
                            tx.execute(
                                "INSERT INTO desktop_job_music(job_id,path) VALUES (?1,?2)",
                                params![id, path],
                            )?;
                        } else {
                            tx.execute(
                                "INSERT INTO desktop_job_music_extra(job_id,position,path)
                                 VALUES (?1,?2,?3)",
                                params![id, position as i64, path],
                            )?;
                        }
                    }
                }
                Ok(Job {
                    kind,
                    job_id: id,
                    state: "queued",
                    completed: 0,
                    total,
                    code: None,
                    action,
                })
            })?;
        let mut core = self.core.take().expect("the writer queued this job");
        let signal = Arc::new(Signal::default());
        if job.action.is_some() {
            signal.set_scan(0, job.total);
        }
        let signal_worker = Arc::clone(&signal);
        let worker = Arc::clone(&self.worker);
        let encoder = self.encoder.directory.clone();
        let protected = self.protected.clone();
        let mut job_worker = job.clone();
        let thread = thread::spawn(move || {
            let result = match work {
                Work::Scan { source } => scan(&mut core, &worker, &source, &signal_worker),
                Work::Analyze(approval) => analyze(&mut core, &worker, &approval, &signal_worker),
                Work::Export {
                    output,
                    plan,
                    music,
                } => export(
                    &mut core,
                    &worker,
                    encoder.as_deref(),
                    protected,
                    &output,
                    &music,
                    *plan,
                    &signal_worker,
                ),
            };
            match result {
                Ok(()) => {
                    job_worker.state = "succeeded";
                    if job_worker.kind == Kind::Scan {
                        job_worker.total = signal_worker.scan_status().total;
                    }
                    job_worker.completed = job_worker.total.unwrap_or_default();
                }
                Err(error) => {
                    job_worker.state = match error.code.as_str() {
                        "job_cancelled" => "cancelled",
                        "source_unavailable"
                        | "source_eligibility_unverified"
                        | "export_music_unavailable" => "blocked",
                        "host_job_interrupted" => "interrupted",
                        _ => "failed",
                    };
                    set_job_progress(&mut job_worker, &signal_worker);
                    job_worker.code = Some(error.code);
                }
            }
            let saved = save_job(&mut core, &job_worker);
            (core, job_worker, saved)
        });
        self.active = Some(Active {
            job: job.clone(),
            signal,
            thread,
        });
        Ok(json!(job))
    }
}

fn save_job(core: &mut Core, job: &Job) -> Result<()> {
    core.catalog.project_transaction(|tx| {
        let updated = tx.execute(
            "UPDATE desktop_jobs SET state=?2,completed=?3,total=?4,code=?5 WHERE id=?1",
            params![job.job_id, job.state, job.completed, job.total, job.code],
        )?;
        if updated != 1 {
            return Err(Fault::new("job_missing"));
        }
        Ok(())
    })
}

fn read_jobs_page(
    tx: &Transaction<'_>,
    scope: Option<&JobScope>,
    args: JobsPageArg,
) -> Result<JobsPage> {
    if !(1..=JOBS_PAGE_LIMIT).contains(&args.limit) || args.before.is_some_and(|id| id <= 0) {
        return Err(Fault::new("invalid_request"));
    }
    let Some(scope) = scope else {
        return Ok(JobsPage {
            items: vec![],
            next_before: None,
        });
    };
    let mut query = tx.prepare(&format!(
        "SELECT {JOB_COLUMNS} FROM desktop_jobs WHERE id <= ?3 AND {JOB_SCOPE} ORDER BY id DESC LIMIT ?4"
    ))?;
    let bound = args.before.map_or(i64::MAX, |id| id - 1);
    let rows = query.query_map(
        params![scope.source, scope.project, bound, args.limit + 1],
        StoredJob::read,
    )?;
    let mut items = rows
        .map(|row| row?.into_job())
        .collect::<Result<Vec<_>>>()?;
    let next_before = if items.len() > args.limit as usize {
        items.pop();
        items.last().map(|job| job.job_id)
    } else {
        None
    };
    Ok(JobsPage { items, next_before })
}

fn read_job(tx: &Transaction<'_>, scope: Option<&JobScope>, key: &JobKey) -> Result<Job> {
    let scope = scope.ok_or_else(|| Fault::new("job_missing"))?;
    let row = tx
        .query_row(
            &format!(
                "SELECT {JOB_COLUMNS} FROM desktop_jobs WHERE id=?3 AND kind=?4 AND {JOB_SCOPE}"
            ),
            params![scope.source, scope.project, key.job_id, key.kind.code()],
            StoredJob::read,
        )
        .optional()?
        .ok_or_else(|| Fault::new("job_missing"))?;
    row.into_job()
}

struct StoredJob {
    kind: String,
    id: i64,
    state: String,
    completed: u32,
    total: Option<u32>,
    code: Option<String>,
    analysis: bool,
}

impl StoredJob {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            kind: row.get(0)?,
            id: row.get(1)?,
            state: row.get(2)?,
            completed: row.get(3)?,
            total: row.get(4)?,
            code: row.get(5)?,
            analysis: row.get(6)?,
        })
    }

    fn into_job(self) -> Result<Job> {
        let kind = match self.kind.as_str() {
            "scan" => Kind::Scan,
            "export" => Kind::Export,
            _ => return Err(Fault::new("host_data_invalid")),
        };
        let state = match self.state.as_str() {
            "queued" => "queued",
            "running" => "running",
            "cancelling" => "cancelling",
            "succeeded" => "succeeded",
            "blocked" => "blocked",
            "cancelled" => "cancelled",
            "failed" => "failed",
            "interrupted" => "interrupted",
            _ => return Err(Fault::new("host_data_invalid")),
        };
        let code = self.code.map(|code| {
            let bytes = code.as_bytes();
            if bytes.len() <= 80
                && bytes.first().is_some_and(u8::is_ascii_lowercase)
                && bytes
                    .iter()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_')
            {
                code
            } else {
                "host_data_invalid".into()
            }
        });
        Ok(Job {
            kind,
            job_id: self.id,
            state,
            completed: self.completed,
            total: self.total,
            code,
            action: self.analysis.then_some(JobAction::ImageAnalysis),
        })
    }
}

fn load_work(tx: &Transaction<'_>, key: &JobKey) -> Result<Work> {
    match key.kind {
        Kind::Scan => {
            let source = tx.query_row(
                "SELECT source_id FROM desktop_jobs WHERE id=?1",
                [key.job_id],
                |row| row.get(0),
            )?;
            Ok(Work::Scan {
                source: SourceId(source),
            })
        }
        Kind::Export => {
            let (path, plan) = tx.query_row(
                "SELECT j.target,COALESCE(p.plan,j.plan) FROM desktop_jobs j
                 LEFT JOIN desktop_export_plans p ON p.job_id=j.id WHERE j.id=?1",
                [key.job_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?)),
            )?;
            let output = PathBuf::from(path);
            validate_output(&output)?;
            let plan: RenderPlan = serde_json::from_slice(&plan)?;
            let mut music: Vec<PathBuf> = tx
                .query_row(
                    "SELECT path FROM desktop_job_music WHERE job_id=?1",
                    [key.job_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .map(PathBuf::from)
                .into_iter()
                .collect();
            let mut extra = tx.prepare(
                "SELECT path FROM desktop_job_music_extra WHERE job_id=?1 ORDER BY position",
            )?;
            for path in extra.query_map([key.job_id], |row| row.get::<_, String>(0))? {
                music.push(PathBuf::from(path?));
            }
            for path in &music {
                validate_native_path(path)?;
            }
            // Music evidence without its path, or a path without evidence, is not ours.
            let tracks = plan.soundtrack.iter().count() + plan.extra_soundtracks.len();
            if tracks != music.len() {
                return Err(Fault::new("host_data_invalid"));
            }
            Ok(Work::Export {
                output,
                plan: Box::new(plan),
                music,
            })
        }
    }
}

/// `processed` hears how many items of an analysis batch are done so far.
fn run_catalog_job(
    core: &mut Core,
    worker: &MediaWorker,
    id: JobId,
    deadline: Instant,
    signal: &Signal,
    processed: impl FnMut(u64),
) -> Result<looment_catalog::JobRow> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if signal.cancelled() || remaining.is_zero() {
        core.catalog.cancel_queued(id)?;
        return Err(Fault::new(if signal.cancelled() {
            "job_cancelled"
        } else {
            "scan_timed_out"
        }));
    }
    // The media worker accepts at most five minutes per request; longer runs
    // are made of several requests (batches) under the same overall deadline.
    let row = core
        .catalog
        .run_next_reporting(
            worker,
            remaining.min(WORKER_REQUEST_TIME),
            || signal.cancelled() || Instant::now() >= deadline,
            processed,
        )?
        .filter(|row| row.id == id)
        .ok_or_else(|| Fault::new("host_job_interrupted"))?;
    match row.state {
        JobState::Succeeded => Ok(row),
        JobState::Blocked => Err(Fault::new("source_unavailable")),
        JobState::Cancelled if signal.cancelled() => Err(Fault::new("job_cancelled")),
        JobState::Interrupted | JobState::Cancelled => Err(Fault::new("scan_timed_out")),
        _ => Err(Fault::new("catalog_worker_failed")),
    }
}

fn scan(core: &mut Core, worker: &MediaWorker, source: &SourceId, signal: &Signal) -> Result<()> {
    let deadline = Instant::now() + SCAN_TIME;
    if core.scans_metadata_only(&source.0) {
        let deadline = Instant::now() + FOLDER_SCAN_TIME;
        let id = core.catalog.queue_scan(source, true)?;
        let report = run_catalog_job(core, worker, id, deadline, signal, |_| ())?;
        let observed =
            u32::try_from(report.observed).map_err(|_| Fault::new("catalog_integrity_error"))?;
        signal.set_scan(observed, Some(observed));
        return Ok(());
    }
    let scope = core.require_source(&source.0)?;
    let lease = core
        .workspace
        .pin_source(&scope.directory, &scope.files)
        .map_err(|_| Fault::new("source_unavailable"))?;
    let id = core.catalog.queue_scan(source, true)?;
    let scan = run_catalog_job(core, worker, id, deadline, signal, |_| ())?;
    let counts = core.source_row()?;
    let pending = u32::try_from(counts.pending).map_err(|_| Fault::new("demo_scope_invalid"))?;
    let observed = u32::try_from(scan.observed).map_err(|_| Fault::new("demo_scope_invalid"))?;
    let total = observed + pending;
    signal.set_scan(observed, Some(total));
    if pending != 0 {
        let id = core.catalog.queue_analysis(source, 64)?;
        let analyzed = run_catalog_job(core, worker, id, deadline, signal, |done| {
            signal.set_scan(observed + batch_done(done, pending), Some(total));
        })?;
        if analyzed.processed != u64::from(pending) || core.source_row()?.pending != 0 {
            return Err(Fault::new("catalog_analysis_incomplete"));
        }
        signal.set_scan(total, Some(total));
    }
    drop(lease);
    Ok(())
}

fn analyze(
    core: &mut Core,
    worker: &MediaWorker,
    approval: &looment_catalog::LocalAnalysisApproval,
    signal: &Signal,
) -> Result<()> {
    let total = approval.count();
    let deadline = Instant::now() + SCAN_TIME.max(ANALYSIS_TIME_PER_ITEM * total);
    let mut completed = 0;
    signal.set_scan(0, Some(total));
    let locations = core
        .catalog
        .analysis_preview_locations(approval)
        .unwrap_or_default();
    let mut last_page = None;
    let mut previous = 0;
    while completed < total {
        last_page = Some(signal.gallery.refresh(
            &mut core.catalog,
            worker,
            approval,
            &locations,
            last_page,
            previous as usize..completed as usize,
            || signal.cancelled() || Instant::now() >= deadline,
        ));
        let batch = (total - completed).min(looment_catalog::ANALYSIS_PREVIEW_PAGE as u32);
        let id = core.catalog.queue_approved_analysis(approval, batch)?;
        let report = run_catalog_job(core, worker, id, deadline, signal, |done| {
            signal.set_scan(completed + batch_done(done, batch), Some(total));
        })?;
        if report.processed != u64::from(batch) {
            return Err(Fault::new("catalog_analysis_incomplete"));
        }
        previous = completed;
        completed += batch;
        signal.set_scan(completed, Some(total));
    }
    Ok(())
}

/// Items finished in a running batch, never past the batch itself.
fn batch_done(done: u64, batch: u32) -> u32 {
    u32::try_from(done).unwrap_or(u32::MAX).min(batch)
}

fn render_plan(seed: ManifestSeed) -> RenderPlan {
    let key = |key: projects::AssetKey| renderer::AssetKey {
        media_id: key.media_id,
        revision_id: key.revision_id,
    };
    let theme = |theme: projects::SlideTheme| match theme {
        projects::SlideTheme::Dark => renderer::SlideTheme::Dark,
        projects::SlideTheme::Warm => renderer::SlideTheme::Warm,
        projects::SlideTheme::Forest => renderer::SlideTheme::Forest,
        projects::SlideTheme::PhotoBlur => renderer::SlideTheme::PhotoBlur,
    };
    let convert_slide = |slide: projects::TitleSlide| renderer::TitleSlide {
        title: slide.title,
        subtitle: slide.subtitle,
        duration_ms: slide.duration_ms,
        theme: theme(slide.theme),
    };
    let chapters = seed.chapters;
    let show_date = seed.show_capture_date;
    let default_video_audio = seed.video_audio_mix;
    let pair_portrait_photos = seed.pair_portrait_photos;
    RenderPlan {
        job_id: 0,
        project_id: seed.project.0,
        project_revision: seed.project_revision.0,
        selection_revision: seed.selection_revision.0,
        settings_sha256: seed.settings_sha256,
        versions: renderer::Versions {
            normalization: seed.versions.normalization,
            hash: seed.versions.image_hash,
            metrics: seed.versions.metric,
            selection: seed.versions.algorithm,
        },
        preset: match seed.output {
            OutputLayout::Landscape1080p => renderer::Preset::Landscape1080p,
            OutputLayout::Portrait1080p => renderer::Preset::Portrait1080p,
            OutputLayout::Square1080p => renderer::Preset::Square1080p,
        },
        slots: seed
            .assets
            .into_iter()
            .map(|asset| {
                let capture_label = if show_date {
                    asset
                        .capture
                        .map(|c| format!("{:04}/{:02}/{:02}", c.day.year, c.day.month, c.day.day))
                } else {
                    None
                };
                renderer::Slot {
                    position: asset.slot,
                    selected: key(asset.selected),
                    source: key(asset.source),
                    byte_length: asset.content.byte_length,
                    sha256: asset.content.sha256,
                    byte_variant: asset.content.byte_variant,
                    reason: asset.reason.code().into(),
                    caption: asset.caption,
                    capture_label,
                    kind: renderer::SlotKind::Photo,
                    chapter: asset.chapter.map(|chapter| renderer::TitleSlide {
                        title: chapter.title,
                        subtitle: chapter.subtitle,
                        duration_ms: chapters.duration_ms,
                        theme: theme(chapters.theme),
                    }),
                    duration_ms: asset.duration_ms,
                    focus: asset.focus.map(|p| (p.x, p.y)),
                    video_start_ms: asset.video_start_ms,
                    video_audio: asset.video_audio.unwrap_or(default_video_audio),
                    is_portrait: false,
                }
            })
            .collect(),
        soundtrack: None,
        photo_duration_ms: seed.photo_duration_ms,
        transition: match seed.transition {
            projects::TransitionKind::None => renderer::Transition::None,
            projects::TransitionKind::Crossfade => renderer::Transition::Crossfade,
            projects::TransitionKind::FadeBlack => renderer::Transition::FadeBlack,
            projects::TransitionKind::SlideLeft => renderer::Transition::SlideLeft,
        },
        transition_duration_ms: seed.transition_duration_ms,
        opening_slide: seed.opening_slide.map(convert_slide),
        ending_slide: seed.ending_slide.map(convert_slide),
        photo_fit: match seed.photo_fit {
            projects::PhotoFit::Letterbox => renderer::PhotoFit::Letterbox,
            projects::PhotoFit::BlurredBackground => renderer::PhotoFit::BlurredBackground,
            projects::PhotoFit::Fill => renderer::PhotoFit::Fill,
        },
        motion: match seed.motion {
            projects::Motion::None => renderer::Motion::None,
            projects::Motion::KenBurns => renderer::Motion::KenBurns,
        },
        soundtrack_options: SoundtrackOptions::default(),
        extra_soundtracks: Vec::new(),
        quality: match seed.export_quality {
            projects::ExportQuality::Light => renderer::Quality::Light,
            projects::ExportQuality::Standard => renderer::Quality::Standard,
            projects::ExportQuality::High => renderer::Quality::High,
        },
        // Set only once a soundtrack is attached to the plan.
        beat_sync: false,
        pair_portrait_photos,
    }
}

const ES_CONTINUOUS: u32 = 0x8000_0000;
const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetThreadExecutionState(es_flags: u32) -> u32;
}

/// Prevents Windows idle sleep on the current export thread until dropped.
struct SleepGuard {
    active: bool,
}

impl SleepGuard {
    fn prevent_sleep() -> Self {
        let previous = unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        Self {
            active: previous != 0,
        }
    }
}

impl Drop for SleepGuard {
    fn drop(&mut self) {
        if self.active {
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS);
            }
        }
    }
}

fn collect_protected_roots(
    core: &Core,
    mut protected: Vec<ProtectedRoot>,
) -> Result<Vec<ProtectedRoot>> {
    // Only the strict catalog supplies roots; non-native rows are lexical-only.
    let mut after = None;
    loop {
        let rows = core.catalog.protected_roots_page(after.as_ref(), 100)?;
        for root in &rows {
            protected.push(ProtectedRoot {
                path: root.root.clone(),
                kind: if root.kind == SourceKind::NativeLocal
                    && core.require_scan_source(&root.source_id.0).is_ok()
                {
                    RootKind::Local
                } else {
                    RootKind::DeclaredProvider
                },
            });
        }
        if rows.len() < 100 {
            break;
        }
        after = rows.last().map(|root| root.source_id.clone());
        // Removed personal folders remain protected output paths throughout the workspace's history.
        if !core.personal_local() && protected.len() > 512 {
            return Err(Fault::new("demo_scope_invalid"));
        }
    }
    Ok(protected)
}

fn approve_source_location(
    core: &Core,
    worker: &MediaWorker,
    key: projects::AssetKey,
    evidence: ExactContent,
    lease: &mut Option<looment_catalog::SyntheticLease>,
) -> Result<renderer::SourceLocation> {
    if !core.content_allowed(None, evidence) {
        return Err(Fault::new(if core.personal_local() {
            "source_unavailable"
        } else {
            "demo_scope_invalid"
        }));
    }
    let media = MediaId(key.media_id);
    let revision = RevisionId(key.revision_id);
    let approved = if core.personal_local() {
        core.catalog
            .approve_selected_source(worker, media, revision, evidence)
    } else {
        core.catalog
            .approve_render_source(worker, media, revision, evidence)
    }
    .map_err(|_| Fault::new("source_unavailable"))?;
    if !core.content_allowed(Some(&approved.source_id), evidence) {
        return Err(Fault::new("source_unavailable"));
    }
    if let Some(scope) = &core.scope
        && approved.source_id.0 == scope.source
        && lease.is_none()
    {
        *lease = Some(
            core.workspace
                .pin_source(&scope.directory, &scope.files)
                .map_err(|_| Fault::new("source_unavailable"))?,
        );
    }
    Ok(renderer::SourceLocation {
        approved_root: approved.root,
        relative_file: approved.relative,
        identity: Some(renderer::SourceIdentity {
            root: approved.root_identity,
            file: approved.identity,
        }),
    })
}

fn load_export_seed(
    core: &mut Core,
    project: &RevisionArgs,
) -> Result<(projects::ProjectSettings, ManifestSeed)> {
    core.require_project(project.project_id)?;
    core.catalog
        .project_transaction(|tx| -> Result<(projects::ProjectSettings, ManifestSeed)> {
            let current = projects::current_project(tx, project.project_id)?;
            if current.revision != project.expected_revision {
                return Err(projects::Error::ProjectChanged {
                    current: current.revision,
                }
                .into());
            }
            let _ = projects::plan_header(tx, current.project, current.revision)?;
            let seed = projects::manifest_seed(tx, current.project, current.revision)?;
            Ok((current.settings, seed))
        })
}

fn export_selected_photos(
    core: &mut Core,
    worker: &MediaWorker,
    base_protected: Vec<ProtectedRoot>,
    arg: &ExportPhotosArg,
) -> Result<Value> {
    let (_settings, seed) = load_export_seed(core, &arg.project)?;
    let protected = collect_protected_roots(core, base_protected)?;
    let mut lease = None;
    let mut items = Vec::with_capacity(seed.assets.len());
    for asset in &seed.assets {
        let evidence = ExactContent {
            byte_length: asset.content.byte_length,
            sha256: asset.content.sha256,
            byte_variant: asset.content.byte_variant,
        };
        let location = approve_source_location(core, worker, asset.source, evidence, &mut lease)?;
        items.push(renderer::SelectedFileExport {
            position: asset.slot,
            byte_length: evidence.byte_length,
            sha256: evidence.sha256,
            capture_date: asset.capture.map(|c| (c.day.year, c.day.month, c.day.day)),
            location,
        });
    }
    let copied = renderer::export_selected_files(
        core.workspace.render_path(),
        &arg.output_directory,
        &protected,
        &items,
    )
    .map_err(render_fault)?;
    Ok(json!({ "copied": copied }))
}

fn export_cover(
    core: &mut Core,
    worker: &MediaWorker,
    base_protected: Vec<ProtectedRoot>,
    arg: &ExportCoverArg,
) -> Result<Value> {
    let (settings, seed) = load_export_seed(core, &arg.project)?;
    let protected = collect_protected_roots(core, base_protected)?;
    let preset = match seed.output {
        OutputLayout::Landscape1080p => renderer::Preset::Landscape1080p,
        OutputLayout::Portrait1080p => renderer::Preset::Portrait1080p,
        OutputLayout::Square1080p => renderer::Preset::Square1080p,
    };
    let fit = match seed.photo_fit {
        projects::PhotoFit::Letterbox => renderer::PhotoFit::Letterbox,
        projects::PhotoFit::BlurredBackground => renderer::PhotoFit::BlurredBackground,
        projects::PhotoFit::Fill => renderer::PhotoFit::Fill,
    };
    let map_theme = |theme: projects::SlideTheme| match theme {
        projects::SlideTheme::Dark => renderer::SlideTheme::Dark,
        projects::SlideTheme::Warm => renderer::SlideTheme::Warm,
        projects::SlideTheme::Forest => renderer::SlideTheme::Forest,
        projects::SlideTheme::PhotoBlur => renderer::SlideTheme::PhotoBlur,
    };

    let mut lease = None;
    let resolve_photo = |core: &mut Core,
                         lease: &mut Option<looment_catalog::SyntheticLease>,
                         requested: Option<u32>,
                         required: bool|
     -> Result<Option<renderer::CoverPhoto>> {
        let chosen = if let Some(slot_index) = requested {
            let asset = seed
                .assets
                .get(slot_index as usize)
                .ok_or_else(|| Fault::new("invalid_request"))?;
            let rev = RevisionId(asset.source.revision_id);
            if core.catalog.revision_format(rev)? == Some(looment_catalog::MediaFormat::Video) {
                if required {
                    return Err(Fault::new("cover_requires_photo"));
                }
                None
            } else {
                Some(asset)
            }
        } else {
            let mut found = None;
            for asset in &seed.assets {
                let rev = RevisionId(asset.source.revision_id);
                if core.catalog.revision_format(rev)? != Some(looment_catalog::MediaFormat::Video) {
                    found = Some(asset);
                    break;
                }
            }
            if found.is_none() && required {
                return Err(Fault::new("cover_requires_photo"));
            }
            found
        };
        let Some(asset) = chosen else {
            return Ok(None);
        };
        let evidence = ExactContent {
            byte_length: asset.content.byte_length,
            sha256: asset.content.sha256,
            byte_variant: asset.content.byte_variant,
        };
        let location = approve_source_location(core, worker, asset.source, evidence, lease)?;
        let focus = match asset.focus {
            Some(point) => Some((point.x, point.y)),
            None if seed.smart_crop && seed.photo_fit == projects::PhotoFit::Fill => {
                crate::people::face_focus(&mut core.catalog, RevisionId(asset.source.revision_id))
                    .ok()
                    .flatten()
            }
            None => None,
        };
        Ok(Some(renderer::CoverPhoto {
            location,
            byte_length: evidence.byte_length,
            sha256: evidence.sha256,
            focus,
        }))
    };

    let default_title = seed
        .opening_slide
        .as_ref()
        .map(|s| s.title.as_str())
        .unwrap_or(settings.name.as_str());
    let default_subtitle = seed
        .opening_slide
        .as_ref()
        .map(|s| s.subtitle.as_str())
        .unwrap_or("");
    let title = arg
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_title)
        .to_owned();
    let subtitle = arg
        .subtitle
        .as_deref()
        .map(str::trim)
        .unwrap_or(default_subtitle)
        .to_owned();

    let spec = match arg.mode {
        CoverMode::OpeningSlide => {
            let theme = map_theme(
                arg.theme
                    .or_else(|| seed.opening_slide.as_ref().map(|s| s.theme))
                    .unwrap_or(projects::SlideTheme::Dark),
            );
            let backdrop = if theme == renderer::SlideTheme::PhotoBlur {
                resolve_photo(core, &mut lease, arg.slot, false)?
            } else {
                None
            };
            renderer::CoverSpec::OpeningSlide {
                slide: renderer::TitleSlide {
                    title,
                    subtitle,
                    duration_ms: 3000,
                    theme,
                },
                backdrop,
            }
        }
        CoverMode::PhotoWithTitle => {
            let photo = resolve_photo(core, &mut lease, arg.slot, true)?
                .ok_or_else(|| Fault::new("cover_requires_photo"))?;
            renderer::CoverSpec::PhotoWithTitle {
                photo,
                title,
                subtitle,
            }
        }
        CoverMode::PhotoOnly => {
            let photo = resolve_photo(core, &mut lease, arg.slot, true)?
                .ok_or_else(|| Fault::new("cover_requires_photo"))?;
            renderer::CoverSpec::PhotoOnly { photo }
        }
    };

    let result = renderer::export_cover_image(
        core.workspace.render_path(),
        &arg.output_path,
        &protected,
        preset,
        fit,
        spec,
    )
    .map_err(render_fault)?;
    Ok(json!({
        "width": result.width,
        "height": result.height,
        "format": result.format.code(),
        "bytes": result.bytes
    }))
}

#[allow(clippy::too_many_arguments)]
fn export(
    core: &mut Core,
    worker: &MediaWorker,
    directory: Option<&Path>,
    protected: Vec<ProtectedRoot>,
    output: &Path,
    music: &[PathBuf],
    plan: RenderPlan,
    signal: &Signal,
) -> Result<()> {
    let _sleep_guard = SleepGuard::prevent_sleep();
    if signal.cancelled() {
        return Err(Fault::new("job_cancelled"));
    }
    core.require_project(projects::ProjectId(plan.project_id))?;
    if plan.slots.iter().any(|slot| {
        !core.content_allowed(
            None,
            ExactContent {
                byte_length: slot.byte_length,
                sha256: slot.sha256,
                byte_variant: slot.byte_variant,
            },
        )
    }) {
        return Err(Fault::new(if core.personal_local() {
            "source_unavailable"
        } else {
            "demo_scope_invalid"
        }));
    }
    let encoder = VerifiedEncoder::open(directory.ok_or_else(|| Fault::new("encoder_unverified"))?)
        .map_err(|_| Fault::new("encoder_unverified"))?;
    let protected = collect_protected_roots(core, protected)?;
    let renderer = Renderer::new(core.workspace.render_path(), encoder).map_err(render_fault)?;
    let sources: Vec<_> = plan
        .slots
        .iter()
        .map(|slot| {
            (
                slot.source,
                ExactContent {
                    byte_length: slot.byte_length,
                    sha256: slot.sha256,
                    byte_variant: slot.byte_variant,
                },
            )
        })
        .collect();
    let mut lease = None;
    let music: Vec<&Path> = music.iter().map(PathBuf::as_path).collect();
    // Moving frames are composed one by one; allow time in step with length.
    let timeout = EXPORT_TIME.max(Duration::from_secs(
        120 + 8 * u64::from(plan.total_duration_ms().div_ceil(1000)),
    ));
    // The renderer can recover a published receipt before requesting any source.
    renderer
        .render_with_soundtrack(
            plan,
            output,
            &music,
            &protected,
            timeout,
            &signal.render,
            |key| {
                let evidence = sources.iter().find(|(source, _)| *source == key)?.1;
                let media = MediaId(key.media_id);
                let revision = RevisionId(key.revision_id);
                let approved = if core.personal_local() {
                    core.catalog
                        .approve_selected_source(worker, media, revision, evidence)
                } else {
                    core.catalog
                        .approve_render_source(worker, media, revision, evidence)
                }
                .ok()?;
                if !core.content_allowed(Some(&approved.source_id), evidence) {
                    return None;
                }
                if let Some(scope) = &core.scope
                    && approved.source_id.0 == scope.source
                    && lease.is_none()
                {
                    lease = Some(
                        core.workspace
                            .pin_source(&scope.directory, &scope.files)
                            .ok()?,
                    );
                }
                Some(renderer::SourceLocation {
                    approved_root: approved.root,
                    relative_file: approved.relative,
                    identity: Some(renderer::SourceIdentity {
                        root: approved.root_identity,
                        file: approved.identity,
                    }),
                })
            },
        )
        .map_err(render_fault)?;
    Ok(())
}

fn render_fault(error: renderer::Error) -> Fault {
    use renderer::Error::*;
    Fault::new(match error {
        UnsafePath => "export_path_unsafe",
        OutputExists => "export_output_exists",
        Cancelled => "job_cancelled",
        TimedOut => "export_timed_out",
        UnverifiedEncoder => "encoder_unverified",
        DumpPolicy => "privacy_policy",
        SourceUnavailable { .. } | SourceChanged { .. } => "source_unavailable",
        Image { .. } => "export_image_failed",
        InvalidManifest => "export_manifest_invalid",
        ManifestConflict => "export_manifest_conflict",
        InvalidVideo => "export_validation_failed",
        SoundtrackEncoder => "encoder_soundtrack_required",
        SoundtrackUnavailable => "export_music_unavailable",
        SoundtrackChanged => "export_music_changed",
        SoundtrackUnsafePath => "export_music_path_unsafe",
        SoundtrackUnsupported => "export_music_unsupported",
        ExtendedEncoder => "encoder_extended_required",
        VideoClip => "export_video_failed",
        Busy => "export_busy",
        EncoderExit { .. } | Runner => "export_encoder_failed",
        Io(_) => "export_storage_error",
    })
}

fn validate_output(path: &Path) -> Result<()> {
    validate_native_path(path)?;
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mp4"))
    {
        return Err(Fault::new("export_path_unsafe"));
    }
    Ok(())
}

fn validate_cover_output(path: &Path) -> Result<()> {
    validate_native_path(path)?;
    if !path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("jpg")
            || extension.eq_ignore_ascii_case("jpeg")
            || extension.eq_ignore_ascii_case("png")
    }) {
        return Err(Fault::new("export_path_unsafe"));
    }
    Ok(())
}

fn validate_native_path(path: &Path) -> Result<()> {
    let mut components = path.components();
    if !matches!(components.next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
        || components.next() != Some(Component::RootDir)
        || !components.all(|component| {
            matches!(component, Component::Normal(name)
            if name.to_str().is_some_and(|name| !name.contains([':', '\0'])
                && !name.ends_with([' ', '.'])))
        })
    {
        return Err(Fault::new("export_path_unsafe"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_guard_acquires_and_releases_execution_state() {
        let guard = SleepGuard::prevent_sleep();
        assert!(guard.active);
        drop(guard);
    }
}
