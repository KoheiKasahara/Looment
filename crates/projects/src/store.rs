use rusqlite::{OptionalExtension, Transaction, params};
use serde::de::DeserializeOwned;

use crate::{
    AssetKey, BurstMember, Error, MANIFEST_SEED_VERSION, ManifestAsset, ManifestSeed, PAGE_LIMIT,
    PagedNotice, PlanHeader, PlanNotice, ProjectId, ProjectSettings, ProjectState, Revision,
    RevisionKind, SavedSlot, VIDEO_FPS, duration_ms_to_frames, resolve_chapters,
};

const SCHEMA_VERSION: i64 = 4;

pub fn migrate(tx: &Transaction<'_>) -> Result<(), Error> {
    migrate_with_project_id_floor(tx, || Ok(0))
}

/// Read the largest ID still referenced by the caller when initializing the
/// allocator. Subsequent opens use the durable value without reading old jobs.
pub fn migrate_with_project_id_floor(
    tx: &Transaction<'_>,
    historical_max: impl FnOnce() -> rusqlite::Result<i64>,
) -> Result<(), Error> {
    let foreign_keys: bool = tx.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
    if !foreign_keys {
        return Err(Error::ForeignKeysRequired);
    }
    atomic(tx, || {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS project_schema (
            singleton INTEGER PRIMARY KEY CHECK (singleton = 1), version INTEGER NOT NULL
        ) STRICT",
        )?;
        let version: Option<i64> = tx
            .query_row(
                "SELECT version FROM project_schema WHERE singleton = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let version = match version {
            None => {
                tx.execute_batch(include_str!("schema.sql"))?;
                tx.execute(
                    "INSERT INTO project_schema(singleton, version) VALUES (1, ?1)",
                    [1],
                )?;
                1
            }
            Some(version @ 1..=3) => version,
            Some(SCHEMA_VERSION) => return Ok(()),
            Some(version) => return Err(Error::UnsupportedSchema(version)),
        };
        if version == 1 {
            tx.execute_batch(include_str!("schema_v2.sql"))?;
        }
        if version <= 2 {
            tx.execute_batch(include_str!("schema_v3.sql"))?;
        }
        tx.execute_batch(
            "ALTER TABLE project_schema ADD COLUMN last_project_id INTEGER NOT NULL
             DEFAULT 0 CHECK (last_project_id >= 0)",
        )?;
        tx.execute(
            "UPDATE project_schema SET version = ?1,
             last_project_id = max(?2, coalesce((SELECT max(id) FROM project_roots), 0))
             WHERE singleton = 1",
            [SCHEMA_VERSION, historical_max()?],
        )?;
        Ok(())
    })
}

