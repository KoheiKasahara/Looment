use crate::SyntheticFile;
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
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub(crate) const MAX_THUMBNAIL: u64 = 512 * 1024;
pub(crate) const CONFIGURATION_VERSION: u32 = 1;
pub(crate) const SNAPSHOT: &str = "input.snapshot";
pub(crate) const THUMBNAIL: &str = "thumbnail.png";
const FRAME_BYTES: u64 = 400 * 1024;
const QUEUE: usize = 32;
const MAX_FIXTURE_CHECKPOINTS: usize = 16_384;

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

#[derive(Serialize, Deserialize)]
pub(crate) enum Request {
    // V4 requires the worker to enforce the external content proof.
    // Older workers must reject these requests before accessing any source.
    #[serde(rename = "identify_v4")]
    Identify(Vec<u8>),
    #[serde(rename = "scan_v4")]
    Scan(SourceRef),
    #[serde(rename = "analyze_v4")]
    Analyze(SourceRef, Observation),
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
    Equal(bool),
    Finished,
    Unavailable,
    ContentChanged,
}

/// Supply the fixed installed worker executable from trusted Rust startup.
/// Each service admits a single job-bound process and one in-flight request.
pub struct MediaWorker {
    executable: PathBuf,
    _lease: File,
    previous: Mutex<Option<Child>>,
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
        mut receive: impl FnMut(Response) -> Result<()>,
    ) -> Result<()> {
        if timeout.is_zero() || timeout > Duration::from_secs(300) {
            return Err(Error::InvalidRequest);
        }
        if cancelled() {
            return Err(Error::Cancelled);
        }
        let mut previous = self.previous.try_lock().map_err(|_| Error::Busy)?;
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
            .creation_flags(CREATE_NO_WINDOW)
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
        let payload = serde_json::to_vec(request).map_err(|_| Error::WorkerFailed)?;
        if payload.len() as u64 >= FRAME_BYTES {
            return Err(Error::InvalidRequest);
        }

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
                    if let Some(status) = child.try_wait()? {
                        return if status.success() {
                            terminal.unwrap_or(Err(Error::WorkerFailed))
                        } else {
                            Err(Error::WorkerFailed)
                        };
                    }
                    thread::sleep(wait);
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
                if let Some(files) = &scope.files {
                    Some(
                        files
                            .iter()
                            .map(|p| (p.identity, p.bytes))
                            .collect::<HashMap<_, _>>(),
                    )
                } else {
                    None
                }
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
        Request::Analyze(source, item) => {
            if !item.format.supports_analysis() {
                return Err(Error::IneligibleSource);
            }
            let byte_size = u64::try_from(item.bytes).map_err(|_| Error::Unavailable)?;
            if byte_size > item.format.byte_limit() {
                return Err(Error::IneligibleSource);
            }
            let _workspace = verify_work_directory()?;
            let permit = permit_for(&source, &item)?;
            let expected = approved_digest(&source, &item)?;
            let (_parent, mut source) = open_observation(&source, &item)?;
            let mut snapshot = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(SNAPSHOT)?;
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
                snapshot.write_all(&scratch[..count])?;
                sha.update(&scratch[..count]);
            }
            if copied != byte_size || !matches_observation(&source, &item)? {
                return Err(Error::Unavailable);
            }
            // No flush to disk: the snapshot is scratch, deleted with this work
            // directory, and later readers see it through the file cache.
            drop(snapshot);
            let digest = sha.finalize().into();
            if let Some(permit) = permit {
                permit.verify_hash(digest)?;
            }
            if expected.is_some_and(|expected| expected != digest) {
                return Err(Error::ContentChanged);
            }
            let analysis = if item.format == MediaFormat::Video {
                analyze_video_snapshot(digest, item.mtime)?
            } else {
                analyze_snapshot(digest, item.mtime)?
            };
            send(&Response::Analyzed(analysis))?;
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
fn analyze_video_snapshot(digest: [u8; 32], source_mtime: i64) -> Result<Analysis> {
    let mut head = [0_u8; 12];
    File::open(SNAPSHOT)?.read_exact(&mut head)?;
    let Some(extension) = looment_images::video_extension(&head) else {
        return Ok(skipped(digest, source_mtime, MediaIssue::UnsupportedFormat));
    };
    let link = std::env::current_dir()?.join(format!("video.{extension}"));
    fs::hard_link(SNAPSHOT, &link)?;
    let budget = WorkerBudget::default();
    let outcome = looment_images::analyze_video(&link, digest, &budget);
    fs::remove_file(&link)?;
    match outcome {
        Ok(analysis) => finish_analysis(analysis, digest, source_mtime),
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
    }
}

fn analyze_snapshot(digest: [u8; 32], source_mtime: i64) -> Result<Analysis> {
    let budget = WorkerBudget::default();
    let analysis = match looment_images::analyze(Path::new(SNAPSHOT), &budget) {
        Ok(analysis) => analysis,
        Err(reason) => {
            return Ok(Analysis {
                digest,
                capture: None,
                capture_details: CaptureMetadata::from_mtime(source_mtime),
                format: None,
                issue: Some(skip_reason(reason)),
                features: None,
                thumbnail_bytes: 0,
            });
        }
    };
    finish_analysis(analysis, digest, source_mtime)
}

fn finish_analysis(
    analysis: looment_images::Analysis<'_>,
    digest: [u8; 32],
    source_mtime: i64,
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
            });
        }
    };
    let mut thumbnail = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(THUMBNAIL)?;
    thumbnail.write_all(analysis.thumbnail_png())?;
    thumbnail.sync_all()?;
    Ok(Analysis {
        digest,
        capture,
        capture_details,
        format,
        issue: None,
        thumbnail_bytes,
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
