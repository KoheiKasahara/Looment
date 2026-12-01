use std::fs::{self, FileTimes, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use image::codecs::{jpeg::JpegEncoder, png::PngEncoder};
use image::{ExtendedColorType, ImageEncoder, RgbImage};
use looment_images::{
    CaptureTime, Color, ExifSource, ExifStatus, Format, MAX_ENCODED_BYTES, OffsetStatus, Skip,
    WorkerBudget, analyze, count_extensions, write_new_thumbnail,
};

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "looment-image-test-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path(name);
        fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("delete generated test files only");
    }
}

fn png((width, height): (u32, u32), pixels: &[u8], color: ExtendedColorType) -> Vec<u8> {
    let mut encoded = Vec::new();
    PngEncoder::new(&mut encoded)
        .write_image(pixels, width, height, color)
        .unwrap();
    encoded
}

fn rgb_jpeg(image: &RgbImage, profile: Option<&[u8]>) -> Vec<u8> {
    let mut encoded = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut encoded, 90);
    if let Some(profile) = profile {
        encoder.set_icc_profile(profile.to_vec()).unwrap();
    }
    encoder
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            ExtendedColorType::Rgb8,
        )
        .unwrap();
    encoded
}

fn png_chunk(kind: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
    let mut chunk = Vec::new();
    chunk.extend((bytes.len() as u32).to_be_bytes());
    chunk.extend(kind);
    chunk.extend(bytes);
    let crc = crc32fast::hash(&chunk[4..]);
    chunk.extend(crc.to_be_bytes());
    chunk
}

fn with_png_chunk(mut png: Vec<u8>, kind: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
    png.splice(33..33, png_chunk(kind, bytes));
    png
}

fn with_jpeg_exif(mut jpeg: Vec<u8>, tiff: &[u8]) -> Vec<u8> {
    let mut app1 = vec![0xff, 0xe1];
    app1.extend(((tiff.len() + 8) as u16).to_be_bytes());
    app1.extend(b"Exif\0\0");
    app1.extend(tiff);
    jpeg.splice(2..2, app1);
    jpeg
}

fn exif(orientation: u8, date: Option<&[u8]>, offset: Option<&[u8]>) -> Vec<u8> {
    fn entry(data: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32) {
        data.extend(tag.to_le_bytes());
        data.extend(kind.to_le_bytes());
        data.extend(count.to_le_bytes());
        data.extend(value.to_le_bytes());
    }
    let mut tiff = vec![b'I', b'I', 42, 0, 8, 0, 0, 0];
    const EXIF_IFD: u32 = 8 + 2 + 12 * 3 + 4;
    let count = u16::from(date.is_some()) * 2 + u16::from(offset.is_some());
    let gps_ifd = EXIF_IFD + 2 + 12 * u32::from(count) + 4;
    let data_start = gps_ifd + 2 + 12 + 4;
    tiff.extend(3_u16.to_le_bytes());
    entry(&mut tiff, 0x0112, 3, 1, u32::from(orientation));
    entry(&mut tiff, 0x8769, 4, 1, EXIF_IFD);
    entry(&mut tiff, 0x8825, 4, 1, gps_ifd);
    tiff.extend(0_u32.to_le_bytes());
    tiff.extend(count.to_le_bytes());
    if let Some(date) = date {
        entry(&mut tiff, 0x9003, 2, date.len() as u32, data_start);
    }
    if let Some(offset) = offset {
        entry(
            &mut tiff,
            0x9011,
            2,
            offset.len() as u32,
            data_start + date.map_or(0, |value| value.len() as u32),
        );
    }
    if date.is_some() {
        entry(&mut tiff, 0x9291, 2, 4, u32::from_le_bytes(*b"123\0"));
    }
    tiff.extend(0_u32.to_le_bytes());
    tiff.extend(1_u16.to_le_bytes());
    entry(&mut tiff, 1, 2, 2, u32::from(b'N'));
    tiff.extend(0_u32.to_le_bytes());
    for bytes in [date, offset].into_iter().flatten() {
        tiff.extend(bytes);
    }
    tiff
}

fn small_png() -> Vec<u8> {
    png((3, 2), &[11, 22, 33, 44, 55, 66], ExtendedColorType::L8)
}

fn thumbnail_pixels(bytes: &[u8]) -> Vec<u8> {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .unwrap()
        .into_rgb8()
        .pixels()
        .map(|pixel| pixel[0])
        .collect()
}

