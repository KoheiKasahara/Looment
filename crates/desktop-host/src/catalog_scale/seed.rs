use super::{PROJECT_NAME, check_namespace};
use crate::{NAMESPACE, core::selection_item, demo};
use looment_catalog::{
    CaptureMetadata, CaptureOffsetStatus, CaptureProvenance, Catalog, EntryStatus, ExactContent,
    FeatureRow, JobState, LocationId, MediaId, MediaWorker, RevisionId, SelectionRow, SourceKind,
    SyntheticWorkspace, TrustedCapture,
};
use looment_projects as projects;
use rusqlite::params;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const ROWS: i64 = 50_000;
const PICKS: [i64; 3] = [4, 25_000, 49_999];
const NORMALIZATION: &str = "looment-srgb8-fit256-v1";
const HASH: &str = "looment-image-hash64-v1";
const METRICS: &str = "looment-selection-metrics-v2";

fn marker(number: i64) -> String {
    format!("Looment generated index fixture {number:05}\n")
}

fn number(relative: Vec<u8>) -> i64 {
    let wide: Vec<_> = relative
        .chunks_exact(2)
        .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
        .collect();
    let relative = String::from_utf16(&wide).unwrap();
    Path::new(&relative)
        .file_stem()
        .unwrap()
        .to_str()
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
#[ignore = "creates a dedicated 50,000-file NTFS fixture and stores synthetic review rows"]
fn seed_real_index() -> Result<(), Box<dyn std::error::Error>> {
    check_namespace(NAMESPACE).expect("set a fresh compile-time test namespace");
    let worker = MediaWorker::new(&PathBuf::from(
        std::env::var_os("LOOMENT_SCALE_WORKER").unwrap(),
    ))?;
    let workspace = SyntheticWorkspace::open(NAMESPACE)?;
    let mut catalog = Catalog::open_synthetic_sandbox(NAMESPACE)?;
    assert!(
        catalog.sources_page(None, 1)?.is_empty(),
        "fresh catalog namespace"
    );
    let directory = workspace.create_source_directory()?;
    let root = workspace.source_path(&directory)?;
    let start = Instant::now();
    for bucket in 0..50 {
        let folder = root.join(format!("合成-{bucket:02}"));
        fs::create_dir(&folder)?;
        for entry in 1..=1000 {
            let number = bucket * 1000 + entry;
            File::create_new(folder.join(format!("{number:05}.png")))?
                .write_all(marker(number).as_bytes())?;
        }
    }
    println!(
        "generated={ROWS} elapsed_ms={}",
        start.elapsed().as_millis()
    );

    let source = catalog.register_source(&worker, SourceKind::NativeLocal, &root)?;
    catalog.queue_scan(&source, false)?;
    let start = Instant::now();
    let result = catalog
        .run_next(&worker, Duration::from_secs(60), || false)?
        .unwrap();
    assert_eq!(
        (result.state, result.observed, result.processed),
        (JobState::Succeeded, ROWS as u64, 0)
    );
    println!(
        "real_v4_metadata={ROWS} elapsed_ms={} decoded=0",
        start.elapsed().as_millis()
    );

    let mut count = 0;
    loop {
        let rows = catalog.source_entries_page(&source, Some(LocationId(count)), 500)?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            count += 1;
            assert_eq!(row.location_id.0, count);
            assert!(
                row.status == EntryStatus::Pending
                    && row.media_id.is_none()
                    && row.revision_id.is_none()
            );
        }
    }
    assert_eq!(count, ROWS);

    let outsider = catalog.register_source(
        &worker,
        SourceKind::UnverifiedProvider,
        &root.join("未登録"),
    )?;
    let start = Instant::now();
    let (project, plan, other_project) = catalog.project_transaction(|tx| -> Result<_, Box<dyn std::error::Error>> {
        let empty = tx.query_row("SELECT NOT EXISTS(SELECT 1 FROM revisions) AND NOT EXISTS(SELECT 1 FROM features)", [], |row| row.get::<_,bool>(0))?;
        assert!(empty);
        projects::migrate(tx)?;
        tx.execute_batch(include_str!("../host.sql"))?;
        let mut settings = demo::settings();
        settings.name = PROJECT_NAME.into();
        settings.target = PICKS.len() as u32;
        settings.group_bursts = false;
        let project = projects::create_project(tx, &settings)?;
        settings.name = "非公開の合成対照".into();
        let other_project = projects::create_project(tx, &settings)?;

        let version = format!("{NORMALIZATION}/{HASH}/{METRICS}/1");
        let mut adopted = Vec::with_capacity(PICKS.len());
        {
            let mut observations = tx.prepare("SELECT id,relative,byte_size FROM locations WHERE source_id=?1 ORDER BY id")?;
            let mut observations = observations.query([&source.0])?;
            let mut group = tx.prepare("INSERT INTO content_groups(id,byte_length,sha256,byte_variant) VALUES(?1,?2,?3,0)")?;
            let mut media = tx.prepare("INSERT INTO media(id) VALUES(?1)")?;
            let mut revision = tx.prepare("INSERT INTO revisions(id,media_id,group_id,capture,capture_details,decoded_format,analysis_ok)
                VALUES(?1,?1,?1,?2,?3,'png',1)")?;
            let mut current = tx.prepare("UPDATE media SET current_revision=?1 WHERE id=?1")?;
            let mut feature = tx.prepare("INSERT INTO features(revision_id,version,data) VALUES(?1,?2,?3)")?;
            let mut location = tx.prepare("UPDATE locations SET media_id=?1,pending=0,verified=1 WHERE id=?1")?;
            while let Some(row) = observations.next()? {
                let id: i64 = row.get(0)?;
                let payload = marker(number(row.get(1)?));
                let size = row.get::<_, i64>(2)?;
                assert_eq!(size, payload.len() as i64);
                let digest: [u8; 32] = Sha256::digest(payload.as_bytes()).into();
                let evidence = ExactContent { byte_length: payload.len() as u64, sha256: digest, byte_variant: 0 };
                let choose = PICKS.iter().position(|pick| *pick == id);
                let capture = TrustedCapture { year: 2025, month: 4 + choose.unwrap_or(0) as u8, day: 12, millis: 0, offset_minutes: Some(540) };
                let details = CaptureMetadata { provenance: CaptureProvenance::OriginalExif,
                    wall_time: Some(capture), offset_status: Some(CaptureOffsetStatus::Valid), source_mtime_100ns: None };
                let features = FeatureRow {
                    normalization_version: NORMALIZATION.into(), image_hash_version: HASH.into(), feature_version: METRICS.into(),
                    configuration_version: 1, width: 128, height: 96, dhash: id.to_le_bytes(), phash: id.to_be_bytes(),
                    sharpness: 700, exposure: 770, resolution: 500, high_frequency: 300, motion: 80, interdecile_range: 123, edge_permille: 230,
                };
                group.execute(params![id, size, &digest[..]])?;
                media.execute([id])?;
                revision.execute(params![id, serde_json::to_string(&capture)?, serde_json::to_string(&details)?])?;
                current.execute([id])?;
                feature.execute(params![id, version, serde_json::to_string(&features)?])?;
                location.execute([id])?;
                if choose.is_some() {
                    adopted.push(selection_item(SelectionRow { media_id: MediaId(id), revision_id: RevisionId(id),
                        available: true, exact_content: Some(evidence), capture: Some(capture), features: Some(features), place_e4: None }));
                }
            }
        }

        // A populated foreign location sorts after the authorized source, so a scope
        // leak would be visible as an unexpected candidate on the terminal page.
        tx.execute_batch("INSERT INTO media(id) VALUES(50001);
            INSERT INTO revisions(id,media_id,group_id,decoded_format,analysis_ok) VALUES(50001,50001,1,'png',0);
            UPDATE media SET current_revision=50001 WHERE id=50001;")?;
        tx.execute("INSERT INTO locations(source_id,media_id,relative,identity,byte_size,mtime,format,seen,pending)
            VALUES(?1,50001,X'6162',zeroblob(24),0,0,'png',1,0)", [&outsider.0])?;
        let plan = projects::regenerate(tx, project.project, project.revision, &projects::CatalogSnapshot::new(adopted)?)?;
        assert_eq!(plan.slot_count, 3);
        let scope = demo::Scope { source:source.0.clone(), project:project.project.0, directory, files:Vec::new() };
        tx.execute("INSERT INTO desktop_demo(id,scope) VALUES(1,?1)", [serde_json::to_vec(&scope)?])?;
        Ok((project.project.0, plan.revision.0, other_project.project.0))
    })?;
    println!(
        "sql_fixture_rows={ROWS} elapsed_ms={} adopted=4,25000,49999 project={project} revision={plan}",
        start.elapsed().as_millis()
    );
    println!(
        "source={} other_source={} other_project={other_project}",
        source.0, outsider.0
    );
    Ok(())
}
