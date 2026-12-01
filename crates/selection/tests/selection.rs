use std::io::Cursor;

use looment_selection::*;

fn day(month: u8, date: u8) -> Day {
    Day::new(2026, month, date).unwrap()
}

fn when(date: Day, seconds: u32, offset: Option<i16>) -> CivilTime {
    CivilTime::new(date, seconds * 1000, offset).unwrap()
}

fn photo(id: i64, date: Day, seconds: u32, hash: u64) -> Candidate {
    let bits = hash.to_le_bytes();
    let mut sha256 = [0; 32];
    sha256[..8].copy_from_slice(&id.to_le_bytes());
    Candidate {
        key: ItemKey {
            media: MediaId(id),
            revision: RevisionId(1),
        },
        content: ExactContent {
            sha256,
            byte_length: 100,
            byte_variant: 0,
        },
        capture: Capture::Trusted(when(date, seconds, None)),
        features: Features {
            dhash: bits,
            phash: bits,
            quality: Metrics::default(),
            texture: Texture {
                interdecile_range: 60,
                edge_permille: 250,
            },
            tile: None,
        },
        available: true,
        folder: 0,
        sequence: None,
        people_score: 0,
        place: None,
    }
}

fn config(last: Day, target: u32) -> Settings {
    Settings {
        similarity: Similarity::Disabled,
        ..Settings::for_period(
            Period {
                first: day(1, 1),
                last,
            },
            target,
        )
    }
}

fn adjust(candidate: &Candidate, decision: ManualDecision, order: Option<u32>) -> Adjustment {
    Adjustment::Media(MediaAdjustment {
        decision: Some(decision),
        order,
        ..MediaAdjustment::for_item(candidate.key)
    })
}

#[test]
fn exact_falls_through_same_size_and_same_edges_to_sha256() {
    let mut changed = vec![17; 16_000];
    let base = changed.clone();
    changed[8000] += 1;
    let mut different_edges = base.clone();
    different_edges[0] += 1;
    let data = [base.clone(), base, changed, different_edges, vec![0; 200]];
    let entries: Vec<_> = data
        .iter()
        .enumerate()
        .map(|(index, bytes)| ExactCandidate {
            key: photo(index as i64, day(1, 1), 0, 0).key,
            byte_length: bytes.len() as u64,
        })
        .collect();
    let report = find_exact(&entries, true, |key| {
        Ok(Cursor::new(data[key.media.0 as usize].as_slice()))
    });
    assert!(report.skipped.is_empty());
    assert_eq!(report.groups.len(), 1);
    assert_eq!(report.groups[0].members, [entries[0].key, entries[1].key]);
    assert_eq!(report.groups[0].content.byte_length, 16_000);
    assert_eq!(report.reads.partial_inputs, 4);
    assert_eq!(report.reads.partial_bytes, 4 * 8192);
    assert_eq!(report.reads.full_inputs, 3);
    assert_eq!(report.reads.full_bytes, 3 * 16_000);
    assert_eq!(report.reads.verified_pairs, 1);
    assert_eq!(report.reads.verification_bytes, 32_000);
}

#[test]
fn default_requires_both_distances_at_most_four_and_usable_texture() {
    let date = day(1, 10);
    let mut entries = [
        photo(1, date, 10, 0),
        photo(2, date, 11, 0b1111),
        photo(3, date, 12, 0),
        photo(4, date, 13, 0),
    ];
    entries[2].features.phash[0] = 0b11111;
    entries[3].features.texture = Texture::default();
    let policy = Settings::for_period(
        Period {
            first: date,
            last: date,
        },
        4,
    );
    assert_eq!(
        policy.similarity,
        Similarity::Hashes {
            max_dhash: 4,
            max_phash: 4
        }
    );
    let result = group(&entries, &policy).unwrap();
    assert_eq!(result.bursts.len(), 3);
    assert_eq!(result.bursts[0].members, [entries[0].key, entries[1].key]);
    assert_eq!(result.stats.low_texture_items, 1);
    assert_eq!(
        result.notes,
        [GroupNote {
            item: entries[3].key,
            reason: GroupReason::LowTexture
        }]
    );
}

