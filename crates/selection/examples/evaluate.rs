use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Cursor};
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use image::codecs::{jpeg::JpegEncoder, png::PngEncoder};
use image::{ExtendedColorType, ImageEncoder, Rgb, RgbImage, imageops};
use looment_images::{WorkerBudget, analyze};
use looment_selection::*;

const TRAIN: &[u64] = &[11, 23, 31, 47, 59, 71, 83, 97];
const HOLDOUT: &[u64] = &[113, 127, 139, 151, 167, 181, 193, 211, 223, 239, 251, 269];
const CASES: &[&str] = &[
    "near_subject",
    "crop_rotate",
    "dark",
    "low_texture",
    "separate_day",
];
const WIDTH: u32 = 160;
const HEIGHT: u32 = 120;

fn main() {
    let mut arguments = std::env::args_os().skip(1);
    let destination = match arguments.next() {
        None => None,
        Some(flag) if flag == "--fixtures" => {
            let path = arguments
                .next()
                .expect("provide the new synthetic fixture directory");
            assert!(
                arguments.next().is_none(),
                "run with --fixtures NEW_DIRECTORY only"
            );
            Some(PathBuf::from(path))
        }
        _ => panic!("run without source paths or with --fixtures NEW_DIRECTORY"),
    };
    let work = Scratch::new(destination);
    exact_evaluation();
    let (train, train_labels) = dataset(&work, TRAIN);
    let (holdout, holdout_labels) = dataset(&work, HOLDOUT);
    let train_hashes: BTreeSet<_> = train.iter().map(|photo| photo.content.sha256).collect();
    assert!(
        holdout
            .iter()
            .all(|photo| !train_hashes.contains(&photo.content.sha256)),
        "training and holdout must have disjoint encoded inputs"
    );
    println!(
        "train_items={} holdout_items={}",
        train.len(),
        holdout.len()
    );
    let candidates = [
        Similarity::DHash { max: 8 },
        Similarity::PHash { max: 6 },
        Similarity::Hashes {
            max_dhash: 8,
            max_phash: 6,
        },
        Similarity::GlobalSsim { minimum: 970 },
        Similarity::HashesAndGlobal {
            max_dhash: 8,
            max_phash: 6,
            minimum: 970,
        },
        Similarity::Hashes {
            max_dhash: 4,
            max_phash: 4,
        },
        Similarity::Hashes {
            max_dhash: 2,
            max_phash: 2,
        },
        Similarity::HashesAndPatch {
            max_dhash: 8,
            max_phash: 6,
            minimum: 700,
        },
        Similarity::HashesAndPatch {
            max_dhash: 8,
            max_phash: 6,
            minimum: 850,
        },
        Similarity::HashesAndPatch {
            max_dhash: 8,
            max_phash: 6,
            minimum: 950,
        },
    ];
    let mut pick = Similarity::Disabled;
    let mut best_train = 0;
    for mode in candidates {
        let report = score(&train, &train_labels, mode, "train");
        if report.tp > best_train && report.tp * 100 >= (report.tp + report.fp) * 98 {
            pick = mode;
            best_train = report.tp;
        }
    }
    println!("training_choice={pick:?}");
    for mode in candidates.into_iter().chain([Similarity::Disabled]) {
        score(&holdout, &holdout_labels, mode, "holdout");
    }
    let tuned = score(&holdout, &holdout_labels, pick, "locked_tuned_holdout");
    println!(
        "tuned_passed_precision={}",
        tuned.tp > 0 && tuned.tp * 100 >= (tuned.tp + tuned.fp) * 98
    );
    quality_evaluation(&work);
    cap_evaluation();
    allocation_evaluation();
}

struct Scratch {
    path: PathBuf,
    keep: bool,
}

