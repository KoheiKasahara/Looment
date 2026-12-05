use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};

use crate::store::{Heads, append_version, can_split_burst, mutate, read_version};
use crate::{
    ActiveEdits, ActiveMediaEdit, AssetKey, CatalogItem, CatalogSnapshot, ContentEvidence,
    DURATION_STEP_MS, Decision, Edit, Error, MAX_CAPTION_CHARS, MAX_PHOTO_DURATION_MS,
    MAX_VIDEO_START_MS, MIN_PHOTO_DURATION_MS, MediaEdit, ProjectId, ProjectState, Revision,
    RevisionKind,
};

#[derive(Clone, Deserialize, Serialize)]
struct RecordedEdit {
    edit: Edit,
    evidence: Option<ContentEvidence>,
}

#[derive(Default)]
struct EditState {
    media: BTreeMap<i64, ActiveMediaEdit>,
    excluded_content: BTreeSet<ContentEvidence>,
}

impl EditState {
    fn apply(&mut self, record: RecordedEdit) -> Result<(), Error> {
        match record.edit {
            Edit::ExcludeContent { evidence, exclude } => {
                if exclude {
                    self.excluded_content.insert(evidence);
                } else {
                    self.excluded_content.remove(&evidence);
                }
            }
            Edit::Media { base, change } => {
                if change == MediaEdit::Clear {
                    let current = self.media.get(&base.media_id).ok_or(Error::InvalidEdit)?;
                    if current.base != base {
                        return Err(Error::StaleEdit { base: current.base });
                    }
                    self.media.remove(&base.media_id);
                    return Ok(());
                }
                let current = self.media_entry(base, record.evidence)?;
                match change {
                    MediaEdit::Decision(decision) => current.decision = decision,
                    MediaEdit::Order(position) => current.order = position,
                    MediaEdit::Capture(capture) => current.capture = capture,
                    MediaEdit::Event(event) => current.event = event,
                    MediaEdit::Caption(caption) => current.caption = caption,
                    MediaEdit::Chapter(chapter) => current.chapter = chapter,
                    MediaEdit::DurationMs(duration_ms) => current.duration_ms = duration_ms,
                    MediaEdit::Focus(focus) => current.focus = focus,
                    MediaEdit::VideoStartMs(start_ms) => current.video_start_ms = start_ms,
                    MediaEdit::VideoAudio(audio) => current.video_audio = audio,
                    MediaEdit::Clear => unreachable!("clear handled above"),
                }
                if current.decision.is_none()
                    && current.order.is_none()
                    && current.capture.is_none()
                    && current.event.is_none()
                    && current.caption.is_none()
                    && current.chapter.is_none()
                    && current.duration_ms.is_none()
                    && current.focus.is_none()
                    && current.video_start_ms.is_none()
                    && current.video_audio.is_none()
                    && !current.burst_separated
                {
                    self.media.remove(&base.media_id);
                }
            }
            Edit::SplitBurst { member, .. } => {
                self.media_entry(member, record.evidence)?.burst_separated = true;
            }
        }
        Ok(())
    }

    fn media_entry(
        &mut self,
        base: AssetKey,
        evidence: Option<ContentEvidence>,
    ) -> Result<&mut ActiveMediaEdit, Error> {
        let current = self.media.entry(base.media_id).or_insert(ActiveMediaEdit {
            base,
            evidence,
            decision: None,
            order: None,
            capture: None,
            event: None,
            burst_separated: false,
            caption: None,
            chapter: None,
            duration_ms: None,
            focus: None,
            video_start_ms: None,
            video_audio: None,
        });
        if current.base != base {
            return Err(Error::StaleEdit { base: current.base });
        }
        if current.evidence.is_some() && current.evidence != evidence {
            return Err(Error::StaleEdit { base });
        }
        current.evidence = evidence;
        Ok(current)
    }

    fn visible(self) -> ActiveEdits {
        ActiveEdits {
            media: self.media.into_values().collect(),
            excluded_content: self.excluded_content.into_iter().collect(),
        }
    }
}