pub(crate) fn atomic<T>(
    tx: &Transaction<'_>,
    action: impl FnOnce() -> Result<T, Error>,
) -> Result<T, Error> {
    tx.execute_batch("SAVEPOINT looment_project_operation")?;
    match action() {
        Ok(value) => {
            tx.execute_batch("RELEASE looment_project_operation")?;
            Ok(value)
        }
        Err(error) => {
            tx.execute_batch(
                "ROLLBACK TO looment_project_operation; RELEASE looment_project_operation",
            )?;
            Err(error)
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Heads {
    pub edit: Option<Revision>,
    pub redo: Option<Revision>,
}

pub(crate) struct Version {
    pub state: ProjectState,
    pub heads: Heads,
}

pub fn create_project(
    tx: &Transaction<'_>,
    settings: &ProjectSettings,
) -> Result<ProjectState, Error> {
    settings.to_engine()?;
    atomic(tx, || {
        let project = ProjectId(tx.query_row(
            "UPDATE project_schema SET last_project_id = last_project_id + 1
             WHERE singleton = 1 RETURNING last_project_id",
            [],
            |row| row.get(0),
        )?);
        tx.execute(
            "INSERT INTO project_roots(id, current_revision) VALUES (?1, 1)",
            [project.0],
        )?;
        append_version(
            tx,
            project,
            Revision(1),
            settings,
            Heads::default(),
            RevisionKind::Created,
        )
    })
}

pub fn update_settings(
    tx: &Transaction<'_>,
    project: ProjectId,
    expected: Revision,
    settings: &ProjectSettings,
) -> Result<ProjectState, Error> {
    settings.to_engine()?;
    mutate(tx, project, expected, |version, next| {
        let mut previous = version.state.settings;
        let name_changed = previous.name != settings.name;
        previous.name.clone_from(&settings.name);
        let state = append_version(
            tx,
            project,
            next,
            settings,
            version.heads,
            RevisionKind::Settings,
        )?;
        if name_changed && previous == *settings {
            carry_renamed_plan(tx, project, expected, next, settings)?;
        }
        Ok(state)
    })
}

fn carry_renamed_plan(
    tx: &Transaction<'_>,
    project: ProjectId,
    previous: Revision,
    next: Revision,
    settings: &ProjectSettings,
) -> Result<(), Error> {
    let mut header = match plan_header(tx, project, previous) {
        Ok(header) => header,
        Err(Error::MissingPlan) => return Ok(()),
        Err(error) => return Err(error),
    };
    header.revision = next;
    header.settings_sha256 = settings.digest(header.hash_gate)?;
    save_plan_header(tx, &header)?;
    let revisions = params![project.0, next.0, previous.0];
    tx.execute(
        "INSERT INTO project_slots(project_id, revision, position, slot)
         SELECT project_id, ?2, position, slot FROM project_slots WHERE project_id=?1 AND revision=?3",
        revisions,
    )?;
    tx.execute(
        "INSERT INTO project_notices(project_id, revision, position, notice)
         SELECT project_id, ?2, position, notice FROM project_notices WHERE project_id=?1 AND revision=?3",
        revisions,
    )?;
    tx.execute(
        "INSERT INTO project_burst_members(project_id, revision, anchor_media, anchor_revision, position, member)
         SELECT project_id, ?2, anchor_media, anchor_revision, position, member
         FROM project_burst_members WHERE project_id=?1 AND revision=?3",
        revisions,
    )?;
    Ok(())
}

#[derive(Clone, Debug, Default)]
pub struct DuplicateOptions<'a> {
    pub name: Option<&'a str>,
    pub include_plan: bool,
    pub output: Option<crate::OutputLayout>,
}

pub fn duplicate_project(
    tx: &Transaction<'_>,
    source: ProjectId,
    name: Option<&str>,
) -> Result<ProjectState, Error> {
    duplicate_project_with_options(
        tx,
        source,
        DuplicateOptions {
            name,
            include_plan: false,
            output: None,
        },
    )
}

pub fn duplicate_project_with_options(
    tx: &Transaction<'_>,
    source: ProjectId,
    options: DuplicateOptions<'_>,
) -> Result<ProjectState, Error> {
    let source_rev = current_revision(tx, source)?;
    let source_version = read_version(tx, source, source_rev)?;
    let mut settings = source_version.state.settings.clone();
    if let Some(output) = options.output {
        settings.output = output;
    }
    settings.name = match options.name {
        Some(custom) if !custom.trim().is_empty() => custom.trim().to_string(),
        _ => match options.output {
            Some(output) if output != source_version.state.settings.output => {
                let suffix = match output {
                    crate::OutputLayout::Landscape1080p => "横長 16:9",
                    crate::OutputLayout::Portrait1080p => "縦長 9:16",
                    crate::OutputLayout::Square1080p => "正方形 1:1",
                };
                format!("{}（{suffix}）", settings.name)
            }
            _ => format!("{} のコピー", settings.name),
        },
    };
    settings.to_engine()?;
    if !options.include_plan {
        return create_project(tx, &settings);
    }
    let operations =
        crate::edits::snapshot_active_operations(tx, source, source_version.heads.edit)?;
    let source_plan = match plan_header(tx, source, source_rev) {
        Ok(header) => Some(header),
        Err(Error::MissingPlan) => None,
        Err(error) => return Err(error),
    };
    atomic(tx, || {
        let target = ProjectId(tx.query_row(
            "UPDATE project_schema SET last_project_id = last_project_id + 1
             WHERE singleton = 1 RETURNING last_project_id",
            [],
            |row| row.get(0),
        )?);
        tx.execute(
            "INSERT INTO project_roots(id, current_revision) VALUES (?1, 1)",
            [target.0],
        )?;
        let heads = if let Some(ops) = &operations {
            tx.execute(
                "INSERT INTO project_edit_batches(project_id, revision, parent_edit, operations)
                 VALUES (?1, 1, NULL, ?2)",
                params![target.0, ops],
            )?;
            Heads {
                edit: Some(Revision(1)),
                redo: None,
            }
        } else {
            Heads::default()
        };
        let state = append_version(
            tx,
            target,
            Revision(1),
            &settings,
            heads,
            RevisionKind::Created,
        )?;
        if let Some(mut header) = source_plan {
            header.project = target;
            header.revision = Revision(1);
            header.output = settings.output;
            header.settings_sha256 = settings.digest(header.hash_gate)?;
            save_plan_header(tx, &header)?;
            let copy_params = params![target.0, source.0, source_rev.0];
            tx.execute(
                "INSERT INTO project_slots(project_id, revision, position, slot)
                 SELECT ?1, 1, position, slot FROM project_slots WHERE project_id=?2 AND revision=?3",
                copy_params,
            )?;
            tx.execute(
                "INSERT INTO project_notices(project_id, revision, position, notice)
                 SELECT ?1, 1, position, notice FROM project_notices WHERE project_id=?2 AND revision=?3",
                copy_params,
            )?;
            tx.execute(
                "INSERT INTO project_burst_members(project_id, revision, anchor_media, anchor_revision, position, member)
                 SELECT ?1, 1, anchor_media, anchor_revision, position, member
                 FROM project_burst_members WHERE project_id=?2 AND revision=?3",
                copy_params,
            )?;
        }
        Ok(state)
    })
}

pub fn delete_project(tx: &Transaction<'_>, project: ProjectId) -> Result<(), Error> {
    atomic(tx, || {
        let _ = current_revision(tx, project)?;
        tx.execute(
            "DELETE FROM project_burst_members WHERE project_id = ?1",
            [project.0],
        )?;
        tx.execute(
            "DELETE FROM project_notices WHERE project_id = ?1",
            [project.0],
        )?;
        tx.execute(
            "DELETE FROM project_slots WHERE project_id = ?1",
            [project.0],
        )?;
        tx.execute(
            "DELETE FROM project_plans WHERE project_id = ?1",
            [project.0],
        )?;
        tx.execute(
            "UPDATE project_revisions SET edit_head = NULL, redo_head = NULL WHERE project_id = ?1",
            [project.0],
        )?;
        tx.execute(
            "UPDATE project_redo_frames SET next_frame = NULL WHERE project_id = ?1",
            [project.0],
        )?;
        tx.execute(
            "DELETE FROM project_redo_frames WHERE project_id = ?1",
            [project.0],
        )?;
        tx.execute(
            "UPDATE project_edit_batches SET parent_edit = NULL WHERE project_id = ?1",
            [project.0],
        )?;
        tx.execute(
            "DELETE FROM project_edit_batches WHERE project_id = ?1",
            [project.0],
        )?;
        tx.execute(
            "DELETE FROM project_revisions WHERE project_id = ?1",
            [project.0],
        )?;
        tx.execute("DELETE FROM project_roots WHERE id = ?1", [project.0])?;
        Ok(())
    })
}

pub(crate) fn mutate<T>(
    tx: &Transaction<'_>,
    project: ProjectId,
    expected: Revision,
    action: impl FnOnce(Version, Revision) -> Result<T, Error>,
) -> Result<T, Error> {
    atomic(tx, || {
        // The first statement claims the writer and compares the base, before
        // replaying edits. The outer protected transaction controls commit.
        let matched = tx.execute(
            "UPDATE project_roots SET current_revision = current_revision WHERE id = ?1 AND current_revision = ?2",
            params![project.0, expected.0],
        )?;
        if matched == 0 {
            return Err(Error::ProjectChanged {
                current: current_revision(tx, project)?,
            });
        }
        let version = read_version(tx, project, expected)?;
        let next = Revision(expected.0.checked_add(1).ok_or(Error::RevisionExhausted)?);
        let result = action(version, next)?;
        tx.execute(
            "UPDATE project_roots SET current_revision = ?2 WHERE id = ?1",
            params![project.0, next.0],
        )?;
        Ok(result)
    })
}

pub(crate) fn append_version(
    tx: &Transaction<'_>,
    project: ProjectId,
    revision: Revision,
    settings: &ProjectSettings,
    heads: Heads,
    kind: RevisionKind,
) -> Result<ProjectState, Error> {
    tx.execute(
        "INSERT INTO project_revisions(project_id, revision, kind, settings, edit_head, redo_head)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            project.0,
            revision.0,
            serde_json::to_string(&kind)?,
            serde_json::to_vec(settings)?,
            heads.edit.map(|head| head.0),
            heads.redo.map(|head| head.0)
        ],
    )?;
    Ok(ProjectState {
        project,
        revision,
        kind,
        settings: settings.clone(),
        can_undo: heads.edit.is_some(),
        can_redo: heads.redo.is_some(),
    })
}

pub fn project_page(
    tx: &Transaction<'_>,
    after: Option<ProjectId>,
    limit: u32,
) -> Result<Vec<ProjectState>, Error> {
    page_size(limit)?;
    let mut query = tx.prepare(
        "SELECT id, current_revision FROM project_roots WHERE id > ?1 ORDER BY id LIMIT ?2",
    )?;
    let mut rows = query.query(params![after.map_or(0, |id| id.0), limit])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let project = ProjectId(row.get(0)?);
        let revision = Revision(row.get(1)?);
        result.push(get_revision(tx, project, revision)?);
    }
    Ok(result)
}