fn failure(file: &Path, budget: &WorkerBudget) -> Skip {
    analyze(file, budget)
        .err()
        .expect("synthetic input should be skipped")
}

#[test]
fn orientations_cover_all_mirrors_and_rotations() {
    let files = Scratch::new();
    let expected = [
        [11, 22, 33, 44, 55, 66],
        [33, 22, 11, 66, 55, 44],
        [66, 55, 44, 33, 22, 11],
        [44, 55, 66, 11, 22, 33],
        [11, 44, 22, 55, 33, 66],
        [44, 11, 55, 22, 66, 33],
        [66, 33, 55, 22, 44, 11],
        [33, 66, 22, 55, 11, 44],
    ];
    let budget = WorkerBudget::default();
    for (index, pixels) in expected.into_iter().enumerate() {
        let orientation = index as u8 + 1;
        let source = files.write(
            &format!("orientation-{orientation}.png"),
            &with_png_chunk(small_png(), b"eXIf", &exif(orientation, None, None)),
        );
        let analysis = analyze(&source, &budget).unwrap();
        assert_eq!(analysis.exif, ExifStatus::Valid);
        assert_eq!(analysis.orientation, orientation);
        assert_eq!(
            analysis.oriented_dimensions,
            if orientation >= 5 { (2, 3) } else { (3, 2) }
        );
        assert_eq!(thumbnail_pixels(analysis.thumbnail_png()), pixels);
    }
    assert_eq!(budget.reserved_bytes(), 0);
}

#[test]
fn reads_jpeg_exif_without_copying_gps_or_changing_source() {
    let files = Scratch::new();
    let tiff = exif(6, Some(b"2024:02:29 23:55:01\0"), Some(b"+09:30\0"));
    let parsed = exif::Reader::new().read_raw(tiff.clone()).unwrap();
    assert!(
        parsed
            .get_field(exif::Tag::GPSLatitudeRef, exif::In::PRIMARY)
            .is_some()
    );
    let jpeg = with_jpeg_exif(rgb_jpeg(&RgbImage::new(32, 16), None), &tiff);
    // Format detection ignores the suffix.
    let source = files.write("合成写真.bin", &jpeg);
    let file = OpenOptions::new().write(true).open(&source).unwrap();
    let mtime = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    file.set_times(FileTimes::new().set_modified(mtime))
        .unwrap();
    drop(file);
    let before = fs::metadata(&source).unwrap().modified().unwrap();
    let budget = WorkerBudget::default();
    let analysis = analyze(&source, &budget).unwrap();
    assert_eq!(analysis.format, Format::Jpeg);
    assert_eq!(analysis.oriented_dimensions, (16, 32));
    let CaptureTime::Exif {
        source: ExifSource::Original,
        wall_time,
        offset_status: OffsetStatus::Valid,
    } = &analysis.capture
    else {
        panic!("expected original wall time with offset");
    };
    assert_eq!(wall_time.to_string(), "2024-02-29 23:55:01");
    assert_eq!(wall_time.nanosecond, Some(123_000_000));
    assert_eq!(wall_time.offset, Some(570));
    let thumb = files.path("thumb.png");
    write_new_thumbnail(&thumb, &analysis).unwrap();
    assert!(matches!(
        exif::Reader::new()
            .read_from_container(&mut std::io::Cursor::new(fs::read(thumb).unwrap())),
        Err(exif::Error::NotFound(_))
    ));
    assert_eq!(
        write_new_thumbnail(&source, &analysis),
        Err(Skip::ThumbnailFailed)
    );
    let hard_link = files.path("hard-link.png");
    fs::hard_link(&source, &hard_link).unwrap();
    assert_eq!(
        write_new_thumbnail(&hard_link, &analysis),
        Err(Skip::ThumbnailFailed)
    );
    #[cfg(windows)]
    assert_eq!(
        write_new_thumbnail(&files.path("合成写真.bin:stream"), &analysis),
        Err(Skip::ThumbnailFailed)
    );
    assert_eq!(fs::read(&source).unwrap(), jpeg);
    assert_eq!(fs::metadata(&source).unwrap().modified().unwrap(), before);
}