#[test]
fn a_b_c_chain_does_not_change_anchor_when_quality_representative_changes() {
    let date = day(1, 10);
    let mut candidates = [
        photo(1, date, 10, 0b0000),
        photo(2, date, 11, 0b0011),
        photo(3, date, 12, 0b1111),
    ];
    candidates[1].features.quality.sharpness = 900;
    let settings = Settings {
        similarity: Similarity::Hashes {
            max_dhash: 2,
            max_phash: 2,
        },
        ..config(date, 3)
    };
    let report = group(&candidates, &settings).unwrap();
    assert_eq!(report.bursts.len(), 2);
    assert_eq!(report.bursts[0].anchor, candidates[0].key);
    assert_eq!(report.bursts[0].representative, candidates[1].key);
    assert_eq!(
        report.bursts[0].members,
        [candidates[0].key, candidates[1].key]
    );
    assert_eq!(report.bursts[0].event, report.bursts[1].event);
    let plan = plan(&candidates, &[], &settings).unwrap();
    assert_eq!(
        plan.slots.iter().map(|slot| slot.key).collect::<Vec<_>>(),
        [candidates[1].key, candidates[2].key]
    );
    assert_eq!(plan.unfilled, 1);
}

#[test]
fn day_offset_event_and_burst_span_are_independent() {
    let date = day(1, 2);
    let mut continuous = Vec::new();
    for index in 0..14 {
        continuous.push(photo(index, date, index as u32 * 10, 0));
    }
    let settings = Settings {
        similarity: Similarity::Hashes {
            max_dhash: 0,
            max_phash: 0,
        },
        ..config(day(1, 3), 30)
    };
    let result = group(&continuous, &settings).unwrap();
    assert_eq!(result.bursts.len(), 2);
    assert_eq!(result.bursts[0].members.len(), 13);
    assert_eq!(result.bursts[0].event, result.bursts[1].event);

    let mut events: Vec<_> = (0..10)
        .map(|index| photo(index, date, index as u32 * 1800, 0))
        .collect();
    let mut changed_offset = photo(10, date, 1, 0);
    changed_offset.capture = Capture::Trusted(when(date, 1, Some(0)));
    events.push(changed_offset);
    events.push(photo(11, day(1, 3), 0, 0));
    let result = group(&events, &settings).unwrap();
    assert_eq!(result.bursts.len(), 12);
    assert_eq!(result.bursts[0].event, result.bursts[8].event);
    assert_ne!(result.bursts[8].event, result.bursts[9].event);
    assert_ne!(result.bursts[0].event, result.bursts[10].event);
    assert_ne!(result.bursts[0].event, result.bursts[11].event);
}

#[test]
fn capped_or_ambiguous_comparisons_keep_separate_groups() {
    let date = day(1, 5);
    let small = [
        photo(0, date, 1, 0),
        photo(1, date, 2, 0b1111),
        photo(2, date, 3, 0b0011),
    ];
    let settings = Settings {
        similarity: Similarity::Hashes {
            max_dhash: 2,
            max_phash: 2,
        },
        ..config(date, 5)
    };
    let outcome = group(&small, &settings).unwrap();
    assert_eq!(outcome.bursts.len(), 3);
    assert_eq!(outcome.stats.ambiguous_items, 1);
    assert_eq!(
        outcome.notes,
        [GroupNote {
            item: small[2].key,
            reason: GroupReason::Ambiguous
        }]
    );
    let mut dense: Vec<_> = (0..40).map(|id| photo(id, date, 1, id as u64)).collect();
    dense.push(photo(40, date, 2, 0));
    let settings = Settings {
        similarity: Similarity::Hashes {
            max_dhash: 0,
            max_phash: 0,
        },
        ..settings
    };
    let bounded = group(&dense, &settings).unwrap();
    let wider = group(
        &dense,
        &Settings {
            max_anchors: 64,
            ..settings
        },
    )
    .unwrap();
    assert_eq!(bounded.bursts.len(), 41);
    assert_eq!(wider.bursts.len(), 40);
    assert_eq!(bounded.stats.max_comparisons_per_item, 32);
    assert!(bounded.stats.capped_items > 0 && bounded.stats.omitted_anchors > 0);
}

