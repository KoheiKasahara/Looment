#![cfg(all(target_os = "windows", feature = "runtime"))]

use looment_catalog::*;
use sha2::{Digest, Sha256};
use std::fs::{self, FileTimes, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type Test<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const JPEG: &[u8] = include_bytes!("../../images/tests/fixtures/progressive-420.jpg");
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
        .join(format!("LoomentRuntimeFixture-{id}"));
    fs::create_dir(&folder)?;
    let catalog = Catalog::open_synthetic_sandbox(&id)
        .map_err(|err| format!("open catalog: {}", fixture_error(err)))?;
    let worker = MediaWorker::new(Path::new(env!("CARGO_BIN_EXE_looment-media-worker")))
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
fn personal_folder_requires_confirmation_and_survives_reopen() -> Test {
    let (namespace, folder, catalog, worker) = setup()?;
    drop(catalog);
    let input = folder.join("写真.jpg");
    fs::write(&input, JPEG)?;
    let before = fs::metadata(&input)?.modified()?;
    let mut catalog = Catalog::open_desktop_sandbox(&namespace)?;
    let mut locked = LocalSourceEnrollment::locked();
    assert!(matches!(
        locked.prepare(folder.clone(), LocalSourceIntent::Register),
        Err(CatalogError::PrivacyGatePending)
    ));
    let mut enrollment = LocalSourceEnrollment::personal_local(&mut catalog)?;
    let prompt = enrollment.prepare(folder, LocalSourceIntent::Register)?;
    assert!(enrollment.source().is_none());
    let source = enrollment.confirm(&mut catalog, &worker, &prompt.confirmation_id)?;
    assert!(
        enrollment
            .confirm(&mut catalog, &worker, &prompt.confirmation_id)
            .is_err()
    );
    assert_eq!(scan(&mut catalog, &worker, &source, false)?.observed, 1);
    assert!(catalog.selection_page(None, 10)?.is_empty());
    assert!(catalog.queue_analysis(&source, 1).is_err());
    let prompt = enrollment.prepare_analysis(&catalog, &source)?;
    assert_eq!(prompt.eligible_count, 1);
    let approval = enrollment.confirm_analysis(&catalog, &prompt.confirmation_id)?;
    let preview_ids = catalog.analysis_preview_locations(&approval)?;
    assert_eq!(preview_ids.len(), 1);
    let mut tiles = Vec::new();
    catalog.analysis_preview_page(
        &worker,
        &approval,
        &preview_ids,
        || false,
        |id, png| {
            tiles.push((id, png));
        },
    )?;
    assert!(tiles.is_empty()); // This JPEG has no early HEIC thumbnail.
    catalog.queue_approved_analysis(&approval, 1)?;
    assert_eq!(
        catalog
            .run_next(&worker, TWENTY, || false)?
            .unwrap()
            .processed,
        1
    );
    catalog.analysis_preview_page(
        &worker,
        &approval,
        &preview_ids,
        || false,
        |id, png| {
            tiles.push((id, png));
        },
    )?;
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0].0, preview_ids[0]);
    assert!(tiles[0].1.starts_with(b"\x89PNG\r\n\x1a\n"));
    // A fresh scan supersedes this gallery's approval, even for the same file.
    scan(&mut catalog, &worker, &source, false)?;
    assert_eq!(
        catalog.analysis_preview_page(&worker, &approval, &preview_ids, || false, |_, _| {}),
        Err(CatalogError::InvalidConfirmation)
    );
    drop(catalog);
    let mut catalog = Catalog::open_desktop_sandbox(&namespace)?;
    let enrollment = LocalSourceEnrollment::personal_local(&mut catalog)?;
    assert_eq!(enrollment.source(), Some(&source));
    let rows = catalog.selection_page(None, 10)?;
    assert_eq!(rows.len(), 1);
    assert!(catalog.source_has_content(&source, rows[0].exact_content.unwrap())?);
    assert_eq!(fs::metadata(&input)?.modified()?, before);
    assert_eq!(fs::read(input)?, JPEG);
    Ok(())
}