#[test]
fn preserves_unknown_and_invalid_offset_and_falls_back_on_missing_datetime() {
    let files = Scratch::new();
    let budget = WorkerBudget::default();
    for (name, offset, expected) in [
        ("missing.png", None, OffsetStatus::Missing),
        ("invalid.png", Some(&b"+09:90\0"[..]), OffsetStatus::Invalid),
    ] {
        let source = files.write(
            name,
            &with_png_chunk(
                small_png(),
                b"eXIf",
                &exif(1, Some(b"2024:02:29 23:55:01\0"), offset),
            ),
        );
        match analyze(&source, &budget).unwrap().capture {
            CaptureTime::Exif {
                wall_time,
                offset_status,
                ..
            } => {
                assert_eq!(wall_time.offset, None);
                assert_eq!(offset_status, expected);
            }
            _ => panic!("expected local wall time"),
        }
    }
    let source = files.write("new.png", &small_png());
    let analysis = analyze(&source, &budget).unwrap();
    assert_eq!(analysis.exif, ExifStatus::Missing);
    assert!(matches!(analysis.capture, CaptureTime::FileModified(_)));
    let broken = files.write(
        "broken-exif.png",
        &with_png_chunk(small_png(), b"eXIf", b"broken TIFF"),
    );
    assert_eq!(analyze(&broken, &budget).unwrap().exif, ExifStatus::Invalid);
    let no_date = files.write(
        "invalid-date.png",
        &with_png_chunk(
            small_png(),
            b"eXIf",
            &exif(9, Some(b"2023:02:29 23:55:01\0"), None),
        ),
    );
    let analysis = analyze(&no_date, &budget).unwrap();
    assert_eq!(analysis.orientation, 1);
    assert!(matches!(analysis.capture, CaptureTime::FileModified(_)));
}

#[test]
fn normalizes_jpeg_icc_and_rejects_unsupported_png_color() {
    let files = Scratch::new();
    let budget = WorkerBudget::default();
    let profile = moxcms::ColorProfile::new_display_p3().encode().unwrap();
    let rgb = RgbImage::from_pixel(3, 2, image::Rgb([160, 110, 40]));
    let jpeg = files.write("p3.jpg", &rgb_jpeg(&rgb, Some(&profile)));
    let jpeg = analyze(&jpeg, &budget).unwrap();
    assert_eq!(jpeg.color, Color::TaggedSrgb);
    let plain = files.write("plain.jpg", &rgb_jpeg(&rgb, None));
    assert_ne!(
        jpeg.thumbnail_png(),
        analyze(&plain, &budget).unwrap().thumbnail_png()
    );

    let mut png = Vec::new();
    let mut encoder = PngEncoder::new(&mut png);
    encoder.set_icc_profile(profile).unwrap();
    encoder
        .write_image(rgb.as_raw(), 3, 2, ExtendedColorType::Rgb8)
        .unwrap();
    let p3 = files.write("p3.png", &png);
    assert_eq!(failure(&p3, &budget), Skip::UnsupportedColor);
    let hdr = files.write(
        "hdr.png",
        &with_png_chunk(small_png(), b"cICP", &[9, 16, 0, 1]),
    );
    assert_eq!(failure(&hdr, &budget), Skip::UnsupportedColor);
    let gamma = files.write(
        "gamma.png",
        &with_png_chunk(small_png(), b"gAMA", &100_000_u32.to_be_bytes()),
    );
    assert_eq!(failure(&gamma, &budget), Skip::UnsupportedColor);
    let srgb = files.write("srgb.png", &with_png_chunk(small_png(), b"sRGB", &[0]));
    assert_eq!(analyze(&srgb, &budget).unwrap().color, Color::TaggedSrgb);
    let plain = files.write("plain.png", &small_png());
    assert_eq!(analyze(&plain, &budget).unwrap().color, Color::AssumedSrgb);
}