pub fn current_project(tx: &Transaction<'_>, project: ProjectId) -> Result<ProjectState, Error> {
    get_revision(tx, project, current_revision(tx, project)?)
}

pub fn get_revision(
    tx: &Transaction<'_>,
    project: ProjectId,
    revision: Revision,
) -> Result<ProjectState, Error> {
    Ok(read_version(tx, project, revision)?.state)
}

pub(crate) fn current_revision(
    tx: &Transaction<'_>,
    project: ProjectId,
) -> Result<Revision, Error> {
    tx.query_row(
        "SELECT current_revision FROM project_roots WHERE id = ?1",
        [project.0],
        |row| Ok(Revision(row.get(0)?)),
    )
    .optional()?
    .ok_or(Error::MissingProject)
}

pub(crate) fn read_version(
    tx: &Transaction<'_>,
    project: ProjectId,
    revision: Revision,
) -> Result<Version, Error> {
    let (kind, settings, edit, redo): (String, Vec<u8>, Option<i64>, Option<i64>) = tx
        .query_row(
            "SELECT kind, settings, edit_head, redo_head FROM project_revisions WHERE project_id = ?1 AND revision = ?2",
            params![project.0, revision.0], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?.ok_or(Error::MissingProject)?;
    Ok(Version {
        state: ProjectState {
            project,
            revision,
            kind: serde_json::from_str(&kind)?,
            settings: serde_json::from_slice(&settings)?,
            can_undo: edit.is_some(),
            can_redo: redo.is_some(),
        },
        heads: Heads {
            edit: edit.map(Revision),
            redo: redo.map(Revision),
        },
    })
}

fn save_plan_header(tx: &Transaction<'_>, header: &PlanHeader) -> Result<(), Error> {
    tx.execute(
        "INSERT INTO project_plans(project_id, revision, header) VALUES (?1, ?2, ?3)",
        params![
            header.project.0,
            header.revision.0,
            serde_json::to_vec(header)?
        ],
    )?;
    Ok(())
}

pub(crate) fn save_plan(
    tx: &Transaction<'_>,
    header: &PlanHeader,
    slots: &[SavedSlot],
    notices: &[PlanNotice],
) -> Result<(), Error> {
    save_plan_header(tx, header)?;
    let mut statement = tx.prepare(
        "INSERT INTO project_slots(project_id, revision, position, slot) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for slot in slots {
        statement.execute(params![
            header.project.0,
            header.revision.0,
            slot.slot,
            serde_json::to_vec(slot)?
        ])?;
    }
    let mut statement = tx.prepare(
        "INSERT INTO project_notices(project_id, revision, position, notice) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for (position, notice) in notices.iter().enumerate() {
        statement.execute(params![
            header.project.0,
            header.revision.0,
            position as u32,
            serde_json::to_vec(notice)?
        ])?;
    }
    Ok(())
}

pub fn plan_header(
    tx: &Transaction<'_>,
    project: ProjectId,
    revision: Revision,
) -> Result<PlanHeader, Error> {
    let value: Vec<u8> = tx
        .query_row(
            "SELECT header FROM project_plans WHERE project_id = ?1 AND revision = ?2",
            params![project.0, revision.0],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(Error::MissingPlan)?;
    let header: PlanHeader = serde_json::from_slice(&value)?;
    if header.project != project || header.revision != revision {
        return Err(Error::CorruptData);
    }
    Ok(header)
}

pub fn saved_slots(
    tx: &Transaction<'_>,
    project: ProjectId,
    revision: Revision,
    after: Option<u32>,
    limit: u32,
) -> Result<Vec<SavedSlot>, Error> {
    plan_header(tx, project, revision)?;
    let rows = records(
        tx,
        project,
        revision,
        after,
        limit,
        "SELECT position, slot FROM project_slots WHERE project_id = ?1 AND revision = ?2
         AND position > ?3 ORDER BY position LIMIT ?4",
    )?;
    rows.into_iter()
        .map(|(position, slot): (u32, SavedSlot)| {
            if position != slot.slot {
                return Err(Error::CorruptData);
            }
            Ok(slot)
        })
        .collect()
}

pub fn review_page(
    tx: &Transaction<'_>,
    project: ProjectId,
    revision: Revision,
    after: Option<u32>,
    limit: u32,
) -> Result<Vec<PagedNotice>, Error> {
    plan_header(tx, project, revision)?;
    records(
        tx,
        project,
        revision,
        after,
        limit,
        "SELECT position, notice FROM project_notices WHERE project_id = ?1 AND revision = ?2
         AND position > ?3 ORDER BY position LIMIT ?4",
    )
    .map(|rows| {
        rows.into_iter()
            .map(|(index, notice)| PagedNotice { index, notice })
            .collect()
    })
}

fn records<T: DeserializeOwned>(
    tx: &Transaction<'_>,
    project: ProjectId,
    revision: Revision,
    after: Option<u32>,
    limit: u32,
    sql: &'static str,
) -> Result<Vec<(u32, T)>, Error> {
    page_size(limit)?;
    let mut statement = tx.prepare(sql)?;
    let mut rows = statement.query(params![
        project.0,
        revision.0,
        after.map_or(-1, i64::from),
        limit
    ])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let data: Vec<u8> = row.get(1)?;
        result.push((row.get(0)?, serde_json::from_slice(&data)?));
    }
    Ok(result)
}

fn page_size(limit: u32) -> Result<(), Error> {
    if (1..=PAGE_LIMIT).contains(&limit) {
        Ok(())
    } else {
        Err(Error::InvalidPage)
    }
}

pub(crate) fn save_burst_members(
    tx: &Transaction<'_>,
    project: ProjectId,
    revision: Revision,
    rows: impl IntoIterator<Item = (AssetKey, BurstMember)>,
) -> Result<(), Error> {
    let mut statement = tx.prepare(
        "INSERT INTO project_burst_members(project_id,revision,anchor_media,anchor_revision,position,member)
         VALUES (?1,?2,?3,?4,?5,?6)",
    )?;
    for (anchor, member) in rows {
        statement.execute(params![
            project.0,
            revision.0,
            anchor.media_id,
            anchor.revision_id,
            member.index,
            serde_json::to_vec(&member)?
        ])?;
    }
    Ok(())
}

/// Pages only the members fixed at plan creation. Pre-v2 plans require reselection.
pub fn burst_members_page(
    tx: &Transaction<'_>,
    project: ProjectId,
    revision: Revision,
    anchor: AssetKey,
    after: Option<u32>,
    limit: u32,
) -> Result<Vec<BurstMember>, Error> {
    page_size(limit)?;
    plan_header(tx, project, revision)?;
    let mut statement = tx.prepare(
        "SELECT position,member FROM project_burst_members
         WHERE project_id=?1 AND revision=?2 AND anchor_media=?3 AND anchor_revision=?4
           AND position>?5 ORDER BY position LIMIT ?6",
    )?;
    let mut rows = statement.query(params![
        project.0,
        revision.0,
        anchor.media_id,
        anchor.revision_id,
        after.map_or(-1, i64::from),
        limit
    ])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let position: u32 = row.get(0)?;
        let bytes: Vec<u8> = row.get(1)?;
        let member: BurstMember = serde_json::from_slice(&bytes)?;
        if member.index != position {
            return Err(Error::CorruptData);
        }
        result.push(member);
    }
    Ok(result)
}