pub fn apply_edits(
    tx: &Transaction<'_>,
    project: ProjectId,
    expected: Revision,
    changes: &[Edit],
    snapshot: &CatalogSnapshot,
) -> Result<ProjectState, Error> {
    if changes.is_empty() {
        return Err(Error::EmptyEdits);
    }
    mutate(tx, project, expected, |version, next| {
        let mut active = replay(tx, project, version.heads.edit)?;
        let mut operations = Vec::with_capacity(changes.len());
        for edit in changes {
            let evidence = validate(tx, project, expected, edit, &active, snapshot)?;
            let operation = RecordedEdit {
                edit: edit.clone(),
                evidence,
            };
            active.apply(operation.clone())?;
            operations.push(operation);
        }
        tx.execute(
            "INSERT INTO project_edit_batches(project_id, revision, parent_edit, operations)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                project.0,
                next.0,
                version.heads.edit.map(|head| head.0),
                serde_json::to_vec(&operations)?
            ],
        )?;
        append_version(
            tx,
            project,
            next,
            &version.state.settings,
            Heads {
                edit: Some(next),
                redo: None,
            },
            RevisionKind::Edits,
        )
    })
}

fn validate(
    tx: &Transaction<'_>,
    project: ProjectId,
    revision: Revision,
    edit: &Edit,
    active: &EditState,
    snapshot: &CatalogSnapshot,
) -> Result<Option<ContentEvidence>, Error> {
    match edit {
        Edit::ExcludeContent { evidence, exclude } => {
            if *exclude
                && !snapshot.contains_content(*evidence)
                && !active.excluded_content.contains(evidence)
            {
                return Err(Error::InvalidEdit);
            }
            Ok(None)
        }
        Edit::Media {
            base,
            change: MediaEdit::Clear,
        } => {
            let current = active.media.get(&base.media_id).ok_or(Error::InvalidEdit)?;
            if current.base != *base {
                return Err(Error::StaleEdit { base: current.base });
            }
            Ok(current.evidence)
        }
        Edit::Media { base, change } => {
            let item = current_asset(snapshot, *base)?;
            if matches!(change, MediaEdit::Capture(Some(capture)) if capture.as_civil().is_none()) {
                return Err(Error::InvalidEdit);
            }
            if let MediaEdit::Caption(Some(text)) = change
                && (text.trim().is_empty()
                    || text.contains('\0')
                    || text.chars().count() > MAX_CAPTION_CHARS)
            {
                return Err(Error::InvalidEdit);
            }
            if matches!(change, MediaEdit::Chapter(Some(mark)) if !mark.valid()) {
                return Err(Error::InvalidEdit);
            }
            if let MediaEdit::DurationMs(Some(ms)) = change
                && (!(MIN_PHOTO_DURATION_MS..=MAX_PHOTO_DURATION_MS).contains(ms)
                    || !ms.is_multiple_of(DURATION_STEP_MS))
            {
                return Err(Error::InvalidEdit);
            }
            if let MediaEdit::Focus(Some(point)) = change
                && !point.valid()
            {
                return Err(Error::InvalidEdit);
            }
            if let MediaEdit::VideoStartMs(Some(ms)) = change
                && *ms > MAX_VIDEO_START_MS
            {
                return Err(Error::InvalidEdit);
            }
            if matches!(
                change,
                MediaEdit::Decision(Some(Decision::Include | Decision::Pin))
                    | MediaEdit::Order(Some(_))
            ) && item.content.is_none()
            {
                return Err(Error::InvalidEdit);
            }
            Ok(item.content)
        }
        Edit::SplitBurst { anchor, member } => {
            current_asset(snapshot, *anchor)?;
            let item = current_asset(snapshot, *member)?;
            if !item.available
                || item.content.is_none()
                || !can_split_burst(tx, project, revision, *anchor, *member)?
            {
                return Err(Error::InvalidBurstSplit);
            }
            Ok(item.content)
        }
    }
}

fn current_asset(snapshot: &CatalogSnapshot, key: AssetKey) -> Result<&CatalogItem, Error> {
    let item = snapshot.get(key.media_id).ok_or(Error::MissingAsset(key))?;
    if item.key != key {
        return Err(Error::AssetChanged { current: item.key });
    }
    Ok(item)
}

pub fn edits_at(
    tx: &Transaction<'_>,
    project: ProjectId,
    revision: Revision,
) -> Result<ActiveEdits, Error> {
    let version = read_version(tx, project, revision)?;
    active_edits(tx, project, version.heads.edit)
}

pub(crate) fn active_edits(
    tx: &Transaction<'_>,
    project: ProjectId,
    edit: Option<Revision>,
) -> Result<ActiveEdits, Error> {
    Ok(replay(tx, project, edit)?.visible())
}