#[test]
fn reduced_jpeg_uses_the_original_aspect_ratio_exif_and_color_profile() {
    let files = Scratch::new();
    let budget = WorkerBudget::default();
    let photo = RgbImage::from_fn(2051, 1203, |x, _| {
        if x < 1000 {
            image::Rgb([190, 75, 50])
        } else {
            image::Rgb([20, 60, 210])
        }
    });
    let profile = moxcms::ColorProfile::new_display_p3().encode().unwrap();
    let tiff = exif(6, None, None);
    let plain = files.write(
        "rotated.jpg",
        &with_jpeg_exif(rgb_jpeg(&photo, None), &tiff),
    );
    let tagged = files.write(
        "rotated-p3.jpg",
        &with_jpeg_exif(rgb_jpeg(&photo, Some(&profile)), &tiff),
    );
    let tagged = analyze(&tagged, &budget).unwrap();
    assert_eq!(tagged.oriented_dimensions, (1203, 2051));
    assert_eq!(tagged.thumbnail_dimensions, (150, 256));
    let thumbnail = image::load_from_memory(tagged.thumbnail_png())
        .unwrap()
        .to_rgb8();
    assert!(thumbnail.get_pixel(75, 10)[0] > thumbnail.get_pixel(75, 245)[0]);
    assert_ne!(
        tagged.thumbnail_png(),
        analyze(&plain, &budget).unwrap().thumbnail_png()
    );
}

#[test]
fn jpeg_mpf_decodes_only_the_primary_image() {
    let files = Scratch::new();
    let budget = WorkerBudget::default();
    let primary = rgb_jpeg(&RgbImage::new(8, 8), None);
    let auxiliary = rgb_jpeg(&RgbImage::new(3, 2), None);
    let mut multi = primary.clone();
    multi.extend_from_slice(&auxiliary);
    let unmarked = files.write("unmarked.jpg", &multi);
    assert_eq!(failure(&unmarked, &budget), Skip::Malformed);

    multi.splice(2..2, *b"\xff\xe2\0\x06MPF\0");
    let marked = files.write("primary.jpg", &multi);
    let analysis = analyze(&marked, &budget).unwrap();
    let plain = files.write("plain.jpg", &primary);
    let plain = analyze(&plain, &budget).unwrap();
    assert_eq!(analysis.encoded_dimensions, (8, 8));
    assert_eq!(analysis.thumbnail_png(), plain.thumbnail_png());
    assert_ne!(analysis.sha256, plain.sha256);
}

#[test]
fn alpha_uses_black_matte_and_disregards_hidden_pixels() {
    let files = Scratch::new();
    let first = files.write(
        "a.png",
        &png(
            (3, 1),
            &[20, 40, 60, 0, 100, 200, 10, 128, 100, 56, 22, 255],
            ExtendedColorType::Rgba8,
        ),
    );
    let second = files.write(
        "b.png",
        &png(
            (3, 1),
            &[30, 70, 90, 0, 100, 200, 10, 128, 100, 56, 22, 255],
            ExtendedColorType::Rgba8,
        ),
    );
    let budget = WorkerBudget::default();
    let a = analyze(&first, &budget).unwrap();
    let b = analyze(&second, &budget).unwrap();
    assert_ne!(a.sha256, b.sha256);
    assert_eq!(a.dhash, b.dhash);
    assert_eq!(a.phash, b.phash);
    let rgb = image::load_from_memory(a.thumbnail_png())
        .unwrap()
        .into_rgb8();
    assert_eq!(rgb.as_raw(), &[0, 0, 0, 50, 100, 5, 100, 56, 22]);
}

#[test]
fn progressive_jpeg_accounts_for_full_coefficient_planes() {
    let files = Scratch::new();
    let budget = WorkerBudget::default();
    let fixture = include_bytes!("fixtures/progressive-420.jpg");
    let source = files.write("progressive.jpg", fixture);
    let result = analyze(&source, &budget).unwrap();
    assert_eq!(result.encoded_dimensions, (48, 32));
    let coefficients = 3 * 2 * 6 * 64 * 2;
    assert_eq!(
        result.reserved_bytes(),
        16 * looment_images::MIB + 2 * fixture.len() as u64 + 48 * 32 * 4 + coefficients
    );
    drop(result);

    // Change only the preflight frame header to 7500×8000, 4:4:4. The frame is within
    // the pixel gate but is deterministically rejected before touching its entropy data.
    let mut too_costly = fixture.to_vec();
    let sof = too_costly
        .windows(2)
        .position(|pair| pair == [0xff, 0xc2])
        .unwrap();
    too_costly[sof + 5..sof + 9].copy_from_slice(&[0x1f, 0x40, 0x1d, 0x4c]);
    too_costly[sof + 11] = 0x11;
    let source = files.write("beyond-budget.jpg", &too_costly);
    assert_eq!(failure(&source, &budget), Skip::WorkerBudget);
    assert_eq!(budget.reserved_bytes(), 0);
}

