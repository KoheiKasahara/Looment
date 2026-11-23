#![cfg(all(target_os = "windows", feature = "runtime"))]

use momentia_catalog::*;
use sha2::{Digest, Sha256};
use std::fs::{self, FileTimes, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type Test<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const JPEG: &[u8] = include_bytes!("../../../pocs/images/tests/fixtures/progressive-420.jpg");
const TWENTY: Duration = Duration::from_secs(20);
static SERIAL: AtomicUsize = AtomicUsize::new(0);

fn setup() -> Test<(String, PathBuf, Catalog, MediaWorker)> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed) as u128;
    let id = format!(
        "{:08x}-{:04x}-4abc-8abc-{:012x}",
        std::process::id(),
        serial,
        now & 0xffff_ffff_ffff
    );
    let folder = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
        .join(format!("MomentiaRuntimeFixture-{id}"));
    fs::create_dir(&folder)?;
    let catalog = Catalog::open_synthetic_sandbox(&id)
        .map_err(|err| format!("open catalog: {}", fixture_error(err)))?;
    let worker = MediaWorker::new(Path::new(env!("CARGO_BIN_EXE_momentia-media-worker")))
        .map_err(|err| format!("open media worker: {}", fixture_error(err)))?;
    Ok((id, folder, catalog, worker))
}

fn fixture_error(err: CatalogError) -> String {
    match err {
        CatalogError::Storage(kind) => format!("{err} ({kind:?})"),
        _ => err.to_string(),
    }
}

fn jpeg_marker(value: u8) -> Vec<u8> {
    let mut bytes = Vec::from(&JPEG[..2]);
    bytes.extend_from_slice(&[0xff, 0xfe, 0, 3, value]);
    bytes.extend_from_slice(&JPEG[2..]);
    bytes
}

fn scan(catalog: &mut Catalog, worker: &MediaWorker, id: &SourceId, verify: bool) -> Test<JobRow> {
    let job = catalog.queue_scan(id, verify)?;
    let reader = catalog.progress_reader()?;
    assert_eq!(reader.job(job)?.unwrap().state, JobState::Queued);
    let result = catalog.run_next(worker, TWENTY, || false)?.unwrap();
    assert_eq!(reader.job(job)?.unwrap(), result);
    Ok(result)
}

fn analyze(catalog: &mut Catalog, worker: &MediaWorker, id: &SourceId) -> Test<JobRow> {
    catalog.queue_analysis(id, 64)?;
    Ok(catalog.run_next(worker, TWENTY, || false)?.unwrap())
}