impl Scratch {
    fn new(destination: Option<PathBuf>) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let keep = destination.is_some();
        let path = destination.unwrap_or_else(|| {
            std::env::temp_dir().join(format!("looment-selection-{}-{nonce}", std::process::id()))
        });
        fs::create_dir(&path).unwrap();
        Self { path, keep }
    }

    fn analyze(&self, key: i64, bytes: &[u8], capture: Capture) -> Candidate {
        let extension = if bytes.starts_with(&[0xff, 0xd8]) {
            "jpg"
        } else {
            "png"
        };
        let path = self.path.join(format!("fixture-{key}.{extension}"));
        fs::write(&path, bytes).unwrap();
        let budget = WorkerBudget::default();
        let analysis = analyze(&path, &budget).unwrap();
        let features = Features::from_analysis(&analysis, true).unwrap();
        Candidate {
            key: item(key),
            content: ExactContent {
                sha256: analysis.sha256,
                byte_length: bytes.len() as u64,
                byte_variant: 0,
            },
            capture,
            features,
            available: true,
            folder: 0,
            sequence: None,
            people_score: 0,
            place: None,
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.keep {
            fs::remove_dir_all(&self.path).expect("remove generated fixtures only");
        }
    }
}

fn item(id: i64) -> ItemKey {
    ItemKey {
        media: MediaId(id),
        revision: RevisionId(1),
    }
}

fn day(day: u8) -> Day {
    Day::new(2026, 1, day).unwrap()
}

fn time(date: u8, seconds: u32) -> Capture {
    Capture::Trusted(CivilTime::new(day(date), seconds * 1000, Some(540)).unwrap())
}

fn settings() -> Settings {
    Settings::for_period(
        Period {
            first: day(1),
            last: day(31),
        },
        120,
    )
}

fn encode(rgb: &RgbImage, quality: Option<u8>) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Some(quality) = quality {
        JpegEncoder::new_with_quality(&mut bytes, quality)
            .write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                ExtendedColorType::Rgb8,
            )
            .unwrap();
    } else {
        PngEncoder::new(&mut bytes)
            .write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                ExtendedColorType::Rgb8,
            )
            .unwrap();
    }
    bytes
}

fn with_exif(mut jpeg: Vec<u8>, orientation: u8) -> Vec<u8> {
    // A little-endian TIFF IFD0 with just the Orientation field.
    let app = [
        0xff,
        0xe1,
        0,
        34,
        b'E',
        b'x',
        b'i',
        b'f',
        0,
        0,
        b'I',
        b'I',
        42,
        0,
        8,
        0,
        0,
        0,
        1,
        0,
        0x12,
        0x01,
        3,
        0,
        1,
        0,
        0,
        0,
        orientation,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
    ];
    jpeg.splice(2..2, app);
    jpeg
}

fn noise(seed: u64, amplitude: i16, rgb: &RgbImage) -> RgbImage {
    RgbImage::from_fn(rgb.width(), rgb.height(), |x, y| {
        let word = mix(seed ^ u64::from(x) ^ (u64::from(y) << 32));
        let delta = (word % (2 * amplitude + 1) as u64) as i16 - amplitude;
        Rgb(rgb
            .get_pixel(x, y)
            .0
            .map(|channel| (i16::from(channel) + delta).clamp(0, 255) as u8))
    })
}

fn scene(seed: u64, alternate_subject: bool) -> RgbImage {
    let base = seed as u32;
    let location = (37 + base % 70, 60 + (base / 7) % 30);
    RgbImage::from_fn(WIDTH, HEIGHT, |x, y| {
        let ridge = 42 + ((x + 4 * base) % 61).abs_diff(30) / 2;
        let strip = 7 + (x / 9 + base / 13) % 9;
        let variation = (mix(u64::from(x / 5 + (y / 5) * 37) ^ seed) % 24) as u8;
        let [r, g, b] = if y < ridge {
            [72 + y as u8 / 2, 123 + variation, 167 + variation]
        } else if y < ridge + strip {
            [133 + variation, 112 + variation, 78 + variation]
        } else if (x / 13 + y / 11 + base).is_multiple_of(3) {
            [40 + variation, 63 + variation, 47 + variation]
        } else {
            [96 + variation, 94 + variation, 61 + variation]
        };
        let dx = x.abs_diff(location.0);
        let dy = y.abs_diff(location.1);
        let subject = if alternate_subject {
            dx < 6 && dy < 6 && (dx < 2 || dy < 2)
        } else {
            dx * dx + dy * dy < 24
        };
        if subject {
            if alternate_subject {
                Rgb([28, 32, 73])
            } else {
                Rgb([212, 157, 125])
            }
        } else {
            Rgb([r, g, b])
        }
    })
}

fn mix(mut value: u64) -> u64 {
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    value ^ (value >> 31)
}