#[test]
fn rejects_limits_and_corruption_and_releases_the_budget() {
    let files = Scratch::new();
    let budget = WorkerBudget::default();
    let too_long = files.write("too-long.png", b"");
    OpenOptions::new()
        .write(true)
        .open(&too_long)
        .unwrap()
        .set_len(MAX_ENCODED_BYTES + 1)
        .unwrap();
    assert_eq!(failure(&too_long, &budget), Skip::EncodedLimit);
    let mut huge = small_png();
    huge[16..24].copy_from_slice(&[0, 0, 0x27, 0x10, 0, 0, 0x27, 0x10]);
    assert_eq!(
        failure(&files.write("huge.png", &huge), &budget),
        Skip::PixelLimit
    );
    let mut huge_jpeg = rgb_jpeg(&RgbImage::new(8, 8), None);
    let sof = huge_jpeg
        .windows(2)
        .position(|pair| pair == [0xff, 0xc0])
        .unwrap();
    huge_jpeg[sof + 5..sof + 9].copy_from_slice(&[0x27, 0x10, 0x27, 0x10]);
    assert_eq!(
        failure(&files.write("huge.jpg", &huge_jpeg), &budget),
        Skip::PixelLimit
    );
    assert_eq!(budget.peak_reserved_bytes(), 0);
    let mut corrupted = small_png();
    corrupted[29] ^= 0xff;
    assert_eq!(
        failure(&files.write("bad-crc.png", &corrupted), &budget),
        Skip::Malformed
    );
    let mut truncated = rgb_jpeg(&RgbImage::new(8, 8), None);
    truncated.truncate(truncated.len() - 3);
    assert_eq!(
        failure(&files.write("truncated.jpg", &truncated), &budget),
        Skip::Malformed
    );
    assert_eq!(budget.reserved_bytes(), 0);
    assert!(budget.peak_reserved_bytes() > 0);
    let large_ancillary = vec![0; 1024 * 1024 + 1];
    let over = with_png_chunk(small_png(), b"tEXt", &large_ancillary);
    assert_eq!(
        failure(&files.write("large-text.png", &over), &budget),
        Skip::MetadataLimit
    );
}

#[test]
fn cli_redacts_failures_and_inventory_reports_only_fixed_extension_buckets() {
    let files = Scratch::new();
    let broken = files.write("非公開人物.png", b"broken");
    let valid = files.write("非公開撮影.png", &small_png());
    files.write("初回.HEIC", &[]);
    files.write("二回目.HeIf", &[]);
    files.write("三回目.HIF", &[]);
    files.write("四回目.jpeg", b"fake magic");
    files.write("その他.秘密拡張子", &[]);
    fs::create_dir(files.path("sub")).unwrap();
    files.write("sub/五回目.jpg", &[]);
    let counts = count_extensions(&files.0)
        .unwrap()
        .iter()
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(
        (
            counts["heic"],
            counts["heif"],
            counts["hif"],
            counts["jpg"],
            counts["jpeg"],
            counts["png"],
            counts["other"]
        ),
        (1, 1, 1, 1, 1, 2, 1)
    );

    let tool = env!("CARGO_BIN_EXE_looment-images");
    let failure = Command::new(tool)
        .arg("analyze")
        .arg(broken)
        .output()
        .unwrap();
    assert_eq!(failure.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(failure.stderr).unwrap().trim(),
        "skip=malformed"
    );
    assert!(failure.stdout.is_empty());
    let inventory = Command::new(tool)
        .arg("inventory")
        .arg(&files.0)
        .output()
        .unwrap();
    assert!(inventory.status.success());
    assert!(inventory.stderr.is_empty());
    let report = String::from_utf8(inventory.stdout).unwrap();
    assert!(report.lines().all(|line| {
        line.split_once(' ').is_some_and(|(kind, n)| {
            counts.contains_key(kind) && n.parse::<u64>().ok() == counts.get(kind).copied()
        })
    }));
    assert_eq!(report.lines().count(), counts.len());
    let success = Command::new(tool)
        .arg("analyze")
        .arg(valid)
        .output()
        .unwrap();
    assert!(success.status.success(), "{:?}", success.stderr);
    let report = String::from_utf8(success.stdout).unwrap();
    assert!(!report.contains("非公開"));
    assert!(!report.contains("sha256"));
}