#[test]
fn sparse_bins_and_even_days_avoid_chronological_and_listing_bias() {
    let mut small: Vec<_> = (1..=9)
        .map(|n| photo(i64::from(n), day(1, n), 10, 0))
        .collect();
    let settings = config(day(1, 9), 3);
    let selected = plan(&small, &[], &settings).unwrap();
    assert_eq!(
        selected
            .slots
            .iter()
            .map(|slot| slot.key.media.0)
            .collect::<Vec<_>>(),
        [2, 5, 8]
    );
    assert!(
        selected
            .slots
            .iter()
            .all(|slot| slot.reason == SlotReason::TimeBin)
    );
    small.reverse();
    assert_eq!(selected.slots, plan(&small, &[], &settings).unwrap().slots);
    let adjustment = adjust(&small[8], ManualDecision::Pin, None);
    let with_pin = plan(&small, &[adjustment], &settings).unwrap();
    assert_eq!(
        with_pin
            .slots
            .iter()
            .map(|slot| slot.key.media.0)
            .collect::<Vec<_>>(),
        [1, 5, 8]
    );
    // Open endpoints use the observed range, including days occupied only by a pin.
    for (first, last) in [
        (Day::MIN, settings.period.last),
        (settings.period.first, Day::MAX),
        (Day::MIN, Day::MAX),
    ] {
        let open = Settings {
            period: Period { first, last },
            ..settings
        };
        assert_eq!(plan(&small, &[], &open).unwrap().slots, selected.slots);
        assert_eq!(
            plan(&small, &[adjustment], &open).unwrap().slots,
            with_pin.slots
        );
    }

    let dense: Vec<_> = (0..105)
        .map(|id| {
            photo(
                id,
                day(1, if id < 100 { 1 } else { 2 }),
                id as u32 + 100,
                id as u64,
            )
        })
        .collect();
    let plan = plan(&dense, &[], &config(day(1, 2), 4)).unwrap();
    assert_eq!(
        plan.slots
            .iter()
            .filter(|slot| slot.capture.unwrap().day() == day(1, 1))
            .count(),
        2
    );
    assert_eq!(
        plan.slots
            .iter()
            .filter(|slot| slot.capture.unwrap().day() == day(1, 2))
            .count(),
        2
    );
}

#[test]
fn month_day_and_event_caps_are_charged_to_pins_first() {
    let first = day(1, 1);
    let mut candidates = [
        photo(1, first, 5, 0),
        photo(2, first, 8, 1),
        photo(3, day(1, 31), 8, 2),
        photo(4, day(2, 1), 5, 3),
        photo(5, day(2, 2), 5, 4),
        photo(6, day(3, 2), 5, 5),
    ];
    let settings = Settings {
        per_day: 1,
        per_event: 1,
        per_month: Some(1),
        ..config(day(3, 31), 4)
    };
    let pinned = adjust(&candidates[0], ManualDecision::Pin, Some(1));
    let second = adjust(&candidates[1], ManualDecision::Include, None);
    let chosen = plan(&candidates, &[pinned, second], &settings).unwrap();
    assert_eq!(
        chosen
            .slots
            .iter()
            .map(|slot| slot.key.media.0)
            .collect::<Vec<_>>(),
        [2, 1, 5, 6]
    );
    for reason in [
        ReviewReason::EventCap,
        ReviewReason::DayCap,
        ReviewReason::MonthCap,
    ] {
        assert!(chosen.review.contains(&Review {
            target: candidates[1].key,
            reason
        }));
    }
    candidates.rotate_left(3);
    let repeated = plan(&candidates, &[second, pinned], &settings).unwrap();
    assert_eq!(chosen.slots, repeated.slots);
    assert_eq!(chosen.review, repeated.review);
}