#[test]
fn personal_folders_keep_their_active_registration_order_across_restarts() -> Test {
    let (namespace, folder, catalog, worker) = setup()?;
    drop(catalog);
    let a = folder.join("A");
    let b = folder.join("B");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    let mut catalog = Catalog::open_desktop_sandbox(&namespace)?;
    let mut enrollment = LocalSourceEnrollment::personal_local(&mut catalog)?;
    let prompt = enrollment.prepare(a.clone(), LocalSourceIntent::Register)?;
    let first = enrollment.confirm(&mut catalog, &worker, &prompt.confirmation_id)?;
    let prompt = enrollment.prepare(b.clone(), LocalSourceIntent::Register)?;
    let second = enrollment.confirm(&mut catalog, &worker, &prompt.confirmation_id)?;
    assert_ne!(first, second);

    // A v4 catalog restored folders by their original sources.rowid, even when
    // its metadata-only rows had been inserted in a different order.
    catalog.project_transaction::<_, rusqlite::Error>(|tx| {
        tx.execute_batch("DROP TABLE metadata_only_sources;
            CREATE TABLE metadata_only_sources (source_id TEXT PRIMARY KEY REFERENCES sources(id)) STRICT;
            INSERT INTO metadata_only_sources SELECT id FROM sources ORDER BY rowid DESC;
            PRAGMA user_version=4;")
    })?;
    drop(catalog);
    let mut catalog = Catalog::open_desktop_sandbox(&namespace)?;
    let mut enrollment = LocalSourceEnrollment::personal_local(&mut catalog)?;
    assert_eq!(enrollment.sources(), &[first.clone(), second.clone()]);

    enrollment.detach(&mut catalog, &first)?;
    let prompt = enrollment.prepare(a, LocalSourceIntent::Register)?;
    assert_eq!(
        enrollment.confirm(&mut catalog, &worker, &prompt.confirmation_id)?,
        first
    );
    let prompt = enrollment.prepare(b, LocalSourceIntent::Reconnect(second.clone()))?;
    assert_eq!(
        enrollment.confirm(&mut catalog, &worker, &prompt.confirmation_id)?,
        second
    );
    let ordered = [second, first];
    assert_eq!(enrollment.sources(), &ordered);
    drop(catalog);
    let mut catalog = Catalog::open_desktop_sandbox(&namespace)?;
    let restored = LocalSourceEnrollment::personal_local(&mut catalog)?;
    assert_eq!(restored.source(), Some(&ordered[0]));
    assert_eq!(restored.sources(), &ordered);
    Ok(())
}

#[test]
fn personal_limit_counts_existing_assets_and_keeps_missing_history() -> Test {
    let (namespace, folder, catalog, worker) = setup()?;
    drop(catalog);
    let mut catalog = Catalog::open_desktop_sandbox(&namespace)?;
    let mut enrollment = LocalSourceEnrollment::personal_local(&mut catalog)?;
    let registration = enrollment.prepare(folder, LocalSourceIntent::Register)?;
    let source = enrollment.confirm(&mut catalog, &worker, &registration.confirmation_id)?;
    assert_eq!(scan(&mut catalog, &worker, &source, false)?.observed, 0);
    catalog.project_transaction::<_, rusqlite::Error>(|tx| {
        // Reproduce a partial/incremental queue without decoding hundreds of images.
        tx.execute("INSERT INTO content_groups(id,byte_length,sha256,byte_variant) VALUES(1,1,zeroblob(32),0)", [])?;
        tx.execute_batch("WITH RECURSIVE n(id) AS (VALUES(1) UNION ALL SELECT id+1 FROM n WHERE id<500)
            INSERT INTO media(id) SELECT id FROM n;
            INSERT INTO revisions(id,media_id,group_id,analysis_ok) SELECT id,id,1,1 FROM media;
            UPDATE media SET current_revision=id;")?;
        // One more current file than a personal folder may contribute.
        tx.execute("WITH RECURSIVE n(id) AS (VALUES(1) UNION ALL SELECT id+1 FROM n WHERE id<?2)
            INSERT INTO locations(id,source_id,media_id,relative,identity,byte_size,mtime,format,seen,pending)
            SELECT id,?1,CASE WHEN id<=500 THEN id END,CAST(printf('%d.jpg',id) AS BLOB),zeroblob(24),1,0,'jpeg',1,(id>500) FROM n",
            rusqlite::params![&source.0, i64::from(MAX_PERSONAL_ITEMS) + 1])?;
        Ok(())
    })?;
    assert!(matches!(
        enrollment.prepare_analysis(&catalog, &source),
        Err(CatalogError::InvalidRequest)
    ));
    catalog.project_transaction::<_, rusqlite::Error>(|tx| {
        tx.execute("UPDATE locations SET missing=1 WHERE id=1", [])?;
        Ok(())
    })?;
    assert_eq!(
        enrollment
            .prepare_analysis(&catalog, &source)?
            .eligible_count,
        MAX_PERSONAL_ITEMS + 1 - 500
    );
    assert_eq!(
        catalog.source_revision_keys(&source, 513, false)?.len(),
        499
    );
    assert_eq!(catalog.source_revision_keys(&source, 513, true)?.len(), 500);
    Ok(())
}

#[test]
fn rescan_reuses_verified_png_and_rebuilds_damaged_or_outdated_results() -> Test {
    let (_, folder, mut catalog, worker) = setup()?;
    fs::write(
        folder.join("one.png"),
        include_bytes!("fixtures/synthetic.png"),
    )?;
    let source = catalog.register_source(&worker, SourceKind::NativeLocal, &folder)?;
    scan(&mut catalog, &worker, &source, true)?;
    analyze(&mut catalog, &worker, &source)?;
    let revision = catalog.selection_page(None, 1)?[0].revision_id;
    let info = |catalog: &mut Catalog| {
        catalog.project_transaction::<_, rusqlite::Error>(|tx| {
            tx.query_row(
                "SELECT file,key,last_used FROM pragma_database_list,cache
                 WHERE name='main' AND revision_id=?1 ORDER BY last_used DESC LIMIT 1",
                [revision.0],
                |r| {
                    Ok((
                        PathBuf::from(r.get::<_, String>(0)?),
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                },
            )
        })
    };
    let (database, key, tick) = info(&mut catalog)?;
    let path = database
        .parent()
        .unwrap()
        .join("thumbnails")
        .join(format!("cache-{key}.png"));
    let original = fs::read(&path)?;
    scan(&mut catalog, &worker, &source, true)?;
    assert_eq!(analyze(&mut catalog, &worker, &source)?.processed, 1);
    let (_, reused, new_tick) = info(&mut catalog)?;
    assert_eq!(key, reused);
    assert!(new_tick > tick);

    let mut damaged = original.clone();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(&path, damaged)?;
    scan(&mut catalog, &worker, &source, true)?;
    analyze(&mut catalog, &worker, &source)?;
    assert_eq!(catalog.thumbnail(revision)?, Some(original.clone()));
    assert_ne!(info(&mut catalog)?.1, key);

    catalog.project_transaction::<_, rusqlite::Error>(|tx| {
        tx.execute(
            "UPDATE features SET version='previous-version' WHERE revision_id=?1",
            [revision.0],
        )?;
        tx.execute(
            "UPDATE cache SET version='previous-version' WHERE revision_id=?1",
            [revision.0],
        )?;
        Ok(())
    })?;
    scan(&mut catalog, &worker, &source, true)?;
    analyze(&mut catalog, &worker, &source)?;
    assert_eq!(catalog.thumbnail(revision)?, Some(original));
    assert!(catalog.selection_page(None, 1)?[0].features.is_some());
    Ok(())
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
fn cancelling_after_one_photo_commits_only_its_thumbnail_and_resumes_the_other() -> Test {
    let (_, folder, mut catalog, worker) = setup()?;
    fs::write(folder.join("first.jpg"), JPEG)?;
    fs::write(folder.join("second.jpg"), JPEG)?;
    let source = catalog.register_source(&worker, SourceKind::NativeLocal, &folder)?;
    scan(&mut catalog, &worker, &source, false)?;
    catalog.queue_analysis(&source, 2)?;
    let cancelled = std::cell::Cell::new(false);
    let interrupted = catalog
        .run_next_reporting(
            &worker,
            TWENTY,
            || cancelled.get(),
            |done| {
                assert_eq!(done, 1);
                cancelled.set(true);
            },
        )?
        .unwrap();
    assert_eq!(
        (interrupted.state, interrupted.processed),
        (JobState::Cancelled, 1)
    );
    let partial = catalog.selection_page(None, 2)?;
    assert_eq!(partial.len(), 1);
    assert!(catalog.thumbnail(partial[0].revision_id)?.is_some());

    let resumed = analyze(&mut catalog, &worker, &source)?;
    assert_eq!((resumed.state, resumed.processed), (JobState::Succeeded, 1));
    let rows = catalog.selection_page(None, 2)?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].exact_content, rows[1].exact_content);
    assert!(catalog.thumbnail(rows[1].revision_id)?.is_some());
    Ok(())
}

#[test]
fn cancelled_scan_does_not_mark_a_vanished_file_missing() -> Test {
    let (_, folder, mut catalog, worker) = setup()?;
    let original = folder.join("original.jpg");
    fs::write(&original, JPEG)?;
    let id = catalog.register_source(&worker, SourceKind::NativeLocal, &folder)?;
    scan(&mut catalog, &worker, &id, false)?;
    fs::remove_file(original)?;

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
    let entries = catalog.source_entries_page(&id, None, 1)?;
    assert_ne!(entries[0].status, EntryStatus::Missing);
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
    let directory = local.join(format!("LoomentCatalogSandbox-{namespace}/catalog"));
    let path = directory.join("looment-catalog.sqlite");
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
    assert!(!directory.join("looment-catalog.sqlite-wal").exists());
    Ok(())
}

#[test]
fn catalog_v1_open_and_restore_preserve_metadata_and_job_identity() -> Test {
    let (namespace, folder, mut catalog, worker) = setup()?;
    fs::write(folder.join("old-catalog.jpg"), JPEG)?;
    let id = catalog.register_source(&worker, SourceKind::NativeLocal, &folder)?;
    let ticket = scan(&mut catalog, &worker, &id, false)?.id;
    let retained = catalog.source_entries_page(&id, None, 10)?;
    catalog.project_transaction::<_, rusqlite::Error>(|tx| {
        tx.execute_batch(
            "DROP INDEX location_media_page; DROP TABLE metadata_only_sources;
            DROP TABLE detached_sources; PRAGMA user_version=1;",
        )
    })?;
    let old_backup = catalog.backup()?;
    drop(catalog);
    let mut catalog = Catalog::open_synthetic_sandbox(&namespace)?;
    assert_eq!(catalog.job(ticket)?.unwrap().state, JobState::Succeeded);
    assert_eq!(catalog.source_entries_page(&id, None, 10)?, retained);
    catalog.restore(&old_backup)?;
    assert_eq!(catalog.job(ticket)?.unwrap().state, JobState::Succeeded);
    assert_eq!(catalog.source_entries_page(&id, None, 10)?, retained);
    let version = catalog.project_transaction::<_, rusqlite::Error>(|tx| {
        tx.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
    })?;
    assert_eq!(version, 5);
    Ok(())
}

#[test]
fn persisted_metadata_only_source_requires_a_grant_and_cannot_queue_analysis() -> Test {
    let (namespace, folder, mut catalog, worker) = setup()?;
    let id = catalog.register_source(&worker, SourceKind::NativeLocal, &folder)?;
    catalog.project_transaction::<_, rusqlite::Error>(|tx| {
        tx.execute(
            "INSERT INTO metadata_only_sources(source_id) VALUES (?1)",
            [&id.0],
        )?;
        Ok(())
    })?;
    drop(catalog);
    let mut catalog = Catalog::open_synthetic_sandbox(&namespace)?;
    assert_eq!(
        catalog.queue_scan(&id, true),
        Err(CatalogError::IneligibleSource)
    );
    assert_eq!(
        catalog.queue_analysis(&id, 1),
        Err(CatalogError::IneligibleSource)
    );
    assert_eq!(
        catalog.rebind_source(&worker, &id, &folder),
        Err(CatalogError::IneligibleSource)
    );
    Ok(())
}

#[test]
fn unsupported_and_skipped_media_are_paged_without_repeated_decode() -> Test {
    let (_, folder, mut catalog, worker) = setup()?;
    let good = folder.join("valid.jpg");
    fs::write(&good, JPEG)?;
    fs::write(
        folder.join("truncated.JPG"),
        [0xff, 0xd8, 0xff, 0xe1, 0, 16, b'E'],
    )?;
    // HEIC and MP4/MOV are read now; WebP and AVIF stay unsupported.
    let heic = folder.join("phone.WEBP");
    let video = folder.join("clip.avif");
    let oversized = folder.join("over-limit.jpeg");
    fs::write(&heic, b"RIFF\x0c\0\0\0WEBPVP8 ")?;
    fs::write(&video, b"\0\0\0\x18ftypavif\0\0\0\0avifmif1")?;
    fs::File::create(&oversized)?.set_len(100 * 1024 * 1024 + 1)?;
    // Attribute-only discovery still works. Any attempt to open these three
    // files for data reading would fail, so success proves the no-read route.
    let held = [&heic, &video, &oversized]
        .into_iter()
        .map(|path| OpenOptions::new().read(true).share_mode(0).open(path))
        .collect::<std::io::Result<Vec<_>>>()?;
    let source = catalog.register_source(&worker, SourceKind::NativeLocal, &folder)?;
    let indexed = scan(&mut catalog, &worker, &source, false)?;
    assert_eq!(
        (indexed.state, indexed.observed, indexed.changed),
        (JobState::Succeeded, 5, 5)
    );
    assert_eq!(
        (
            catalog.sources_page(None, 10)?[0].pending,
            catalog.sources_page(None, 10)?[0].unsupported
        ),
        (3, Some(2))
    );
    let analyzed = analyze(&mut catalog, &worker, &source)?;
    assert_eq!(
        (analyzed.state, analyzed.processed),
        (JobState::Succeeded, 3)
    );
    let first_page = catalog.source_entries_page(&source, None, 2)?;
    let next_page =
        catalog.source_entries_page(&source, Some(first_page.last().unwrap().location_id), 20)?;
    assert_eq!((first_page.len(), next_page.len()), (2, 3));
    let rows: Vec<_> = first_page.into_iter().chain(next_page).collect();
    let unsupported: Vec<_> = rows
        .iter()
        .filter(|row| row.format == MediaFormat::Other)
        .collect();
    assert_eq!(unsupported.len(), 2);
    for row in unsupported {
        assert_eq!(
            (row.status, row.reason, row.media_id, row.revision_id),
            (
                EntryStatus::Unsupported,
                Some(MediaIssue::UnsupportedFormat),
                None,
                None
            )
        );
    }
    let malformed = rows
        .iter()
        .find(|row| row.reason == Some(MediaIssue::Malformed))
        .unwrap();
    assert_eq!(malformed.status, EntryStatus::Skipped);
    let limit = rows
        .iter()
        .find(|row| row.reason == Some(MediaIssue::EncodedLimit))
        .unwrap();
    assert_eq!(
        (limit.status, limit.media_id, limit.revision_id),
        (EntryStatus::Skipped, None, None)
    );
    let ready = rows
        .iter()
        .find(|row| row.status == EntryStatus::Ready)
        .unwrap();
    assert_eq!(ready.capture.provenance, CaptureProvenance::FileMtime);
    assert_eq!(
        ready.capture.source_mtime_100ns,
        Some(fs::metadata(&good)?.last_write_time())
    );
    assert!(
        catalog
            .selection_page(None, 100)?
            .into_iter()
            .find(|row| row.available)
            .unwrap()
            .capture
            .is_none()
    );
    let counts = &catalog.sources_page(None, 10)?[0];
    assert_eq!(
        (
            counts.observed,
            counts.pending,
            counts.unsupported,
            counts.skipped
        ),
        (5, 0, Some(2), Some(2))
    );
    assert_eq!(scan(&mut catalog, &worker, &source, false)?.changed, 0);
    assert_eq!(analyze(&mut catalog, &worker, &source)?.processed, 0);
    drop(held);
    fs::remove_file(oversized)?;
    Ok(())
}

#[test]
fn short_videos_are_skipped_without_stopping_folder_analysis() -> Test {
    let (_, folder, mut catalog, worker) = setup()?;
    fs::write(folder.join("empty.mp4"), [])?;
    fs::write(folder.join("truncated.mov"), b"\0\0\0\x18ftypqt ")?;
    fs::write(folder.join("valid.jpg"), JPEG)?;
    let source = catalog.register_source(&worker, SourceKind::NativeLocal, &folder)?;
    scan(&mut catalog, &worker, &source, false)?;
    let job = analyze(&mut catalog, &worker, &source)?;
    assert_eq!((job.state, job.processed), (JobState::Succeeded, 3));

    let entries = catalog.source_entries_page(&source, None, 10)?;
    assert_eq!(entries.len(), 3);
    assert_eq!(
        entries
            .iter()
            .filter(|row| {
                row.format == MediaFormat::Video
                    && row.status == EntryStatus::Skipped
                    && row.reason == Some(MediaIssue::Malformed)
            })
            .count(),
        2
    );
    assert!(entries.iter().any(|row| row.status == EntryStatus::Ready));
    assert_eq!(catalog.sources_page(None, 1)?[0].pending, 0);
    Ok(())
}

#[test]
fn digitized_exif_is_visible_without_becoming_trusted_capture() -> Test {
    let (_, folder, mut catalog, worker) = setup()?;
    // Little-endian TIFF with one ExifIFD pointer and one ASCII DateTimeDigitized tag.
    let mut exif = b"Exif\0\0II\x2a\0\x08\0\0\0".to_vec();
    exif.extend_from_slice(&[1, 0, 0x69, 0x87, 4, 0, 1, 0, 0, 0, 26, 0, 0, 0, 0, 0, 0, 0]);
    exif.extend_from_slice(&[1, 0, 0x04, 0x90, 2, 0, 20, 0, 0, 0, 44, 0, 0, 0, 0, 0, 0, 0]);
    exif.extend_from_slice(b"2004:06:03 04:05:06\0");
    let mut tagged = Vec::from(&JPEG[..2]);
    tagged.extend_from_slice(&[0xff, 0xe1]);
    tagged.extend_from_slice(&((exif.len() as u16) + 2).to_be_bytes());
    tagged.extend_from_slice(&exif);
    tagged.extend_from_slice(&JPEG[2..]);
    let source_file = folder.join("digitized.jpg");
    fs::write(&source_file, tagged)?;
    let source = catalog.register_source(&worker, SourceKind::NativeLocal, &folder)?;
    scan(&mut catalog, &worker, &source, false)?;
    assert_eq!(analyze(&mut catalog, &worker, &source)?.processed, 1);
    let entry = &catalog.source_entries_page(&source, None, 1)?[0];
    assert_eq!(entry.status, EntryStatus::Ready);
    assert_eq!(
        entry.capture,
        CaptureMetadata {
            provenance: CaptureProvenance::DigitizedExif,
            wall_time: Some(TrustedCapture {
                year: 2004,
                month: 6,
                day: 3,
                millis: 14_706_000,
                offset_minutes: None
            }),
            offset_status: Some(CaptureOffsetStatus::Missing),
            source_mtime_100ns: Some(fs::metadata(&source_file)?.last_write_time())
        }
    );
    assert!(catalog.selection_page(None, 1)?[0].capture.is_none());
    Ok(())
}