#[test]
fn versioned_hash_goldens() {
    let files = Scratch::new();
    let pattern: Vec<_> = (0..72_u32)
        .map(|n| ((n * n + 13 * n + 23) % 256) as u8)
        .collect();
    let source = files.write("golden.png", &png((9, 8), &pattern, ExtendedColorType::L8));
    let budget = WorkerBudget::default();
    let result = analyze(&source, &budget).unwrap();
    let expected: Vec<_> = pattern
        .chunks(9)
        .map(|row| {
            row.windows(2).enumerate().fold(0, |bits, (n, pair)| {
                bits | (u8::from(pair[0] < pair[1]) << n)
            })
        })
        .collect();
    assert_eq!(
        looment_images::NORMALIZATION_VERSION,
        "looment-srgb8-fit256-v3"
    );
    assert_eq!(looment_images::HASH_VERSION, "looment-image-hash64-v1");
    let dhash = [255, 125, 119, 219, 218, 173, 85, 82];
    assert_eq!(expected, dhash, "row order and bit packing");
    assert_eq!(result.dhash, dhash);
    assert_eq!(result.phash, [141, 44, 236, 29, 214, 192, 97, 238]);
}

#[test]
fn thumbnail_fits_oriented_dimensions_and_averages_integer_bins() {
    let files = Scratch::new();
    let rows = (0..1024)
        .map(|index| (index % 253) as u8)
        .collect::<Vec<_>>();
    let source = files.write(
        "wide.png",
        &with_png_chunk(
            png((512, 2), &rows, ExtendedColorType::L8),
            b"eXIf",
            &exif(6, None, None),
        ),
    );
    let budget = WorkerBudget::default();
    let result = analyze(&source, &budget).unwrap();
    assert_eq!(result.oriented_dimensions, (2, 512));
    assert_eq!(result.thumbnail_dimensions, (1, 256));
    let expected = (0..256)
        .map(|index| {
            let index = index * 2;
            let values = [
                rows[index],
                rows[index + 1],
                rows[512 + index],
                rows[512 + index + 1],
            ];
            ((values.into_iter().map(u16::from).sum::<u16>() + 2) / 4) as u8
        })
        .collect::<Vec<_>>();
    assert_eq!(thumbnail_pixels(result.thumbnail_png()), expected);
}

#[test]
#[ignore = "optional Windows PoC throughput and memory measurement with generated images"]
fn measure_synthetic_workloads() {
    use std::sync::Barrier;

    let files = Scratch::new();
    let mut inputs = Vec::new();
    for index in 0..1000_u32 {
        let pixels = RgbImage::from_fn(160, 120, |x, y| {
            image::Rgb([
                (x * 7 + y * 3 + index) as u8,
                (x * 5 + y * 13 + index * 11) as u8,
                (x * 11 + y * 17 - (x + y) / 3) as u8,
            ])
        });
        let bytes = if index.is_multiple_of(2) {
            rgb_jpeg(&pixels, None)
        } else {
            png(
                pixels.dimensions(),
                pixels.as_raw(),
                ExtendedColorType::Rgb8,
            )
        };
        inputs.push(files.write(&format!("small-{index}"), &bytes));
    }
    for size in [100, 1000] {
        let budget = WorkerBudget::default();
        measure("small", size, &budget, || {
            std::thread::scope(|scope| {
                let paths = &inputs[..size];
                for worker in 0..2 {
                    let budget = &budget;
                    scope.spawn(move || {
                        for path in paths.iter().skip(worker).step_by(2) {
                            let result = analyze(path, budget).unwrap();
                            std::hint::black_box(result.thumbnail_png());
                        }
                    });
                }
            });
        });
    }

    for (size, dimensions, workers) in [
        ("large_png_24mp_pair", (6000, 4000), 2),
        ("large_png_48mp", (8000, 6000), 1),
    ] {
        let pixels = RgbImage::from_fn(dimensions.0, dimensions.1, |x, y| {
            image::Rgb([
                (x + y * 11) as u8,
                (x * 13 + y / 5) as u8,
                (x / 7 + y * 3) as u8,
            ])
        });
        let bytes = png(dimensions, pixels.as_raw(), ExtendedColorType::Rgb8);
        drop(pixels);
        let source = files.write(size, &bytes);
        let encoded_bytes = bytes.len();
        drop(bytes);
        let budget = WorkerBudget::default();
        println!("workload={size} encoded_bytes={encoded_bytes}");
        measure(size, workers, &budget, || {
            let start = Barrier::new(workers);
            let consume = Barrier::new(workers);
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| {
                        start.wait();
                        let result = analyze(&source, &budget);
                        consume.wait();
                        let result = result.unwrap();
                        std::hint::black_box(result.thumbnail_png());
                    });
                }
            });
        });
    }
}