#[test]
fn exact_copies_have_independent_media_and_revisions_survive_rename() -> Test {
    let (_, folder, mut catalog, worker) = setup()?;
    let nested = folder.join("写".repeat(100)).join("真".repeat(100));
    fs::create_dir_all(&nested)?;
    let first = nested.join("元の写真 & 001.jpg");
    let second = nested.join("同じ写真.jpg");
    let original = jpeg_marker(b'A');
    fs::write(&first, &original)?;
    fs::write(&second, &original)?;
    let before = fs::metadata(&first)?.modified()?;
    let source = catalog.register_source(&worker, SourceKind::NativeLocal, &folder)?;
    assert!(
        catalog
            .register_source(&worker, SourceKind::NativeLocal, &nested)
            .is_err()
    );
    let first_scan = scan(&mut catalog, &worker, &source, false)?;
    assert_eq!(
        (first_scan.state, first_scan.observed, first_scan.changed),
        (JobState::Succeeded, 2, 2)
    );
    assert_eq!(analyze(&mut catalog, &worker, &source)?.processed, 2);
    let rows = catalog.selection_page(None, 9)?;
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|row| row.available && row.features.is_some())
    );
    assert_ne!(rows[0].media_id, rows[1].media_id);
    assert_eq!(rows[0].exact_content, rows[1].exact_content);
    let left = rows
        .iter()
        .find(|row| {
            catalog
                .approve_render_source(
                    &worker,
                    row.media_id,
                    row.revision_id,
                    row.exact_content.unwrap(),
                )
                .is_ok_and(|approved| approved.relative.file_name() == first.file_name())
        })
        .unwrap()
        .clone();
    let right = rows
        .iter()
        .find(|row| row.media_id != left.media_id)
        .unwrap()
        .clone();
    let thumb = catalog.thumbnail(left.revision_id)?.unwrap();
    assert!(thumb.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(!thumb.windows(4).any(|part| part == b"eXIf"));
    let lease = catalog.begin_cache_lease()?;
    assert!(catalog.pin_thumbnail(lease, left.revision_id)?);
    assert!(catalog.release_cache_lease(lease)?);
    assert_eq!(fs::metadata(&first)?.modified()?, before);
    assert_eq!(fs::read(&first)?, original);
    assert_eq!(scan(&mut catalog, &worker, &source, false)?.changed, 0);
    assert_eq!(analyze(&mut catalog, &worker, &source)?.processed, 0);

    let moved = nested.join("移動後.jpg");
    fs::rename(&first, &moved)?;
    assert_eq!(scan(&mut catalog, &worker, &source, false)?.missing, 1);
    assert_eq!(analyze(&mut catalog, &worker, &source)?.processed, 1);
    let approved = catalog.approve_render_source(
        &worker,
        left.media_id,
        left.revision_id,
        left.exact_content.unwrap(),
    )?;
    assert_eq!(approved.relative.file_name(), moved.file_name());

    fs::write(&moved, jpeg_marker(b'B'))?;
    OpenOptions::new()
        .write(true)
        .open(&moved)?
        .set_times(FileTimes::new().set_modified(before))?;
    assert_eq!(scan(&mut catalog, &worker, &source, false)?.changed, 0);
    assert_eq!(scan(&mut catalog, &worker, &source, true)?.changed, 2);
    assert_eq!(analyze(&mut catalog, &worker, &source)?.processed, 2);
    let updated = catalog.selection_page(None, 9)?;
    let after = updated
        .iter()
        .find(|row| row.media_id == left.media_id)
        .unwrap();
    assert_ne!(after.revision_id, left.revision_id);
    assert_ne!(after.exact_content, left.exact_content);
    assert_eq!(
        updated
            .iter()
            .find(|row| row.media_id == right.media_id)
            .unwrap()
            .revision_id,
        right.revision_id
    );
    assert_eq!(
        catalog
            .approve_render_source(
                &worker,
                left.media_id,
                left.revision_id,
                left.exact_content.unwrap()
            )
            .err(),
        Some(CatalogError::Unavailable)
    );
    assert_eq!(
        Sha256::digest(fs::read(&second)?).as_slice(),
        right.exact_content.unwrap().sha256
    );
    Ok(())
}

#[test]
fn provider_flags_never_trigger_reads_and_intake_is_single_file() -> Test {
    let (_, folder, mut catalog, worker) = setup()?;
    fs::write(folder.join("looks-local.jpg"), JPEG)?;
    for (kind, guidance) in [
        (
            SourceKind::DriveMirror,
            SourceGuidance::PrepareLocalMirrorCopy,
        ),
        (
            SourceKind::DriveStream,
            SourceGuidance::SaveSelectedFileOfflineThenCopyLocally,
        ),
        (
            SourceKind::UnverifiedProvider,
            SourceGuidance::VerifyProviderBeforeReading,
        ),
    ] {
        let id = catalog.register_source(&worker, kind, &folder)?;
        assert_eq!(
            scan(&mut catalog, &worker, &id, false)?.state,
            JobState::Blocked
        );
        assert_eq!(
            catalog
                .sources_page(None, 99)?
                .into_iter()
                .find(|row| row.id == id)
                .unwrap()
                .guidance,
            guidance
        );
        assert_eq!(
            catalog.register_source(&worker, SourceKind::NativeLocal, &folder),
            Err(CatalogError::IneligibleSource)
        );
        assert!(
            catalog
                .register_confirmed_copy(&worker, &id, &folder.join("looks-local.jpg"))
                .is_err()
        );
        if kind == SourceKind::DriveStream {
            let intake = catalog.prepare_local_copy(&id)?;
            let selected = intake.join("user-confirmed.jpg");
            fs::write(&selected, JPEG)?;
            fs::write(intake.join("not-selected.jpg"), JPEG)?;
            let source = catalog.register_confirmed_copy(&worker, &id, &selected)?;
            let result = scan(&mut catalog, &worker, &source, false)?;
            assert_eq!((result.state, result.observed), (JobState::Succeeded, 1));
            assert_eq!(analyze(&mut catalog, &worker, &source)?.processed, 1);
        }
    }
    let rows = catalog.selection_page(None, 10)?;
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    let approved = catalog.approve_render_source(
        &worker,
        row.media_id,
        row.revision_id,
        row.exact_content.unwrap(),
    )?;
    assert_eq!(approved.relative, Path::new("user-confirmed.jpg"));
    Ok(())
}