#[derive(Clone, Copy)]
struct Label {
    truth: u64,
    category: usize,
}

fn dataset(work: &Scratch, seeds: &[u64]) -> (Vec<Candidate>, BTreeMap<ItemKey, Label>) {
    let mut items = Vec::new();
    let mut labels = BTreeMap::new();
    for (ordinal, &seed) in seeds.iter().enumerate() {
        let date = ordinal as u8 * 2 + 1;
        let mut emit = |category: usize, images: &[(Vec<u8>, u64, u8)]| {
            for (index, (bytes, class, date_delta)) in images.iter().enumerate() {
                let id = (seed * 100 + (category * 10 + index) as u64) as i64;
                let capture = time(
                    date + *date_delta,
                    3600 + category as u32 * 2700 + index as u32,
                );
                let candidate = work.analyze(id, bytes, capture);
                labels.insert(
                    candidate.key,
                    Label {
                        truth: seed * 100 + category as u64 * 10 + class,
                        category,
                    },
                );
                items.push(candidate);
            }
        };
        let original = scene(seed, false);
        let alternative = scene(seed, true);
        emit(
            0,
            &[
                (encode(&original, None), 0, 0),
                (encode(&original, Some(72)), 0, 0),
                (encode(&alternative, None), 1, 0),
            ],
        );

        let crop = imageops::crop_imm(&original, 4, 3, WIDTH - 12, HEIGHT - 8).to_image();
        let rotated = imageops::rotate90(&original);
        emit(
            1,
            &[
                (encode(&original, None), 0, 0),
                (encode(&crop, None), 0, 0),
                (with_exif(encode(&rotated, Some(88)), 8), 0, 0),
                (encode(&rotated, None), 0, 0),
            ],
        );

        let darken = |rgb: &RgbImage| {
            RgbImage::from_fn(rgb.width(), rgb.height(), |x, y| {
                Rgb(rgb.get_pixel(x, y).0.map(|channel| channel / 12 + 3))
            })
        };
        let dark = darken(&original);
        emit(
            2,
            &[
                (encode(&dark, None), 0, 0),
                (encode(&noise(seed, 2, &dark), Some(84)), 0, 0),
                (encode(&darken(&alternative), None), 1, 0),
            ],
        );

        let tones = [
            55 + (seed % 64) as u8,
            60 + (seed / 64) as u8,
            64 + (seed % 37) as u8,
        ];
        let low = RgbImage::from_pixel(WIDTH, HEIGHT, Rgb(tones));
        let mut patch = low.clone();
        let left = 50 + (seed % 42) as u32;
        let top = 55 + ((seed / 9) % 31) as u32;
        for y in top..top + 10 {
            for x in left..left + 10 {
                patch.put_pixel(x, y, Rgb(tones.map(|tone| tone + 20)));
            }
        }
        emit(
            3,
            &[
                (encode(&low, None), 0, 0),
                (encode(&low, Some(90)), 0, 0),
                (encode(&patch, None), 1, 0),
            ],
        );

        emit(
            4,
            &[
                (encode(&original, Some(75)), 0, 0),
                (encode(&original, Some(75)), 1, 1),
            ],
        );
    }
    (items, labels)
}

#[derive(Clone, Copy, Debug, Default)]
struct Scores {
    tp: usize,
    fp: usize,
    missed: usize,
}