fn measure(label: &str, count: usize, budget: &WorkerBudget, operation: impl FnOnce()) {
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;

    let done = AtomicBool::new(false);
    let baseline = process_memory();
    let (elapsed, peak) = std::thread::scope(|scope| {
        let sampler = scope.spawn(|| {
            let mut peak = baseline;
            while !done.load(Ordering::Acquire) {
                let sample = process_memory();
                peak.0 = peak.0.max(sample.0);
                peak.1 = peak.1.max(sample.1);
                std::thread::sleep(Duration::from_millis(5));
            }
            peak
        });
        let start = Instant::now();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation));
        let elapsed = start.elapsed();
        done.store(true, Ordering::Release);
        let peak = sampler.join().unwrap();
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic);
        }
        (elapsed, peak)
    });
    println!(
        "workload={label} count={count} ms={} peak_reserved_bytes={} base_working={} peak_working={} base_private={} peak_private={}",
        elapsed.as_millis(),
        budget.peak_reserved_bytes(),
        baseline.0,
        peak.0,
        baseline.1,
        peak.1
    );
    assert_eq!(budget.reserved_bytes(), 0);
}

#[cfg(windows)]
fn process_memory() -> (usize, usize) {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        size: u32,
        page_faults: u32,
        peak_working: usize,
        working: usize,
        quota_peak_paged_pool: usize,
        quota_paged_pool: usize,
        quota_peak_nonpaged_pool: usize,
        quota_nonpaged_pool: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut Counters, size: u32)
        -> i32;
    }
    let size = std::mem::size_of::<Counters>() as u32;
    let mut counters = Counters {
        size,
        ..Counters::default()
    };
    // The process pseudo-handle remains valid and the writable C struct has the size passed.
    let success = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    assert_ne!(success, 0);
    (counters.working, counters.private_usage)
}

#[cfg(not(windows))]
fn process_memory() -> (usize, usize) {
    (0, 0)
}

#[test]
fn verifies_source_hash_and_keeps_budget_for_the_fitted_frame() {
    use looment_images::decode_verified;
    use sha2::{Digest, Sha256};

    let scratch = Scratch::new();
    let bytes = with_png_chunk(small_png(), b"eXIf", &exif(6, None, None));
    let source = scratch.write("verified.png", &bytes);
    let budget = WorkerBudget::default();
    assert_eq!(
        decode_verified(&source, [0; 32], &budget).err(),
        Some(Skip::SourceChanged)
    );
    assert_eq!(budget.reserved_bytes(), 0);

    let verified = decode_verified(&source, Sha256::digest(bytes).into(), &budget).unwrap();
    let fitted = verified.into_letterbox((1920, 1080)).unwrap();
    assert!(budget.reserved_bytes() > 32 * looment_images::MIB);
    let pixels = fitted.as_rgb8();
    assert_eq!(pixels.len(), 1920 * 1080 * 3);
    let value_at = |x: usize, y: usize| pixels[(y * 1920 + x) * 3];
    assert_eq!(value_at(0, 0), 0);
    assert_eq!(value_at(600, 0), 44);
    assert_eq!(value_at(1319, 1079), 33);
    drop(fitted);
    assert_eq!(budget.reserved_bytes(), 0);
}

