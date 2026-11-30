use std::cmp::Reverse;
use std::collections::{BTreeSet, VecDeque};

use crate::{Candidate, CivilTime, Features, ItemKey, SelectionError, Settings, hamming};

const EVENT_GAP: u32 = 30 * 60 * 1000;
const EVENT_SPAN: u32 = 4 * 60 * 60 * 1000;
const BURST_GAP: u32 = 10 * 1000;
const BURST_SPAN: u32 = 120 * 1000;
/// A new scene starts after moving at least this far between two located
/// pictures taken at least `PLACE_MIN_GAP` apart. Shots from a moving car or
/// train, seconds apart, stay together.
const PLACE_SPLIT_M: f64 = 1_000.0;
const PLACE_MIN_GAP: u32 = 3 * 60 * 1000;
/// Similar compositions are folded only within this time of each other, and
/// only against the most recent scenes of the event.
const SIMILAR_SPAN: u32 = 20 * 60 * 1000;
const SIMILAR_LIMIT: usize = 32;

/// Thresholds for folding similar compositions taken minutes apart (beyond
/// the seconds of a burst) into one choice.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SimilarScenes {
    pub max_dhash: u8,
    pub max_phash: u8,
}

impl SimilarScenes {
    fn matches(self, left: &Features, right: &Features) -> bool {
        left.texture.usable()
            && right.texture.usable()
            && hamming(left.dhash, right.dhash) <= self.max_dhash
            && hamming(left.phash, right.phash) <= self.max_phash
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Similarity {
    Disabled,
    DHash {
        max: u8,
    },
    PHash {
        max: u8,
    },
    Hashes {
        max_dhash: u8,
        max_phash: u8,
    },
    GlobalSsim {
        minimum: u16,
    },
    HashesAndGlobal {
        max_dhash: u8,
        max_phash: u8,
        minimum: u16,
    },
    HashesAndPatch {
        max_dhash: u8,
        max_phash: u8,
        minimum: u16,
    },
}

impl Similarity {
    pub fn matches(self, left: &Features, right: &Features) -> bool {
        let dhash = |max| hamming(left.dhash, right.dhash) <= max;
        let phash = |max| hamming(left.phash, right.phash) <= max;
        let ssim = |minimum: u16, patch| {
            left.tile
                .as_ref()
                .zip(right.tile.as_ref())
                .is_some_and(|(left, right)| {
                    let score = if patch {
                        left.minimum_patch_ssim(right)
                    } else {
                        left.global_ssim(right)
                    };
                    i32::from(score) >= i32::from(minimum)
                })
        };
        match self {
            Self::Disabled => false,
            Self::DHash { max } => dhash(max),
            Self::PHash { max } => phash(max),
            Self::Hashes {
                max_dhash,
                max_phash,
            } => dhash(max_dhash) && phash(max_phash),
            Self::GlobalSsim { minimum } => ssim(minimum, false),
            Self::HashesAndGlobal {
                max_dhash,
                max_phash,
                minimum,
            } => dhash(max_dhash) && phash(max_phash) && ssim(minimum, false),
            Self::HashesAndPatch {
                max_dhash,
                max_phash,
                minimum,
            } => dhash(max_dhash) && phash(max_phash) && ssim(minimum, true),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum EventKey {
    Inferred(ItemKey),
    Manual(i64),
}

#[derive(Debug)]
pub struct Burst {
    pub anchor: ItemKey,
    pub event: EventKey,
    pub members: Vec<ItemKey>,
    pub representative: ItemKey,
    /// Bursts of similar compositions folded into this one (1 = none).
    pub scenes: u16,
    /// Its scene began after the camera moved to another place.
    pub moved: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GroupingStats {
    pub comparisons: u64,
    pub max_comparisons_per_item: u16,
    pub omitted_anchors: u64,
    pub capped_items: usize,
    pub ambiguous_items: usize,
    pub low_texture_items: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GroupReason {
    LowTexture,
    CandidateLimit { omitted: usize },
    Ambiguous,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GroupNote {
    pub item: ItemKey,
    pub reason: GroupReason,
}

#[derive(Debug, Default)]
pub struct Grouping {
    pub bursts: Vec<Burst>,
    pub unresolved: Vec<ItemKey>,
    pub stats: GroupingStats,
    pub notes: Vec<GroupNote>,
}

pub(crate) struct TimedCandidate<'a> {
    pub candidate: &'a Candidate,
    pub time: CivilTime,
    pub event: Option<i64>,
    pub separate_burst: bool,
    /// Chosen by hand; never folded into a similar scene with another picture.
    pub manual: bool,
}

pub(crate) fn validate(
    candidates: &[Candidate],
    settings: &Settings,
) -> Result<(), SelectionError> {
    if settings.max_anchors == 0
        || settings.max_anchors > 512
        || settings.period.first > settings.period.last
    {
        return Err(SelectionError::InvalidSettings);
    }
    let mut seen = BTreeSet::new();
    for candidate in candidates {
        if !seen.insert(candidate.key.media) {
            return Err(SelectionError::DuplicateMedia(candidate.key.media));
        }
    }
    Ok(())
}

/// Measure appearance grouping independently of exact deduplication and manual edits.
pub fn group(candidates: &[Candidate], settings: &Settings) -> Result<Grouping, SelectionError> {
    validate(candidates, settings)?;
    let entries = candidates
        .iter()
        .filter(|entry| entry.available)
        .filter_map(|candidate| {
            let time = candidate.capture.time()?;
            settings
                .period
                .contains(time.day())
                .then_some(TimedCandidate {
                    candidate,
                    time,
                    event: None,
                    separate_burst: false,
                    manual: false,
                })
        })
        .collect();
    let mut result = group_entries(entries, settings);
    result.unresolved = candidates
        .iter()
        .filter(|entry| entry.available && entry.capture.time().is_none())
        .map(|entry| entry.key)
        .collect();
    result.unresolved.sort_unstable();
    Ok(result)
}

pub(crate) fn group_entries(mut entries: Vec<TimedCandidate<'_>>, settings: &Settings) -> Grouping {
    entries.sort_unstable_by_key(|entry| {
        (
            entry.time.day(),
            entry.time.offset_minutes(),
            entry.event,
            entry.time.millis(),
            entry.candidate.content.sha256,
            entry.candidate.key,
        )
    });
    let mut result = Grouping::default();
    let mut first = 0;
    let mut moved = false;
    while first < entries.len() {
        let anchor = &entries[first];
        let mut end = first + 1;
        let mut last_place = anchor
            .candidate
            .place
            .map(|place| (place, anchor.time.millis()));
        let mut moves_on = false;
        while let Some(next) = entries.get(end) {
            let same_partition = next.time.day() == anchor.time.day()
                && next.time.offset_minutes() == anchor.time.offset_minutes()
                && next.event == anchor.event;
            if !same_partition
                || (anchor.event.is_none()
                    && (next.time.millis() - entries[end - 1].time.millis() > EVENT_GAP
                        || next.time.millis() - anchor.time.millis() > EVENT_SPAN))
            {
                break;
            }
            if anchor.event.is_none()
                && settings.split_by_place
                && let (Some((place, at)), Some(here)) = (last_place, next.candidate.place)
                && next.time.millis() - at >= PLACE_MIN_GAP
                && place.distance_m(here) >= PLACE_SPLIT_M
            {
                moves_on = true;
                break;
            }
            if let Some(here) = next.candidate.place {
                last_place = Some((here, next.time.millis()));
            }
            end += 1;
        }
        let event = anchor
            .event
            .map_or(EventKey::Inferred(anchor.candidate.key), EventKey::Manual);
        group_event(&entries[first..end], event, moved, settings, &mut result);
        moved = moves_on;
        first = end;
    }
    result
}

struct State {
    anchor: usize,
    latest: u32,
    members: Vec<usize>,
}

fn group_event(
    entries: &[TimedCandidate<'_>],
    event: EventKey,
    moved: bool,
    settings: &Settings,
    result: &mut Grouping,
) {
    let mut states: Vec<State> = Vec::new();
    let mut active: BTreeSet<(u32, usize)> = BTreeSet::new();
    let mut births: VecDeque<usize> = VecDeque::new();
    for (index, entry) in entries.iter().enumerate() {
        let time = entry.time.millis();
        while let Some(&birth) = births.front() {
            let state = &states[birth];
            if time - entries[state.anchor].time.millis() <= BURST_SPAN {
                break;
            }
            active.remove(&(state.latest, birth));
            births.pop_front();
        }
        while active
            .first()
            .is_some_and(|entry| time - entry.0 > BURST_GAP)
        {
            active.pop_first();
        }

        let texture = entry.candidate.features.texture.usable();
        result.stats.low_texture_items += usize::from(!texture);
        let allow_match =
            texture && settings.similarity != Similarity::Disabled && !entry.separate_burst;
        let decision = if entry.separate_burst {
            Ok(None)
        } else if allow_match {
            best_match(
                entries,
                &states,
                &active,
                entry,
                settings,
                &mut result.stats,
            )
        } else if !texture {
            Err(GroupReason::LowTexture)
        } else {
            Ok(None)
        };
        let match_state = match decision {
            Ok(value) => value,
            Err(reason) => {
                result.notes.push(GroupNote {
                    item: entry.candidate.key,
                    reason,
                });
                None
            }
        };
        if let Some(state_index) = match_state {
            let state = &mut states[state_index];
            active.remove(&(state.latest, state_index));
            state.latest = time;
            state.members.push(index);
            active.insert((time, state_index));
        } else {
            let state_index = states.len();
            states.push(State {
                anchor: index,
                latest: time,
                members: vec![index],
            });
            if allow_match {
                active.insert((time, state_index));
                births.push_back(state_index);
            }
        }
    }
    for scene in fold_scenes(entries, &states, settings) {
        let mut members: Vec<usize> = scene
            .iter()
            .flat_map(|&state| states[state].members.iter().copied())
            .collect();
        members.sort_unstable();
        // Judge shake against the clearest shot of the same burst or scene.
        let sharpest = members
            .iter()
            .map(|&i| entries[i].candidate.features.quality.sharpness)
            .max()
            .unwrap_or_default();
        let representative = members
            .iter()
            .map(|&i| &entries[i])
            .min_by_key(|entry| rank(entry, settings.prefer_people, sharpest))
            .expect("a burst has members");
        result.bursts.push(Burst {
            anchor: entries[states[scene[0]].anchor].candidate.key,
            event,
            members: members.iter().map(|&i| entries[i].candidate.key).collect(),
            representative: representative.candidate.key,
            scenes: u16::try_from(scene.len()).unwrap_or(u16::MAX),
            moved,
        });
    }
}

struct Scene {
    states: Vec<usize>,
    /// The first burst's best picture; later bursts are compared with it, so
    /// a slowly changing view cannot chain unrelated pictures together.
    reference: usize,
    latest: u32,
    foldable: bool,
}

/// Group bursts (as state indices, in time order) whose best pictures show
/// the same composition. Bursts holding a manual choice or a picture split
/// from its burst stay alone, and an ambiguous match folds nothing.
fn fold_scenes(
    entries: &[TimedCandidate<'_>],
    states: &[State],
    settings: &Settings,
) -> Vec<Vec<usize>> {
    let Some(similar) = settings.similar_scenes else {
        return (0..states.len()).map(|state| vec![state]).collect();
    };
    let mut scenes: Vec<Scene> = Vec::new();
    for (index, state) in states.iter().enumerate() {
        let sharpest = state
            .members
            .iter()
            .map(|&i| entries[i].candidate.features.quality.sharpness)
            .max()
            .unwrap_or_default();
        let best = state
            .members
            .iter()
            .copied()
            .min_by_key(|&i| rank(&entries[i], settings.prefer_people, sharpest))
            .expect("a burst has members");
        let start = entries[state.anchor].time.millis();
        let latest = state
            .members
            .iter()
            .map(|&i| entries[i].time.millis())
            .max()
            .unwrap_or(start);
        let foldable = state
            .members
            .iter()
            .all(|&i| !entries[i].separate_burst && !entries[i].manual);
        let mut matched = None;
        let mut ambiguous = false;
        if foldable {
            for (scene_index, scene) in scenes
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, scene)| scene.foldable)
                .take(SIMILAR_LIMIT)
            {
                if start.saturating_sub(scene.latest) <= SIMILAR_SPAN
                    && similar.matches(
                        &entries[best].candidate.features,
                        &entries[scene.reference].candidate.features,
                    )
                {
                    ambiguous |= matched.replace(scene_index).is_some();
                }
            }
        }
        match matched {
            Some(scene_index) if !ambiguous => {
                let scene = &mut scenes[scene_index];
                scene.states.push(index);
                scene.latest = scene.latest.max(latest);
            }
            _ => scenes.push(Scene {
                states: vec![index],
                reference: best,
                latest,
                foldable,
            }),
        }
    }
    scenes.into_iter().map(|scene| scene.states).collect()
}

fn rank(
    entry: &TimedCandidate<'_>,
    prefer_people: bool,
    sharpest: u16,
) -> (Reverse<u32>, CivilTime, [u8; 32], ItemKey) {
    (
        Reverse(
            entry
                .candidate
                .representative_score(prefer_people, sharpest),
        ),
        entry.time,
        entry.candidate.content.sha256,
        entry.candidate.key,
    )
}

fn best_match(
    entries: &[TimedCandidate<'_>],
    states: &[State],
    active: &BTreeSet<(u32, usize)>,
    entry: &TimedCandidate<'_>,
    settings: &Settings,
    stats: &mut GroupingStats,
) -> Result<Option<usize>, GroupReason> {
    let limit = usize::from(settings.max_anchors);
    let omitted = active.len().saturating_sub(limit);
    let mut matched = None;
    let mut ambiguous = false;
    let mut compared = 0;
    for &(_, state_index) in active.iter().rev().take(limit) {
        let anchor = entries[states[state_index].anchor].candidate;
        if settings
            .similarity
            .matches(&entry.candidate.features, &anchor.features)
        {
            ambiguous |= matched.replace(state_index).is_some();
        }
        compared += 1;
    }
    stats.comparisons += u64::from(compared);
    stats.max_comparisons_per_item = stats.max_comparisons_per_item.max(compared);
    stats.omitted_anchors += omitted as u64;
    stats.capped_items += usize::from(omitted != 0);
    stats.ambiguous_items += usize::from(ambiguous);
    if omitted != 0 {
        Err(GroupReason::CandidateLimit { omitted })
    } else if ambiguous {
        Err(GroupReason::Ambiguous)
    } else {
        Ok(matched)
    }
}
