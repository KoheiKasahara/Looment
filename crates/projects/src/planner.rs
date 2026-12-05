use std::collections::{BTreeMap, BTreeSet};

use looment_selection as engine;
use rusqlite::Transaction;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::chapters::assign_chapters;
use crate::edits::active_edits;
use crate::store::{append_version, mutate, save_burst_members, save_plan};
use crate::{
    ActiveEdits, ActiveMediaEdit, AssetKey, BurstMember, ChapterMode, ContentEvidence, Decision,
    Error, FEATURE_CONFIGURATION_VERSION, LocalCapture, ManualProvenance, NoticeKind, PlanHeader,
    PlanNotice, ProjectId, Quality, Revision, RevisionKind, SavedEvent, SavedSlot, Versions,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct FeatureRecord {
    pub normalization_version: String,
    pub image_hash_version: String,
    pub feature_version: String,
    pub configuration_version: u32,
    pub dhash: [u8; 8],
    pub phash: [u8; 8],
    pub quality: Quality,
    pub interdecile_range: u8,
    pub edge_permille: u16,
}

impl FeatureRecord {
    fn usable(&self) -> bool {
        self.normalization_version == engine::IMAGE_NORMALIZATION_VERSION
            && self.image_hash_version == engine::IMAGE_HASH_VERSION
            && self.feature_version == engine::FEATURE_VERSION
            && self.configuration_version == FEATURE_CONFIGURATION_VERSION
            && [
                self.quality.sharpness,
                self.quality.exposure,
                self.quality.resolution,
                self.quality.high_frequency,
                self.quality.motion,
                self.edge_permille,
            ]
            .into_iter()
            .all(|value| value <= 1000)
    }

    fn to_engine(&self) -> engine::Features {
        engine::Features {
            dhash: self.dhash,
            phash: self.phash,
            quality: engine::Metrics {
                sharpness: self.quality.sharpness,
                exposure: self.quality.exposure,
                resolution: self.quality.resolution,
                high_frequency: self.quality.high_frequency,
                motion: self.quality.motion,
            },
            texture: engine::Texture {
                interdecile_range: self.interdecile_range,
                edge_permille: self.edge_permille,
            },
            tile: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CatalogItem {
    pub key: AssetKey,
    pub content: Option<ContentEvidence>,
    pub available: bool,
    pub capture: Option<LocalCapture>,
    pub features: Option<FeatureRecord>,
    #[serde(default)]
    pub folder: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<(u32, u64)>,
    #[serde(default)]
    pub people_score: u16,
    /// Coarse GPS position (1/10,000 degree). Omitted when unknown, so the
    /// catalog digest of earlier snapshots is unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place_e4: Option<(i32, i32)>,
}

enum Readiness {
    Ready,
    Unavailable,
    NeedsAnalysis,
    IncompatibleFeatures,
}

impl CatalogItem {
    fn readiness(&self) -> Readiness {
        if !self.available {
            return Readiness::Unavailable;
        }
        match (self.content, &self.features) {
            (Some(_), Some(features)) if features.usable() => Readiness::Ready,
            (Some(_), Some(_)) => Readiness::IncompatibleFeatures,
            _ => Readiness::NeedsAnalysis,
        }
    }

    fn candidate(&self) -> Option<engine::Candidate> {
        if !matches!(self.readiness(), Readiness::Ready) {
            return None;
        }
        Some(engine::Candidate {
            key: self.key.into(),
            content: self.content?.into(),
            capture: self
                .capture
                .and_then(LocalCapture::as_civil)
                .map_or(engine::Capture::Unresolved, engine::Capture::Trusted),
            features: self.features.as_ref()?.to_engine(),
            available: true,
            folder: self.folder,
            sequence: self.sequence,
            people_score: self.people_score,
            place: self
                .place_e4
                .and_then(|(lat, lon)| engine::GeoPoint::new(lat, lon)),
        })
    }
}

/// Construct from a consistent read of current catalog revisions, including
/// previously identified offline entries. No paths are accepted here.
pub struct CatalogSnapshot {
    items: BTreeMap<i64, CatalogItem>,
    outside_selection: BTreeSet<i64>,
}

impl CatalogSnapshot {
    pub fn new(rows: impl IntoIterator<Item = CatalogItem>) -> Result<Self, Error> {
        let mut items = BTreeMap::new();
        for row in rows {
            if row
                .capture
                .is_some_and(|capture| capture.as_civil().is_none())
            {
                return Err(Error::InvalidCatalogRow(row.key));
            }
            let media = row.key.media_id;
            if items.insert(media, row).is_some() {
                return Err(Error::DuplicateAsset(media));
            }
        }
        Ok(Self {
            items,
            outside_selection: BTreeSet::new(),
        })
    }

    /// Suspend edits for folders the movie deliberately left out.
    pub fn exclude_media(&mut self, ids: impl Iterator<Item = i64>) {
        self.outside_selection.extend(ids);
    }

    pub(crate) fn get(&self, id: i64) -> Option<&CatalogItem> {
        self.items.get(&id)
    }

    pub(crate) fn contains_content(&self, evidence: ContentEvidence) -> bool {
        self.items
            .values()
            .any(|item| item.content == Some(evidence))
    }

    fn digest(&self) -> Result<[u8; 32], Error> {
        let mut hash = Sha256::new();
        hash.update(b"looment-catalog-snapshot-v1\0");
        for item in self.items.values() {
            let payload = serde_json::to_vec(item)?;
            hash.update((payload.len() as u64).to_le_bytes());
            hash.update(payload);
        }
        Ok(hash.finalize().into())
    }
}

pub fn regenerate(
    tx: &Transaction<'_>,
    project: ProjectId,
    expected: Revision,
    snapshot: &CatalogSnapshot,
) -> Result<PlanHeader, Error> {
    mutate(tx, project, expected, |version, next| {
        let settings = &version.state.settings;
        let engine_settings = settings.to_engine()?;
        let mut active = active_edits(tx, project, version.heads.edit)?;
        active
            .media
            .retain(|edit| !snapshot.outside_selection.contains(&edit.base.media_id));
        let mut input = prepare(snapshot, &active);
        let plan = engine::plan(&input.candidates, &input.adjustments, &engine_settings)
            .map_err(|_| Error::CorruptData)?;
        let (slots, notices) = presented(&plan, &mut input, &active, settings.chapters.mode)?;
        let counts = status_counts(snapshot, &active, engine_settings.period);
        let hash_gate = settings.hash_gate();
        let header = PlanHeader {
            project,
            revision: next,
            versions: Versions {
                algorithm: plan.algorithm_version.into(),
                normalization: plan.normalization_version.into(),
                image_hash: plan.image_hash_version.into(),
                metric: plan.metric_version.into(),
                feature_configuration: FEATURE_CONFIGURATION_VERSION,
            },
            hash_gate,
            settings_sha256: settings.digest(hash_gate)?,
            catalog_sha256: snapshot.digest()?,
            output: settings.output,
            slot_count: count(slots.len())?,
            notice_count: count(notices.len())?,
            blocking_notices: count(notices.iter().filter(|notice| notice.blocks_export).count())?,
            unresolved_dates: count(plan.unresolved_dates.len())?,
            unavailable: count(counts.unavailable)?,
            pending_features: count(counts.pending)?,
            unfilled: plan.unfilled,
            comparisons: plan.grouping.comparisons,
            max_comparisons_per_item: plan.grouping.max_comparisons_per_item,
            omitted_anchors: plan.grouping.omitted_anchors,
            capped_items: count(plan.grouping.capped_items)?,
            chapter_count: count(slots.iter().filter(|slot| slot.chapter.is_some()).count())?,
        };
        append_version(
            tx,
            project,
            next,
            settings,
            version.heads,
            RevisionKind::Plan,
        )?;
        save_plan(tx, &header, &slots, &notices)?;
        save_burst_members(tx, project, next, burst_rows(&plan, &input, &slots)?)?;
        Ok(header)
    })
}

fn burst_rows(
    plan: &engine::Plan,
    input: &Prepared,
    slots: &[SavedSlot],
) -> Result<Vec<(AssetKey, BurstMember)>, Error> {
    let anchors: BTreeSet<_> = slots.iter().filter_map(|slot| slot.burst_anchor).collect();
    let selected: BTreeSet<_> = slots.iter().map(|slot| slot.selected).collect();
    let quality: BTreeMap<_, _> = input
        .candidates
        .iter()
        .map(|candidate| (candidate.key, candidate.features.quality))
        .collect();
    let logical = |source| input.original_keys.get(&source).copied().unwrap_or(source);
    let mut rows = Vec::new();
    for burst in &plan.bursts {
        let anchor = logical(burst.anchor.into());
        if anchors.contains(&anchor) {
            for (index, &key) in burst.members.iter().enumerate() {
                let source = AssetKey::from(key);
                let asset = logical(source);
                rows.push((
                    anchor,
                    BurstMember {
                        index: count(index)?,
                        asset,
                        source,
                        selected: selected.contains(&asset),
                        quality: quality.get(&key).copied().ok_or(Error::CorruptData)?.into(),
                    },
                ));
            }
        }
    }
    Ok(rows)
}

fn count(count: usize) -> Result<u32, Error> {
    u32::try_from(count).map_err(|_| Error::CorruptData)
}

#[derive(Default)]
struct StatusCounts {
    unavailable: usize,
    pending: usize,
}

fn status_counts(
    snapshot: &CatalogSnapshot,
    active: &ActiveEdits,
    period: engine::Period,
) -> StatusCounts {
    let amended_dates: BTreeMap<_, _> = active
        .media
        .iter()
        .filter_map(|edit| Some((edit.base, edit.capture?.as_civil()?)))
        .collect();
    let mut counts = StatusCounts::default();
    for item in snapshot.items.values() {
        let capture = amended_dates
            .get(&item.key)
            .copied()
            .or_else(|| item.capture.and_then(LocalCapture::as_civil));
        if capture.is_some_and(|time| !period.contains(time.day())) {
            continue;
        }
        match item.readiness() {
            Readiness::Unavailable => counts.unavailable += 1,
            Readiness::NeedsAnalysis | Readiness::IncompatibleFeatures => counts.pending += 1,
            Readiness::Ready => {}
        }
    }
    counts
}

struct Prepared {
    candidates: Vec<engine::Candidate>,
    adjustments: Vec<engine::Adjustment>,
    original_keys: BTreeMap<AssetKey, AssetKey>,
    notices: Vec<PlanNotice>,
}

fn prepare(snapshot: &CatalogSnapshot, active: &ActiveEdits) -> Prepared {
    let mut excluded: BTreeSet<_> = active.excluded_content.iter().copied().collect();
    excluded.extend(active.media.iter().filter_map(|edit| {
        (edit.decision == Some(Decision::Exclude))
            .then_some(edit.evidence)
            .flatten()
    }));
    let mut adjustments: Vec<_> = excluded
        .into_iter()
        .map(|value| engine::Adjustment::ExcludeContent(value.into()))
        .collect();
    let mut copies: BTreeMap<ContentEvidence, Vec<AssetKey>> = active
        .media
        .iter()
        .filter_map(|edit| {
            let item = snapshot.get(edit.base.media_id)?;
            (forces_slot(edit) && item.key == edit.base && !item.available)
                .then_some(edit.evidence)
                .flatten()
                .map(|evidence| (evidence, Vec::new()))
        })
        .collect();
    if !copies.is_empty() {
        for item in snapshot.items.values() {
            if let Some(aliases) = item.content.and_then(|evidence| copies.get_mut(&evidence))
                && matches!(item.readiness(), Readiness::Ready)
            {
                aliases.push(item.key);
            }
        }
    }
    let edited: BTreeSet<_> = active.media.iter().map(|edit| edit.base.media_id).collect();
    let mut blocked = BTreeSet::new();
    let mut suspended_content = BTreeSet::new();
    let mut forced_sources = BTreeSet::new();
    let mut original_keys = BTreeMap::new();
    let mut notices = Vec::new();
    for edit in &active.media {
        match resolve(edit, snapshot, &copies, &edited, &original_keys) {
            Ok(EditResolution::Apply { source, capture }) => {
                if forces_slot(edit) {
                    forced_sources.insert(source);
                }
                adjustments.push(engine::Adjustment::Media(engine_adjustment(
                    edit, source, capture,
                )));
                if source != edit.base {
                    original_keys.insert(source, edit.base);
                    notices.push(PlanNotice {
                        target: edit.base,
                        kind: NoticeKind::ExactCopy { source },
                        blocks_export: false,
                    });
                }
            }
            Ok(EditResolution::Exclude) => {
                blocked.insert(edit.base.media_id);
            }
            Err(kind) => {
                blocked.insert(edit.base.media_id);
                notices.push(PlanNotice {
                    target: edit.base,
                    kind,
                    blocks_export: forces_slot(edit)
                        || edit.decision == Some(Decision::Exclude)
                        || edit.burst_separated,
                });
                // An unresolved forced edit cannot appear as a silently substituted
                // automatic selection of the same verified content.
                if forces_slot(edit)
                    && let Some(content) = edit.evidence
                {
                    suspended_content.insert(content);
                }
            }
        }
    }
    let allowed = |row: &CatalogItem| {
        !blocked.contains(&row.key.media_id)
            && (forced_sources.contains(&row.key)
                || row
                    .content
                    .is_none_or(|content| !suspended_content.contains(&content)))
    };
    let candidates = snapshot
        .items
        .values()
        .filter(|row| allowed(row))
        .filter_map(CatalogItem::candidate)
        .collect();
    adjustments.retain(|adjustment| match adjustment {
        engine::Adjustment::Media(edit) => snapshot.get(edit.target.media.0).is_some_and(allowed),
        engine::Adjustment::ExcludeContent(_) => true,
    });
    Prepared {
        candidates,
        adjustments,
        original_keys,
        notices,
    }
}

enum EditResolution {
    Apply {
        source: AssetKey,
        capture: Option<LocalCapture>,
    },
    Exclude,
}

fn forces_slot(edit: &ActiveMediaEdit) -> bool {
    match edit.decision {
        Some(Decision::Include | Decision::Pin) => true,
        Some(Decision::Exclude) => false,
        None => edit.order.is_some(),
    }
}

fn resolve(
    edit: &ActiveMediaEdit,
    snapshot: &CatalogSnapshot,
    copies: &BTreeMap<ContentEvidence, Vec<AssetKey>>,
    edited: &BTreeSet<i64>,
    reserved_copies: &BTreeMap<AssetKey, AssetKey>,
) -> Result<EditResolution, NoticeKind> {
    let item = snapshot
        .get(edit.base.media_id)
        .ok_or(NoticeKind::MissingTarget)?;
    if item.key != edit.base {
        return Err(NoticeKind::StaleRevision);
    }
    if edit.evidence.is_some() && item.content != edit.evidence {
        return Err(NoticeKind::ContentChanged);
    }
    if edit.decision == Some(Decision::Exclude) {
        return Ok(EditResolution::Exclude);
    }
    let capture = edit.capture.or(item.capture);
    match item.readiness() {
        Readiness::Ready => Ok(EditResolution::Apply {
            source: item.key,
            capture,
        }),
        Readiness::Unavailable if forces_slot(edit) => {
            let sources = edit
                .evidence
                .and_then(|content| copies.get(&content))
                .ok_or(NoticeKind::Unavailable)?;
            let copy = sources
                .iter()
                .copied()
                .find(|key| !edited.contains(&key.media_id) && !reserved_copies.contains_key(key))
                .ok_or(NoticeKind::Unavailable)?;
            Ok(EditResolution::Apply {
                source: copy,
                capture,
            })
        }
        Readiness::Unavailable => Err(NoticeKind::Unavailable),
        Readiness::NeedsAnalysis => Err(NoticeKind::NeedsAnalysis),
        Readiness::IncompatibleFeatures => Err(NoticeKind::IncompatibleFeatures),
    }
}

fn engine_adjustment(
    edit: &ActiveMediaEdit,
    source: AssetKey,
    capture: Option<LocalCapture>,
) -> engine::MediaAdjustment {
    engine::MediaAdjustment {
        target: source.into(),
        decision: edit.decision.map(|decision| match decision {
            Decision::Include => engine::ManualDecision::Include,
            Decision::Pin => engine::ManualDecision::Pin,
            Decision::Exclude => engine::ManualDecision::Exclude,
        }),
        order: edit.order,
        capture: capture.and_then(LocalCapture::as_civil),
        event: edit.event,
        separate_burst: edit.burst_separated,
    }
}

fn presented(
    plan: &engine::Plan,
    input: &mut Prepared,
    active: &ActiveEdits,
    chapter_mode: ChapterMode,
) -> Result<(Vec<SavedSlot>, Vec<PlanNotice>), Error> {
    let logical = |key: engine::ItemKey| {
        let source = AssetKey::from(key);
        input.original_keys.get(&source).copied().unwrap_or(source)
    };
    let manual: BTreeMap<_, _> = active
        .media
        .iter()
        .map(|edit| (edit.base, ManualProvenance::from(edit)))
        .collect();
    let captions: BTreeMap<_, _> = active
        .media
        .iter()
        .filter_map(|edit| Some((edit.base, edit.caption.clone()?)))
        .collect();
    let chapter_marks: BTreeMap<_, _> = active
        .media
        .iter()
        .filter_map(|edit| Some((edit.base, edit.chapter.clone()?)))
        .collect();
    let durations: BTreeMap<_, _> = active
        .media
        .iter()
        .filter_map(|edit| Some((edit.base, edit.duration_ms?)))
        .collect();
    let focuses: BTreeMap<_, _> = active
        .media
        .iter()
        .filter_map(|edit| Some((edit.base, edit.focus?)))
        .collect();
    let video_starts: BTreeMap<_, _> = active
        .media
        .iter()
        .filter_map(|edit| Some((edit.base, edit.video_start_ms?)))
        .collect();
    let video_audios: BTreeMap<_, _> = active
        .media
        .iter()
        .filter_map(|edit| Some((edit.base, edit.video_audio?)))
        .collect();
    let mut slots = Vec::with_capacity(plan.slots.len());
    for (ordinal, slot) in plan.slots.iter().enumerate() {
        let selected = logical(slot.key);
        slots.push(SavedSlot {
            slot: count(ordinal)?,
            selected,
            source: slot.key.into(),
            content: slot.content.into(),
            reason: slot.reason.into(),
            manual: manual.get(&selected).copied(),
            capture: slot.capture.map(LocalCapture::from),
            event: slot.event.map(|event| match event {
                engine::EventKey::Inferred(key) => SavedEvent::Inferred(logical(key)),
                engine::EventKey::Manual(id) => SavedEvent::Manual(id),
            }),
            burst_anchor: slot.burst_anchor.map(logical),
            quality: slot.quality.into(),
            caption: captions.get(&selected).cloned(),
            chapter_mark: chapter_marks.get(&selected).cloned(),
            chapter: None,
            chapters_before: 0,
            detail: Some(slot.detail.into()),
            duration_ms: durations.get(&selected).copied(),
            focus: focuses.get(&selected).copied(),
            video_start_ms: video_starts.get(&selected).copied(),
            video_audio: video_audios.get(&selected).copied(),
        });
    }
    assign_chapters(&mut slots, chapter_mode);
    let mut notices = std::mem::take(&mut input.notices);
    notices.extend(plan.review.iter().map(|review| PlanNotice {
        target: logical(review.target),
        kind: engine_review(review.reason),
        blocks_export: true,
    }));
    notices.extend(plan.group_notes.iter().map(|note| PlanNotice {
        target: logical(note.item),
        kind: match note.reason {
            engine::GroupReason::LowTexture => NoticeKind::LowTexture,
            engine::GroupReason::CandidateLimit { omitted } => NoticeKind::CandidateLimit {
                omitted: omitted as u64,
            },
            engine::GroupReason::Ambiguous => NoticeKind::Ambiguous,
        },
        blocks_export: false,
    }));
    notices.extend(plan.unresolved_dates.iter().map(|&key| PlanNotice {
        target: logical(key),
        kind: NoticeKind::UnresolvedDate,
        blocks_export: false,
    }));
    notices.sort_unstable();
    notices.dedup();
    Ok((slots, notices))
}

fn engine_review(reason: engine::ReviewReason) -> NoticeKind {
    match reason {
        engine::ReviewReason::MissingTarget => NoticeKind::MissingTarget,
        engine::ReviewReason::StaleRevision => NoticeKind::StaleRevision,
        engine::ReviewReason::CompetingEdits => NoticeKind::CompetingEdits,
        engine::ReviewReason::Unavailable => NoticeKind::Unavailable,
        engine::ReviewReason::OutsidePeriod => NoticeKind::OutsidePeriod,
        engine::ReviewReason::ContentExcluded => NoticeKind::ContentExcluded,
        engine::ReviewReason::DuplicateContent => NoticeKind::DuplicateContent,
        engine::ReviewReason::BurstCap => NoticeKind::BurstCap,
        engine::ReviewReason::EventCap => NoticeKind::EventCap,
        engine::ReviewReason::DayCap => NoticeKind::DayCap,
        engine::ReviewReason::MonthCap => NoticeKind::MonthCap,
        engine::ReviewReason::TotalCap => NoticeKind::TotalCap,
        engine::ReviewReason::OrderConflict => NoticeKind::OrderConflict,
        engine::ReviewReason::OrderOutOfRange => NoticeKind::OrderOutOfRange,
    }
}
