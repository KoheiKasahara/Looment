use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use looment_projects::*;
use looment_selection::{FEATURE_VERSION, IMAGE_HASH_VERSION, IMAGE_NORMALIZATION_VERSION};
use rusqlite::{Connection, Transaction};

static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let index = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "looment-project-db-{}-{time}-{index}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        Self { root }
    }

    fn database(&self) -> PathBuf {
        self.root.join("synthetic.sqlite3")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).expect("only the generated test directory");
    }
}

fn connect(path: &Path) -> Connection {
    let connection = Connection::open(path).unwrap();
    connection
        .pragma_update(None, "foreign_keys", true)
        .unwrap();
    connection.busy_timeout(Duration::from_secs(10)).unwrap();
    connection
}

fn fixture_database() -> (Scratch, Connection) {
    let scratch = Scratch::new();
    let mut connection = connect(&scratch.database());
    let mode: String = connection
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    transact(&mut connection, migrate).unwrap();
    (scratch, connection)
}

fn transact<T>(
    connection: &mut Connection,
    operation: impl FnOnce(&Transaction<'_>) -> Result<T, Error>,
) -> Result<T, Error> {
    let transaction = connection.transaction()?;
    let result = operation(&transaction)?;
    transaction.commit()?;
    Ok(result)
}

fn day(month: u8, day: u8) -> LocalDay {
    LocalDay {
        year: 2026,
        month,
        day,
    }
}

fn capture(month: u8, date: u8, millis: u32) -> LocalCapture {
    LocalCapture {
        day: day(month, date),
        millis,
        offset_minutes: None,
    }
}

fn settings(target: u32) -> ProjectSettings {
    ProjectSettings::new(
        "合成プロジェクト".to_owned(),
        Some(day(1, 1)),
        Some(day(12, 31)),
        target,
    )
}

fn item(media_id: i64, revision_id: i64, capture: Option<LocalCapture>) -> CatalogItem {
    let mut sha256 = [0; 32];
    sha256[..8].copy_from_slice(&media_id.to_le_bytes());
    sha256[8..16].copy_from_slice(&revision_id.to_le_bytes());
    CatalogItem {
        folder: 0,
        sequence: None,
        people_score: 0,
        place_e4: None,
        key: AssetKey {
            media_id,
            revision_id,
        },
        content: Some(ContentEvidence {
            byte_length: 1200,
            sha256,
            byte_variant: 0,
        }),
        available: true,
        capture,
        features: Some(FeatureRecord {
            normalization_version: IMAGE_NORMALIZATION_VERSION.into(),
            image_hash_version: IMAGE_HASH_VERSION.into(),
            feature_version: FEATURE_VERSION.into(),
            configuration_version: FEATURE_CONFIGURATION_VERSION,
            dhash: [0; 8],
            phash: [0; 8],
            quality: Quality {
                sharpness: 400,
                exposure: 700,
                resolution: 1000,
                high_frequency: 12,
                motion: 40,
            },
            interdecile_range: 57,
            edge_permille: 150,
        }),
    }
}

fn media_edit(item: &CatalogItem, change: MediaEdit) -> Edit {
    Edit::Media {
        base: item.key,
        change,
    }
}

fn with_project(connection: &mut Connection, settings: ProjectSettings) -> ProjectState {
    transact(connection, |tx| create_project(tx, &settings)).unwrap()
}

#[test]
fn migration_preserves_the_catalog_namespace_and_is_idempotent() {
    let (scratch, mut db) = fixture_database();
    let mut other = Connection::open(scratch.root.join("unprotected.sqlite3")).unwrap();
    other.pragma_update(None, "foreign_keys", false).unwrap();
    assert!(matches!(
        transact(&mut other, migrate),
        Err(Error::ForeignKeysRequired)
    ));
    db.pragma_update(None, "user_version", 40).unwrap();
    db.execute("CREATE TABLE catalog_sentinel (id INTEGER PRIMARY KEY)", [])
        .unwrap();
    db.execute("INSERT INTO catalog_sentinel VALUES (91)", [])
        .unwrap();
    transact(&mut db, migrate).unwrap();
    let catalog: i64 = db
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    let sentinel: i64 = db
        .query_row("SELECT id FROM catalog_sentinel", [], |row| row.get(0))
        .unwrap();
    assert_eq!((catalog, sentinel), (40, 91));

    let first = with_project(&mut db, settings(3));
    let second = with_project(&mut db, settings(4));
    assert_eq!(
        transact(&mut db, |tx| project_page(tx, None, 1))
            .unwrap()
            .as_slice(),
        std::slice::from_ref(&first)
    );
    assert_eq!(
        transact(&mut db, |tx| project_page(tx, Some(first.project), 1)).unwrap(),
        [second]
    );
    assert!(matches!(
        transact(&mut db, |tx| project_page(tx, None, 501)),
        Err(Error::InvalidPage)
    ));
}

#[test]
fn durable_edit_branch_undo_redo_and_settings_snapshots() {
    let (scratch, mut db) = fixture_database();
    let old = with_project(&mut db, settings(3));
    let photos = [
        item(1, 1, Some(capture(1, 2, 1000))),
        item(2, 1, Some(capture(2, 3, 1000))),
    ];
    let snapshot = CatalogSnapshot::new(photos.clone()).unwrap();
    let first = transact(&mut db, |tx| {
        apply_edits(
            tx,
            old.project,
            old.revision,
            &[
                media_edit(&photos[0], MediaEdit::Decision(Some(Decision::Pin))),
                media_edit(&photos[0], MediaEdit::Order(Some(1))),
            ],
            &snapshot,
        )
    })
    .unwrap();
    let second = transact(&mut db, |tx| {
        apply_edits(
            tx,
            old.project,
            first.revision,
            &[media_edit(
                &photos[1],
                MediaEdit::Decision(Some(Decision::Exclude)),
            )],
            &snapshot,
        )
    })
    .unwrap();
    let saved = transact(&mut db, |tx| {
        update_settings(tx, old.project, second.revision, &settings(4))
    })
    .unwrap();
    assert_eq!(saved.kind, RevisionKind::Settings);
    assert!(saved.can_undo && !saved.can_redo);
    let undone = transact(&mut db, |tx| undo(tx, old.project, saved.revision)).unwrap();
    let both_undone = transact(&mut db, |tx| undo(tx, old.project, undone.revision)).unwrap();
    assert!(!both_undone.can_undo && both_undone.can_redo);
    drop(db);

    let mut db = connect(&scratch.database());
    let current = transact(&mut db, |tx| current_project(tx, old.project)).unwrap();
    assert_eq!(current, both_undone);
    assert_eq!(current.settings.target, 4);
    let restored = transact(&mut db, |tx| redo(tx, old.project, current.revision)).unwrap();
    let restored_both = transact(&mut db, |tx| redo(tx, old.project, restored.revision)).unwrap();
    let active = transact(&mut db, |tx| {
        edits_at(tx, old.project, restored_both.revision)
    })
    .unwrap();
    assert_eq!(active.media[0].order, Some(1));
    assert_eq!(active.media[0].decision, Some(Decision::Pin));
    assert_eq!(active.media[1].decision, Some(Decision::Exclude));
    let undone_again =
        transact(&mut db, |tx| undo(tx, old.project, restored_both.revision)).unwrap();
    let branch = transact(&mut db, |tx| {
        apply_edits(
            tx,
            old.project,
            undone_again.revision,
            &[media_edit(&photos[0], MediaEdit::Event(Some(44)))],
            &snapshot,
        )
    })
    .unwrap();
    assert!(matches!(
        transact(&mut db, |tx| redo(tx, old.project, branch.revision)),
        Err(Error::NoRedo)
    ));
    let historic = transact(&mut db, |tx| edits_at(tx, old.project, second.revision)).unwrap();
    assert_eq!(historic.media[1].decision, Some(Decision::Exclude));
    let historical_settings =
        transact(&mut db, |tx| get_revision(tx, old.project, old.revision)).unwrap();
    assert_eq!(historical_settings.settings.target, 3);
}

#[test]
fn open_date_bounds_persist_and_filter_independently() {
    let (_scratch, mut db) = fixture_database();
    let snapshot = CatalogSnapshot::new(vec![
        item(1, 1, Some(capture(1, 5, 1000))),
        item(2, 1, Some(capture(12, 5, 1000))),
    ])
    .unwrap();
    for (first, last, expected) in [
        (None, None, 2),
        (Some(day(6, 1)), None, 1),
        (None, Some(day(6, 1)), 1),
        (Some(day(6, 1)), Some(day(6, 30)), 0),
    ] {
        let mut config = settings(4);
        config.first = first;
        config.last = last;
        let created = with_project(&mut db, config.clone());
        let saved = transact(&mut db, |tx| {
            get_revision(tx, created.project, created.revision)
        })
        .unwrap();
        assert_eq!(saved.settings, config);
        let plan = transact(&mut db, |tx| {
            regenerate(tx, created.project, created.revision, &snapshot)
        })
        .unwrap();
        assert_eq!(plan.slot_count, expected);
    }
}

#[test]
fn time_distribution_reselection_and_manifest_keep_manual_order() {
    let (scratch, mut db) = fixture_database();
    let mut project_settings = settings(4);
    project_settings.output = OutputLayout::Portrait1080p;
    project_settings.per_month = Some(1);
    let created = with_project(&mut db, project_settings);
    let mut rows: Vec<_> = (1..=12)
        .map(|month| item(i64::from(month), 1, Some(capture(month, 15, 1000))))
        .collect();
    let mut alias = item(30, 1, rows[1].capture);
    alias.content = rows[1].content;
    rows.push(alias);
    let snapshot = CatalogSnapshot::new(rows.clone()).unwrap();
    let amended = transact(&mut db, |tx| {
        apply_edits(
            tx,
            created.project,
            created.revision,
            &[
                media_edit(&rows[11], MediaEdit::Decision(Some(Decision::Pin))),
                media_edit(&rows[11], MediaEdit::Order(Some(0))),
                media_edit(&rows[11], MediaEdit::Event(Some(51))),
                Edit::ExcludeContent {
                    evidence: rows[1].content.unwrap(),
                    exclude: true,
                },
            ],
            &snapshot,
        )
    })
    .unwrap();
    let first = transact(&mut db, |tx| {
        regenerate(tx, created.project, amended.revision, &snapshot)
    })
    .unwrap();
    assert_eq!((first.slot_count, first.blocking_notices), (4, 0));
    assert!(first.max_comparisons_per_item <= 32);
    assert_eq!(first.output.dimensions(), (1080, 1920));
    assert_eq!(
        first.hash_gate,
        Some(HashGate {
            max_dhash: 4,
            max_phash: 4,
            candidate_limit: 32
        })
    );
    let page_one = transact(&mut db, |tx| {
        saved_slots(tx, created.project, first.revision, None, 2)
    })
    .unwrap();
    assert_eq!(page_one[0].selected, rows[11].key);
    assert_eq!(page_one[0].reason, SlotReason::Pinned);
    assert_eq!(page_one[0].event, Some(SavedEvent::Manual(51)));
    let page_two = transact(&mut db, |tx| {
        saved_slots(tx, created.project, first.revision, Some(1), 2)
    })
    .unwrap();
    let slots = [page_one, page_two].concat();
    assert!(
        slots
            .iter()
            .all(|slot| slot.content != rows[1].content.unwrap())
    );
    assert!(
        slots
            .iter()
            .any(|slot| slot.capture.unwrap().day.month >= 7 && slot.selected != rows[11].key)
    );
    drop(db);

    let mut db = connect(&scratch.database());
    let persisted = transact(&mut db, |tx| {
        plan_header(tx, created.project, first.revision)
    })
    .unwrap();
    assert_eq!(persisted, first);
    let manifest = transact(&mut db, |tx| {
        manifest_seed(tx, created.project, first.revision)
    })
    .unwrap();
    assert_eq!(
        (
            manifest.fps,
            manifest.frames_per_asset,
            manifest.frame_count
        ),
        (30, 30, 120)
    );
    assert_eq!(
        manifest
            .assets
            .iter()
            .map(|asset| asset.selected)
            .collect::<Vec<_>>(),
        slots.iter().map(|slot| slot.selected).collect::<Vec<_>>()
    );
    assert_eq!(manifest.assets[0].reason.code(), "pinned");
    assert_eq!(
        manifest.assets[0].manual,
        Some(ManualProvenance {
            decision: Some(Decision::Pin),
            order: Some(0),
            capture_overridden: false,
            event_overridden: true,
            burst_separated: false,
            caption_overridden: false,
            chapter_overridden: false,
            duration_overridden: false,
            focus_overridden: false,
            video_start_overridden: false,
            video_audio_overridden: false,
        })
    );
    assert!(manifest.assets[1..].iter().all(|asset| {
        matches!(asset.reason, SlotReason::TimeBin | SlotReason::RoundRobin)
            && asset.manual.is_none()
    }));
    rows.reverse();
    let next_snapshot = CatalogSnapshot::new(rows).unwrap();
    let second = transact(&mut db, |tx| {
        regenerate(tx, created.project, first.revision, &next_snapshot)
    })
    .unwrap();
    assert_eq!(first.catalog_sha256, second.catalog_sha256);
    assert_eq!(first.settings_sha256, second.settings_sha256);
    let repeated = transact(&mut db, |tx| {
        saved_slots(tx, created.project, second.revision, None, 4)
    })
    .unwrap();
    assert_eq!(slots, repeated);
    assert!(
        matches!(transact(&mut db, |tx| manifest_seed(tx, created.project, first.revision)),
        Err(Error::ProjectChanged { current }) if current == second.revision)
    );
}

#[test]
fn offline_pin_can_use_verified_alias_and_replaced_asset_is_never_substituted() {
    let (_scratch, mut db) = fixture_database();
    let created = with_project(&mut db, settings(2));
    let original = item(1, 1, Some(capture(1, 6, 1200)));
    let mut alias = item(2, 1, original.capture);
    alias.content = original.content;
    let before = CatalogSnapshot::new([original.clone(), alias.clone()]).unwrap();
    let pinned = transact(&mut db, |tx| {
        apply_edits(
            tx,
            created.project,
            created.revision,
            &[
                media_edit(&original, MediaEdit::Decision(Some(Decision::Pin))),
                media_edit(&original, MediaEdit::Capture(Some(capture(2, 9, 42)))),
            ],
            &before,
        )
    })
    .unwrap();
    let mut offline = original.clone();
    offline.available = false;
    let disconnected = CatalogSnapshot::new([offline, alias.clone()]).unwrap();
    let copied = transact(&mut db, |tx| {
        regenerate(tx, created.project, pinned.revision, &disconnected)
    })
    .unwrap();
    assert_eq!(
        (
            copied.slot_count,
            copied.unfilled,
            copied.blocking_notices,
            copied.unavailable
        ),
        (1, 1, 0, 1)
    );
    let notices = transact(&mut db, |tx| {
        review_page(tx, created.project, copied.revision, None, 1)
    })
    .unwrap();
    assert_eq!(
        notices[0].notice,
        PlanNotice {
            target: original.key,
            kind: NoticeKind::ExactCopy { source: alias.key },
            blocks_export: false
        }
    );
    let manifest = transact(&mut db, |tx| {
        manifest_seed(tx, created.project, copied.revision)
    })
    .unwrap();
    assert_eq!(manifest.assets[0].selected, original.key);
    assert_eq!(manifest.assets[0].source, alias.key);
    assert_eq!(manifest.assets[0].content, original.content.unwrap());
    assert!(manifest.assets[0].manual.unwrap().capture_overridden);
    let saved = transact(&mut db, |tx| {
        saved_slots(tx, created.project, copied.revision, None, 1)
    })
    .unwrap();
    assert_eq!(saved[0].capture, Some(capture(2, 9, 42)));

    let replacement = item(1, 2, original.capture);
    let changed = CatalogSnapshot::new([replacement.clone(), alias]).unwrap();
    let reviewed = transact(&mut db, |tx| {
        regenerate(tx, created.project, copied.revision, &changed)
    })
    .unwrap();
    assert_eq!((reviewed.slot_count, reviewed.blocking_notices), (0, 1));
    assert!(matches!(
        transact(&mut db, |tx| manifest_seed(
            tx,
            created.project,
            reviewed.revision
        )),
        Err(Error::NeedsReview)
    ));
    let notes = transact(&mut db, |tx| {
        review_page(tx, created.project, reviewed.revision, None, 2)
    })
    .unwrap();
    assert_eq!(
        notes[0].notice,
        PlanNotice {
            target: original.key,
            kind: NoticeKind::StaleRevision,
            blocks_export: true
        }
    );
    assert!(
        matches!(transact(&mut db, |tx| apply_edits(tx, created.project, reviewed.revision,
        &[media_edit(&original, MediaEdit::Decision(None))], &changed)), Err(Error::AssetChanged { current }) if current == replacement.key)
    );
    assert!(
        matches!(transact(&mut db, |tx| apply_edits(tx, created.project, reviewed.revision,
        &[media_edit(&replacement, MediaEdit::Decision(Some(Decision::Pin)))], &changed)), Err(Error::StaleEdit { base }) if base == original.key)
    );
    let acknowledged = transact(&mut db, |tx| {
        apply_edits(
            tx,
            created.project,
            reviewed.revision,
            &[
                media_edit(&original, MediaEdit::Clear),
                media_edit(&replacement, MediaEdit::Decision(Some(Decision::Pin))),
            ],
            &changed,
        )
    })
    .unwrap();
    let confirmed = transact(&mut db, |tx| {
        regenerate(tx, created.project, acknowledged.revision, &changed)
    })
    .unwrap();
    assert_eq!(confirmed.blocking_notices, 0);
}

#[test]
fn blank_limits_spread_a_short_trip_evenly_and_numbers_still_cap() {
    // A three-day trip: eight photos a day, an hour apart (separate events).
    let rows: Vec<_> = (0..24_i64)
        .map(|index| {
            let millis = 9 * 3_600_000 + (index % 8) as u32 * 3_600_000;
            item(
                index + 1,
                1,
                Some(capture(8, 11 + (index / 8) as u8, millis)),
            )
        })
        .collect();
    let snapshot = CatalogSnapshot::new(rows).unwrap();
    let per_day = |limit: Option<u32>| {
        let (_scratch, mut db) = fixture_database();
        let mut config = settings(12);
        config.per_day = limit;
        let project = with_project(&mut db, config);
        let plan = transact(&mut db, |tx| {
            regenerate(tx, project.project, project.revision, &snapshot)
        })
        .unwrap();
        let slots = transact(&mut db, |tx| {
            saved_slots(tx, project.project, plan.revision, None, 100)
        })
        .unwrap();
        let mut days = [0; 3];
        for slot in &slots {
            days[usize::from(slot.capture.unwrap().day.day - 11)] += 1;
        }
        (plan.slot_count, days)
    };

    let blank = settings(12);
    assert_eq!(
        (blank.per_day, blank.per_event, blank.per_month),
        (None, None, None)
    );
    // No cap: the whole target is used and each day gets its share.
    assert_eq!(per_day(None), (12, [4, 4, 4]));
    // A number is a hard cap, even when the target is then not reached.
    assert_eq!(per_day(Some(2)), (6, [2, 2, 2]));

    // Settings saved before limits could be blank keep their numbers.
    let old: ProjectSettings = serde_json::from_value(serde_json::json!({
        "name": "以前の設定", "first": null, "last": null, "target": 30,
        "per_month": null, "per_day": 3, "per_event": 2,
        "group_bursts": true, "output": "Landscape1080p"
    }))
    .unwrap();
    assert_eq!((old.per_day, old.per_event), (Some(3), Some(2)));
    assert_eq!(old.selection_style, SelectionStyle::Balanced);
    assert!(!old.prefer_people);
    let mut updated = old;
    updated.selection_style = SelectionStyle::Variety;
    updated.prefer_people = true;
    let restored: ProjectSettings =
        serde_json::from_slice(&serde_json::to_vec(&updated).unwrap()).unwrap();
    assert_eq!(restored, updated);
}

#[test]
fn saved_undated_slots_follow_the_catalog_sequence_and_keep_dates_unknown() {
    let (_scratch, mut db) = fixture_database();
    let mut config = settings(3);
    config.group_bursts = false;
    config.selection_style = SelectionStyle::PhotoCount;
    let project = with_project(&mut db, config);
    let snapshot = CatalogSnapshot::new([(1, 10), (2, 22), (3, 2)].map(|(id, number)| {
        let mut row = item(id, id, None);
        row.folder = 1;
        row.sequence = Some((1, number));
        row
    }))
    .unwrap();
    let slots = transact(&mut db, |tx| {
        let plan = regenerate(tx, project.project, project.revision, &snapshot)?;
        saved_slots(tx, project.project, plan.revision, None, 10)
    })
    .unwrap();
    assert_eq!(
        slots
            .iter()
            .map(|s| s.selected.media_id)
            .collect::<Vec<_>>(),
        [3, 1, 2]
    );
    assert!(slots.iter().all(|s| s.capture.is_none()));
}

#[test]
fn review_gates_caps_duplicate_content_unavailable_and_changed_feature_versions() {
    let (_scratch, mut db) = fixture_database();
    let mut config = settings(1);
    config.per_month = Some(1);
    config.per_day = Some(1);
    config.per_event = Some(1);
    let project = with_project(&mut db, config);
    let mut rows = [
        item(1, 1, Some(capture(3, 1, 1000))),
        item(2, 1, Some(capture(3, 1, 2000))),
        item(3, 1, Some(capture(3, 2, 1000))),
        item(4, 1, Some(capture(3, 3, 1000))),
        item(5, 1, None),
    ];
    rows[1].content = rows[0].content;
    rows[2].available = false;
    rows[3].features.as_mut().unwrap().configuration_version += 1;
    let snapshot = CatalogSnapshot::new(rows.clone()).unwrap();
    let pinned = transact(&mut db, |tx| {
        apply_edits(
            tx,
            project.project,
            project.revision,
            &[
                media_edit(&rows[0], MediaEdit::Decision(Some(Decision::Pin))),
                media_edit(&rows[1], MediaEdit::Decision(Some(Decision::Include))),
                media_edit(&rows[2], MediaEdit::Decision(Some(Decision::Pin))),
                media_edit(&rows[3], MediaEdit::Decision(Some(Decision::Pin))),
                Edit::ExcludeContent {
                    evidence: rows[0].content.unwrap(),
                    exclude: true,
                },
            ],
            &snapshot,
        )
    })
    .unwrap();
    let plan = transact(&mut db, |tx| {
        regenerate(tx, project.project, pinned.revision, &snapshot)
    })
    .unwrap();
    assert_eq!(
        (
            plan.slot_count,
            plan.unavailable,
            plan.pending_features,
            plan.unresolved_dates
        ),
        (2, 1, 1, 1)
    );
    let notices = transact(&mut db, |tx| {
        review_page(tx, project.project, plan.revision, None, 500)
    })
    .unwrap();
    for expected in [
        NoticeKind::Unavailable,
        NoticeKind::IncompatibleFeatures,
        NoticeKind::ContentExcluded,
        NoticeKind::DuplicateContent,
        NoticeKind::BurstCap,
        NoticeKind::EventCap,
        NoticeKind::DayCap,
        NoticeKind::MonthCap,
        NoticeKind::TotalCap,
    ] {
        assert!(
            notices
                .iter()
                .any(|row| row.notice.kind == expected && row.notice.blocks_export),
            "{expected:?}"
        );
    }
    assert!(matches!(
        transact(&mut db, |tx| manifest_seed(
            tx,
            project.project,
            plan.revision
        )),
        Err(Error::NeedsReview)
    ));
}

#[test]
fn narrowed_period_keeps_pin_and_invalidates_current_manifest_until_review() {
    let (_scratch, mut db) = fixture_database();
    let project = with_project(&mut db, settings(2));
    let early = item(1, 1, Some(capture(3, 15, 1000)));
    let late = item(2, 1, Some(capture(11, 15, 1000)));
    let snapshot = CatalogSnapshot::new([early, late.clone()]).unwrap();
    let pinned = transact(&mut db, |tx| {
        apply_edits(
            tx,
            project.project,
            project.revision,
            &[media_edit(&late, MediaEdit::Decision(Some(Decision::Pin)))],
            &snapshot,
        )
    })
    .unwrap();
    let original = transact(&mut db, |tx| {
        regenerate(tx, project.project, pinned.revision, &snapshot)
    })
    .unwrap();
    assert_eq!(original.blocking_notices, 0);
    let mut spring = settings(2);
    spring.last = Some(day(6, 30));
    let narrowed = transact(&mut db, |tx| {
        update_settings(tx, project.project, original.revision, &spring)
    })
    .unwrap();
    assert!(matches!(
        transact(&mut db, |tx| manifest_seed(
            tx,
            project.project,
            narrowed.revision
        )),
        Err(Error::MissingPlan)
    ));
    let review = transact(&mut db, |tx| {
        regenerate(tx, project.project, narrowed.revision, &snapshot)
    })
    .unwrap();
    assert_eq!(review.blocking_notices, 1);
    assert_ne!(review.settings_sha256, original.settings_sha256);
    let current_slots = transact(&mut db, |tx| {
        saved_slots(tx, project.project, review.revision, None, 2)
    })
    .unwrap();
    assert!(
        current_slots
            .iter()
            .any(|slot| slot.selected == late.key && slot.reason == SlotReason::Pinned)
    );
    let notices = transact(&mut db, |tx| {
        review_page(tx, project.project, review.revision, None, 3)
    })
    .unwrap();
    assert_eq!(
        notices[0].notice,
        PlanNotice {
            target: late.key,
            kind: NoticeKind::OutsidePeriod,
            blocks_export: true
        }
    );
    assert!(matches!(
        transact(&mut db, |tx| manifest_seed(
            tx,
            project.project,
            review.revision
        )),
        Err(Error::NeedsReview)
    ));
    spring.name = "要確認のムービー".into();
    transact(&mut db, |tx| {
        let renamed = update_settings(tx, project.project, review.revision, &spring)?;
        let copied = review_page(tx, project.project, renamed.revision, None, 3)?;
        assert_eq!(copied, notices);
        assert!(matches!(
            manifest_seed(tx, project.project, renamed.revision),
            Err(Error::NeedsReview)
        ));
        Ok(())
    })
    .unwrap();
    assert_eq!(
        transact(&mut db, |tx| plan_header(
            tx,
            project.project,
            original.revision
        ))
        .unwrap(),
        original
    );
}

#[test]
fn retained_burst_members_allow_real_replacement_and_old_plan_survives_migration() {
    let (_scratch, mut db) = fixture_database();
    let project = with_project(&mut db, settings(1));
    let sharp = item(1, 1, Some(capture(1, 3, 1000)));
    let mut alternate = item(2, 1, Some(capture(1, 3, 2000)));
    alternate.features.as_mut().unwrap().quality.sharpness = 200;
    let snapshot = CatalogSnapshot::new([sharp.clone(), alternate.clone()]).unwrap();
    let old_plan = transact(&mut db, |tx| {
        regenerate(tx, project.project, project.revision, &snapshot)
    })
    .unwrap();
    db.execute_batch(
        "ALTER TABLE project_schema DROP COLUMN last_project_id;
         DROP INDEX project_slot_selected_asset;
         ALTER TABLE project_slots DROP COLUMN selected_media_id;
         ALTER TABLE project_slots DROP COLUMN selected_revision_id;
         DROP TABLE project_burst_members;
         UPDATE project_schema SET version=1",
    )
    .unwrap();
    transact(&mut db, migrate).unwrap();
    let old_slots = transact(&mut db, |tx| {
        saved_slots(tx, project.project, old_plan.revision, None, 1)
    })
    .unwrap();
    assert_eq!(old_slots[0].selected, sharp.key);
    let selected: (i64, i64) = db
        .query_row(
            "SELECT selected_media_id, selected_revision_id FROM project_slots
         WHERE project_id=?1 AND revision=?2 AND position=?3",
            (project.project.0, old_plan.revision.0, old_slots[0].slot),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(selected, (sharp.key.media_id, sharp.key.revision_id));
    assert!(
        transact(&mut db, |tx| burst_members_page(
            tx,
            project.project,
            old_plan.revision,
            sharp.key,
            None,
            8
        ))
        .unwrap()
        .is_empty()
    );

    let plan = transact(&mut db, |tx| {
        regenerate(tx, project.project, old_plan.revision, &snapshot)
    })
    .unwrap();
    let first = transact(&mut db, |tx| {
        burst_members_page(tx, project.project, plan.revision, sharp.key, None, 1)
    })
    .unwrap();
    let second = transact(&mut db, |tx| {
        burst_members_page(
            tx,
            project.project,
            plan.revision,
            sharp.key,
            Some(first[0].index),
            1,
        )
    })
    .unwrap();
    assert_eq!((first[0].asset, first[0].selected), (sharp.key, true));
    assert_eq!(
        (second[0].asset, second[0].source, second[0].selected),
        (alternate.key, alternate.key, false)
    );
    let mut renamed_settings = project.settings.clone();
    renamed_settings.name = "連写を残す".into();
    let renamed = transact(&mut db, |tx| {
        let state = update_settings(tx, project.project, plan.revision, &renamed_settings)?;
        let members = burst_members_page(tx, project.project, state.revision, sharp.key, None, 8)?;
        assert_eq!(members, [first[0].clone(), second[0].clone()]);
        Ok(state)
    })
    .unwrap();
    let changed = transact(&mut db, |tx| {
        apply_edits(
            tx,
            project.project,
            renamed.revision,
            &[
                media_edit(&sharp, MediaEdit::Decision(Some(Decision::Exclude))),
                media_edit(&alternate, MediaEdit::Decision(Some(Decision::Include))),
                media_edit(&alternate, MediaEdit::Order(Some(0))),
            ],
            &snapshot,
        )
    })
    .unwrap();
    let replaced = transact(&mut db, |tx| {
        regenerate(tx, project.project, changed.revision, &snapshot)
    })
    .unwrap();
    let manifest = transact(&mut db, |tx| {
        manifest_seed(tx, project.project, replaced.revision)
    })
    .unwrap();
    assert_eq!(
        (manifest.assets[0].selected, manifest.assets[0].reason),
        (alternate.key, SlotReason::Included)
    );
    let historic = transact(&mut db, |tx| {
        burst_members_page(tx, project.project, plan.revision, sharp.key, None, 8)
    })
    .unwrap();
    assert_eq!(historic.len(), 2);
}

#[test]
fn failed_batch_or_cancelled_outer_transaction_leaves_revision_and_edits_intact() {
    let (_scratch, mut db) = fixture_database();
    let project = with_project(&mut db, settings(2));
    let photo = item(1, 1, Some(capture(1, 15, 1000)));
    let snapshot = CatalogSnapshot::new([photo.clone()]).unwrap();
    transact(&mut db, |tx| {
        let bad_date = LocalCapture {
            day: day(2, 30),
            millis: 0,
            offset_minutes: None,
        };
        let result = apply_edits(
            tx,
            project.project,
            project.revision,
            &[
                media_edit(&photo, MediaEdit::Decision(Some(Decision::Pin))),
                media_edit(&photo, MediaEdit::Capture(Some(bad_date))),
            ],
            &snapshot,
        );
        assert!(matches!(result, Err(Error::InvalidEdit)));
        assert_eq!(current_project(tx, project.project)?, project);
        assert!(
            edits_at(tx, project.project, project.revision)?
                .media
                .is_empty()
        );
        Ok(())
    })
    .unwrap();
    let result: Result<(), Error> = transact(&mut db, |tx| {
        apply_edits(
            tx,
            project.project,
            project.revision,
            &[media_edit(&photo, MediaEdit::Decision(Some(Decision::Pin)))],
            &snapshot,
        )?;
        Err(Error::InvalidEdit)
    });
    assert!(matches!(result, Err(Error::InvalidEdit)));
    let current = transact(&mut db, |tx| current_project(tx, project.project)).unwrap();
    assert_eq!(current, project);
    let errors: i64 = db
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(errors, 0);
}

#[test]
fn two_writers_with_same_base_yield_one_success_and_one_stale_revision() {
    let (scratch, mut db) = fixture_database();
    let initial = with_project(&mut db, settings(2));
    let database = scratch.database();
    let gate = Barrier::new(2);
    let outcomes = std::thread::scope(|scope| {
        let compete = |target| {
            let mut other = connect(&database);
            gate.wait();
            transact(&mut other, |tx| {
                update_settings(tx, initial.project, initial.revision, &settings(target))
            })
        };
        let one = scope.spawn(move || compete(3));
        let two = scope.spawn(move || compete(4));
        [one.join().unwrap(), two.join().unwrap()]
    });
    assert_eq!(outcomes.iter().filter(|result| result.is_ok()).count(), 1);
    assert!(outcomes.iter().any(|result| matches!(
        result,
        Err(Error::ProjectChanged {
            current: Revision(2)
        })
    )));
    let winner = transact(&mut db, |tx| current_project(tx, initial.project)).unwrap();
    assert_eq!(winner.revision, Revision(2));
}

#[test]
fn split_of_a_replaced_member_becomes_a_blocking_review() {
    let (_scratch, mut db) = fixture_database();
    let project = with_project(&mut db, settings(2));
    let anchor = item(1, 1, Some(capture(1, 3, 1000)));
    let member = item(2, 1, Some(capture(1, 3, 2000)));
    let snapshot = CatalogSnapshot::new([anchor.clone(), member.clone()]).unwrap();
    let grouped = transact(&mut db, |tx| {
        regenerate(tx, project.project, project.revision, &snapshot)
    })
    .unwrap();
    let edited = transact(&mut db, |tx| {
        apply_edits(
            tx,
            project.project,
            grouped.revision,
            &[Edit::SplitBurst {
                anchor: anchor.key,
                member: member.key,
            }],
            &snapshot,
        )
    })
    .unwrap();
    let old = member.key;
    let mut replaced = member;
    replaced.key.revision_id += 1;
    let refreshed = CatalogSnapshot::new([anchor, replaced]).unwrap();
    let plan = transact(&mut db, |tx| {
        regenerate(tx, project.project, edited.revision, &refreshed)
    })
    .unwrap();
    let notifications = transact(&mut db, |tx| {
        review_page(tx, project.project, plan.revision, None, 4)
    })
    .unwrap();
    assert!(notifications.iter().any(|row| row.notice
        == PlanNotice {
            target: old,
            kind: NoticeKind::StaleRevision,
            blocks_export: true,
        }));
    assert!(matches!(
        transact(&mut db, |tx| manifest_seed(
            tx,
            project.project,
            plan.revision
        )),
        Err(Error::NeedsReview)
    ));
}

#[test]
fn video_editing_settings_captions_and_manifest_seed_persist_and_undo() {
    let (scratch, mut db) = fixture_database();
    let mut cfg = settings(2);
    cfg.photo_duration_ms = 1500;
    cfg.transition = TransitionKind::Crossfade;
    cfg.transition_duration_ms = 600;
    cfg.show_capture_date = true;
    cfg.opening_slide = Some(TitleSlide {
        title: "2026年 夏の思い出".into(),
        subtitle: "家族旅行の記録".into(),
        duration_ms: 3000,
        theme: SlideTheme::Warm,
    });
    cfg.ending_slide = Some(TitleSlide {
        title: "Thank you!".into(),
        subtitle: "".into(),
        duration_ms: 2500,
        theme: SlideTheme::Forest,
    });

    let project = with_project(&mut db, cfg.clone());
    assert_eq!(project.settings, cfg);

    // Invalid duration / slide / caption values must be rejected.
    let mut bad = cfg.clone();
    bad.photo_duration_ms = 400;
    assert!(matches!(
        transact(&mut db, |tx| update_settings(
            tx,
            project.project,
            project.revision,
            &bad
        )),
        Err(Error::InvalidSettings)
    ));
    bad.photo_duration_ms = 1250;
    assert!(matches!(
        transact(&mut db, |tx| update_settings(
            tx,
            project.project,
            project.revision,
            &bad
        )),
        Err(Error::InvalidSettings)
    ));
    bad.photo_duration_ms = 1500;
    bad.opening_slide = Some(TitleSlide {
        title: "   ".into(),
        subtitle: "".into(),
        duration_ms: 3000,
        theme: SlideTheme::Dark,
    });
    assert!(matches!(
        transact(&mut db, |tx| update_settings(
            tx,
            project.project,
            project.revision,
            &bad
        )),
        Err(Error::InvalidSettings)
    ));

    let photos = [
        item(1, 1, Some(capture(7, 19, 3_600_000))),
        item(2, 1, Some(capture(7, 20, 7_200_000))),
    ];
    let snapshot = CatalogSnapshot::new(photos.clone()).unwrap();

    // Empty caption rejected; valid caption applied, saved to slot & manifest, and undoable.
    assert!(matches!(
        transact(&mut db, |tx| apply_edits(
            tx,
            project.project,
            project.revision,
            &[media_edit(
                &photos[0],
                MediaEdit::Caption(Some("  ".into()))
            )],
            &snapshot,
        )),
        Err(Error::InvalidEdit)
    ));
    let captioned = transact(&mut db, |tx| {
        apply_edits(
            tx,
            project.project,
            project.revision,
            &[media_edit(
                &photos[0],
                MediaEdit::Caption(Some("はじめての海！".into())),
            )],
            &snapshot,
        )
    })
    .unwrap();
    let plan = transact(&mut db, |tx| {
        regenerate(tx, project.project, captioned.revision, &snapshot)
    })
    .unwrap();
    let slots = transact(&mut db, |tx| {
        saved_slots(tx, project.project, plan.revision, None, 10)
    })
    .unwrap();
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[0].caption.as_deref(), Some("はじめての海！"));
    assert_eq!(slots[0].manual.map(|m| m.caption_overridden), Some(true));
    assert_eq!(slots[1].caption, None);

    let seed = transact(&mut db, |tx| {
        manifest_seed(tx, project.project, plan.revision)
    })
    .unwrap();
    // opening 3.0s (90f) + 2 * 1.5s (90f) + ending 2.5s (75f) = 255f
    assert_eq!(seed.fps, 30);
    assert_eq!(seed.frames_per_asset, 45);
    assert_eq!(seed.frame_count, 255);
    assert_eq!(seed.photo_duration_ms, 1500);
    assert_eq!(seed.transition, TransitionKind::Crossfade);
    assert_eq!(seed.transition_duration_ms, 600);
    assert!(seed.show_capture_date);
    assert_eq!(seed.opening_slide, cfg.opening_slide);
    assert_eq!(seed.ending_slide, cfg.ending_slide);
    assert_eq!(seed.assets[0].caption.as_deref(), Some("はじめての海！"));
    assert_eq!(seed.assets[0].capture, photos[0].capture);

    // A name-only update must keep the frozen movie usable after reopening.
    cfg.name = "旅行の完成版".into();
    let renamed = transact(&mut db, |tx| {
        update_settings(tx, project.project, plan.revision, &cfg)
    })
    .unwrap();
    drop(db);
    let mut db = connect(&scratch.database());
    transact(&mut db, |tx| {
        let current = current_project(tx, project.project)?;
        assert_eq!(current.settings.name, cfg.name);
        let header = plan_header(tx, project.project, renamed.revision)?;
        assert_ne!(header.settings_sha256, plan.settings_sha256);
        assert_eq!(header.catalog_sha256, plan.catalog_sha256);
        assert_eq!(plan_header(tx, project.project, plan.revision)?, plan);
        let restored = saved_slots(tx, project.project, renamed.revision, None, 10)?;
        assert_eq!(restored, slots);
        let export = manifest_seed(tx, project.project, renamed.revision)?;
        assert_eq!(export.assets, seed.assets);
        assert_eq!(export.frame_count, seed.frame_count);
        Ok(())
    })
    .unwrap();

    // Undo still clears the caption after the rename.
    let undone = transact(&mut db, |tx| undo(tx, project.project, renamed.revision)).unwrap();
    let replanned = transact(&mut db, |tx| {
        regenerate(tx, project.project, undone.revision, &snapshot)
    })
    .unwrap();
    let cleared = transact(&mut db, |tx| {
        saved_slots(tx, project.project, replanned.revision, None, 10)
    })
    .unwrap();
    assert_eq!(cleared[0].caption, None);

    // Default settings keep compact JSON without new optional fields.
    let defaults = serde_json::to_value(settings(4)).unwrap();
    assert!(defaults.get("photo_duration_ms").is_none());
    assert!(defaults.get("transition").is_none());
    assert!(defaults.get("opening_slide").is_none());
    assert!(defaults.get("ending_slide").is_none());
    assert!(defaults.get("show_capture_date").is_none());
    assert!(defaults.get("chapters").is_none());
    assert_eq!(
        serde_json::from_value::<ProjectSettings>(defaults).unwrap(),
        settings(4)
    );
}

#[test]
fn chapter_dividers_follow_dates_edits_and_current_settings() {
    let (_scratch, mut db) = fixture_database();
    let mut cfg = settings(3);
    cfg.chapters = ChapterSettings {
        mode: ChapterMode::DayNumber,
        duration_ms: 1500,
        theme: SlideTheme::Warm,
    };
    let project = with_project(&mut db, cfg.clone());
    let photos = [
        item(1, 1, Some(capture(8, 12, 3_600_000))),
        item(2, 1, Some(capture(8, 12, 7_200_000))),
        item(3, 1, Some(capture(8, 13, 3_600_000))),
    ];
    let snapshot = CatalogSnapshot::new(photos.clone()).unwrap();
    let plan = transact(&mut db, |tx| {
        regenerate(tx, project.project, project.revision, &snapshot)
    })
    .unwrap();
    let slots = transact(&mut db, |tx| {
        saved_slots(tx, project.project, plan.revision, None, 10)
    })
    .unwrap();
    let titles = |slots: &[SavedSlot]| {
        slots
            .iter()
            .map(|slot| slot.chapter.as_ref().map(|c| c.title.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        titles(&slots),
        [Some("1日目".to_owned()), None, Some("2日目".to_owned())]
    );
    assert_eq!(
        slots.iter().map(|s| s.chapters_before).collect::<Vec<_>>(),
        [0, 1, 1]
    );
    assert_eq!(plan.chapter_count, 2);

    // Invalid marks are rejected; a custom divider on photo 2 and a hidden
    // automatic divider on photo 3 are saved, shown and undoable.
    assert!(matches!(
        transact(&mut db, |tx| apply_edits(
            tx,
            project.project,
            plan.revision,
            &[media_edit(
                &photos[1],
                MediaEdit::Chapter(Some(ChapterMark::Title {
                    title: " ".into(),
                    subtitle: String::new(),
                }))
            )],
            &snapshot,
        )),
        Err(Error::InvalidEdit)
    ));
    let edited = transact(&mut db, |tx| {
        apply_edits(
            tx,
            project.project,
            plan.revision,
            &[
                media_edit(
                    &photos[1],
                    MediaEdit::Chapter(Some(ChapterMark::Title {
                        title: "午後は海へ".into(),
                        subtitle: "葉山".into(),
                    })),
                ),
                media_edit(&photos[2], MediaEdit::Chapter(Some(ChapterMark::Hidden))),
            ],
            &snapshot,
        )
    })
    .unwrap();
    let plan = transact(&mut db, |tx| {
        regenerate(tx, project.project, edited.revision, &snapshot)
    })
    .unwrap();
    let slots = transact(&mut db, |tx| {
        saved_slots(tx, project.project, plan.revision, None, 10)
    })
    .unwrap();
    assert_eq!(
        titles(&slots),
        [
            Some("1日目".to_owned()),
            Some("午後は海へ".to_owned()),
            None
        ]
    );
    assert!(!slots[1].chapter.as_ref().unwrap().auto);
    assert_eq!(slots[2].manual.map(|m| m.chapter_overridden), Some(true));
    assert_eq!(slots[2].chapter_mark, Some(ChapterMark::Hidden));

    // The export seed resolves dividers against the current settings and
    // counts their frames: 3 * 1 s (90f) + 2 dividers * 1.5 s (90f).
    let seed = transact(&mut db, |tx| {
        manifest_seed(tx, project.project, plan.revision)
    })
    .unwrap();
    assert_eq!(seed.chapters, cfg.chapters);
    assert_eq!(seed.frame_count, 180);
    assert_eq!(
        seed.assets
            .iter()
            .map(|asset| asset.chapter.as_ref().map(|c| c.title.as_str()))
            .collect::<Vec<_>>(),
        [Some("1日目"), Some("午後は海へ"), None]
    );

    let undone = transact(&mut db, |tx| undo(tx, project.project, plan.revision)).unwrap();
    let plan = transact(&mut db, |tx| {
        regenerate(tx, project.project, undone.revision, &snapshot)
    })
    .unwrap();
    let slots = transact(&mut db, |tx| {
        saved_slots(tx, project.project, plan.revision, None, 10)
    })
    .unwrap();
    assert_eq!(
        titles(&slots),
        [Some("1日目".to_owned()), None, Some("2日目".to_owned())]
    );

    let mut bad = cfg.clone();
    bad.chapters.duration_ms = 500;
    assert!(matches!(
        transact(&mut db, |tx| update_settings(
            tx,
            project.project,
            plan.revision,
            &bad
        )),
        Err(Error::InvalidSettings)
    ));
}

#[test]
fn duplicate_and_delete_project_preserve_other_projects_and_clean_up_fk() {
    let (_scratch, mut db) = fixture_database();
    let original = with_project(&mut db, settings(4));
    let photos = [
        item(1, 1, Some(capture(5, 1, 1000))),
        item(2, 1, Some(capture(5, 2, 1000))),
    ];
    let snapshot = CatalogSnapshot::new(photos.clone()).unwrap();
    let edited = transact(&mut db, |tx| {
        apply_edits(
            tx,
            original.project,
            original.revision,
            &[media_edit(
                &photos[0],
                MediaEdit::Decision(Some(Decision::Pin)),
            )],
            &snapshot,
        )
    })
    .unwrap();
    let undone = transact(&mut db, |tx| undo(tx, original.project, edited.revision)).unwrap();
    let _plan = transact(&mut db, |tx| {
        regenerate(tx, original.project, undone.revision, &snapshot)
    })
    .unwrap();

    let copy = transact(&mut db, |tx| {
        duplicate_project(tx, original.project, Some("複製テスト"))
    })
    .unwrap();
    assert_ne!(copy.project, original.project);
    assert_eq!(copy.settings.name, "複製テスト");
    assert_eq!(copy.settings.target, original.settings.target);

    let list = transact(&mut db, |tx| project_page(tx, None, 10)).unwrap();
    assert_eq!(list.len(), 2);

    // Deleting a project with plans, slots, edits, and redo frames succeeds cleanly.
    transact(&mut db, |tx| delete_project(tx, original.project)).unwrap();
    assert!(matches!(
        transact(&mut db, |tx| current_project(tx, original.project)),
        Err(Error::MissingProject)
    ));
    let remaining = transact(&mut db, |tx| project_page(tx, None, 10)).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].project, copy.project);
}

#[test]
fn deleted_project_ids_stay_retired_across_reopen_and_duplication() {
    let (scratch, mut db) = fixture_database();
    let kept = with_project(&mut db, settings(4));
    let deleted = with_project(&mut db, settings(2));
    db.execute_batch(
        "ALTER TABLE project_schema DROP COLUMN last_project_id;
         UPDATE project_schema SET version=3",
    )
    .unwrap();
    transact(&mut db, migrate).unwrap();
    transact(&mut db, |tx| delete_project(tx, deleted.project)).unwrap();
    drop(db);

    let mut db = connect(&scratch.database());
    transact(&mut db, |tx| {
        migrate_with_project_id_floor(tx, || panic!("historical IDs were already migrated"))
    })
    .unwrap();
    let copy = transact(&mut db, |tx| duplicate_project(tx, kept.project, None)).unwrap();
    assert!(copy.project.0 > deleted.project.0);
    assert!(matches!(
        transact(&mut db, |tx| update_settings(
            tx,
            deleted.project,
            deleted.revision,
            &settings(99)
        )),
        Err(Error::MissingProject)
    ));
    assert_eq!(
        transact(&mut db, |tx| current_project(tx, copy.project)).unwrap(),
        copy
    );
}

#[test]
fn slot_presentation_overrides_and_new_settings_persist_with_undo() {
    let (_scratch, mut db) = fixture_database();
    let mut cfg = settings(2);
    cfg.photo_fit = PhotoFit::Fill;
    cfg.smart_crop = true;
    cfg.video_audio_mix = true;
    cfg.pair_portrait_photos = true;
    cfg.opening_slide = Some(TitleSlide {
        title: "旅の記録".into(),
        subtitle: "2026年".into(),
        duration_ms: 2000,
        theme: SlideTheme::PhotoBlur,
    });
    let created = with_project(&mut db, cfg);
    let a = item(1, 1, Some(capture(1, 5, 1_000)));
    let b = item(2, 1, Some(capture(1, 6, 1_000)));
    let snapshot = CatalogSnapshot::new([a.clone(), b.clone()]).unwrap();
    let base = transact(&mut db, |tx| {
        regenerate(tx, created.project, created.revision, &snapshot)
    })
    .unwrap();

    // Out-of-range duration and focus are rejected cleanly.
    assert!(matches!(
        transact(&mut db, |tx| {
            apply_edits(
                tx,
                created.project,
                base.revision,
                &[media_edit(&a, MediaEdit::DurationMs(Some(250)))],
                &snapshot,
            )
        }),
        Err(Error::InvalidEdit)
    ));
    assert!(matches!(
        transact(&mut db, |tx| {
            apply_edits(
                tx,
                created.project,
                base.revision,
                &[media_edit(
                    &a,
                    MediaEdit::Focus(Some(FocusPoint { x: 1001, y: 500 })),
                )],
                &snapshot,
            )
        }),
        Err(Error::InvalidEdit)
    ));

    let edited = transact(&mut db, |tx| {
        apply_edits(
            tx,
            created.project,
            base.revision,
            &[
                media_edit(&a, MediaEdit::DurationMs(Some(2500))),
                media_edit(&a, MediaEdit::Focus(Some(FocusPoint { x: 500, y: 250 }))),
                media_edit(&b, MediaEdit::VideoStartMs(Some(3000))),
                media_edit(&b, MediaEdit::VideoAudio(Some(true))),
            ],
            &snapshot,
        )
    })
    .unwrap();
    let planned = transact(&mut db, |tx| {
        regenerate(tx, created.project, edited.revision, &snapshot)
    })
    .unwrap();
    let slots = transact(&mut db, |tx| {
        saved_slots(tx, created.project, planned.revision, None, 10)
    })
    .unwrap();
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[0].duration_ms, Some(2500));
    assert_eq!(slots[0].focus, Some(FocusPoint { x: 500, y: 250 }));
    assert_eq!(slots[1].video_start_ms, Some(3000));
    assert_eq!(slots[1].video_audio, Some(true));

    let manifest = transact(&mut db, |tx| {
        manifest_seed(tx, created.project, planned.revision)
    })
    .unwrap();
    assert!(manifest.smart_crop && manifest.video_audio_mix && manifest.pair_portrait_photos);
    assert_eq!(
        manifest.opening_slide.as_ref().map(|s| s.theme),
        Some(SlideTheme::PhotoBlur)
    );
    // Opening (60) + slot 0 (2.5s = 75) + slot 1 (default 1.0s = 30) = 165 frames.
    assert_eq!(manifest.frame_count, 60 + 75 + 30);
    assert_eq!(manifest.assets[0].duration_ms, Some(2500));
    assert_eq!(
        manifest.assets[0].focus,
        Some(FocusPoint { x: 500, y: 250 })
    );
    assert_eq!(
        manifest.assets[0]
            .manual
            .as_ref()
            .map(|m| (m.duration_overridden, m.focus_overridden)),
        Some((true, true))
    );
    assert_eq!(manifest.assets[1].video_start_ms, Some(3000));
    assert_eq!(manifest.assets[1].video_audio, Some(true));

    // Undo clears all four edits; redo restores them.
    let undone = transact(&mut db, |tx| undo(tx, created.project, planned.revision)).unwrap();
    let after_undo = transact(&mut db, |tx| {
        regenerate(tx, created.project, undone.revision, &snapshot)
    })
    .unwrap();
    let undone_slots = transact(&mut db, |tx| {
        saved_slots(tx, created.project, after_undo.revision, None, 10)
    })
    .unwrap();
    assert!(
        undone_slots
            .iter()
            .all(|s| s.duration_ms.is_none() && s.focus.is_none() && s.video_audio.is_none())
    );

    let redone = transact(&mut db, |tx| redo(tx, created.project, after_undo.revision)).unwrap();
    let after_redo = transact(&mut db, |tx| {
        regenerate(tx, created.project, redone.revision, &snapshot)
    })
    .unwrap();
    let redone_slots = transact(&mut db, |tx| {
        saved_slots(tx, created.project, after_redo.revision, None, 10)
    })
    .unwrap();
    assert_eq!(redone_slots[0].duration_ms, Some(2500));
    assert_eq!(redone_slots[1].video_start_ms, Some(3000));
}