#[test]
fn revision_content_and_manual_order_conflicts_are_visible() {
    let date = day(1, 3);
    let mut candidates = [
        photo(1, date, 6, 0),
        photo(2, date, 7, 0),
        photo(3, date, 8, 11),
        photo(4, date, 9, 12),
        photo(5, date, 10, 13),
        photo(6, date, 11, 14),
    ];
    candidates[1].content = candidates[0].content;
    candidates[4].key.revision = RevisionId(2);
    candidates[5].available = false;
    let adjustments = [
        adjust(&candidates[0], ManualDecision::Pin, Some(1)),
        adjust(&candidates[1], ManualDecision::Include, None),
        adjust(&candidates[2], ManualDecision::Exclude, None),
        Adjustment::Media(MediaAdjustment {
            order: Some(0),
            ..MediaAdjustment::for_item(candidates[3].key)
        }),
        Adjustment::Media(MediaAdjustment {
            decision: Some(ManualDecision::Pin),
            ..MediaAdjustment::for_item(ItemKey {
                revision: RevisionId(1),
                ..candidates[4].key
            })
        }),
        adjust(&candidates[5], ManualDecision::Pin, None),
    ];
    let result = plan(&candidates, &adjustments, &config(date, 2)).unwrap();
    assert_eq!(
        result
            .slots
            .iter()
            .map(|slot| (slot.key.media.0, slot.reason))
            .collect::<Vec<_>>(),
        [
            (4, SlotReason::ManualOrder),
            (1, SlotReason::Pinned),
            (2, SlotReason::Included),
        ]
    );
    assert_eq!(result.unfilled, 0);
    for reason in [
        ReviewReason::DuplicateContent,
        ReviewReason::TotalCap,
        ReviewReason::StaleRevision,
        ReviewReason::Unavailable,
    ] {
        assert!(
            result.review.iter().any(|outcome| outcome.reason == reason),
            "{reason:?}"
        );
    }

    let content = candidates[0].content;
    candidates[0].available = false;
    let automatic = plan(
        &candidates,
        &[Adjustment::ExcludeContent(content)],
        &config(date, 6),
    )
    .unwrap();
    assert!(automatic.slots.iter().all(|slot| slot.content != content));
}

#[test]
fn date_event_overrides_and_burst_pins_prevent_automatic_replacement() {
    let first = day(1, 1);
    let second = day(1, 2);
    let mut candidates = [
        photo(1, first, 5, 0),
        photo(2, first, 6, 0),
        photo(3, second, 9, 4),
        photo(4, second, 10, 7),
    ];
    candidates[0].capture = Capture::Unresolved;
    candidates[1].features.quality.sharpness = 1000;
    candidates[3].capture = Capture::Unresolved;
    let edits = [
        Adjustment::Media(MediaAdjustment {
            decision: Some(ManualDecision::Pin),
            capture: Some(when(first, 5, None)),
            event: Some(21),
            ..MediaAdjustment::for_item(candidates[0].key)
        }),
        Adjustment::Media(MediaAdjustment {
            event: Some(21),
            ..MediaAdjustment::for_item(candidates[1].key)
        }),
        Adjustment::Media(MediaAdjustment {
            event: Some(21),
            ..MediaAdjustment::for_item(candidates[2].key)
        }),
    ];
    let settings = Settings {
        per_event: 1,
        similarity: Similarity::Hashes {
            max_dhash: 0,
            max_phash: 0,
        },
        ..config(second, 4)
    };
    let result = plan(&candidates, &edits, &settings).unwrap();
    assert_eq!(result.slots.len(), 2);
    assert_eq!(result.slots[0].event, Some(EventKey::Manual(21)));
    assert_eq!(result.slots[0].key, candidates[0].key);
    assert_eq!(result.slots[0].burst_anchor, Some(candidates[0].key));
    assert_eq!(result.unresolved_dates, [candidates[3].key]);
    assert_eq!(result.slots[1].reason, SlotReason::Undated);
    assert_eq!(result.unfilled, 2);
}

#[test]
fn undated_folder_uses_quality_and_similarity_without_inventing_times_or_bursts() {
    let date = day(1, 1);
    let mut photos = [
        photo(1, date, 0, 0),
        photo(2, date, 0, 1),
        photo(3, date, 0, u64::MAX),
        photo(4, date, 0, 0xff00),
        photo(5, date, 0, 0xffff),
    ];
    for item in &mut photos {
        item.capture = Capture::Unresolved;
    }
    photos[1].features.quality.sharpness = 900;
    photos[3].content = photos[2].content;
    let settings = Settings::for_period(config(date, 5).period, 5);
    let edits = [adjust(&photos[4], ManualDecision::Exclude, None)];
    let keys = |photos: &[Candidate]| {
        let plan = plan(photos, &edits, &settings).unwrap();
        assert!(
            plan.slots
                .iter()
                .all(|s| s.capture.is_none() && s.burst_anchor.is_none())
        );
        plan.slots.iter().map(|s| s.key.media.0).collect::<Vec<_>>()
    };
    assert_eq!(keys(&photos), [2, 3]);
    photos.reverse();
    assert_eq!(keys(&photos), [2, 3]);
}

