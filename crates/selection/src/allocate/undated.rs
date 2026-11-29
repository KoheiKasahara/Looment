use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::{Allocation, Prepared, SlotReason};
use crate::spread::{Activity, Sample, share_used, spread, weight};
use crate::{Candidate, EventKey, ExactContent, Features, ItemKey, Similarity};

#[derive(Default)]
struct SeenPhotos<'a> {
    content: BTreeSet<ExactContent>,
    features: Vec<&'a Features>,
    hash_parts: BTreeMap<(usize, u16), Vec<&'a Features>>,
}

impl<'a> SeenPhotos<'a> {
    fn add(&mut self, photo: &'a Candidate, compare: bool, similarity: Similarity) {
        self.content.insert(photo.content);
        if !compare || !photo.features.texture.usable() || similarity == Similarity::Disabled {
            return;
        }
        if let Some(parts) = hash_parts(&photo.features, similarity) {
            for part in parts {
                self.hash_parts
                    .entry(part)
                    .or_default()
                    .push(&photo.features);
            }
        } else {
            self.features.push(&photo.features);
        }
    }

    fn contains(&self, item: Prepared<'_>, similarity: Similarity) -> bool {
        if self.content.contains(&item.candidate.content) {
            return true;
        }
        let features = &item.candidate.features;
        if item.separate_burst || !features.texture.usable() || similarity == Similarity::Disabled {
            return false;
        }
        if let Some(parts) = hash_parts(features, similarity) {
            parts
                .into_iter()
                .filter_map(|part| self.hash_parts.get(&part))
                .flatten()
                .any(|other| similarity.matches(features, other))
        } else {
            self.features
                .iter()
                .any(|other| similarity.matches(features, other))
        }
    }
}

/// With at most four differing bits, at least one of five disjoint
/// pieces must match exactly. This avoids an all-pairs scan in numbered albums.
fn hash_parts(features: &Features, similarity: Similarity) -> Option<[(usize, u16); 5]> {
    let hash = match similarity {
        Similarity::Hashes {
            max_dhash: 0..=4, ..
        }
        | Similarity::DHash { max: 0..=4 } => features.dhash,
        Similarity::Hashes {
            max_phash: 0..=4, ..
        }
        | Similarity::PHash { max: 0..=4 } => features.phash,
        _ => return None,
    };
    let bits = u64::from_le_bytes(hash);
    Some(std::array::from_fn(|part| {
        (part, ((bits >> (13 * part)) & 0x1fff) as u16)
    }))
}

impl Allocation<'_> {
    pub(super) fn fill_undated<'b>(
        &mut self,
        mut pool: Vec<Prepared<'b>>,
        candidates: &BTreeMap<ItemKey, &'b Candidate>,
    ) {
        let settings = self.settings;
        let group_of = |photo: &Candidate| (photo.folder, photo.sequence.map(|(series, _)| series));
        let mut groups: BTreeMap<_, Vec<(Prepared<'b>, bool)>> = BTreeMap::new();
        let mut selected = SeenPhotos::default();
        for slot in &self.slots {
            let photo = candidates[&slot.key];
            selected.add(photo, true, settings.similarity);
            if slot.capture.is_none() {
                groups
                    .entry(group_of(photo))
                    .or_default()
                    .push((Prepared::new(photo, None), true));
            }
        }
        pool.sort_unstable_by_key(|item| {
            (
                Reverse(item.candidate.representative_score(settings.prefer_people)),
                item.candidate.key,
            )
        });
        // Deduplicate before calculating shares and ordinal positions. Keep
        // alternatives with different manual event caps until a slot is charged.
        let mut representatives: BTreeMap<_, SeenPhotos> = BTreeMap::new();
        for item in pool {
            if item
                .event
                .is_some_and(|e| self.event_used(EventKey::Manual(e)) >= settings.per_event)
                || selected.contains(item, settings.similarity)
            {
                continue;
            }
            let seen = representatives.entry(item.event).or_default();
            if seen.contains(item, settings.similarity) {
                continue;
            }
            seen.add(item.candidate, !item.separate_burst, settings.similarity);
            groups
                .entry(group_of(item.candidate))
                .or_default()
                .push((item, false));
        }
        let mut queues = BTreeMap::new();
        let mut turns = BTreeSet::new();
        for (group, mut members) in groups {
            let used = members.iter().filter(|(_, pin)| *pin).count() as u32;
            let w = weight(settings.style, members.len(), Activity::default());
            let queue: VecDeque<_> = if group.1.is_some() {
                members.sort_unstable_by_key(|(p, _)| (p.candidate.sequence, p.candidate.key));
                let samples: Vec<_> = members
                    .iter()
                    .enumerate()
                    .map(|(i, (p, pin))| Sample {
                        photo: p.candidate,
                        position: 1000 * i as u64,
                        selected: *pin,
                    })
                    .collect();
                spread(&samples, settings.prefer_people)
                    .map(|i| members[i].0)
                    .collect()
            } else {
                members
                    .into_iter()
                    .filter_map(|(p, pin)| (!pin).then_some(p))
                    .collect()
            };
            if !queue.is_empty() {
                turns.insert((share_used(used, w), group));
                queues.insert(group, (queue, used, w));
            }
        }
        while self.remaining() > 0
            && let Some((_, group)) = turns.pop_first()
        {
            let (queue, used, w) = queues.get_mut(&group).unwrap();
            while let Some(item) = queue.pop_front() {
                let slot = item.slot(SlotReason::Undated);
                if slot
                    .event
                    .is_some_and(|e| self.event_used(e) >= settings.per_event)
                    || selected.contains(item, settings.similarity)
                {
                    continue;
                }
                selected.add(item.candidate, !item.separate_burst, settings.similarity);
                self.charge(slot);
                self.slots.push(slot);
                *used += 1;
                if !queue.is_empty() {
                    turns.insert((share_used(*used, *w), group));
                }
                break;
            }
        }
    }
}