#[test]
fn duplicate_project_with_plan_and_aspect_ratio_copies_edits_slots_and_manifest() {
    let (_scratch, mut db) = fixture_database();
    let cfg = settings(2);
    let created = with_project(&mut db, cfg);
    let a = item(1, 1, Some(capture(7, 19, 1_000)));
    let b = item(2, 1, Some(capture(7, 20, 1_000)));
    let snapshot = CatalogSnapshot::new([a.clone(), b.clone()]).unwrap();
    let base = transact(&mut db, |tx| {
        regenerate(tx, created.project, created.revision, &snapshot)
    })
    .unwrap();
    let edited = transact(&mut db, |tx| {
        apply_edits(
            tx,
            created.project,
            base.revision,
            &[
                media_edit(&b, MediaEdit::Order(Some(0))),
                media_edit(&b, MediaEdit::Caption(Some("海辺の午後".into()))),
                media_edit(&b, MediaEdit::DurationMs(Some(2000))),
                media_edit(
                    &a,
                    MediaEdit::Chapter(Some(ChapterMark::Title {
                        title: "2日目".into(),
                        subtitle: "山へ".into(),
                    })),
                ),
            ],
            &snapshot,
        )
    })
    .unwrap();
    let planned = transact(&mut db, |tx| {
        regenerate(tx, created.project, edited.revision, &snapshot)
    })
    .unwrap();

    // Full duplication into 9:16 portrait carries edits, slots, and an export-ready plan.
    let portrait = transact(&mut db, |tx| {
        duplicate_project_with_options(
            tx,
            created.project,
            DuplicateOptions {
                name: None,
                include_plan: true,
                output: Some(OutputLayout::Portrait1080p),
            },
        )
    })
    .unwrap();
    assert_eq!(portrait.revision, Revision(1));
    assert!(portrait.can_undo);
    assert_eq!(portrait.settings.output, OutputLayout::Portrait1080p);
    assert_eq!(portrait.settings.name, "合成プロジェクト（縦長 9:16）");

    let copied_plan = transact(&mut db, |tx| {
        plan_header(tx, portrait.project, portrait.revision)
    })
    .unwrap();
    assert_eq!(copied_plan.output, OutputLayout::Portrait1080p);
    assert_eq!(copied_plan.slot_count, 2);

    let orig_slots = transact(&mut db, |tx| {
        saved_slots(tx, created.project, planned.revision, None, 10)
    })
    .unwrap();
    let copied_slots = transact(&mut db, |tx| {
        saved_slots(tx, portrait.project, portrait.revision, None, 10)
    })
    .unwrap();
    assert_eq!(copied_slots, orig_slots);
    assert_eq!(copied_slots[0].caption.as_deref(), Some("海辺の午後"));
    assert_eq!(copied_slots[0].duration_ms, Some(2000));

    let orig_edits = transact(&mut db, |tx| {
        edits_at(tx, created.project, planned.revision)
    })
    .unwrap();
    let copied_edits = transact(&mut db, |tx| {
        edits_at(tx, portrait.project, portrait.revision)
    })
    .unwrap();
    assert_eq!(copied_edits, orig_edits);

    let seed = transact(&mut db, |tx| {
        manifest_seed(tx, portrait.project, portrait.revision)
    })
    .unwrap();
    assert_eq!(seed.output, OutputLayout::Portrait1080p);
    assert_eq!(seed.assets.len(), 2);
    assert_eq!(seed.assets[0].caption.as_deref(), Some("海辺の午後"));

    // Settings-only duplication still omits edits and saved plan.
    let settings_only = transact(&mut db, |tx| {
        duplicate_project_with_options(
            tx,
            created.project,
            DuplicateOptions {
                name: Some("設定のみ"),
                include_plan: false,
                output: Some(OutputLayout::Square1080p),
            },
        )
    })
    .unwrap();
    assert!(!settings_only.can_undo);
    assert_eq!(settings_only.settings.output, OutputLayout::Square1080p);
    assert!(matches!(
        transact(&mut db, |tx| {
            plan_header(tx, settings_only.project, settings_only.revision)
        }),
        Err(Error::MissingPlan)
    ));

    // Deleting the duplicated project leaves the original intact.
    transact(&mut db, |tx| delete_project(tx, portrait.project)).unwrap();
    assert_eq!(
        transact(&mut db, |tx| {
            saved_slots(tx, created.project, planned.revision, None, 10)
        })
        .unwrap(),
        orig_slots
    );
}