#[test]
fn travel_events_cover_the_trip_and_change_share_with_the_preset() {
    let date = day(3, 18);
    let mut photos = Vec::new();
    // A busy opening, followed by short stops in the same inferred event.
    for i in 0..40 {
        photos.push(photo(i, date, i as u32, 0));
    }
    for i in 0..12 {
        photos.push(photo(40 + i, date, 600 + i as u32 * 450, 0));
    }
    for i in 0..10 {
        photos.push(photo(100 + i, date, 10_000 + i as u32 * 30, 0));
    }
    for i in 0..204 {
        photos.push(photo(200 + i, date, 20_000 + i as u32 * 30, 0));
    }
    let choose = |style| {
        let settings = Settings {
            style,
            per_event: u32::MAX,
            per_day: u32::MAX,
            ..config(date, 27)
        };
        plan(&photos, &[], &settings).unwrap()
    };
    let small_event = |p: &Plan| {
        p.slots
            .iter()
            .filter(|s| (100..110).contains(&s.key.media.0))
            .count()
    };
    let large_event = |p: &Plan| p.slots.iter().filter(|s| s.key.media.0 >= 200).count();
    let variety = choose(SelectionStyle::Variety);
    let balanced = choose(SelectionStyle::Balanced);
    let dense = choose(SelectionStyle::PhotoCount);
    assert!((1..=3).contains(&small_event(&variety)));
    assert!(small_event(&balanced) > small_event(&dense));
    assert!(large_event(&variety) > large_event(&balanced));
    assert!(large_event(&balanced) < large_event(&dense));
    for p in [&variety, &balanced, &dense] {
        assert_eq!(p.slots.len(), 27);
        assert!(p.slots.iter().any(|s| s.key.media.0 < 40));
        assert!(p.slots.iter().any(|s| (45..52).contains(&s.key.media.0)));
        assert!(p.slots.iter().any(|s| s.key.media.0 >= 370));
    }
}

#[test]
fn variety_prefers_uncovered_moments_over_additional_frames_of_one_scene() {
    let date = day(3, 18);
    // Two short clusters eight minutes apart, followed by twenty distinct
    // moments at six minute intervals in another event. Disable burst folding
    // to make sure mere shot density cannot raise the variety weight.
    let mut photos: Vec<_> = (0..180)
        .map(|i| photo(i, date, if i < 90 { 0 } else { 8 * 60 }, i as u64))
        .collect();
    for i in 0..20 {
        photos.push(photo(1000 + i, date, 3600 + i as u32 * 360, i as u64));
    }
    let short_scene_picks = |style| {
        let settings = Settings {
            per_event: 10,
            per_day: 10,
            style,
            ..config(date, 10)
        };
        let result = plan(&photos, &[], &settings).unwrap();
        assert_eq!(result.slots.len(), 10);
        result.slots.iter().filter(|s| s.key.media.0 < 1000).count()
    };
    let variety = short_scene_picks(SelectionStyle::Variety);
    let balanced = short_scene_picks(SelectionStyle::Balanced);
    let photo_count = short_scene_picks(SelectionStyle::PhotoCount);
    assert!((1..=2).contains(&variety));
    assert!(variety < balanced && balanced < photo_count);
}

#[test]
fn face_hint_compares_nearby_choices_and_cannot_displace_a_manual_pick() {
    let date = day(2, 2);
    let mut photos = [
        photo(1, date, 0, 0),
        photo(2, date, 0, 0),
        photo(3, date, 601, 0),
        photo(4, date, 1200, 0),
        photo(5, date, 1800, 0),
    ];
    photos[0].features.quality.sharpness = 50;
    photos[1].people_score = 1000;
    let settings = Settings {
        target: 1,
        ..config(date, 1)
    };
    let people = Settings {
        prefer_people: true,
        ..settings
    };
    assert_eq!(
        plan(&photos[..2], &[], &settings).unwrap().slots[0].key,
        photos[0].key
    );
    assert_eq!(
        plan(&photos[..2], &[], &people).unwrap().slots[0].key,
        photos[1].key
    );
    assert_ne!(
        plan(&photos, &[], &people).unwrap().slots[0].key,
        photos[1].key
    );
    let pinned = [adjust(&photos[0], ManualDecision::Pin, None)];
    assert_eq!(
        plan(&photos, &pinned, &people).unwrap().slots[0].key,
        photos[0].key
    );
    let burst = Settings {
        similarity: Similarity::Hashes {
            max_dhash: 4,
            max_phash: 4,
        },
        ..people
    };
    assert_eq!(
        plan(&photos[..2], &[], &burst).unwrap().slots[0].key,
        photos[1].key
    );
}