/// Collect the active edit chain as a single serialized batch for full project
/// duplication. Returns `None` when no effective edits remain.
pub(crate) fn snapshot_active_operations(
    tx: &Transaction<'_>,
    project: ProjectId,
    edit: Option<Revision>,
) -> Result<Option<Vec<u8>>, Error> {
    let Some(head) = edit else {
        return Ok(None);
    };
    let mut statement = tx.prepare(
        "WITH RECURSIVE history(revision, parent_edit, operations) AS (
            SELECT revision, parent_edit, operations FROM project_edit_batches
            WHERE project_id = ?1 AND revision = ?2
            UNION ALL
            SELECT batch.revision, batch.parent_edit, batch.operations FROM project_edit_batches AS batch
            JOIN history ON batch.revision = history.parent_edit
            WHERE batch.project_id = ?1
         )
         SELECT operations FROM history ORDER BY revision",
    )?;
    let mut rows = statement.query(params![project.0, head.0])?;
    let mut found = false;
    let mut combined = Vec::new();
    let mut state = EditState::default();
    while let Some(row) = rows.next()? {
        found = true;
        let payload: Vec<u8> = row.get(0)?;
        let operations: Vec<RecordedEdit> = serde_json::from_slice(&payload)?;
        for operation in operations {
            state
                .apply(operation.clone())
                .map_err(|_| Error::CorruptData)?;
            combined.push(operation);
        }
    }
    if !found {
        return Err(Error::CorruptData);
    }
    if state.media.is_empty() && state.excluded_content.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_vec(&combined)?))
}

fn replay(
    tx: &Transaction<'_>,
    project: ProjectId,
    edit: Option<Revision>,
) -> Result<EditState, Error> {
    let mut state = EditState::default();
    let Some(head) = edit else {
        return Ok(state);
    };
    let mut statement = tx.prepare(
        "WITH RECURSIVE history(revision, parent_edit, operations) AS (
            SELECT revision, parent_edit, operations FROM project_edit_batches
            WHERE project_id = ?1 AND revision = ?2
            UNION ALL
            SELECT batch.revision, batch.parent_edit, batch.operations FROM project_edit_batches AS batch
            JOIN history ON batch.revision = history.parent_edit
            WHERE batch.project_id = ?1
         )
         SELECT operations FROM history ORDER BY revision",
    )?;
    let mut rows = statement.query(params![project.0, head.0])?;
    let mut found = false;
    while let Some(row) = rows.next()? {
        found = true;
        let payload: Vec<u8> = row.get(0)?;
        let operations: Vec<RecordedEdit> = serde_json::from_slice(&payload)?;
        for operation in operations {
            state.apply(operation).map_err(|_| Error::CorruptData)?;
        }
    }
    if !found {
        return Err(Error::CorruptData);
    }
    Ok(state)
}

pub fn undo(
    tx: &Transaction<'_>,
    project: ProjectId,
    expected: Revision,
) -> Result<ProjectState, Error> {
    mutate(tx, project, expected, |version, next| {
        let head = version.heads.edit.ok_or(Error::NoUndo)?;
        let parent = parent_edit(tx, project, head)?;
        tx.execute(
            "INSERT INTO project_redo_frames(project_id, revision, edit, next_frame)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                project.0,
                next.0,
                head.0,
                version.heads.redo.map(|frame| frame.0)
            ],
        )?;
        append_version(
            tx,
            project,
            next,
            &version.state.settings,
            Heads {
                edit: parent,
                redo: Some(next),
            },
            RevisionKind::Undo,
        )
    })
}

pub fn redo(
    tx: &Transaction<'_>,
    project: ProjectId,
    expected: Revision,
) -> Result<ProjectState, Error> {
    mutate(tx, project, expected, |version, next| {
        let frame = version.heads.redo.ok_or(Error::NoRedo)?;
        let (edit, restore): (i64, Option<i64>) = tx.query_row(
            "SELECT edit, next_frame FROM project_redo_frames WHERE project_id = ?1 AND revision = ?2",
            params![project.0, frame.0], |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let edit = Revision(edit);
        if parent_edit(tx, project, edit)? != version.heads.edit {
            return Err(Error::CorruptData);
        }
        append_version(
            tx,
            project,
            next,
            &version.state.settings,
            Heads {
                edit: Some(edit),
                redo: restore.map(Revision),
            },
            RevisionKind::Redo,
        )
    })
}

fn parent_edit(
    tx: &Transaction<'_>,
    project: ProjectId,
    edit: Revision,
) -> Result<Option<Revision>, Error> {
    let parent: Option<i64> = tx.query_row(
        "SELECT parent_edit FROM project_edit_batches WHERE project_id = ?1 AND revision = ?2",
        params![project.0, edit.0],
        |row| row.get(0),
    )?;
    Ok(parent.map(Revision))
}