pub(crate) fn can_split_burst(
    tx: &Transaction<'_>,
    project: ProjectId,
    revision: Revision,
    anchor: AssetKey,
    member: AssetKey,
) -> Result<bool, Error> {
    Ok(tx.query_row(
        "SELECT
          EXISTS(SELECT 1 FROM project_burst_members
            WHERE project_id=?1 AND revision=?2 AND anchor_media=?3 AND anchor_revision=?4 AND position>0)
          AND EXISTS(SELECT 1 FROM project_burst_members
            WHERE project_id=?1 AND revision=?2 AND anchor_media=?3 AND anchor_revision=?4
            AND json_extract(CAST(member AS TEXT),'$.asset.media_id')=?5
            AND json_extract(CAST(member AS TEXT),'$.asset.revision_id')=?6)",
        params![project.0, revision.0, anchor.media_id, anchor.revision_id,
            member.media_id, member.revision_id],
        |row| row.get(0),
    )?)
}

pub fn manifest_seed(
    tx: &Transaction<'_>,
    project: ProjectId,
    expected: Revision,
) -> Result<ManifestSeed, Error> {
    let current = current_revision(tx, project)?;
    if current != expected {
        return Err(Error::ProjectChanged { current });
    }
    let version = read_version(tx, project, current)?;
    let settings = version.state.settings;
    let plan = plan_header(tx, project, current)?;
    if plan.blocking_notices > 0 {
        return Err(Error::NeedsReview);
    }
    if plan.slot_count == 0 {
        return Err(Error::EmptyPlan);
    }
    let mut assets = Vec::new();
    let mut marks = Vec::new();
    while (assets.len() as u64) < u64::from(plan.slot_count) {
        let after = assets.last().map(|asset: &ManifestAsset| asset.slot);
        let slots = saved_slots(tx, project, current, after, PAGE_LIMIT)?;
        if slots.is_empty() {
            return Err(Error::CorruptData);
        }
        for slot in slots {
            if slot.slot as usize != assets.len() || slot.slot >= plan.slot_count {
                return Err(Error::CorruptData);
            }
            assets.push(ManifestAsset {
                slot: slot.slot,
                selected: slot.selected,
                source: slot.source,
                content: slot.content,
                reason: slot.reason,
                manual: slot.manual,
                capture: slot.capture,
                caption: slot.caption,
                chapter: None,
                duration_ms: slot.duration_ms,
                focus: slot.focus,
                video_start_ms: slot.video_start_ms,
                video_audio: slot.video_audio,
            });
            marks.push(slot.chapter_mark);
        }
    }
    // Resolve against the current settings so the export always matches them.
    let items: Vec<_> = assets
        .iter()
        .zip(&marks)
        .map(|(asset, mark)| (asset.capture.map(|c| c.day), mark.as_ref()))
        .collect();
    let chapters = resolve_chapters(settings.chapters.mode, &items);
    for (asset, chapter) in assets.iter_mut().zip(chapters) {
        asset.chapter = chapter;
    }
    let chapter_frames = assets
        .iter()
        .filter(|asset| asset.chapter.is_some())
        .count() as u64
        * duration_ms_to_frames(settings.chapters.duration_ms);
    let frames_per_asset = u16::try_from(duration_ms_to_frames(settings.photo_duration_ms))
        .map_err(|_| Error::CorruptData)?;
    let opening_frames = settings
        .opening_slide
        .as_ref()
        .map_or(0, |slide| duration_ms_to_frames(slide.duration_ms));
    let ending_frames = settings
        .ending_slide
        .as_ref()
        .map_or(0, |slide| duration_ms_to_frames(slide.duration_ms));
    let photo_frames: u64 = assets
        .iter()
        .map(|asset| duration_ms_to_frames(asset.duration_ms.unwrap_or(settings.photo_duration_ms)))
        .sum();
    let frame_count = opening_frames + photo_frames + chapter_frames + ending_frames;
    Ok(ManifestSeed {
        schema_version: MANIFEST_SEED_VERSION,
        project,
        project_revision: current,
        selection_revision: plan.revision,
        settings_sha256: plan.settings_sha256,
        catalog_sha256: plan.catalog_sha256,
        versions: plan.versions,
        hash_gate: plan.hash_gate,
        output: plan.output,
        fps: VIDEO_FPS,
        frames_per_asset,
        frame_count,
        photo_duration_ms: settings.photo_duration_ms,
        transition: settings.transition,
        transition_duration_ms: settings.transition_duration_ms,
        show_capture_date: settings.show_capture_date,
        opening_slide: settings.opening_slide,
        ending_slide: settings.ending_slide,
        photo_fit: settings.photo_fit,
        motion: settings.motion,
        chapters: settings.chapters,
        beat_sync: settings.beat_sync,
        export_quality: settings.export_quality,
        smart_crop: settings.smart_crop,
        video_audio_mix: settings.video_audio_mix,
        pair_portrait_photos: settings.pair_portrait_photos,
        assets,
    })
}