#[test]
fn additional_burst_members_do_not_increase_the_event_share() {
    let date = day(1, 2);
    let mut photos = Vec::new();
    for i in 1..=10 {
        photos.push(photo(i, date, i as u32 * 20, 0));
        photos.push(photo(i + 10, date, 6000 + i as u32 * 20, 0));
    }
    let settings = Settings {
        style: SelectionStyle::PhotoCount,
        per_event: 10,
        per_day: 10,
        similarity: Similarity::Hashes {
            max_dhash: 4,
            max_phash: 4,
        },
        ..config(date, 8)
    };
    let original = plan(&photos, &[], &settings).unwrap();
    for i in 0..80 {
        photos.push(photo(100 + i, date, 21, 0));
    }
    let with_burst = plan(&photos, &[], &settings).unwrap();
    let keys = |p: &Plan| {
        p.slots
            .iter()
            .map(|s| (s.key, s.reason))
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&original), keys(&with_burst));
    // Only the description of the first choice changes: it now stands for the burst.
    assert_eq!(with_burst.slots[0].detail.group_size, 81);
    assert_eq!(original.slots[0].detail.group_size, 1);
    assert_eq!(
        with_burst.bursts.iter().map(|b| b.members.len()).max(),
        Some(81)
    );
}

#[test]
fn undated_series_spreads_by_rank_after_duplicates_and_keeps_folders_distinct() {
    let date = day(1, 2);
    let mut photos: Vec<_> = (0..100)
        .map(|i| {
            let mut p = photo(100 - i, date, 0, i as u64);
            p.capture = Capture::Unresolved;
            p.folder = 1;
            // A gap in filename numbers does not imply a long stay.
            p.sequence = Some((0, if i < 50 { i as u64 } else { 100_000 + i as u64 }));
            p
        })
        .collect();
    for i in 0..50 {
        let mut p = photo(1000 + i, date, 0, 0);
        p.capture = Capture::Unresolved;
        p.folder = 1;
        p.sequence = Some((0, 5));
        p.content = photos[5].content;
        photos.push(p);
    }
    for i in 0..10 {
        let mut p = photo(200 + i, date, 0, 0);
        p.folder = 2;
        p.capture = Capture::Unresolved;
        p.features.quality.sharpness = 50 * i as u16;
        photos.push(p);
    }
    let pin = adjust(&photos[0], ManualDecision::Pin, None);
    let settings = Settings {
        style: SelectionStyle::Variety,
        ..config(date, 10)
    };
    let selection = plan(&photos, &[pin], &settings).unwrap();
    let ids: Vec<_> = selection.slots.iter().map(|s| s.key.media.0).collect();
    assert_eq!(ids.len(), 10);
    assert_eq!(ids[0], 100);
    assert_eq!(ids[4], 1);
    assert!(
        ids[..5]
            .windows(2)
            .all(|w| (10..40).contains(&(w[0] - w[1])))
    );
    assert_eq!(&ids[5..], &[205, 206, 207, 208, 209]);
    photos.reverse();
    assert_eq!(
        selection.slots,
        plan(&photos, &[pin], &settings).unwrap().slots
    );
}

fn quality(sharpness: u16, exposure: u16, motion: u16) -> Metrics {
    Metrics {
        sharpness,
        exposure,
        resolution: 1000,
        high_frequency: 0,
        motion,
    }
}

#[test]
fn heavily_shaken_photo_yields_to_a_steadier_alternative_but_still_fills_alone() {
    let date = day(3, 3);
    let mut photos = [photo(1, date, 10, 0), photo(2, date, 11, 0)];
    // Better exposure and a face, but smeared in one direction and less
    // than half as sharp as the other shot of the same moment.
    photos[0].features.quality = quality(300, 1000, 700);
    photos[0].people_score = 1000;
    photos[1].features.quality = quality(650, 300, 60);
    assert!(photos[0].features.quality.shaken(650));
    assert!(!photos[0].features.quality.shaken(300));
    let settings = config(date, 1);
    let people = Settings {
        prefer_people: true,
        ..settings
    };
    let burst = Settings {
        similarity: Similarity::Hashes {
            max_dhash: 4,
            max_phash: 4,
        },
        ..people
    };
    for settings in [settings, people, burst] {
        let selection = plan(&photos, &[], &settings).unwrap();
        assert_eq!(selection.slots[0].key, photos[1].key, "{settings:?}");
    }
    let report = group(&photos, &burst).unwrap();
    assert_eq!(report.bursts[0].representative, photos[1].key);
    // With nothing steadier nearby the picture is still used.
    assert_eq!(
        plan(&photos[..1], &[], &settings).unwrap().slots[0].key,
        photos[0].key
    );
    // A manual choice always wins.
    let pinned = [adjust(&photos[0], ManualDecision::Pin, None)];
    assert_eq!(
        plan(&photos, &pinned, &settings).unwrap().slots[0].key,
        photos[0].key
    );
}

