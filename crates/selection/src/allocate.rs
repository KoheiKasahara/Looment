mod undated;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::group::{TimedCandidate, group_entries, validate};
use crate::spread::{Sample, active_timeline, share_used, spread, weight};
use crate::{
    Candidate, CivilTime, Day, EventKey, ExactContent, GroupingStats, ItemKey, MediaId, Metrics,
    SelectionError, Settings,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManualDecision {
    Pin,
    Include,
    Exclude,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MediaAdjustment {
    pub target: ItemKey,
    pub decision: Option<ManualDecision>,
    pub order: Option<u32>,
    pub capture: Option<CivilTime>,
    pub event: Option<i64>,
    pub separate_burst: bool,
}

impl MediaAdjustment {
    pub fn for_item(target: ItemKey) -> Self {
        Self {
            target,
            decision: None,
            order: None,
            capture: None,
            event: None,
            separate_burst: false,
        }
    }

    fn reason(self) -> Option<SlotReason> {
        match self.decision {
            Some(ManualDecision::Pin) => Some(SlotReason::Pinned),
            Some(ManualDecision::Include) => Some(SlotReason::Included),
            Some(ManualDecision::Exclude) => None,
            None => self.order.map(|_| SlotReason::ManualOrder),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Adjustment {
    Media(MediaAdjustment),
    ExcludeContent(ExactContent),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum ReviewReason {
    MissingTarget,
    StaleRevision,
    CompetingEdits,
    Unavailable,
    OutsidePeriod,
    ContentExcluded,
    DuplicateContent,
    BurstCap,
    EventCap,
    DayCap,
    MonthCap,
    TotalCap,
    OrderConflict,
    OrderOutOfRange,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Review {
    pub target: ItemKey,
    pub reason: ReviewReason,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SlotReason {
    Pinned,
    Included,
    ManualOrder,
    TimeBin,
    RoundRobin,
    Undated,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Slot {
    pub key: ItemKey,
    pub content: ExactContent,
    pub capture: Option<CivilTime>,
    pub event: Option<EventKey>,
    pub burst_anchor: Option<ItemKey>,
    pub reason: SlotReason,
    pub quality: Metrics,
    pub detail: SlotDetail,
}

/// Why this picture stood out, for showing next to the choice. Only
/// describes the plan; nothing here changes what is chosen.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SlotDetail {
    /// Pictures this choice stands for: its burst and similar compositions
    /// (1 when it was alone).
    pub group_size: u32,
    /// Bursts of similar compositions folded into its group (1 = none).
    pub similar_scenes: u16,
    /// Candidates (after folding) in the same scene; 0 when undated.
    pub scene_choices: u32,
    /// A sharper-scoring picture of the group was passed over for camera shake.
    pub avoided_shake: bool,
    /// Chosen with the people preference and shows people prominently.
    pub people: bool,
    /// Its scene began where the camera moved to another place.
    pub new_place: bool,
}

/// People scores at or above this count as "shows people" in the detail.
const PEOPLE_DETAIL: u16 = 300;

#[derive(Debug)]
pub struct Plan {
    pub algorithm_version: &'static str,
    pub normalization_version: &'static str,
    pub image_hash_version: &'static str,
    pub metric_version: &'static str,
    pub settings: Settings,
    pub slots: Vec<Slot>,
    pub review: Vec<Review>,
    pub unresolved_dates: Vec<ItemKey>,
    pub unavailable: Vec<ItemKey>,
    pub grouping: GroupingStats,
    pub group_notes: Vec<crate::GroupNote>,
    pub bursts: Vec<crate::Burst>,
    pub unfilled: u32,
}

pub fn plan(
    candidates: &[Candidate],
    adjustments: &[Adjustment],
    settings: &Settings,
) -> Result<Plan, SelectionError> {
    validate(candidates, settings)?;
    let mut review = Vec::new();
    let edits = edits_for_current(candidates, adjustments, &mut review);
    let mut excluded: BTreeSet<_> = adjustments
        .iter()
        .filter_map(|edit| match edit {
            Adjustment::ExcludeContent(content) => Some(*content),
            Adjustment::Media(_) => None,
        })
        .collect();
    let mut forced = BTreeMap::new();
    let mut forced_content = BTreeSet::new();
    for candidate in candidates {
        let Some(edit) = edits.valid.get(&candidate.key) else {
            continue;
        };
        if edit.decision == Some(ManualDecision::Exclude) {
            excluded.insert(candidate.content);
        }
        if let Some(reason) = edit.reason() {
            if candidate.available {
                forced_content.insert(candidate.content);
                forced.insert(
                    candidate.key,
                    Prepared::new(candidate, Some(edit)).slot(reason),
                );
            } else {
                review.push(Review {
                    target: candidate.key,
                    reason: ReviewReason::Unavailable,
                });
            }
        }
    }

    let mut eligible = BTreeMap::new();
    let mut exact = BTreeMap::new();
    let mut unresolved_dates = Vec::new();
    let mut undated = Vec::new();
    let mut dated_content = BTreeSet::new();
    let mut unavailable = Vec::new();
    for candidate in candidates {
        if !candidate.available {
            unavailable.push(candidate.key);
            continue;
        }
        if edits.blocked.contains(&candidate.key.media) {
            continue;
        }
        let prepared = Prepared::new(candidate, edits.valid.get(&candidate.key).copied());
        let is_forced = forced.contains_key(&candidate.key);
        let Some(time) = prepared.capture else {
            if !is_forced
                && !excluded.contains(&candidate.content)
                && !forced_content.contains(&candidate.content)
            {
                unresolved_dates.push(candidate.key);
                undated.push(prepared);
            }
            continue;
        };
        dated_content.insert(candidate.content);
        if !settings.period.contains(time.day()) {
            if is_forced {
                review.push(Review {
                    target: candidate.key,
                    reason: ReviewReason::OutsidePeriod,
                });
            }
            continue;
        }
        if is_forced {
            eligible.insert(candidate.key, prepared);
        } else if !excluded.contains(&candidate.content)
            && !forced_content.contains(&candidate.content)
        {
            let best = exact.entry(candidate.content).or_insert(prepared);
            if prepared.order_key() < best.order_key() {
                *best = prepared;
            }
        }
    }
    for candidate in exact.into_values() {
        eligible.insert(candidate.candidate.key, candidate);
    }
    let grouping = group_entries(
        eligible.values().filter_map(Prepared::timed).collect(),
        settings,
    );

    let mut event_slots: BTreeMap<Day, BTreeMap<EventKey, Vec<Slot>>> = BTreeMap::new();
    for burst in &grouping.bursts {
        let mut occupied = false;
        for key in &burst.members {
            if let Some(slot) = forced.get_mut(key) {
                slot.event = Some(burst.event);
                slot.burst_anchor = Some(burst.anchor);
                let day = slot.capture.expect("grouped pinned photo").day();
                event_slots
                    .entry(day)
                    .or_default()
                    .entry(burst.event)
                    .or_default()
                    .push(*slot);
                occupied = true;
            }
        }
        if !occupied {
            let mut slot = eligible[&burst.representative].slot(SlotReason::RoundRobin);
            slot.event = Some(burst.event);
            slot.burst_anchor = Some(burst.anchor);
            let day = slot.capture.expect("grouped daytime candidate").day();
            event_slots
                .entry(day)
                .or_default()
                .entry(burst.event)
                .or_default()
                .push(slot);
        }
    }
    let by_key: BTreeMap<_, _> = candidates.iter().map(|c| (c.key, c)).collect();
    let available = event_slots
        .into_iter()
        .map(|(day, events)| (day, day_queues(events, &by_key, settings)))
        .collect();
    let slots: Vec<_> = forced.into_values().collect();
    let mut allocation = Allocation::new(slots, available, settings);
    allocation.pin_conflicts(&excluded, &mut review);
    allocation.sparse_time_bins();
    allocation.round_robin();
    if allocation.remaining() > 0 && !undated.is_empty() {
        // Do not reintroduce a dated copy that lost its slot to a period or quota.
        undated.retain(|item| !dated_content.contains(&item.candidate.content));
        allocation.fill_undated(undated, &by_key);
    }

    let mut slots = allocation.slots;
    apply_order(&mut slots, &edits.valid, &by_key, &mut review);
    describe(&mut slots, &grouping.bursts, &by_key, settings);
    review.sort_unstable();
    unresolved_dates.sort_unstable();
    unavailable.sort_unstable();
    Ok(Plan {
        algorithm_version: crate::SELECTION_VERSION,
        normalization_version: crate::IMAGE_NORMALIZATION_VERSION,
        image_hash_version: crate::IMAGE_HASH_VERSION,
        metric_version: crate::FEATURE_VERSION,
        settings: *settings,
        unfilled: settings.target.saturating_sub(slots.len() as u32),
        slots,
        review,
        unresolved_dates,
        unavailable,
        grouping: grouping.stats,
        group_notes: grouping.notes,
        bursts: grouping.bursts,
    })
}

struct Edits<'a> {
    valid: BTreeMap<ItemKey, &'a MediaAdjustment>,
    blocked: BTreeSet<MediaId>,
}

fn edits_for_current<'a>(
    candidates: &[Candidate],
    adjustments: &'a [Adjustment],
    review: &mut Vec<Review>,
) -> Edits<'a> {
    let current: BTreeMap<_, _> = candidates
        .iter()
        .map(|entry| (entry.key.media, entry.key))
        .collect();
    let mut valid = BTreeMap::new();
    let mut blocked = BTreeSet::new();
    for adjustment in adjustments {
        let Adjustment::Media(edit) = adjustment else {
            continue;
        };
        let reason = match current.get(&edit.target.media) {
            None => Some(ReviewReason::MissingTarget),
            Some(key) if *key != edit.target => Some(ReviewReason::StaleRevision),
            _ if valid.insert(edit.target, edit).is_some() => Some(ReviewReason::CompetingEdits),
            _ => None,
        };
        if let Some(reason) = reason {
            blocked.insert(edit.target.media);
            review.push(Review {
                target: edit.target,
                reason,
            });
        }
    }
    valid.retain(|key, _| !blocked.contains(&key.media));
    Edits { valid, blocked }
}

#[derive(Clone, Copy)]
struct Prepared<'a> {
    candidate: &'a Candidate,
    capture: Option<CivilTime>,
    event: Option<i64>,
    separate_burst: bool,
    manual: bool,
}

impl<'a> Prepared<'a> {
    fn new(candidate: &'a Candidate, edit: Option<&MediaAdjustment>) -> Self {
        Self {
            candidate,
            capture: edit
                .and_then(|edit| edit.capture)
                .or(candidate.capture.time()),
            event: edit.and_then(|edit| edit.event),
            separate_burst: edit.is_some_and(|edit| edit.separate_burst),
            manual: edit.is_some_and(|edit| edit.reason().is_some()),
        }
    }

    fn slot(self, reason: SlotReason) -> Slot {
        Slot {
            key: self.candidate.key,
            content: self.candidate.content,
            capture: self.capture,
            event: self.event.map(EventKey::Manual),
            burst_anchor: None,
            reason,
            quality: self.candidate.features.quality,
            detail: SlotDetail::default(),
        }
    }

    fn timed(&self) -> Option<TimedCandidate<'a>> {
        Some(TimedCandidate {
            candidate: self.candidate,
            time: self.capture?,
            event: self.event,
            separate_burst: self.separate_burst,
            manual: self.manual,
        })
    }

    fn order_key(self) -> (Option<CivilTime>, ItemKey) {
        (self.capture, self.candidate.key)
    }
}

type Month = (u16, u8);
struct DayQueue {
    events: BTreeMap<EventKey, EventQueue>,
    turns: BTreeSet<(u64, usize, EventKey)>,
}

struct EventQueue {
    slots: VecDeque<Slot>,
    weight: u64,
    priority: usize,
}

fn day_queues(
    events: BTreeMap<EventKey, Vec<Slot>>,
    candidates: &BTreeMap<ItemKey, &Candidate>,
    settings: &Settings,
) -> DayQueue {
    let mut queues = BTreeMap::new();
    let mut centers = Vec::new();
    for (event, mut slots) in events {
        slots.sort_unstable_by_key(chronology);
        let mut samples: Vec<_> = slots
            .iter()
            .map(|slot| Sample {
                photo: candidates[&slot.key],
                position: u64::from(slot.capture.unwrap().millis()),
                selected: slot.reason != SlotReason::RoundRobin,
            })
            .collect();
        let middle = slots.len() / 2;
        centers.push((
            event,
            Sample {
                photo: samples[middle].photo,
                position: samples[middle].position,
                selected: samples.iter().any(|s| s.selected),
            },
        ));
        let active = active_timeline(&mut samples);
        let mut order: Vec<_> = spread(&samples, settings.prefer_people).collect();
        prefer_clear_neighbors(&mut order, &slots, &samples, settings.prefer_people);
        queues.insert(
            event,
            EventQueue {
                weight: weight(settings.style, slots.len(), active),
                slots: order
                    .into_iter()
                    .take(settings.target as usize)
                    .map(|i| slots[i])
                    .collect(),
                priority: usize::MAX,
            },
        );
    }
    centers.sort_unstable_by_key(|(event, s)| (s.position, *event));
    let (keys, mut samples): (Vec<_>, Vec<_>) = centers.into_iter().unzip();
    active_timeline(&mut samples);
    for (priority, i) in spread(&samples, false).enumerate() {
        queues.get_mut(&keys[i]).unwrap().priority = priority;
    }
    let turns = queues
        .iter()
        .filter(|(_, q)| !q.slots.is_empty())
        .map(|(&event, q)| (0, q.priority, event))
        .collect();
    DayQueue {
        events: queues,
        turns,
    }
}

/// Keep the timeline allocation, but allow a clearer shot of the same moment
/// to take a soft shot's turn. Only automatic entries appear in `order`.
fn prefer_clear_neighbors(
    order: &mut [usize],
    slots: &[Slot],
    samples: &[Sample<'_>],
    people: bool,
) {
    let mut ranks = vec![usize::MAX; slots.len()];
    for (rank, &index) in order.iter().enumerate() {
        ranks[index] = rank;
    }
    for rank in 0..order.len() {
        let index = order[rank];
        let photo = samples[index].photo;
        let quality = photo.features.quality;
        let texture = photo.features.texture;
        // Flat or low-contrast scenes naturally have little fine detail.
        if quality.sharpness > 350
            || quality.high_frequency > 8
            || texture.interdecile_range < 80
            || texture.edge_permille < 250
        {
            continue;
        }
        let time = slots[index].capture.unwrap().millis();
        let start = index.saturating_sub(8);
        let end = (index + 9).min(slots.len());
        let replacement = (start..end)
            .filter(|&i| {
                let other = samples[i].photo;
                let clearer = other.features.quality;
                ranks[i] != usize::MAX
                    && ranks[i] > rank
                    && time.abs_diff(slots[i].capture.unwrap().millis()) <= 30_000
                    && clearer.sharpness >= quality.sharpness + 40
                    && clearer.high_frequency >= 12
                    // Avoid trading a little extra detail for a badly exposed
                    // or much lower resolution frame (quality is out of 100,000).
                    && clearer.weighted() + 5_000 >= quality.weighted()
                    && !clearer.shaken(clearer.sharpness)
                    && (!people || other.people_score >= photo.people_score)
            })
            .min_by_key(|&i| ranks[i]);
        if let Some(i) = replacement {
            order.swap(rank, ranks[i]);
            ranks.swap(index, i);
        }
    }
}

struct Allocation<'a> {
    slots: Vec<Slot>,
    days: BTreeMap<Day, DayQueue>,
    day_usage: BTreeMap<Day, u32>,
    month_usage: BTreeMap<Month, u32>,
    event_usage: BTreeMap<EventKey, u32>,
    settings: &'a Settings,
}

impl<'a> Allocation<'a> {
    fn new(slots: Vec<Slot>, days: BTreeMap<Day, DayQueue>, settings: &'a Settings) -> Self {
        Self {
            slots,
            days,
            settings,
            day_usage: BTreeMap::new(),
            month_usage: BTreeMap::new(),
            event_usage: BTreeMap::new(),
        }
    }

    fn charge(&mut self, slot: Slot) {
        if let Some(time) = slot.capture {
            *self.day_usage.entry(time.day()).or_default() += 1;
            *self.month_usage.entry(time.day().month()).or_default() += 1;
        }
        if let Some(event) = slot.event {
            *self.event_usage.entry(event).or_default() += 1;
        }
    }

    fn pin_conflicts(&mut self, excluded: &BTreeSet<ExactContent>, review: &mut Vec<Review>) {
        let mut content = BTreeSet::new();
        let mut bursts = BTreeSet::new();
        for index in 0..self.slots.len() {
            let slot = self.slots[index];
            let day = slot.capture.map(CivilTime::day);
            for (conflict, reason) in [
                (
                    excluded.contains(&slot.content),
                    ReviewReason::ContentExcluded,
                ),
                (
                    !content.insert(slot.content),
                    ReviewReason::DuplicateContent,
                ),
                (
                    slot.burst_anchor
                        .is_some_and(|anchor| !bursts.insert(anchor)),
                    ReviewReason::BurstCap,
                ),
                (
                    slot.event
                        .is_some_and(|event| self.event_used(event) >= self.settings.per_event),
                    ReviewReason::EventCap,
                ),
                (
                    day.is_some_and(|value| self.day_used(value) >= self.settings.per_day),
                    ReviewReason::DayCap,
                ),
                (
                    day.is_some_and(|value| self.month_full(value.month())),
                    ReviewReason::MonthCap,
                ),
                (
                    index >= self.settings.target as usize,
                    ReviewReason::TotalCap,
                ),
            ] {
                if conflict {
                    review.push(Review {
                        target: slot.key,
                        reason,
                    });
                }
            }
            self.charge(slot);
        }
    }

    fn remaining(&self) -> usize {
        (self.settings.target as usize).saturating_sub(self.slots.len())
    }

    fn event_used(&self, event: EventKey) -> u32 {
        self.event_usage.get(&event).copied().unwrap_or(0)
    }

    fn day_used(&self, day: Day) -> u32 {
        self.day_usage.get(&day).copied().unwrap_or(0)
    }

    fn month_used(&self, month: Month) -> u32 {
        self.month_usage.get(&month).copied().unwrap_or(0)
    }

    fn month_full(&self, month: Month) -> bool {
        self.settings
            .per_month
            .is_some_and(|limit| self.month_used(month) >= limit)
    }

    fn take_day(&mut self, day: Day, reason: SlotReason) -> bool {
        if self.day_used(day) >= self.settings.per_day || self.month_full(day.month()) {
            return false;
        }
        let day = self.days.get_mut(&day).expect("existing day");
        while let Some((previous_share, priority, event)) = day.turns.pop_first() {
            let used = self.event_usage.get(&event).copied().unwrap_or(0);
            if used >= self.settings.per_event {
                continue;
            }
            let queue = day.events.get_mut(&event).expect("queued event");
            let share = share_used(used, queue.weight);
            // Pins and a manual event spanning several dates share one cap.
            // Their counts only increase, so update a stale turn at the front.
            if share != previous_share {
                day.turns.insert((share, priority, event));
                continue;
            }
            let mut slot = queue.slots.pop_front().expect("nonempty event");
            if !queue.slots.is_empty() {
                day.turns
                    .insert((share_used(used + 1, queue.weight), priority, event));
            }
            slot.reason = reason;
            self.charge(slot);
            self.slots.push(slot);
            return true;
        }
        false
    }

    fn sparse_time_bins(&mut self) {
        let remaining = self.remaining();
        let mut days: BTreeMap<u32, Day> = self
            .days
            .keys()
            .copied()
            .filter(|day| self.day_used(*day) == 0 && !self.month_full(day.month()))
            .map(|day| (day.ordinal(), day))
            .collect();
        if remaining == 0 || days.len() <= remaining {
            return;
        }
        let mut period = self.settings.period;
        // Spread picks across the observed dates when a project leaves an endpoint open.
        let used_days = self.day_usage.range(period.first..=period.last);
        if period.first == Day::MIN {
            let first_used = used_days.clone().next().map(|(day, _)| day);
            if let Some(first) = self.days.keys().next().into_iter().chain(first_used).min() {
                period.first = *first;
            }
        }
        if period.last == Day::MAX {
            let last_used = used_days.clone().next_back().map(|(day, _)| day);
            if let Some(last) = self
                .days
                .keys()
                .next_back()
                .into_iter()
                .chain(last_used)
                .max()
            {
                period.last = *last;
            }
        }
        let first = u64::from(period.first.ordinal());
        let width = u64::from(period.last.ordinal()) - first + 1;
        let count = u64::from(self.settings.target);
        let used: BTreeSet<u64> = self
            .day_usage
            .keys()
            .filter(|day| self.settings.period.contains(**day))
            .map(|day| (u64::from(day.ordinal()) - first) * count / width)
            .collect();
        let open_bins: Vec<u64> = (0..count).filter(|bin| !used.contains(bin)).collect();
        for index in 0..remaining {
            let bin = open_bins[(2 * index + 1) * open_bins.len() / (2 * remaining)];
            let center = (2 * first * count + (2 * bin + 1) * width).saturating_sub(count);
            let scale = 2 * count;
            while let Some(day) = nearest(&days, center, scale) {
                days.remove(&day.ordinal());
                if self.take_day(day, SlotReason::TimeBin) {
                    break;
                }
            }
        }
    }

    fn round_robin(&mut self) {
        let mut days_by_month: BTreeMap<Month, BTreeSet<(u64, Day)>> = BTreeMap::new();
        let mut day_weights = BTreeMap::new();
        let mut month_weights = BTreeMap::new();
        for (&day, events) in &self.days {
            let weight = events.events.values().map(|e| e.weight).sum();
            day_weights.insert(day, weight);
            *month_weights.entry(day.month()).or_insert(0) += weight;
            let used = self.day_used(day);
            if used < self.settings.per_day {
                days_by_month
                    .entry(day.month())
                    .or_default()
                    .insert((share_used(used, weight), day));
            }
        }
        let mut months: BTreeSet<_> = days_by_month
            .keys()
            .filter(|&&month| !self.month_full(month))
            .map(|&month| {
                (
                    share_used(self.month_used(month), month_weights[&month]),
                    month,
                )
            })
            .collect();
        while self.remaining() > 0
            && let Some((_, month)) = months.pop_first()
        {
            let days = days_by_month.get_mut(&month).expect("existing month");
            while let Some((_, day)) = days.pop_first() {
                if self.take_day(day, SlotReason::RoundRobin) {
                    let used = self.day_used(day);
                    if used < self.settings.per_day {
                        days.insert((share_used(used, day_weights[&day]), day));
                    }
                    break;
                }
            }
            if !days.is_empty() && !self.month_full(month) {
                months.insert((
                    share_used(self.month_used(month), month_weights[&month]),
                    month,
                ));
            }
        }
    }
}

fn nearest(days: &BTreeMap<u32, Day>, center: u64, scale: u64) -> Option<Day> {
    let before = (center / scale) as u32;
    days.range(..=before)
        .next_back()
        .into_iter()
        .chain(days.range((before + 1)..).next())
        .min_by_key(|&(ordinal, _)| ((u64::from(*ordinal) * scale).abs_diff(center), *ordinal))
        .map(|(_, day)| *day)
}

fn chronology(slot: &Slot) -> (bool, Option<CivilTime>, [u8; 32], ItemKey) {
    (
        slot.capture.is_none(),
        slot.capture,
        slot.content.sha256,
        slot.key,
    )
}

fn apply_order(
    slots: &mut [Slot],
    edits: &BTreeMap<ItemKey, &MediaAdjustment>,
    candidates: &BTreeMap<ItemKey, &Candidate>,
    review: &mut Vec<Review>,
) {
    slots.sort_unstable_by_key(|slot| {
        let (undated, capture, hash, key) = chronology(slot);
        let origin = undated.then(|| {
            let item = candidates[&key];
            (item.folder, item.sequence.is_none(), item.sequence)
        });
        (undated, capture, origin, hash, key)
    });
    let mut requests: BTreeMap<usize, Vec<ItemKey>> = BTreeMap::new();
    for slot in slots.iter() {
        if let Some(position) = edits.get(&slot.key).and_then(|edit| edit.order) {
            if position as usize >= slots.len() {
                review.push(Review {
                    target: slot.key,
                    reason: ReviewReason::OrderOutOfRange,
                });
            } else {
                requests
                    .entry(position as usize)
                    .or_default()
                    .push(slot.key);
            }
        }
    }
    let mut positions = BTreeMap::new();
    for (position, requested) in requests {
        if requested.len() == 1 {
            positions.insert(requested[0], position);
        } else {
            review.extend(requested.into_iter().map(|target| Review {
                target,
                reason: ReviewReason::OrderConflict,
            }));
        }
    }
    let mut ordered = vec![None; slots.len()];
    for slot in slots
        .iter()
        .filter(|slot| positions.contains_key(&slot.key))
    {
        ordered[positions[&slot.key]] = Some(*slot);
    }
    let mut remaining = slots
        .iter()
        .copied()
        .filter(|slot| !positions.contains_key(&slot.key));
    for item in &mut ordered {
        if item.is_none() {
            *item = remaining.next();
        }
    }
    for (index, slot) in ordered.into_iter().enumerate() {
        slots[index] = slot.expect("all slots retained");
    }
}

fn describe(
    slots: &mut [Slot],
    bursts: &[crate::Burst],
    candidates: &BTreeMap<ItemKey, &Candidate>,
    settings: &Settings,
) {
    let by_anchor: BTreeMap<_, _> = bursts.iter().map(|burst| (burst.anchor, burst)).collect();
    let mut scene_choices: BTreeMap<EventKey, u32> = BTreeMap::new();
    for burst in bursts {
        *scene_choices.entry(burst.event).or_default() += 1;
    }
    for slot in slots {
        let burst = slot.burst_anchor.and_then(|anchor| by_anchor.get(&anchor));
        let own = slot.quality;
        let avoided_shake = burst.is_some_and(|burst| {
            let sharpest = burst
                .members
                .iter()
                .filter_map(|key| candidates.get(key))
                .map(|member| member.features.quality.sharpness)
                .max()
                .unwrap_or_default();
            !own.shaken(sharpest)
                && burst
                    .members
                    .iter()
                    .filter(|&&key| key != slot.key)
                    .filter_map(|key| candidates.get(key))
                    .any(|member| {
                        let quality = member.features.quality;
                        quality.shaken(sharpest) && quality.weighted() > own.weighted()
                    })
        });
        slot.detail = SlotDetail {
            group_size: burst.map_or(1, |burst| burst.members.len() as u32),
            similar_scenes: burst.map_or(1, |burst| burst.scenes),
            scene_choices: slot
                .event
                .and_then(|event| scene_choices.get(&event).copied())
                .unwrap_or(0),
            avoided_shake,
            people: settings.prefer_people
                && candidates
                    .get(&slot.key)
                    .is_some_and(|candidate| candidate.people_score >= PEOPLE_DETAIL),
            new_place: burst.is_some_and(|burst| burst.moved),
        };
    }
}