fn score(
    cases: &[Candidate],
    labels: &BTreeMap<ItemKey, Label>,
    similarity: Similarity,
    split: &str,
) -> Scores {
    let started = Instant::now();
    let grouping = group(
        cases,
        &Settings {
            similarity,
            ..settings()
        },
    )
    .unwrap();
    let elapsed = started.elapsed();
    let mut predicted = BTreeMap::new();
    let mut join_actions = BTreeMap::<u64, BTreeSet<ItemKey>>::new();
    let mut split_actions = 0;
    for burst in grouping.bursts {
        let mut observed = BTreeSet::new();
        for member in burst.members {
            let truth = labels[&member].truth;
            predicted.insert(member, burst.anchor);
            observed.insert(truth);
            join_actions.entry(truth).or_default().insert(burst.anchor);
        }
        split_actions += observed.len().saturating_sub(1);
    }
    let merge_actions: usize = join_actions
        .values()
        .map(|groups| groups.len().saturating_sub(1))
        .sum();
    let mut total = Scores::default();
    let mut sections = [Scores::default(); CASES.len()];
    let mut mistaken = Vec::new();
    for (index, first) in cases.iter().enumerate() {
        for second in &cases[index + 1..] {
            let left = labels[&first.key];
            let right = labels[&second.key];
            let truth = left.truth == right.truth;
            let selected = predicted[&first.key] == predicted[&second.key];
            let tally = &mut sections[left.category];
            match (truth, selected) {
                (true, true) => {
                    total.tp += 1;
                    tally.tp += 1;
                }
                (false, true) => {
                    total.fp += 1;
                    tally.fp += 1;
                    mistaken.push((first.key.media.0, second.key.media.0));
                }
                (true, false) => {
                    total.missed += 1;
                    tally.missed += 1;
                }
                (false, false) => {}
            }
        }
    }
    let precision = percentage(total.tp, total.tp + total.fp);
    let recall = percentage(total.tp, total.tp + total.missed);
    let correction_proxy = percentage(split_actions + merge_actions, cases.len());
    println!(
        "{split} mode={similarity:?} tp={} false_merge={} false_split={} precision={precision:.2}% recall={recall:.2}% review_actions={}+{} review_proxy={correction_proxy:.2}% comparisons={} low_texture={} elapsed_us={}",
        total.tp,
        total.fp,
        total.missed,
        split_actions,
        merge_actions,
        grouping.stats.comparisons,
        grouping.stats.low_texture_items,
        elapsed.as_micros(),
    );
    if split == "locked_tuned_holdout" {
        for (name, tally) in CASES.iter().zip(sections) {
            println!("  {name}: {tally:?}");
        }
    }
    if !mistaken.is_empty() || split == "locked_tuned_holdout" {
        println!("  false_merge_fixture_ids={mistaken:?}");
    }
    total
}

fn percentage(part: usize, total: usize) -> f64 {
    if total == 0 {
        f64::NAN
    } else {
        part as f64 * 100.0 / total as f64
    }
}

fn exact_evaluation() {
    let mut tiled = vec![7; 25_000];
    tiled[0] = 3;
    let base = tiled.clone();
    let mut center_changed = base.clone();
    center_changed[12_500] = 42;
    let mut edges_changed = base.clone();
    edges_changed[0] = 4;
    let jpeg = encode(&scene(7, false), Some(82));
    let mut fixtures = vec![
        base.clone(),
        base,
        center_changed,
        edges_changed,
        vec![1; 31_000],
        with_exif(jpeg.clone(), 1),
        with_exif(jpeg, 2),
    ];
    for quality in [62, 88] {
        fixtures.push(encode(&scene(7, false), Some(quality)));
    }
    let entries: Vec<_> = fixtures
        .iter()
        .enumerate()
        .map(|(index, bytes)| ExactCandidate {
            key: item(index as i64),
            byte_length: bytes.len() as u64,
        })
        .collect();
    for verify in [false, true] {
        let report = find_exact(&entries, verify, |key| {
            fixtures
                .get(key.media.0 as usize)
                .map(|bytes| Cursor::new(bytes.as_slice()))
                .ok_or(io::ErrorKind::NotFound.into())
        });
        let mut true_positive = 0;
        let mut false_positive = 0;
        let mut negatives = 0;
        for (index, first) in entries.iter().enumerate() {
            for second in &entries[index + 1..] {
                let actual =
                    fixtures[first.key.media.0 as usize] == fixtures[second.key.media.0 as usize];
                let predicted = report.groups.iter().any(|group| {
                    group.members.contains(&first.key) && group.members.contains(&second.key)
                });
                negatives += usize::from(!actual);
                true_positive += usize::from(actual && predicted);
                false_positive += usize::from(!actual && predicted);
            }
        }
        assert_eq!(
            (false_positive, true_positive, report.skipped.len()),
            (0, 1, 0)
        );
        println!(
            "exact verify={verify} positive={true_positive} negative={negatives} false_positive={false_positive} reads={:?}",
            report.reads
        );
    }
}

