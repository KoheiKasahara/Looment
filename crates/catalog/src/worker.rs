use crate::SyntheticFile;
use crate::cache::Work;
use crate::local_source::MetadataScope;
use crate::model::{
    CaptureMetadata, CaptureOffsetStatus, CaptureProvenance, CatalogError as Error, FeatureRow,
    MediaFormat, MediaIssue, Result, TrustedCapture,
};
use crate::windows::{self, Guard, Identity, Root, WalkItem, blocked, path_bytes, stored_path};
use looment_images::{
    CaptureTime, ExifSource, Format, HASH_VERSION, NORMALIZATION_VERSION, OffsetStatus, Skip,
    WORKER_BUDGET_BYTES, WorkerBudget,
};
use looment_selection::{Capture, FEATURE_VERSION, Features};
#[cfg(test)]
use looment_windows_privacy::DumpEnvironment;
use looment_windows_privacy::{Image, SYNC_ROOTS, check_local_dumps};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr::null;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::WAIT_FAILED;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, WaitForSingleObject,
};

pub(crate) const MAX_THUMBNAIL: u64 = 512 * 1024;
pub(crate) const CONFIGURATION_VERSION: u32 = 1;
pub(crate) const SNAPSHOT: &str = "input.snapshot";
pub(crate) const THUMBNAIL: &str = "thumbnail.png";
const FRAME_BYTES: u64 = 400 * 1024;
const QUEUE: usize = 32;
const MAX_FIXTURE_CHECKPOINTS: usize = 16_384;
pub(crate) const PHOTO_BATCH_LIMIT: usize = 8;
const PHOTO_BATCH_BYTES: i64 = 16 * looment_images::MIB as i64;
const WORKER_PARALLEL_THREADS: usize = 2;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourceRef {
    pub root: Vec<u8>,
    pub identity: Identity,
    pub only_file: Option<Vec<u8>>,
    pub permits: Option<Vec<SyntheticFile>>,
    pub metadata: Option<MetadataScope>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Observation {
    pub relative: Vec<u8>,
    pub identity: Identity,
    pub bytes: i64,
    pub mtime: i64,
    pub format: MediaFormat,
}

impl Observation {
    pub(crate) fn can_batch_photo(&self) -> bool {
        // Bounded photo files share one worker and its 512 MiB memory budget.
        self.format != MediaFormat::Video
            && self.format.supports_analysis()
            && (0..=PHOTO_BATCH_BYTES).contains(&self.bytes)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BatchItem {
    pub directory_id: String,
    pub observation: Observation,
    pub keep_snapshot: bool,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Request {
    // V4 requires the worker to enforce the external content proof.
    // Older workers must reject these requests before accessing any source.
    #[serde(rename = "identify_v4")]
    Identify(Vec<u8>),
    #[serde(rename = "scan_v4")]
    Scan(SourceRef),
    #[serde(rename = "analyze_v5")]
    Analyze(SourceRef, Observation, bool),
    #[serde(rename = "verify_cached_v1")]
    VerifyCached(SourceRef, Observation, [u8; 32]),
    #[serde(rename = "analyze_batch_v2")]
    AnalyzeBatch(SourceRef, Vec<BatchItem>),
    #[serde(rename = "embedded_previews_v1")]
    EmbeddedPreviews(SourceRef, Vec<Observation>),
    #[serde(rename = "compare_v4")]
    Compare(SourceRef, Observation),
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Analysis {
    pub digest: [u8; 32],
    pub capture: Option<TrustedCapture>,
    pub capture_details: CaptureMetadata,
    pub format: Option<MediaFormat>,
    pub issue: Option<MediaIssue>,
    pub features: Option<FeatureRow>,
    pub thumbnail_bytes: u64,
    /// Coarse GPS position (1/10,000 degree). Older workers omit it.
    #[serde(default)]
    pub gps_e4: Option<(i32, i32)>,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Response {
    Identified {
        identity: Identity,
        ancestors: Vec<Identity>,
    },
    Seen(Observation),
    Blocked,
    Progress,
    Analyzed(Analysis),
    ItemChanged,
    EmbeddedPreview {
        index: usize,
        png: Vec<u8>,
    },
    Equal(bool),
    Finished,
    Unavailable,
    ContentChanged,
}

/// Supply the fixed installed worker executable from trusted Rust startup.
/// Each slot admits one job-bound process. Only photo analysis uses both slots.
pub struct MediaWorker {
    executable: PathBuf,
    _lease: File,
    previous: Mutex<Option<Child>>,
    second_photo: Mutex<Option<Child>>,
    #[cfg(test)]
    dump_policy: Option<fn(Image) -> io::Result<DumpEnvironment>>,
}

impl MediaWorker {
    pub fn installed() -> Result<Self> {
        Self::new(&std::env::current_exe()?.with_file_name("looment-media-worker.exe"))
    }

    pub fn new(executable: &Path) -> Result<Self> {
        if !executable.is_absolute()
            || executable
                .file_name()
                .is_none_or(|x| x != "looment-media-worker.exe")
        {
            return Err(Error::InvalidRequest);
        }
        let parent = Root::local(executable.parent().ok_or(Error::InvalidRequest)?, true)?;
        let executable = parent.path.join("looment-media-worker.exe");
        let file = Guard::at(&executable, false, true)?;
        Ok(Self {
            executable,
            _lease: file.file,
            previous: Mutex::new(None),
            second_photo: Mutex::new(None),
            #[cfg(test)]
            dump_policy: None,
        })
    }

    pub(crate) fn run(
        &self,
        cwd: &Path,
        request: &Request,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
        receive: impl FnMut(Response) -> Result<()>,
    ) -> Result<()> {
        self.run_in_slot(&self.previous, cwd, request, timeout, cancelled, receive)
    }

    fn run_in_slot(
        &self,
        slot: &Mutex<Option<Child>>,
        cwd: &Path,
        request: &Request,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
        mut receive: impl FnMut(Response) -> Result<()>,
    ) -> Result<()> {
        if timeout.is_zero() || timeout > Duration::from_secs(300) {
            return Err(Error::InvalidRequest);
        }
        if cancelled() {
            return Err(Error::Cancelled);
        }
        let payload = serde_json::to_vec(request).map_err(|_| Error::WorkerFailed)?;
        if payload.len() as u64 >= FRAME_BYTES {
            return Err(Error::InvalidRequest);
        }
        let mut previous = slot.try_lock().map_err(|_| Error::Busy)?;
        if let Some(old) = previous.as_mut()
            && old.try_wait()?.is_none()
        {
            return Err(Error::Busy);
        }
        *previous = None;
        let check = check_local_dumps;
        #[cfg(test)]
        let check = self.dump_policy.unwrap_or(check);
        let folders = check(Image::MediaWorker).map_err(|_| Error::DumpPolicy)?;
        let system_root = std::env::var_os("SystemRoot").ok_or(Error::WorkerFailed)?;
        let mut child = Command::new(&self.executable)
            .env_clear()
            .env("SystemRoot", &system_root)
            .env("PATH", Path::new(&system_root).join("System32"))
            .env("LOCALAPPDATA", folders.local_app_data)
            .env("USERPROFILE", folders.user_profile)
            .envs(
                SYNC_ROOTS
                    .into_iter()
                    .filter_map(|name| std::env::var_os(name).map(|value| (name, value))),
            )
            .env("TEMP", cwd)
            .env("TMP", cwd)
            .current_dir(cwd)
            .creation_flags(
                if matches!(
                    request,
                    Request::Analyze(..)
                        | Request::AnalyzeBatch(..)
                        | Request::EmbeddedPreviews(..)
                ) {
                    CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS
                } else {
                    CREATE_NO_WINDOW
                },
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let job = match limit_process(&child) {
            Ok(job) => job,
            Err(error) => {
                let _ = child.kill();
                *previous = Some(child);
                return Err(error);
            }
        };
        let input = child.stdin.take().ok_or(Error::WorkerFailed)?;
        let output = child.stdout.take().ok_or(Error::WorkerFailed)?;
        // The worker checks the dump policy at entry. It receives its first
        // source path only after the job limits are active.
        thread::spawn(move || {
            let mut input = input;
            let _ = input
                .write_all(&payload)
                .and_then(|_| input.write_all(b"\n"));
        });
        let (sender, receiver) = mpsc::sync_channel(QUEUE);
        thread::spawn(move || {
            let mut output = BufReader::new(output);
            loop {
                match bounded::<Response>(&mut output) {
                    Ok(Some(message)) => {
                        if sender.send(Ok(message)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        let _ = sender.send(Err(error));
                        break;
                    }
                }
            }
        });
        let result = (|| -> Result<()> {
            let mut deadline = Instant::now() + timeout;
            let mut terminal = None;
            let mut disconnected = false;
            loop {
                if cancelled() {
                    return Err(Error::Cancelled);
                }
                if Instant::now() >= deadline {
                    return Err(Error::TimedOut);
                }
                let wait = deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(20));
                if disconnected {
                    // Wake as soon as the worker exits instead of adding a
                    // whole polling interval to a successful photo decode.
                    if unsafe {
                        WaitForSingleObject(child.as_raw_handle(), wait.as_millis() as u32)
                    } == WAIT_FAILED
                    {
                        return Err(io::Error::last_os_error().into());
                    }
                    if let Some(status) = child.try_wait()? {
                        return if status.success() {
                            terminal.unwrap_or(Err(Error::WorkerFailed))
                        } else {
                            Err(Error::WorkerFailed)
                        };
                    }
                    continue;
                }
                match receiver.recv_timeout(wait) {
                    Ok(Ok(Response::Finished)) if terminal.is_none() => terminal = Some(Ok(())),
                    Ok(Ok(Response::Unavailable)) if terminal.is_none() => {
                        // Unavailable is an expected terminal reply. Reap a
                        // normal exit before admitting the next confirmation.
                        terminal = Some(Err(Error::Unavailable));
                    }
                    Ok(Ok(Response::ContentChanged)) if terminal.is_none() => {
                        terminal = Some(Err(Error::ContentChanged));
                    }
                    Ok(Ok(message)) if terminal.is_none() => {
                        receive(message)?;
                        deadline = Instant::now() + timeout;
                    }
                    Ok(_) => return Err(Error::WorkerFailed),
                    Err(mpsc::RecvTimeoutError::Disconnected) => disconnected = true,
                    Err(mpsc::RecvTimeoutError::Timeout) => (),
                }
            }
        })();
        drop(job); // Terminate pending I/O on timeout/cancel or a rejected result.
        drop(receiver);
        if child.try_wait()?.is_none() {
            // Do not block the host on a kernel I/O completion. The service
            // refuses replacement workers until the previous one has exited.
            *previous = Some(child);
        }
        result
    }

    /// Publish in catalog order even when concurrent workers or threads finish out of order.
    /// Reap each bounded job before publishing, as publication may require a
    /// worker to confirm exact duplicates against a photo's snapshot.
    pub(crate) fn analyze_items(
        &self,
        source: &SourceRef,
        tasks: &[(&Observation, Work, bool)],
        parallel: bool,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
        mut publish: impl FnMut(usize, Result<Analysis>) -> Result<()>,
    ) -> Result<()> {
        if tasks.is_empty() {
            return Ok(());
        }
        let mut publish_group =
            |base: usize, status: Result<()>, outcomes: Vec<Result<Analysis>>| {
                if status.is_ok() || matches!(status, Err(Error::Unavailable)) {
                    for (offset, outcome) in outcomes.into_iter().enumerate() {
                        if cancelled() {
                            return Err(Error::Cancelled);
                        }
                        publish(base + offset, outcome)?;
                    }
                }
                status
            };
        if !parallel || tasks.len() == 1 {
            let (status, outcomes) =
                self.run_analyze_group(&self.previous, source, tasks, timeout, cancelled);
            return publish_group(0, status, outcomes);
        }
        let mid = tasks.len().div_ceil(2);
        let first = &tasks[..mid];
        let second = &tasks[mid..];
        let stop = AtomicBool::new(false);
        let run_second = || {
            self.run_analyze_group(&self.second_photo, source, second, timeout, &|| {
                stop.load(Ordering::Relaxed)
            })
        };
        thread::scope(|scope| {
            let (sender, receiver) = mpsc::sync_channel(1);
            let Ok(secondary) = thread::Builder::new().spawn_scoped(scope, move || {
                let _ = sender.send(run_second());
            }) else {
                // Resources may have changed since the memory check. Run both
                // groups on the primary slot in catalog order.
                let (status, outcomes) =
                    self.run_analyze_group(&self.previous, source, first, timeout, cancelled);
                publish_group(0, status, outcomes)?;
                let (status, outcomes) =
                    self.run_analyze_group(&self.previous, source, second, timeout, cancelled);
                return publish_group(mid, status, outcomes);
            };
            let result = (|| {
                let (status, outcomes) =
                    self.run_analyze_group(&self.previous, source, first, timeout, cancelled);
                publish_group(0, status, outcomes)?;
                loop {
                    if cancelled() {
                        return Err(Error::Cancelled);
                    }
                    match receiver.recv_timeout(Duration::from_millis(20)) {
                        Ok((status, outcomes)) => return publish_group(mid, status, outcomes),
                        Err(mpsc::RecvTimeoutError::Timeout) => (),
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            return Err(Error::WorkerFailed);
                        }
                    }
                }
            })();
            stop.store(true, Ordering::Relaxed);
            secondary.join().map_err(|_| Error::WorkerFailed)?;
            result
        })
    }

    fn run_analyze_group(
        &self,
        slot: &Mutex<Option<Child>>,
        source: &SourceRef,
        tasks: &[(&Observation, Work, bool)],
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> (Result<()>, Vec<Result<Analysis>>) {
        if tasks.len() == 1 {
            let (item, work, keep_snapshot) = &tasks[0];
            let request = Request::Analyze(source.clone(), (*item).clone(), *keep_snapshot);
            let mut analysis = None;
            let status =
                self.run_in_slot(slot, work.path(), &request, timeout, cancelled, |reply| {
                    if let Response::Analyzed(value) = reply
                        && analysis.replace(value).is_none()
                    {
                        return Ok(());
                    }
                    Err(Error::WorkerFailed)
                });
            let outcome = match status {
                Ok(()) => match analysis {
                    Some(value) => (Ok(()), vec![Ok(value)]),
                    None => (Err(Error::WorkerFailed), Vec::new()),
                },
                Err(Error::ContentChanged) => (Ok(()), vec![Err(Error::ContentChanged)]),
                Err(error) => (Err(error), Vec::new()),
            };
            return outcome;
        }
        let mut items = Vec::with_capacity(tasks.len());
        for (item, work, keep_snapshot) in tasks {
            let Some(directory_id) = work
                .path()
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("work-"))
            else {
                return (Err(Error::InvalidRequest), Vec::new());
            };
            items.push(BatchItem {
                directory_id: directory_id.to_owned(),
                observation: (*item).clone(),
                keep_snapshot: *keep_snapshot,
            });
        }
        let request = Request::AnalyzeBatch(source.clone(), items);
        let mut outcomes = Vec::with_capacity(tasks.len());
        let status = self.run_in_slot(
            slot,
            tasks[0].1.path(),
            &request,
            timeout,
            cancelled,
            |reply| {
                if outcomes.len() >= tasks.len() {
                    return Err(Error::WorkerFailed);
                }
                outcomes.push(match reply {
                    Response::Analyzed(analysis) => Ok(analysis),
                    Response::ItemChanged => Err(Error::ContentChanged),
                    _ => return Err(Error::WorkerFailed),
                });
                Ok(())
            },
        );
        if status.is_ok() && outcomes.len() != tasks.len() {
            return (Err(Error::WorkerFailed), Vec::new());
        }
        (status, outcomes)
    }
}

/// Leave at least two GiB beyond the two worst-case 512 MiB decoder jobs.
/// Recheck the free physical and commit budgets before each pair.
pub(crate) fn can_pair_photos() -> bool {
    if !thread::available_parallelism().is_ok_and(|count| count.get() >= 4) {
        return false;
    }
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let success = unsafe { GlobalMemoryStatusEx(&mut status) };
    let required = 2 * WORKER_BUDGET_BYTES + 2048 * looment_images::MIB;
    success != 0 && status.ullAvailPhys >= required && status.ullAvailPageFile >= required
}

fn limit_process(child: &Child) -> Result<OwnedHandle> {
    // The new unnamed handle is transferred to OwnedHandle on success. The job
    // contains at most one process and limits both nesting and committed bytes.
    unsafe {
        let handle = CreateJobObjectW(null(), null());
        if handle.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let owned = OwnedHandle::from_raw_handle(handle);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_JOB_MEMORY;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        limits.JobMemoryLimit = WORKER_BUDGET_BYTES as usize;
        if SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(handle, child.as_raw_handle()) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        Ok(owned)
    }
}

fn bounded<T: DeserializeOwned>(reader: &mut impl BufRead) -> Result<Option<T>> {
    let mut frame = Vec::new();
    let bytes = reader.take(FRAME_BYTES + 1).read_until(b'\n', &mut frame)?;
    if bytes == 0 {
        return Ok(None);
    }
    if bytes as u64 > FRAME_BYTES || frame.last() != Some(&b'\n') {
        return Err(Error::WorkerFailed);
    }
    serde_json::from_slice(&frame)
        .map(Some)
        .map_err(|_| Error::WorkerFailed)
}

pub fn worker_stdio() -> Result<()> {
    if !Image::MediaWorker.is_running_image() {
        return Err(Error::DumpPolicy);
    }
    check_local_dumps(Image::MediaWorker).map_err(|_| Error::DumpPolicy)?;
    let input = io::stdin();
    let request: Request = bounded(&mut input.lock())?.ok_or(Error::WorkerFailed)?;
    let mut output = io::stdout().lock();
    let mut send = |message: &Response| -> Result<()> {
        serde_json::to_writer(&mut output, message).map_err(|_| Error::WorkerFailed)?;
        output.write_all(b"\n")?;
        output.flush()?;
        Ok(())
    };
    match execute(request, &mut send) {
        Ok(()) => send(&Response::Finished),
        Err(Error::Unavailable | Error::IneligibleSource) => send(&Response::Unavailable),
        Err(Error::ContentChanged) => send(&Response::ContentChanged),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
#[test]
fn unsafe_dump_destination_stops_worker_before_spawn() {
    let own = std::env::current_exe().unwrap();
    let worker = MediaWorker {
        executable: own.with_file_name("not-an-installed-test-worker.exe"),
        _lease: File::open(&own).unwrap(),
        previous: Mutex::new(None),
        second_photo: Mutex::new(None),
        dump_policy: Some(|image| {
            assert_eq!(image, Image::MediaWorker);
            Err(io::ErrorKind::PermissionDenied.into())
        }),
    };
    let request = Request::Identify(path_bytes(&own.with_file_name("synthetic-source")));
    assert_eq!(
        worker.run(
            own.parent().unwrap(),
            &request,
            Duration::from_secs(1),
            &|| false,
            |_| panic!("rejected worker must not respond")
        ),
        Err(Error::DumpPolicy),
    );
    assert!(worker.previous.lock().unwrap().is_none());
}

#[cfg(test)]
#[test]
fn photo_workers_publish_in_order_and_stop_publishing_on_cancel() -> Result<()> {
    use crate::storage;
    use std::cell::Cell;

    // The complete Cargo test build supplies the companion binary for the
    // Windows integration tests. Support both Cargo's deps and build layouts.
    let harness = std::env::current_exe()?;
    let profile = harness
        .ancestors()
        .find(|dir| {
            matches!(
                dir.file_name().and_then(|s| s.to_str()),
                Some("deps" | "build")
            )
        })
        .and_then(Path::parent)
        .expect("Cargo test profile directory");
    let worker = MediaWorker::new(&profile.join("looment-media-worker.exe"))?;
    let app = storage::app_directory(&format!("LoomentCatalogSandbox-{}", windows::new_id()?))?;
    let catalog = storage::subdirectory(&app, "catalog")?;
    let scratch = storage::subdirectory(&catalog, "work")?;
    let fixture = storage::subdirectory(&app, "fixture")?;
    let source = SourceRef {
        root: path_bytes(&fixture.path),
        identity: fixture.id(),
        only_file: None,
        permits: None,
        metadata: None,
    };
    // HEIC extensions exercise batch dispatch. The decoder identifies the two
    // small fixture payloads by signature, independent of installed HEVC codecs.
    let files: [(&str, &[u8]); 2] = [
        (
            "first.heic",
            include_bytes!("../../images/tests/fixtures/progressive-420.jpg"),
        ),
        (
            "second.heic",
            include_bytes!("../tests/fixtures/synthetic.png"),
        ),
    ];
    let mut items = Vec::new();
    for (name, bytes) in files {
        let path = fixture.path.join(name);
        fs::write(&path, bytes)?;
        items.push(observe(
            path_bytes(Path::new(name)),
            MediaFormat::for_path(&path).unwrap(),
            &Guard::at(&path, false, false)?,
        )?);
    }
    for (parallel, cancel_after_first, keep_snapshot) in [
        (true, false, true),
        (true, true, true),
        (false, false, true),
        (false, true, true),
        (false, false, false),
    ] {
        // Exercise both admission modes and snapshot retention independently of free memory.
        let tasks = [
            (&items[0], Work::create(&scratch)?, keep_snapshot),
            (&items[1], Work::create(&scratch)?, keep_snapshot),
        ];
        let cancelled = Cell::new(false);
        let mut published = Vec::new();
        let outcome = worker.analyze_items(
            &source,
            &tasks,
            parallel,
            Duration::from_secs(20),
            &|| cancelled.get(),
            |index, result| {
                let analysis = result?;
                assert_eq!(
                    analysis.digest,
                    <[u8; 32]>::from(Sha256::digest(files[index].1))
                );
                assert!(analysis.features.is_some());
                let snapshot = tasks[index].1.path().join(SNAPSHOT);
                if keep_snapshot {
                    assert_eq!(fs::read(&snapshot)?, files[index].1);
                } else {
                    assert!(!snapshot.exists());
                }
                assert_eq!(
                    fs::metadata(tasks[index].1.path().join(THUMBNAIL))?.len(),
                    analysis.thumbnail_bytes
                );
                published.push(index);
                cancelled.set(cancel_after_first);
                Ok(())
            },
        );
        if cancel_after_first {
            assert_eq!(outcome, Err(Error::Cancelled));
            assert_eq!(published, [0]);
        } else {
            outcome?;
            assert_eq!(published, [0, 1]);
        }
    }
    // A malformed first image must not discard the next image's good result.
    let broken = fixture.path.join("broken.heic");
    fs::write(&broken, b"not an image")?;
    let broken = observe(
        path_bytes(Path::new("broken.heic")),
        MediaFormat::Heic,
        &Guard::at(&broken, false, false)?,
    )?;
    let tasks = [
        (&broken, Work::create(&scratch)?, false),
        (&items[1], Work::create(&scratch)?, false),
    ];
    let mut decoded = Vec::new();
    worker.analyze_items(
        &source,
        &tasks,
        false,
        Duration::from_secs(20),
        &|| false,
        |_, result| {
            decoded.push(result?.features.is_some());
            Ok(())
        },
    )?;
    assert_eq!(decoded, [false, true]);
    // Multi-format batches up to PHOTO_BATCH_LIMIT keep catalog order across
    // both single-worker multithreaded batches and paired parallel batches.
    let batch_files: [(&str, &[u8]); 6] = [
        ("batch-0.jpg", files[0].1),
        ("batch-1.png", files[1].1),
        ("batch-2.heic", files[0].1),
        ("batch-3.jpg", files[1].1),
        ("batch-4.png", files[0].1),
        ("batch-5.heic", files[1].1),
    ];
    let mut batch_items = Vec::with_capacity(batch_files.len());
    for (name, bytes) in batch_files {
        let path = fixture.path.join(name);
        fs::write(&path, bytes)?;
        batch_items.push(observe(
            path_bytes(Path::new(name)),
            MediaFormat::for_path(&path).unwrap(),
            &Guard::at(&path, false, false)?,
        )?);
    }
    for parallel in [false, true] {
        let tasks = batch_items
            .iter()
            .enumerate()
            .map(|(index, item)| Ok((item, Work::create(&scratch)?, index == 0)))
            .collect::<Result<Vec<_>>>()?;
        let mut order = Vec::new();
        worker.analyze_items(
            &source,
            &tasks,
            parallel,
            Duration::from_secs(20),
            &|| false,
            |index, result| {
                let analysis = result?;
                assert_eq!(
                    analysis.digest,
                    <[u8; 32]>::from(Sha256::digest(batch_files[index].1))
                );
                assert!(analysis.features.is_some());
                assert_eq!(tasks[index].1.path().join(SNAPSHOT).exists(), index == 0);
                order.push(index);
                Ok(())
            },
        )?;
        assert_eq!(order, [0, 1, 2, 3, 4, 5]);
    }
    Ok(())
}

fn execute(request: Request, send: &mut impl FnMut(&Response) -> Result<()>) -> Result<()> {
    match request {
        Request::Identify(root) => {
            let root = Root::native(&stored_path(&root)?).map_err(|_| Error::Unavailable)?;
            send(&Response::Identified {
                identity: root.id(),
                ancestors: root.ancestors().collect(),
            })?;
        }
        Request::Scan(source) => {
            let root = open_root(&source)?;
            let allowed = if let Some(scope) = &source.metadata {
                if source.permits.is_some() || source.only_file.is_some() {
                    return Err(Error::IneligibleSource);
                }
                scope.files.as_ref().map(|files| {
                    files
                        .iter()
                        .map(|p| (p.identity, p.bytes))
                        .collect::<HashMap<_, _>>()
                })
            } else {
                None
            };
            if let Some(permits) = &source.permits {
                crate::synthetic::validate_files(permits)?;
                for permit in permits {
                    let name = Path::new(&permit.name);
                    let format = MediaFormat::for_path(name).ok_or(Error::IneligibleSource)?;
                    let file = Guard::at(&root.path.join(name), false, false)
                        .map_err(|_| Error::Unavailable)?;
                    windows::plain_single_link(&file.file)?;
                    if file.id != permit.identity || file.file.metadata()?.len() != permit.bytes {
                        return Err(Error::Unavailable);
                    }
                    send(&Response::Seen(observe(path_bytes(name), format, &file)?))?;
                }
                let _revalidated = open_root(&source)?;
                return Ok(());
            }
            if let Some(relative) = &source.only_file {
                let name = relative_file(relative)?;
                if name.components().count() != 1 {
                    return Err(Error::IneligibleSource);
                }
                let format = MediaFormat::for_path(&name).ok_or(Error::IneligibleSource)?;
                let path = root.path.join(&name);
                if blocked(
                    fs::symlink_metadata(&path)
                        .map_err(|_| Error::Unavailable)?
                        .file_attributes(),
                ) {
                    return Err(Error::Unavailable);
                }
                let file = Guard::at(&path, false, false).map_err(|_| Error::Unavailable)?;
                if file.id[..8] != source.identity[..8] {
                    return Err(Error::Unavailable);
                }
                send(&Response::Seen(observe(relative.clone(), format, &file)?))?;
                let _revalidated = open_root(&source)?;
                return Ok(());
            }
            let mut next_progress = Instant::now();
            let mut checkpoints = 0;
            windows::walk_with(
                &root,
                |path| MediaFormat::for_path(path).is_some(),
                |event| -> Result<()> {
                    match event {
                        WalkItem::Checkpoint(_) => {
                            if allowed.is_some() {
                                checkpoints += 1;
                                if checkpoints > MAX_FIXTURE_CHECKPOINTS {
                                    return Err(Error::IneligibleSource);
                                }
                            }
                            if Instant::now() >= next_progress {
                                send(&Response::Progress)?;
                                next_progress = Instant::now() + Duration::from_secs(1);
                            }
                        }
                        WalkItem::File {
                            relative, guard, ..
                        } => {
                            if let Some(allowed) = &allowed {
                                let Some(expected_size) = allowed.get(&guard.id) else {
                                    return Ok(());
                                };
                                windows::plain_single_link(&guard.file)?;
                                if guard.file.metadata()?.len() != *expected_size {
                                    return Err(Error::Unavailable);
                                }
                            } else if source.metadata.is_some()
                                && windows::plain_single_link(&guard.file).is_err()
                            {
                                return send(&Response::Blocked);
                            }
                            let format = MediaFormat::for_path(relative).ok_or(Error::Corrupt)?;
                            send(&Response::Seen(observe(
                                path_bytes(relative),
                                format,
                                guard,
                            )?))?;
                        }
                        WalkItem::Blocked => send(&Response::Blocked)?,
                    }
                    Ok(())
                },
            )
            .map_err(|error| {
                if matches!(error, Error::Storage(_)) {
                    Error::Unavailable
                } else {
                    error
                }
            })?;
            let _revalidated = open_root(&source)?;
        }
        Request::EmbeddedPreviews(source, items) => {
            let _workspace = verify_work_directory()?;
            if source.metadata.is_none() || items.len() > crate::ANALYSIS_PREVIEW_PAGE {
                return Err(Error::IneligibleSource);
            }
            let _apartment = looment_images::DecoderApartment::enter().ok();
            for (index, item) in items.iter().enumerate() {
                // This page is illustrative. A vanished, ineligible or
                // malformed item cannot prevent the others from appearing.
                if let Ok(Some(png)) = embedded_preview(&source, item) {
                    send(&Response::EmbeddedPreview { index, png })?;
                }
            }
        }
        Request::Analyze(source, item, keep_snapshot) => {
            let work = verify_work_directory()?;
            let budget = WorkerBudget::default();
            send(&Response::Analyzed(analyze_observation(
                &source,
                &item,
                &work.path,
                keep_snapshot,
                &budget,
                None,
            )?))?;
        }
        Request::VerifyCached(source, item, cached) => {
            let _work = verify_work_directory()?;
            let digest = copy_verified_source(&source, &item, io::sink())?;
            send(&Response::Equal(digest == cached))?;
        }
        Request::AnalyzeBatch(source, items) => {
            if !(2..=PHOTO_BATCH_LIMIT).contains(&items.len()) {
                return Err(Error::InvalidRequest);
            }
            let first = verify_work_directory()?;
            let parent = first.path.parent().ok_or(Error::IneligibleSource)?;
            let mut validated = Vec::with_capacity(items.len());
            for item in items {
                if !crate::storage::is_id(&item.directory_id) || !item.observation.can_batch_photo()
                {
                    return Err(Error::InvalidRequest);
                }
                // Only a checked sibling under this catalog's private work root.
                let work = Root::local(&parent.join(format!("work-{}", item.directory_id)), true)?;
                validated.push((item, work));
            }
            execute_photo_batch(&source, &validated, send)?;
        }
        Request::Compare(source, item) => {
            let _workspace = verify_work_directory()?;
            let permit = permit_for(&source, &item)?;
            let expected = approved_digest(&source, &item)?;
            let (_parent, mut source) = open_observation(&source, &item)?;
            if let Some(expected) = expected {
                let mut digest = Sha256::new();
                let mut buffer = [0; 64 * 1024];
                let mut remaining = u64::try_from(item.bytes).map_err(|_| Error::Unavailable)?;
                if remaining > item.format.byte_limit() {
                    return Err(Error::IneligibleSource);
                }
                while remaining != 0 {
                    let count = remaining.min(buffer.len() as u64) as usize;
                    source.file.read_exact(&mut buffer[..count])?;
                    digest.update(&buffer[..count]);
                    remaining -= count as u64;
                }
                if <[u8; 32]>::from(digest.finalize()) != expected {
                    return Err(Error::ContentChanged);
                }
                source.file.rewind()?;
            }
            let file = Guard::at(Path::new(SNAPSHOT), false, true)?;
            windows::plain_single_link(&file.file)?;
            let equal = if let Some(permit) = permit {
                let mut bytes = Vec::with_capacity(permit.bytes as usize);
                (&mut source.file)
                    .take(permit.bytes + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() as u64 != permit.bytes {
                    return Err(Error::Unavailable);
                }
                permit.verify_hash(Sha256::digest(&bytes).into())?;
                equal_bytes(bytes.as_slice(), BufReader::new(file.file))?
            } else {
                equal_bytes(BufReader::new(&mut source.file), BufReader::new(file.file))?
            };
            if !matches_observation(&source, &item)? {
                return Err(Error::Unavailable);
            }
            send(&Response::Equal(equal))?;
        }
    }
    Ok(())
}

struct BudgetGate {
    state: Mutex<(usize, u64)>,
    changed: Condvar,
}

impl BudgetGate {
    fn new() -> Self {
        Self {
            state: Mutex::new((0, 0)),
            changed: Condvar::new(),
        }
    }

    fn enter(&self) -> (u64, BudgetPermit<'_>) {
        let mut state = self.state.lock().expect("worker budget gate mutex");
        let epoch = state.1;
        state.0 += 1;
        (
            epoch,
            BudgetPermit {
                gate: self,
                released: false,
            },
        )
    }

    fn wait_after_busy(&self, mut permit: BudgetPermit<'_>, epoch: u64) -> bool {
        permit.released = true;
        let mut state = self.state.lock().expect("worker budget gate mutex");
        state.0 -= 1;
        if state.0 == 0 && state.1 == epoch {
            return false;
        }
        while state.1 == epoch && state.0 > 0 {
            state = self.changed.wait(state).expect("worker budget gate mutex");
        }
        true
    }
}

struct BudgetPermit<'a> {
    gate: &'a BudgetGate,
    released: bool,
}

impl Drop for BudgetPermit<'_> {
    fn drop(&mut self) {
        if !self.released {
            let mut state = self.gate.state.lock().expect("worker budget gate mutex");
            state.0 -= 1;
            state.1 += 1;
            self.gate.changed.notify_all();
        }
    }
}

fn execute_photo_batch(
    source: &SourceRef,
    items: &[(BatchItem, Root)],
    send: &mut impl FnMut(&Response) -> Result<()>,
) -> Result<()> {
    let budget = WorkerBudget::default();
    let threads = thread::available_parallelism()
        .map_or(1, |count| count.get())
        .min(WORKER_PARALLEL_THREADS)
        .min(items.len());
    if threads <= 1 {
        let _apartment = looment_images::DecoderApartment::enter().ok();
        for (item, work) in items {
            match analyze_observation(
                source,
                &item.observation,
                &work.path,
                item.keep_snapshot,
                &budget,
                None,
            ) {
                Ok(analysis) => send(&Response::Analyzed(analysis))?,
                Err(Error::ContentChanged) => send(&Response::ItemChanged)?,
                Err(error) => return Err(error),
            }
        }
        return Ok(());
    }

    let gate = BudgetGate::new();
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let (tx, rx) = mpsc::channel::<(usize, Result<Analysis>)>();
    let mut ready: Vec<Option<Result<Analysis>>> = (0..items.len()).map(|_| None).collect();
    let mut next_send = 0;

    thread::scope(|scope| {
        let mut handles = Vec::with_capacity(threads);
        for _ in 0..threads {
            let tx = tx.clone();
            let budget = &budget;
            let gate = &gate;
            let next = &next;
            let stop = &stop;
            let worker = move || {
                let _apartment = looment_images::DecoderApartment::enter().ok();
                loop {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    if index >= items.len() {
                        break;
                    }
                    let (item, work) = &items[index];
                    let outcome = analyze_observation(
                        source,
                        &item.observation,
                        &work.path,
                        item.keep_snapshot,
                        &budget,
                        Some(&gate),
                    );
                    let fatal = matches!(
                        outcome,
                        Err(ref error) if !matches!(error, Error::ContentChanged)
                    );
                    if tx.send((index, outcome)).is_err() || fatal {
                        stop.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            };
            if let Ok(handle) = thread::Builder::new().spawn_scoped(scope, worker) {
                handles.push(handle);
            }
        }
        drop(tx);

        if handles.is_empty() {
            // Fall back to serial execution on this thread if spawning failed.
            let _apartment = looment_images::DecoderApartment::enter().ok();
            for (item, work) in items {
                match analyze_observation(
                    source,
                    &item.observation,
                    &work.path,
                    item.keep_snapshot,
                    &budget,
                    None,
                ) {
                    Ok(analysis) => send(&Response::Analyzed(analysis))?,
                    Err(Error::ContentChanged) => send(&Response::ItemChanged)?,
                    Err(error) => return Err(error),
                }
            }
            return Ok(());
        }

        let mut error = None;
        for (index, outcome) in rx {
            if error.is_some() {
                continue;
            }
            ready[index] = Some(outcome);
            while next_send < ready.len() {
                let Some(item_outcome) = ready[next_send].take() else {
                    break;
                };
                next_send += 1;
                let sent = match item_outcome {
                    Ok(analysis) => send(&Response::Analyzed(analysis)),
                    Err(Error::ContentChanged) => send(&Response::ItemChanged),
                    Err(err) => Err(err),
                };
                if let Err(err) = sent {
                    stop.store(true, Ordering::Relaxed);
                    error = Some(err);
                    break;
                }
            }
        }
        for handle in handles {
            if handle.join().is_err() {
                error.get_or_insert(Error::WorkerFailed);
            }
        }
        if error.is_none() {
            for slot in &mut ready[next_send..] {
                if let Some(Err(err)) = slot.take()
                    && !matches!(err, Error::ContentChanged)
                {
                    error = Some(err);
                    break;
                }
            }
        }
        if let Some(err) = error {
            return Err(err);
        }
        if next_send != items.len() {
            return Err(Error::WorkerFailed);
        }
        Ok(())
    })
}

fn analyze_observation(
    source: &SourceRef,
    item: &Observation,
    work: &Path,
    keep_snapshot: bool,
    budget: &WorkerBudget,
    gate: Option<&BudgetGate>,
) -> Result<Analysis> {
    if item.format == MediaFormat::Video {
        let snapshot = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(work.join(SNAPSHOT))?;
        let digest = copy_verified_source(source, item, snapshot)?;
        return analyze_video_snapshot(digest, item.mtime, work);
    }
    let (bytes, digest) = read_verified_photo(source, item)?;
    if keep_snapshot {
        let mut snapshot = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(work.join(SNAPSHOT))?;
        snapshot.write_all(&bytes)?;
    }
    analyze_photo_bytes(&bytes, digest, item.mtime, work, budget, gate)
}

fn read_verified_photo(source: &SourceRef, item: &Observation) -> Result<(Vec<u8>, [u8; 32])> {
    if !item.format.supports_analysis() || item.format == MediaFormat::Video {
        return Err(Error::IneligibleSource);
    }
    let byte_size = u64::try_from(item.bytes).map_err(|_| Error::Unavailable)?;
    if byte_size > item.format.byte_limit() {
        return Err(Error::IneligibleSource);
    }
    let permit = permit_for(source, item)?;
    let expected = approved_digest(source, item)?;
    let (_parent, mut source) = open_observation(source, item)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(byte_size as usize)
        .map_err(|_| Error::WorkerFailed)?;
    bytes.resize(byte_size as usize, 0);
    if let Err(error) = source.file.read_exact(&mut bytes) {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            return Err(Error::Unavailable);
        }
        return Err(error.into());
    }
    let mut extra = [0u8; 1];
    if source.file.read(&mut extra)? != 0 || !matches_observation(&source, item)? {
        return Err(Error::Unavailable);
    }
    let digest: [u8; 32] = Sha256::digest(&bytes).into();
    if let Some(permit) = permit {
        permit.verify_hash(digest)?;
    }
    if expected.is_some_and(|expected| expected != digest) {
        return Err(Error::ContentChanged);
    }
    Ok((bytes, digest))
}

fn copy_verified_source(
    source: &SourceRef,
    item: &Observation,
    mut destination: impl Write,
) -> Result<[u8; 32]> {
    if !item.format.supports_analysis() {
        return Err(Error::IneligibleSource);
    }
    let byte_size = u64::try_from(item.bytes).map_err(|_| Error::Unavailable)?;
    if byte_size > item.format.byte_limit() {
        return Err(Error::IneligibleSource);
    }
    let permit = permit_for(source, item)?;
    let expected = approved_digest(source, item)?;
    let (_parent, mut source) = open_observation(source, item)?;
    let mut sha = Sha256::new();
    let mut scratch = [0u8; 64 * 1024];
    let mut copied = 0;
    loop {
        let count = source.file.read(&mut scratch)?;
        if count == 0 {
            break;
        }
        copied += count as u64;
        if copied > byte_size {
            return Err(Error::Unavailable);
        }
        destination.write_all(&scratch[..count])?;
        sha.update(&scratch[..count]);
    }
    if copied != byte_size || !matches_observation(&source, item)? {
        return Err(Error::Unavailable);
    }
    let digest = sha.finalize().into();
    if let Some(permit) = permit {
        permit.verify_hash(digest)?;
    }
    if expected.is_some_and(|expected| expected != digest) {
        return Err(Error::ContentChanged);
    }
    Ok(digest)
}

fn verify_work_directory() -> Result<Root> {
    let path = std::env::current_dir()?;
    let local = Root::local(&windows::local_app_data()?, true)?;
    let root = Root::local(&path, true)?;
    let suffix = root
        .path
        .strip_prefix(&local.path)
        .map_err(|_| Error::IneligibleSource)?;
    let mut components = suffix.components();
    let app = components
        .next()
        .and_then(|part| part.as_os_str().to_str())
        .ok_or(Error::IneligibleSource)?;
    if app != "Looment"
        && !app
            .strip_prefix("LoomentCatalogSandbox-")
            .or_else(|| app.strip_prefix("LoomentPersonalTestCatalog-"))
            .is_some_and(crate::storage::is_id)
    {
        return Err(Error::IneligibleSource);
    }
    let mut next = || components.next().and_then(|part| part.as_os_str().to_str());
    if next() != Some("catalog")
        || next() != Some("work")
        || !next()
            .and_then(|part| part.strip_prefix("work-"))
            .is_some_and(crate::storage::is_id)
        || next().is_some()
    {
        return Err(Error::IneligibleSource);
    }
    Ok(root)
}

fn embedded_preview(source: &SourceRef, item: &Observation) -> Result<Option<Vec<u8>>> {
    let size = u64::try_from(item.bytes).map_err(|_| Error::Unavailable)?;
    if item.format != MediaFormat::Heic || size > looment_images::MAX_EARLY_FILE_BYTES {
        return Ok(None);
    }
    let permit = permit_for(source, item)?;
    let expected = approved_digest(source, item)?;
    let (_parent, mut input) = open_observation(source, item)?;
    let mut bytes = vec![0; size as usize];
    input.file.read_exact(&mut bytes)?;
    if !matches_observation(&input, item)? {
        return Err(Error::Unavailable);
    }
    if permit.is_some() || expected.is_some() {
        let digest = Sha256::digest(&bytes).into();
        if let Some(permit) = permit {
            permit.verify_hash(digest)?;
        }
        if expected.is_some_and(|value| value != digest) {
            return Err(Error::ContentChanged);
        }
    }
    Ok(looment_images::embedded_heic_preview(&bytes).ok())
}

fn observe(relative: Vec<u8>, format: MediaFormat, guard: &Guard) -> Result<Observation> {
    let metadata = guard.file.metadata()?;
    Ok(Observation {
        relative,
        identity: guard.id,
        bytes: i64::try_from(metadata.len()).map_err(|_| Error::Unavailable)?,
        mtime: i64::try_from(metadata.last_write_time()).map_err(|_| Error::Unavailable)?,
        format,
    })
}

/// Videos are analyzed from a hard link with the extension Windows needs to
/// pick its MP4/QuickTime reader. The link is removed before replying, so
/// the snapshot keeps a single link for later comparisons.
fn analyze_video_snapshot(digest: [u8; 32], source_mtime: i64, work: &Path) -> Result<Analysis> {
    let mut head = [0_u8; 12];
    let snapshot = work.join(SNAPSHOT);
    if let Err(error) = File::open(&snapshot)?.read_exact(&mut head) {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            return Ok(skipped(digest, source_mtime, MediaIssue::Malformed));
        }
        return Err(error.into());
    }
    let Some(extension) = looment_images::video_extension(&head) else {
        return Ok(skipped(digest, source_mtime, MediaIssue::UnsupportedFormat));
    };
    // Video always runs alone in this verified working directory. The Media
    // Foundation URL reader accepts its DOS path, whereas Root uses a verbatim
    // Win32 path for filesystem operations.
    let link = std::env::current_dir()?.join(format!("video.{extension}"));
    fs::hard_link(snapshot, &link)?;
    let budget = WorkerBudget::default();
    let outcome = looment_images::analyze_video(&link, digest, &budget);
    fs::remove_file(&link)?;
    match outcome {
        Ok(analysis) => finish_analysis(analysis, digest, source_mtime, work),
        Err(reason) => Ok(skipped(digest, source_mtime, skip_reason(reason))),
    }
}

fn skipped(digest: [u8; 32], source_mtime: i64, issue: MediaIssue) -> Analysis {
    Analysis {
        digest,
        capture: None,
        capture_details: CaptureMetadata::from_mtime(source_mtime),
        format: None,
        issue: Some(issue),
        features: None,
        thumbnail_bytes: 0,
        gps_e4: None,
    }
}

fn analyze_photo_bytes(
    bytes: &[u8],
    digest: [u8; 32],
    source_mtime: i64,
    work: &Path,
    budget: &WorkerBudget,
    gate: Option<&BudgetGate>,
) -> Result<Analysis> {
    loop {
        let entered = gate.map(BudgetGate::enter);
        let outcome = looment_images::analyze_bytes(bytes, digest, None, budget);
        match outcome {
            Ok(analysis) => return finish_analysis(analysis, digest, source_mtime, work),
            Err(Skip::WorkerBusy) => {
                if let Some((epoch, permit)) = entered
                    && gate.is_some_and(|g| g.wait_after_busy(permit, epoch))
                {
                    continue;
                }
                return Ok(skipped(digest, source_mtime, MediaIssue::WorkerBusy));
            }
            Err(reason) => return Ok(skipped(digest, source_mtime, skip_reason(reason))),
        }
    }
}

fn finish_analysis(
    analysis: looment_images::Analysis<'_>,
    digest: [u8; 32],
    source_mtime: i64,
    work: &Path,
) -> Result<Analysis> {
    if analysis.sha256 != digest {
        return Err(Error::Corrupt);
    }
    let capture = Capture::from_analysis(&analysis).time().map(|time| {
        let (year, month, day) = time.day().ymd();
        TrustedCapture {
            year,
            month,
            day,
            millis: time.millis(),
            offset_minutes: time.offset_minutes(),
        }
    });
    let capture_details = capture_metadata(&analysis.capture, source_mtime);
    let format = Some(match analysis.format {
        Format::Jpeg => MediaFormat::Jpeg,
        Format::Png => MediaFormat::Png,
        Format::Heic => MediaFormat::Heic,
        Format::Video => MediaFormat::Video,
    });
    let thumbnail_bytes = analysis.thumbnail_png().len() as u64;
    let gps_e4 = analysis.gps_e4;
    let selection = match Features::from_analysis(&analysis, false) {
        Ok(selection) if thumbnail_bytes != 0 && thumbnail_bytes <= MAX_THUMBNAIL => selection,
        _ => {
            return Ok(Analysis {
                digest,
                capture,
                capture_details,
                format,
                issue: Some(MediaIssue::ThumbnailFailed),
                features: None,
                thumbnail_bytes: 0,
                gps_e4,
            });
        }
    };
    let mut thumbnail = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(work.join(THUMBNAIL))?;
    thumbnail.write_all(analysis.thumbnail_png())?;
    Ok(Analysis {
        digest,
        capture,
        capture_details,
        format,
        issue: None,
        thumbnail_bytes,
        gps_e4,
        features: Some(FeatureRow {
            normalization_version: NORMALIZATION_VERSION.into(),
            image_hash_version: HASH_VERSION.into(),
            feature_version: FEATURE_VERSION.into(),
            configuration_version: CONFIGURATION_VERSION,
            width: analysis.oriented_dimensions.0,
            height: analysis.oriented_dimensions.1,
            dhash: selection.dhash,
            phash: selection.phash,
            sharpness: selection.quality.sharpness,
            exposure: selection.quality.exposure,
            resolution: selection.quality.resolution,
            high_frequency: selection.quality.high_frequency,
            motion: selection.quality.motion,
            interdecile_range: selection.texture.interdecile_range,
            edge_permille: selection.texture.edge_permille,
        }),
    })
}

fn capture_metadata(capture: &CaptureTime, source_mtime: i64) -> CaptureMetadata {
    let mut metadata = CaptureMetadata::from_mtime(source_mtime);
    if let CaptureTime::Exif {
        source,
        wall_time,
        offset_status,
    } = capture
    {
        metadata.provenance = match source {
            ExifSource::Original => CaptureProvenance::OriginalExif,
            ExifSource::Digitized => CaptureProvenance::DigitizedExif,
            ExifSource::Modified => CaptureProvenance::ModifiedExif,
        };
        metadata.offset_status = Some(match offset_status {
            OffsetStatus::Missing => CaptureOffsetStatus::Missing,
            OffsetStatus::Valid => CaptureOffsetStatus::Valid,
            OffsetStatus::Invalid => CaptureOffsetStatus::Invalid,
        });
        metadata.wall_time = Some(TrustedCapture {
            year: wall_time.year,
            month: wall_time.month,
            day: wall_time.day,
            millis: (3600 * u32::from(wall_time.hour)
                + 60 * u32::from(wall_time.minute)
                + u32::from(wall_time.second))
                * 1000
                + wall_time.nanosecond.unwrap_or(0) / 1_000_000,
            offset_minutes: if *offset_status == OffsetStatus::Valid {
                wall_time.offset
            } else {
                None
            },
        });
    }
    metadata
}

fn skip_reason(reason: Skip) -> MediaIssue {
    match reason {
        Skip::ReadFailed => MediaIssue::ReadFailed,
        Skip::UnsafeSource => MediaIssue::UnsafeSource,
        Skip::SourceChanged => MediaIssue::SourceChanged,
        Skip::EncodedLimit => MediaIssue::EncodedLimit,
        Skip::PixelLimit => MediaIssue::PixelLimit,
        Skip::MetadataLimit => MediaIssue::MetadataLimit,
        Skip::UnsupportedFormat => MediaIssue::UnsupportedFormat,
        Skip::UnsupportedBitDepth => MediaIssue::UnsupportedBitDepth,
        Skip::UnsupportedColor => MediaIssue::UnsupportedColor,
        Skip::Malformed => MediaIssue::Malformed,
        Skip::WorkerBudget => MediaIssue::WorkerBudget,
        Skip::WorkerBusy => MediaIssue::WorkerBusy,
        Skip::DecoderPanic => MediaIssue::DecoderPanic,
        Skip::ThumbnailFailed => MediaIssue::ThumbnailFailed,
        Skip::InventoryFailed => MediaIssue::InventoryFailed,
        Skip::CodecUnavailable => MediaIssue::CodecUnavailable,
    }
}

fn open_root(source: &SourceRef) -> Result<Root> {
    if let Some(scope) = &source.metadata {
        if scope.is_personal() {
            if !windows::fixed_drive(&stored_path(&source.root)?) {
                return Err(Error::IneligibleSource);
            }
        } else {
            scope.validate(source.identity)?;
        }
    }
    let root = Root::native(&stored_path(&source.root)?).map_err(|_| Error::Unavailable)?;
    if root.id() != source.identity {
        return Err(Error::Unavailable);
    }
    if let Some(scope) = &source.metadata {
        scope.check_parent(&root.ancestors().collect::<Vec<_>>())?;
    }
    Ok(root)
}

pub(crate) fn relative_file(bytes: &[u8]) -> Result<PathBuf> {
    let relative = stored_path(bytes)?;
    if relative.as_os_str().is_empty() || relative.components().any(|piece| {
        !matches!(piece, Component::Normal(name) if !name.to_string_lossy().contains([':', '\0']))
    }) { return Err(Error::InvalidRequest); }
    Ok(relative)
}

fn permit_for<'a>(source: &'a SourceRef, item: &Observation) -> Result<Option<&'a SyntheticFile>> {
    source
        .permits
        .as_ref()
        .map(|permits| {
            permits
                .iter()
                .find(|permit| {
                    path_bytes(Path::new(&permit.name)) == item.relative
                        && permit.identity == item.identity
                        && Some(permit.bytes) == u64::try_from(item.bytes).ok()
                })
                .ok_or(Error::IneligibleSource)
        })
        .transpose()
}

fn approved_digest(source: &SourceRef, item: &Observation) -> Result<Option<[u8; 32]>> {
    source
        .metadata
        .as_ref()
        .filter(|scope| !scope.is_personal())
        .map(|scope| {
            let bytes = u64::try_from(item.bytes).map_err(|_| Error::IneligibleSource)?;
            scope
                .file(&item.identity, bytes)
                .and_then(|file| file.sha256)
                .ok_or(Error::IneligibleSource)
        })
        .transpose()
}

fn open_observation(source: &SourceRef, item: &Observation) -> Result<((Root, Root), Guard)> {
    if source
        .only_file
        .as_ref()
        .is_some_and(|only| *only != item.relative)
    {
        return Err(Error::IneligibleSource);
    }
    let root = open_root(source)?;
    let relative = relative_file(&item.relative)?;
    let parent = Root::native(
        &root
            .path
            .join(relative.parent().ok_or(Error::InvalidRequest)?),
    )
    .map_err(|_| Error::Unavailable)?;
    if parent.id()[..8] != source.identity[..8] {
        return Err(Error::Unavailable);
    }
    let path = parent
        .path
        .join(relative.file_name().ok_or(Error::InvalidRequest)?);
    let attributes = fs::symlink_metadata(&path)
        .map_err(|_| Error::Unavailable)?
        .file_attributes();
    if blocked(attributes) {
        return Err(Error::Unavailable);
    }
    let attributes = Guard::at(&path, false, false).map_err(|_| Error::Unavailable)?;
    if !matches_observation(&attributes, item)? {
        return Err(Error::Unavailable);
    }
    let input = Guard::at(&path, false, true).map_err(|_| Error::Unavailable)?;
    if source.permits.is_some() || source.metadata.is_some() {
        windows::plain_single_link(&input.file)?;
    }
    if !matches_observation(&input, item)? {
        return Err(Error::Unavailable);
    }
    Ok(((root, parent), input))
}

fn matches_observation(guard: &Guard, item: &Observation) -> Result<bool> {
    let metadata = guard.file.metadata().map_err(|_| Error::Unavailable)?;
    Ok(guard.id == item.identity
        && Some(metadata.len()) == u64::try_from(item.bytes).ok()
        && Some(metadata.last_write_time()) == u64::try_from(item.mtime).ok()
        && !blocked(metadata.file_attributes()))
}

fn equal_bytes(mut left: impl BufRead, mut right: impl BufRead) -> io::Result<bool> {
    loop {
        let a = left.fill_buf()?;
        let b = right.fill_buf()?;
        let length = a.len().min(b.len());
        if length == 0 {
            return Ok(a.is_empty() && b.is_empty());
        }
        if a[..length] != b[..length] {
            return Ok(false);
        }
        left.consume(length);
        right.consume(length);
    }
}