#[test]
fn soft_focus_yields_only_to_a_clearer_nearby_automatic_choice() {
    let date = day(3, 3);
    let settings = config(date, 1);
    for (sharpness, high_frequency) in [(199, 6), (339, 8)] {
        let mut photos = [photo(1, date, 10, 0), photo(2, date, 20, u64::MAX)];
        photos[0].features.quality = Metrics {
            high_frequency,
            ..quality(sharpness, 1000, 180)
        };
        photos[0].features.texture.interdecile_range = 130;
        photos[1].features.quality = Metrics {
            high_frequency: 12,
            ..quality(sharpness + 60, 850, 100)
        };
        let first = |photos: &[Candidate], edits: &[Adjustment], settings: &Settings| {
            plan(photos, edits, settings).unwrap().slots[0].key
        };
        assert_eq!(first(&photos, &[], &settings), photos[1].key);
        photos[1].features.quality.exposure = 200;
        assert_eq!(first(&photos, &[], &settings), photos[0].key);
        photos[1].features.quality.exposure = 850;
        assert_eq!(first(&photos[..1], &[], &settings), photos[0].key);
        let pin = [adjust(&photos[0], ManualDecision::Pin, None)];
        assert_eq!(first(&photos, &pin, &settings), photos[0].key);
        photos[0].people_score = 500;
        let people = Settings {
            prefer_people: true,
            ..settings
        };
        assert_eq!(first(&photos, &[], &people), photos[0].key);
        photos[0].features.texture.interdecile_range = 40;
        assert_eq!(first(&photos, &[], &settings), photos[0].key);
        photos[0].features.texture.interdecile_range = 130;
        photos[1].capture = Capture::Trusted(when(date, 41, None));
        assert_eq!(first(&photos, &[], &settings), photos[0].key);
    }
}

#[test]
fn soft_streaked_undated_photo_is_ranked_after_steady_ones() {
    let date = day(3, 3);
    let mut photos = [photo(1, date, 0, 1), photo(2, date, 0, 2)];
    for p in &mut photos {
        p.capture = Capture::Unresolved;
        p.folder = 3;
    }
    photos[0].features.quality = quality(200, 1000, 800);
    photos[1].features.quality = quality(200, 200, 100);
    let selection = plan(&photos, &[], &config(date, 1)).unwrap();
    assert_eq!(selection.slots[0].key, photos[1].key);
}

fn folding(last: Day, target: u32) -> Settings {
    Settings {
        similarity: Similarity::Hashes {
            max_dhash: 4,
            max_phash: 4,
        },
        similar_scenes: Some(SimilarScenes {
            max_dhash: 6,
            max_phash: 6,
        }),
        per_event: u32::MAX,
        per_day: u32::MAX,
        ..config(last, target)
    }
}

#[test]
fn similar_compositions_minutes_apart_fold_into_one_choice() {
    let date = day(4, 5);
    // The same view at 10:00 and 10:05 (beyond a burst), then something else.
    let mut photos = [
        photo(1, date, 36_000, 0),
        photo(2, date, 36_300, 0b11),
        photo(3, date, 36_600, u64::MAX),
    ];
    photos[1].features.quality.sharpness = 800;
    let folded = plan(&photos, &[], &folding(date, 3)).unwrap();
    assert_eq!(
        folded.slots.iter().map(|s| s.key).collect::<Vec<_>>(),
        [photos[1].key, photos[2].key]
    );
    assert_eq!(folded.slots[0].detail.group_size, 2);
    assert_eq!(folded.slots[0].detail.similar_scenes, 2);
    assert_eq!(folded.slots[0].detail.scene_choices, 2);
    assert_eq!(folded.unfilled, 1);

    // Without folding each view is its own candidate.
    let separate = Settings {
        similar_scenes: None,
        ..folding(date, 3)
    };
    assert_eq!(plan(&photos, &[], &separate).unwrap().slots.len(), 3);

    // A hand-picked picture is never folded away with its look-alike.
    let include = adjust(&photos[0], ManualDecision::Include, None);
    let kept = plan(&photos, &[include], &folding(date, 3)).unwrap();
    assert_eq!(kept.slots.len(), 3);
    assert!(kept.review.is_empty());

    // Look-alikes more than twenty minutes apart stay separate.
    photos[1].capture = Capture::Trusted(when(date, 36_000 + 21 * 60, None));
    photos[2].capture = Capture::Trusted(when(date, 36_000 + 22 * 60, None));
    assert_eq!(
        plan(&photos, &[], &folding(date, 3)).unwrap().slots.len(),
        3
    );
}