fn quality_evaluation(work: &Scratch) {
    let sharp = scene(11, false);
    let blurred = imageops::blur(&sharp, 2.2);
    for (index, (label, pixels)) in [
        ("sharp", sharp.clone()),
        ("blurred", blurred.clone()),
        ("sharp_noise", noise(88, 48, &sharp)),
        ("blurred_noise", noise(88, 48, &blurred)),
        ("dark", RgbImage::from_pixel(WIDTH, HEIGHT, Rgb([7, 7, 8]))),
    ]
    .into_iter()
    .enumerate()
    {
        let sample = work.analyze(
            -1 - index as i64,
            &encode(&pixels, None),
            Capture::Unresolved,
        );
        println!("quality {label} {:?}", sample.features.quality);
    }
}

fn fake(id: i64, hash: u64, millis: u32) -> Candidate {
    let bytes = hash.to_le_bytes();
    let mut sha256 = [0; 32];
    sha256[..8].copy_from_slice(&id.to_le_bytes());
    Candidate {
        key: item(id),
        available: true,
        folder: 0,
        sequence: None,
        people_score: 0,
        place: None,
        capture: Capture::Trusted(CivilTime::new(day(1), millis, None).unwrap()),
        content: ExactContent {
            byte_length: 1,
            sha256,
            byte_variant: 0,
        },
        features: Features {
            dhash: bytes,
            phash: bytes,
            quality: Metrics::default(),
            texture: Texture {
                interdecile_range: 120,
                edge_permille: 400,
            },
            tile: None,
        },
    }
}

fn cap_evaluation() {
    let similarity = Similarity::Hashes {
        max_dhash: 0,
        max_phash: 0,
    };
    let config = Settings {
        similarity,
        ..settings()
    };
    let mut dense: Vec<_> = (0..40)
        .map(|id| fake(id, id as u64, id as u32 * 100))
        .collect();
    dense.push(fake(40, 0, 4_000));
    for cap in [32, 64] {
        let measured = group(
            &dense,
            &Settings {
                max_anchors: cap,
                ..config
            },
        )
        .unwrap();
        let recovered = measured
            .bursts
            .iter()
            .any(|group| group.members.contains(&item(0)) && group.members.contains(&item(40)));
        println!(
            "cap_demo={cap} confirmed_positive={recovered} stats={:?}",
            measured.stats
        );
    }
    let many: Vec<_> = (0..50_000)
        .map(|id| fake(id, mix(id as u64), id as u32 / 10))
        .collect();
    let started = Instant::now();
    let result = group(&many, &config).unwrap();
    let duration = started.elapsed();
    println!(
        "stress_items={} elapsed_ms={} stats={:?}",
        many.len(),
        duration.as_millis(),
        result.stats
    );
}

fn allocation_evaluation() {
    let mut dates = Vec::new();
    let mut next_id = 1;
    for month in 1..=12 {
        let date = Day::new(2026, month, 15).unwrap();
        let density = if month <= 3 { 100 } else { 5 };
        for index in 0..density {
            let mut photo = fake(next_id, mix(next_id as u64), index * 1000);
            photo.capture = Capture::Trusted(CivilTime::new(date, index * 1000, None).unwrap());
            dates.push(photo);
            next_id += 1;
        }
    }
    let config = Settings {
        per_month: Some(1),
        similarity: Similarity::Disabled,
        ..Settings::for_period(
            Period {
                first: Day::new(2026, 1, 1).unwrap(),
                last: Day::new(2026, 12, 31).unwrap(),
            },
            6,
        )
    };
    let pin = Adjustment::Media(MediaAdjustment {
        decision: Some(ManualDecision::Pin),
        order: Some(0),
        ..MediaAdjustment::for_item(dates.last().unwrap().key)
    });
    let result = plan(&dates, &[pin], &config).unwrap();
    let months: Vec<_> = result
        .slots
        .iter()
        .map(|slot| slot.capture.unwrap().day().ymd().1)
        .collect();
    assert_eq!(result.unfilled, 0);
    assert!(result.review.is_empty());
    assert_eq!(months.first(), Some(&12));
    assert_eq!(months.iter().copied().collect::<BTreeSet<_>>().len(), 6);
    println!(
        "allocation_inputs={} manual_pins=1 out_order_months={months:?} unfilled={} conflicts={}",
        dates.len(),
        result.unfilled,
        result.review.len()
    );
}
