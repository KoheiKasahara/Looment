use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::group::{TimedCandidate, group_entries, validate};
use crate::{
    Candidate, CivilTime, Day, EventKey, ExactContent, Features, GroupingStats, ItemKey, MediaId,
    Metrics, SelectionError, Settings,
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
}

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

    let mut available: BTreeMap<Day, DayQueue> = BTreeMap::new();
    for burst in &grouping.bursts {
        let mut occupied = false;
        for key in &burst.members {
            if let Some(slot) = forced.get_mut(key) {
                slot.event = Some(burst.event);
                slot.burst_anchor = Some(burst.anchor);
                occupied = true;
            }
        }
        if !occupied {
            let mut slot = eligible[&burst.representative].slot(SlotReason::RoundRobin);
            slot.event = Some(burst.event);
            slot.burst_anchor = Some(burst.anchor);
            let day = slot.capture.expect("grouped daytime candidate").day();
            available
                .entry(day)
                .or_default()
                .entry(burst.event)
                .or_default()
                .push_back(slot);
        }
    }
    for events in available.values_mut() {
        for queue in events.values_mut() {
            queue.make_contiguous().sort_unstable_by_key(chronology);
        }
    }
    let slots: Vec<_> = forced.into_values().collect();
    let mut allocation = Allocation::new(slots, available, settings);
    allocation.pin_conflicts(&excluded, &mut review);
    allocation.sparse_time_bins();
    allocation.round_robin();
    if allocation.remaining() > 0 && !undated.is_empty() {
        // Do not reintroduce a dated copy that lost its slot to a period or quota.
        undated.retain(|item| !dated_content.contains(&item.candidate.content));
        allocation.fill_undated(undated, candidates);
    }

    let mut slots = allocation.slots;
    apply_order(&mut slots, &edits.valid, &mut review);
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
        }
    }

    fn timed(&self) -> Option<TimedCandidate<'a>> {
        Some(TimedCandidate {
            candidate: self.candidate,
            time: self.capture?,
            event: self.event,
            separate_burst: self.separate_burst,
        })
    }

    fn order_key(self) -> (Option<CivilTime>, ItemKey) {
        (self.capture, self.candidate.key)
    }
}

type Month = (u16, u8);
type DayQueue = BTreeMap<EventKey, VecDeque<Slot>>;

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

    fn fill_undated(&mut self, mut pool: Vec<Prepared<'_>>, candidates: &[Candidate]) {
        pool.sort_unstable_by_key(|item| {
            (
                std::cmp::Reverse(item.candidate.features.quality.weighted()),
                item.candidate.key,
            )
        });
        let selected: BTreeSet<_> = self.slots.iter().map(|slot| slot.key).collect();
        let mut representatives: Vec<&Features> = candidates
            .iter()
            .filter(|item| selected.contains(&item.key) && item.features.texture.usable())
            .map(|item| &item.features)
            .collect();
        let mut contents: BTreeSet<_> = self.slots.iter().map(|slot| slot.content).collect();
        for item in pool {
            if self.remaining() == 0 {
                break;
            }
            let slot = item.slot(SlotReason::Undated);
            if slot
                .event
                .is_some_and(|event| self.event_used(event) >= self.settings.per_event)
                || contents.contains(&slot.content)
            {
                continue;
            }
            let features = &item.candidate.features;
            if features.texture.usable() && !item.separate_burst {
                if representatives
                    .iter()
                    .any(|other| self.settings.similarity.matches(features, other))
                {
                    continue;
                }
                representatives.push(features);
            }
            contents.insert(slot.content);
            self.charge(slot);
            self.slots.push(slot);
        }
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
        let Some((event, _)) = self.days[&day]
            .iter()
            .filter(|(key, queue)| {
                !queue.is_empty() && self.event_used(**key) < self.settings.per_event
            })
            .min_by_key(|(key, queue)| (self.event_used(**key), chronology(&queue[0]), **key))
        else {
            return false;
        };
        let event = *event;
        let mut slot = self
            .days
            .get_mut(&day)
            .expect("existing day")
            .get_mut(&event)
            .expect("existing event")
            .pop_front()
            .expect("nonempty event");
        slot.reason = reason;
        self.charge(slot);
        self.slots.push(slot);
        true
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
        let mut days_by_month: BTreeMap<Month, BTreeSet<(u32, Day)>> = BTreeMap::new();
        for &day in self.days.keys() {
            let used = self.day_used(day);
            if used < self.settings.per_day {
                days_by_month
                    .entry(day.month())
                    .or_default()
                    .insert((used, day));
            }
        }
        let mut months: BTreeSet<_> = days_by_month
            .keys()
            .filter(|&&month| !self.month_full(month))
            .map(|&month| (self.month_used(month), month))
            .collect();
        while self.remaining() > 0
            && let Some((_, month)) = months.pop_first()
        {
            let days = days_by_month.get_mut(&month).expect("existing month");
            while let Some((_, day)) = days.pop_first() {
                if self.take_day(day, SlotReason::RoundRobin) {
                    let used = self.day_used(day);
                    if used < self.settings.per_day {
                        days.insert((used, day));
                    }
                    break;
                }
            }
            if !days.is_empty() && !self.month_full(month) {
                months.insert((self.month_used(month), month));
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
    review: &mut Vec<Review>,
) {
    slots.sort_unstable_by_key(chronology);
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