fn at(mut candidate: Candidate, lat_e4: i32, lon_e4: i32) -> Candidate {
    candidate.place = GeoPoint::new(lat_e4, lon_e4);
    candidate
}

#[test]
fn moving_to_another_place_starts_a_new_scene() {
    let date = day(5, 3);
    // A temple in the morning, then a garden 3 km away twenty minutes later.
    let trip = || {
        [
            at(photo(1, date, 36_000, 0), 350_000, 1_357_000),
            at(photo(2, date, 36_600, 1), 350_005, 1_357_004),
            at(photo(3, date, 37_800, 2), 350_270, 1_357_000),
            at(photo(4, date, 38_400, 3), 350_272, 1_357_003),
        ]
    };
    let photos = trip();
    let by_place = Settings {
        split_by_place: true,
        ..config(date, 4)
    };
    let split = group(&photos, &by_place).unwrap();
    let events: Vec<_> = split.bursts.iter().map(|b| (b.event, b.moved)).collect();
    assert_eq!(events[0].0, events[1].0);
    assert_ne!(events[1].0, events[2].0);
    assert_eq!(events[2].0, events[3].0);
    assert_eq!(
        events.iter().map(|(_, moved)| *moved).collect::<Vec<_>>(),
        [false, false, true, true]
    );
    let chosen = plan(&photos, &[], &by_place).unwrap();
    assert!(chosen.slots[2].detail.new_place);
    assert!(!chosen.slots[0].detail.new_place);

    // Without the setting the morning is one scene.
    let together = group(&photos, &config(date, 4)).unwrap();
    assert!(
        together
            .bursts
            .iter()
            .all(|b| b.event == together.bursts[0].event)
    );

    // Pictures from a train, a minute apart and 2 km from each other, stay together.
    let train: Vec<_> = (0..6)
        .map(|i| {
            let picture = photo(10 + i, date, 50_000 + i as u32 * 60, i as u64);
            at(picture, 350_000 + i as i32 * 180, 1_360_000)
        })
        .collect();
    let ride = group(&train, &by_place).unwrap();
    assert!(
        ride.bursts
            .iter()
            .all(|b| b.event == ride.bursts[0].event && !b.moved)
    );

    // Pictures without a location never split a scene.
    let mut unknown = trip();
    unknown[2].place = None;
    unknown[3].place = None;
    let unlocated = group(&unknown, &by_place).unwrap();
    assert!(
        unlocated
            .bursts
            .iter()
            .all(|b| b.event == unlocated.bursts[0].event)
    );
}

#[test]
fn details_explain_shake_and_people_without_changing_the_choice() {
    let date = day(6, 1);
    let mut photos = [
        photo(1, date, 100, 0),
        photo(2, date, 101, 0),
        photo(3, date, 4_000, u64::MAX),
    ];
    // The first frame scores higher on paper but is smeared by camera shake.
    photos[0].features.quality = quality(240, 1000, 700);
    photos[1].features.quality = quality(600, 500, 0);
    photos[2].people_score = 800;
    let settings = Settings {
        prefer_people: true,
        ..folding(date, 2)
    };
    let chosen = plan(&photos, &[], &settings).unwrap();
    assert_eq!(chosen.slots[0].key, photos[1].key);
    assert!(chosen.slots[0].detail.avoided_shake);
    assert_eq!(chosen.slots[0].detail.group_size, 2);
    assert!(!chosen.slots[0].detail.people);
    assert_eq!(chosen.slots[1].key, photos[2].key);
    assert!(chosen.slots[1].detail.people);
    assert!(!chosen.slots[1].detail.avoided_shake);
}
