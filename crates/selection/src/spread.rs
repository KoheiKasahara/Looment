//! Progressively cover the occupied parts of a timeline. Existing manual choices
//! are landmarks, so adding an automatic slot can cover the gap between them.
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::ops::Range;

use crate::{Candidate, SelectionStyle, hamming};

pub(crate) struct Sample<'a> {
    pub photo: &'a Candidate,
    pub position: u64,
    pub selected: bool,
}

#[derive(Default)]
pub(crate) struct Activity {
    active_millis: u64,
    variety_millis: u64,
}

const MOMENT_MILLIS: u64 = 2 * 60_000;

pub(crate) fn weight(style: SelectionStyle, count: usize, activity: Activity) -> u64 {
    // Count independent burst representatives. Sublinear growth in Balanced
    // leaves room for short stops; capped gaps avoid counting idle time.
    let count = count as u64;
    match style {
        SelectionStyle::Variety => 16 + 16 * activity.variety_millis / MOMENT_MILLIS,
        SelectionStyle::Balanced => (256 * count + 256 * activity.active_millis / 60_000)
            .isqrt()
            .max(1),
        SelectionStyle::PhotoCount => 16 * count,
    }
}

pub(crate) fn share_used(used: u32, weight: u64) -> u64 {
    (u64::from(used) << 32) / weight
}

fn similar(a: &Candidate, b: &Candidate) -> bool {
    let (a, b) = (&a.features, &b.features);
    a.texture.usable()
        && b.texture.usable()
        && hamming(a.dhash, b.dhash) <= 12
        && hamming(a.phash, b.phash) <= 12
}

/// Convert capture times (already sorted) to a strictly increasing coordinate.
/// Give distinct compositions a little space even if they share a timestamp.
pub(crate) fn active_timeline(samples: &mut [Sample<'_>]) -> Activity {
    let mut previous: Option<(u64, &Candidate)> = None;
    let mut position = 0;
    let mut activity = Activity::default();
    for sample in samples {
        let time = sample.position;
        if let Some((last, photo)) = previous {
            let gap = (time - last).min(10 * 60_000);
            activity.active_millis += gap;
            // A long break supports one more moment. Extra shots from the
            // same few seconds earn no extra weight just for being numerous.
            activity.variety_millis += gap.min(MOMENT_MILLIS);
            position += gap
                + if similar(sample.photo, photo) {
                    100
                } else {
                    1_000
                };
        }
        previous = Some((time, sample.photo));
        sample.position = position;
    }
    activity
}

/// Highest priority is the interval offering the largest distance from its
/// nearest selected neighbor. Ties use the earlier location.
type Interval = (u64, Reverse<usize>, usize, usize);

pub(crate) fn spread<'a>(
    samples: &'a [Sample<'a>],
    prefer_people: bool,
) -> impl Iterator<Item = usize> + 'a {
    let mut intervals = BinaryHeap::new();
    let mut start = 0;
    for (index, _) in samples.iter().enumerate().filter(|(_, x)| x.selected) {
        push_interval(samples, start..index, prefer_people, &mut intervals);
        start = index + 1;
    }
    push_interval(samples, start..samples.len(), prefer_people, &mut intervals);
    std::iter::from_fn(move || {
        let (_, Reverse(index), start, end) = intervals.pop()?;
        push_interval(samples, start..index, prefer_people, &mut intervals);
        push_interval(samples, index + 1..end, prefer_people, &mut intervals);
        Some(index)
    })
}

fn push_interval(
    samples: &[Sample<'_>],
    range: Range<usize>,
    prefer_people: bool,
    heap: &mut BinaryHeap<Interval>,
) {
    let part = &samples[range.clone()];
    let (Some(first), Some(last)) = (part.first(), part.last()) else {
        return;
    };
    let left = range.start.checked_sub(1).map(|i| &samples[i]);
    let right = samples.get(range.end);
    let center = match (left, right) {
        (Some(a), Some(b)) => u64::midpoint(a.position, b.position),
        (Some(_), None) => last.position,
        (None, Some(_)) => first.position,
        (None, None) => u64::midpoint(first.position, last.position),
    };
    let after = part.partition_point(|s| s.position < center);
    let distance = after
        .checked_sub(1)
        .into_iter()
        .chain((after < part.len()).then_some(after))
        .map(|i| part[i].position.abs_diff(center))
        .min()
        .unwrap();
    // Compare nearby pictures only. Even a perfect portrait cannot pull a
    // selection into an already represented part of a long event.
    let radius = distance + (last.position - first.position) / 8;
    let window_start = part.partition_point(|s| s.position < center.saturating_sub(radius));
    let window_end = part.partition_point(|s| s.position <= center.saturating_add(radius));
    let sharpest = part[window_start..window_end]
        .iter()
        .map(|s| s.photo.features.quality.sharpness)
        .max()
        .unwrap_or_default();
    let best = (window_start..window_end)
        .max_by_key(|&i| {
            let s = &part[i];
            let repeats_neighbor = [left, right]
                .into_iter()
                .flatten()
                .any(|n| similar(s.photo, n.photo));
            let score = s.photo.representative_score(prefer_people, sharpest)
                + if repeats_neighbor { 0 } else { 15_000 };
            (score, Reverse(s.position.abs_diff(center)), Reverse(i))
        })
        .expect("nearest sample is inside the window");
    let selected = part[best].position;
    let separation = [left, right]
        .into_iter()
        .flatten()
        .map(|n| selected.abs_diff(n.position))
        .min()
        .unwrap_or(last.position - first.position);
    heap.push((
        separation,
        Reverse(range.start + best),
        range.start,
        range.end,
    ));
}
