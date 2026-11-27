use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

const DEMO: &str = "10000000-0000-4000-8000-000000000001";
const ENROLLED: &str = "10000000-0000-4000-8000-000000000002";
const OUTSIDE: &str = "10000000-0000-4000-8000-000000000003";

fn candidate(id: i64) -> CatalogItem {
    CatalogItem {
        key: AssetKey {
            media_id: id,
            revision_id: id,
        },
        available: true,
        content: Some(ContentEvidence {
            byte_length: 5,
            sha256: [id as u8; 32],
            byte_variant: 0,
        }),
        capture: Some(LocalCapture {
            day: LocalDay {
                year: 2025,
                month: 4,
                day: id as u8,
            },
            millis: 0,
            offset_minutes: None,
        }),
        features: Some(FeatureRecord {
            normalization_version: "looment-srgb8-fit256-v1".into(),
            image_hash_version: "looment-image-hash64-v1".into(),
            feature_version: "looment-selection-metrics-v1-poc".into(),
            configuration_version: 1,
            dhash: [id as u8; 8],
            phash: [id as u8; 8],
            quality: Quality {
                sharpness: 700,
                exposure: 720,
                resolution: 620,
                high_frequency: 300,
            },
            interdecile_range: 100,
            edge_permille: 100,
        }),
    }
}

fn open_fixture(namespace: &str, project: ProjectId) -> Result<Core> {
    let mut catalog = Catalog::open_desktop_sandbox(namespace)?;
    let identity = |last| {
        let mut identity = [0u8; 24];
        identity[23] = last;
        identity
    };
    // Only catalog rows are exercised; the fictitious NTFS path is never opened.
    let proof = serde_json::from_value(json!({
        "container": r"C:\LoomentSyntheticPaging\container", "root": identity(2),
        "scope": { "container": identity(8), "files": [{ "identity": identity(9), "bytes": 5 }] }
    }))?;
    let enrollment = LocalSourceEnrollment::generated_test(proof, &mut catalog)?;
    assert_eq!(enrollment.source(), Some(&SourceId(ENROLLED.into())));
    Ok(Core {
        catalog,
        workspace: Arc::new(SyntheticWorkspace::open(namespace)?),
        workspace_project: None,
        scope: Some(demo::Scope {
            source: DEMO.into(),
            project: project.0,
            directory: String::new(),
            files: Vec::new(),
        }),
        project_ids: std::collections::BTreeSet::from([project.0]),
        enrollment,
    })
}

fn verify_pages(core: &mut Core, project: ProjectId, revision: Revision) -> Result<()> {
    let expected_raw = [1, 3, 4, 6, 7, 9];
    let mut raw = Vec::new();
    for _ in 0..4 {
        let rows = core.media_rows(raw.last().copied().map(MediaId), 2)?;
        raw.extend(rows.into_iter().map(|row| row.media_id.0));
    }
    assert_eq!(raw, expected_raw);
    for (filter, expected) in [
        (CandidateFilter::All, &[1, 3, 4, 6, 7, 9][..]),
        (CandidateFilter::Selected, &[1, 3][..]),
        (CandidateFilter::NotSelected, &[4, 6, 7, 9][..]),
    ] {
        let mut found = Vec::new();
        let mut after = None;
        // A one-item page checks the continuation between adjoining sources and
        // the selected/unselected cursors independently.
        for _ in 0..9 {
            let report = core.candidate_page(CandidatePageArgs {
                project_id: project,
                selection_revision: revision,
                after,
                limit: 1,
                filter,
            })?;
            let rows = report["items"].as_array().unwrap();
            assert_eq!(rows.len(), 1);
            let row = &rows[0];
            let id = row["media_id"].as_i64().unwrap();
            found.push(id);
            assert_eq!(row["revision_id"], id);
            assert_eq!(row["selected"], id == 1 || id == 3);
            assert_eq!(row["slot"].is_number(), id == 1 || id == 3);
            after = report["next_after"].as_i64();
            if after.is_none() {
                break;
            }
            assert_eq!(after, Some(id));
        }
        assert_eq!(found, expected);
        assert_eq!(after, None);
    }
    for (media_id, error) in [(3, "thumbnail_unavailable"), (5, "selection_asset_missing")] {
        assert_eq!(
            core.thumbnail(AssetKey {
                media_id,
                revision_id: media_id
            })
            .unwrap_err()
            .code,
            error
        );
    }
    core.enrollment = LocalSourceEnrollment::locked();
    assert_eq!(
        core.thumbnail(AssetKey {
            media_id: 3,
            revision_id: 3
        })
        .unwrap_err()
        .code,
        "selection_asset_missing"
    );
    Ok(())
}

#[test]
fn scope_keysets_and_saved_v2_plan_survive_open_and_restore() -> Result<()> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let ns = format!(
        "{:08x}-1234-4cbc-8abc-{:012x}",
        std::process::id(),
        now & 0xffff_ffff_ffff
    );
    let mut catalog = Catalog::open_desktop_sandbox(&ns)?;
    let plan = catalog.project_transaction(|tx| -> Result<PlanHeader> {
        projects::migrate(tx)?;
        for (id, last) in [(DEMO, 1), (ENROLLED, 2), (OUTSIDE, 3)] {
            let mut identity = [0u8; 24];
            identity[23] = last;
            tx.execute("INSERT INTO sources(id,kind,root,identity) VALUES(?1,0,X'6162',?2)", params![id, &identity[..]])?;
        }
        tx.execute("INSERT INTO metadata_only_sources VALUES(?1)", [ENROLLED])?;
        for id in 1i64..=9 {
            let source = [DEMO, OUTSIDE, ENROLLED][(id as usize - 1) % 3];
            tx.execute("INSERT INTO content_groups(id,byte_length,sha256,byte_variant) VALUES(?1,5,?2,0)", params![id, &[id as u8; 32][..]])?;
            tx.execute("INSERT INTO media(id) VALUES(?1)", [id])?;
            tx.execute("INSERT INTO revisions(id,media_id,group_id,analysis_ok) VALUES(?1,?1,?1,1)", [id])?;
            tx.execute("UPDATE media SET current_revision=?1 WHERE id=?1", [id])?;
            tx.execute("INSERT INTO locations(source_id,media_id,relative,identity,byte_size,mtime,format,seen,pending)
                VALUES(?1,?2,?3,zeroblob(24),5,0,'png',1,0)", params![source, id, &id.to_le_bytes()[..]])?;
        }
        let mut settings = demo::settings();
        settings.target = 3;
        settings.group_bursts = false;
        let project = projects::create_project(tx, &settings)?;
        let snapshot = CatalogSnapshot::new([1, 3, 5].into_iter().map(candidate))?;
        let plan = projects::regenerate(tx, project.project, project.revision, &snapshot)?;
        assert_eq!(plan.slot_count, 3);
        // Recreate the v2 fixture before exercising the v3 and v4 migrations.
        tx.execute_batch("DROP TABLE detached_sources; DROP INDEX location_media_page; PRAGMA user_version=2")?;
        Ok(plan)
    })?;
    let backup = catalog.backup()?;
    drop(catalog);

    let mut core = open_fixture(&ns, plan.project)?;
    verify_pages(&mut core, plan.project, plan.revision)?;
    core.catalog.restore(&backup)?;
    drop(core);
    let mut restored = open_fixture(&ns, plan.project)?;
    verify_pages(&mut restored, plan.project, plan.revision)
}