#[test]
fn worker_timeout_does_not_commit_missing_and_restore_reopens() -> Test {
    let (name, folder, mut catalog, worker) = setup()?;
    let original = folder.join("original.jpg");
    fs::write(&original, JPEG)?;
    let id = catalog.register_source(&worker, SourceKind::NativeLocal, &folder)?;
    assert!(Catalog::open_synthetic_sandbox(&name).is_err());
    scan(&mut catalog, &worker, &id, false)?;
    analyze(&mut catalog, &worker, &id)?;
    let before = catalog.selection_page(None, 10)?[0].clone();
    let backup = catalog.backup()?;
    fs::remove_file(&original)?;
    let job = catalog.queue_scan(&id, false)?;
    let result = catalog
        .run_next(&worker, Duration::from_nanos(1), || false)?
        .unwrap();
    assert_eq!(
        (result.id, result.state, result.missing),
        (job, JobState::Interrupted, 0)
    );
    assert_eq!(
        catalog.selection_page(None, 10)?[0].revision_id,
        before.revision_id
    );
    assert!(!catalog.selection_page(None, 10)?[0].available);
    let cancelled = catalog.queue_scan(&id, false)?;
    let checkpoints = AtomicUsize::new(0);
    let result = catalog
        .run_next(&worker, TWENTY, || {
            checkpoints.fetch_add(1, Ordering::Relaxed) >= 1
        })?
        .unwrap();
    assert_eq!(
        (result.id, result.state, result.missing),
        (cancelled, JobState::Cancelled, 0)
    );

    let abandoned = catalog.queue_scan(&id, false)?;
    catalog.project_transaction::<_, rusqlite::Error>(|tx| {
        tx.execute("UPDATE jobs SET state=1 WHERE id=?1", [abandoned.0])?;
        tx.execute_batch("CREATE TABLE project_synthetic_review(id INTEGER PRIMARY KEY);")?;
        Ok(())
    })?;
    drop(catalog);
    let mut catalog = Catalog::open_synthetic_sandbox(&name)?;
    assert_eq!(
        catalog.job(abandoned)?.unwrap().state,
        JobState::Interrupted
    );
    assert!(catalog.restore(&BackupId("../outside".into())).is_err());
    let before_restore = catalog.restore(&backup)?;
    assert_ne!(before_restore, backup);
    assert!(catalog.job(abandoned)?.is_none());
    assert_eq!(
        catalog.selection_page(None, 10)?[0].media_id,
        before.media_id
    );
    assert!(!catalog.selection_page(None, 10)?[0].available);
    Ok(())
}

#[test]
fn foreign_database_is_rejected_without_wal_conversion() -> Test {
    let (namespace, _, catalog, _) = setup()?;
    drop(catalog);
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    let directory = local.join(format!("MomentiaCatalogSandbox-{namespace}/catalog"));
    let path = directory.join("momentia-catalog.sqlite");
    fs::rename(&path, directory.join("former-synthetic.sqlite"))?;
    let other = rusqlite::Connection::open(&path)?;
    other.execute_batch("CREATE TABLE unrelated(content TEXT); INSERT INTO unrelated VALUES ('synthetic sentinel');")?;
    drop(other);
    let before = fs::read(&path)?;
    assert!(matches!(
        Catalog::open_synthetic_sandbox(&namespace),
        Err(CatalogError::Corrupt)
    ));
    assert_eq!(fs::read(&path)?, before);
    assert!(!directory.join("momentia-catalog.sqlite-wal").exists());
    Ok(())
}