#[test]
fn fit_modes_letterbox_fill_and_blur_wide_photos() {
    use image::{Rgb, RgbImage};
    use looment_images::{Fit, fit_rgb};
    // Left half red, right half blue, 200x100.
    let wide = RgbImage::from_fn(200, 100, |x, _| {
        if x < 100 {
            Rgb([200, 0, 0])
        } else {
            Rgb([0, 0, 200])
        }
    });

    let boxed = fit_rgb(&wide, (100, 100), Fit::Letterbox);
    assert_eq!(boxed.dimensions(), (100, 100));
    assert_eq!(boxed.get_pixel(50, 5).0, [0, 0, 0], "bars stay black");
    assert_eq!(boxed.get_pixel(10, 50).0, [200, 0, 0]);

    let filled = fit_rgb(&wide, (100, 100), Fit::Fill);
    // The centre 100 columns are kept: 50 red then 50 blue, no bars.
    assert_eq!(filled.get_pixel(10, 2).0, [200, 0, 0]);
    assert_eq!(filled.get_pixel(90, 98).0, [0, 0, 200]);

    let blurred = fit_rgb(&wide, (100, 100), Fit::BlurredBackground);
    let bar = blurred.get_pixel(10, 5).0;
    assert!(
        bar[0] > 20 && bar[0] < 200,
        "background is a darkened copy: {bar:?}"
    );
    assert_eq!(
        blurred.get_pixel(10, 50).0,
        [200, 0, 0],
        "photo stays sharp in front"
    );

    // A photo with the frame's own shape is unchanged by every fit.
    let square = RgbImage::from_pixel(64, 64, Rgb([10, 120, 30]));
    for fit in [Fit::Letterbox, Fit::Fill, Fit::BlurredBackground] {
        assert!(
            fit_rgb(&square, (32, 32), fit)
                .pixels()
                .all(|p| p.0 == [10, 120, 30])
        );
    }
}

/// A TIFF holding only a GPS IFD with the given references and positions as
/// (degrees, minutes, seconds × 100).
fn gps_exif(lat: (u8, [u32; 3]), lon: (u8, [u32; 3])) -> Vec<u8> {
    fn entry(data: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32) {
        data.extend(tag.to_le_bytes());
        data.extend(kind.to_le_bytes());
        data.extend(count.to_le_bytes());
        data.extend(value.to_le_bytes());
    }
    const GPS_IFD: u32 = 8 + 2 + 12 + 4;
    const DATA: u32 = GPS_IFD + 2 + 12 * 4 + 4;
    let mut tiff = vec![b'I', b'I', 42, 0, 8, 0, 0, 0];
    tiff.extend(1_u16.to_le_bytes());
    entry(&mut tiff, 0x8825, 4, 1, GPS_IFD);
    tiff.extend(0_u32.to_le_bytes());
    tiff.extend(4_u16.to_le_bytes());
    entry(&mut tiff, 1, 2, 2, u32::from(lat.0));
    entry(&mut tiff, 2, 5, 3, DATA);
    entry(&mut tiff, 3, 2, 2, u32::from(lon.0));
    entry(&mut tiff, 4, 5, 3, DATA + 24);
    tiff.extend(0_u32.to_le_bytes());
    for [degrees, minutes, centiseconds] in [lat.1, lon.1] {
        for (num, denom) in [(degrees, 1), (minutes, 1), (centiseconds, 100)] {
            tiff.extend(num.to_le_bytes());
            tiff.extend((denom as u32).to_le_bytes());
        }
    }
    tiff
}

#[test]
fn reads_a_coarse_gps_position_for_telling_places_apart() {
    let files = Scratch::new();
    let budget = WorkerBudget::default();
    let tokyo = gps_exif((b'N', [35, 40, 5232]), (b'E', [139, 46, 156]));
    let source = files.write(
        "tokyo.jpg",
        &with_jpeg_exif(rgb_jpeg(&RgbImage::new(16, 16), None), &tokyo),
    );
    let analysis = analyze(&source, &budget).unwrap();
    assert_eq!(analysis.gps_e4, Some((356_812, 1_397_671)));

    let south_west = gps_exif((b'S', [33, 52, 0]), (b'W', [70, 39, 0]));
    let source = files.write(
        "south-west.png",
        &with_png_chunk(small_png(), b"eXIf", &south_west),
    );
    let analysis = analyze(&source, &budget).unwrap();
    assert_eq!(analysis.gps_e4, Some((-338_667, -706_500)));

    // A reference only (no position), as in the shared EXIF helper, is ignored.
    let source = files.write(
        "reference-only.png",
        &with_png_chunk(small_png(), b"eXIf", &exif(1, None, None)),
    );
    assert_eq!(analyze(&source, &budget).unwrap().gps_e4, None);

    // An unknown reference letter or 0°N 0°E (no fix) is ignored.
    for tiff in [
        gps_exif((b'X', [35, 0, 0]), (b'E', [139, 0, 0])),
        gps_exif((b'N', [0, 0, 0]), (b'E', [0, 0, 0])),
    ] {
        let source = files.write("ignored.png", &with_png_chunk(small_png(), b"eXIf", &tiff));
        assert_eq!(analyze(&source, &budget).unwrap().gps_e4, None);
        fs::remove_file(source).unwrap();
    }
}
