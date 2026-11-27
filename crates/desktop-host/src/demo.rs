#[cfg(feature = "synthetic-test")]
use crate::protocol::{Fault, Result};
#[cfg(feature = "synthetic-test")]
use image::{
    ImageEncoder,
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
};
use looment_catalog::SyntheticFile;
#[cfg(feature = "synthetic-test")]
use looment_catalog::SyntheticWorkspace;
use looment_projects::{LocalDay, ProjectSettings};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scope {
    pub source: String,
    pub project: i64,
    pub directory: String,
    pub files: Vec<SyntheticFile>,
}

pub fn settings() -> ProjectSettings {
    ProjectSettings::new(
        "合成写真デモ".into(),
        LocalDay {
            year: 2025,
            month: 4,
            day: 1,
        },
        LocalDay {
            year: 2025,
            month: 6,
            day: 30,
        },
        5,
    )
}

pub fn personal_settings() -> ProjectSettings {
    ProjectSettings::new(
        "写真の振り返り".into(),
        LocalDay {
            year: 1970,
            month: 1,
            day: 1,
        },
        LocalDay {
            year: 2099,
            month: 12,
            day: 31,
        },
        30,
    )
}

#[cfg(feature = "synthetic-test")]
pub fn create(workspace: &SyntheticWorkspace, directory: &str) -> Result<Vec<SyntheticFile>> {
    let mut fixtures = vec![
        ("coast-a.jpg", jpeg(0, 0, "2025:04:02 08:30:00")?),
        ("coast-b.jpg", jpeg(0, 2, "2025:04:02 08:30:01")?),
        ("coast-copy.jpg", jpeg(0, 0, "2025:04:02 08:30:00")?),
        ("orchard.jpg", jpeg(1, 0, "2025:04:20 15:05:00")?),
        ("hills.jpg", jpeg(2, 0, "2025:05:05 09:02:00")?),
        ("city.jpg", jpeg(3, 0, "2025:05:21 18:56:00")?),
        ("garden.jpg", jpeg(4, 0, "2025:06:01 11:34:00")?),
    ];
    let mut png = Vec::new();
    let pixels = pixels(5, 0);
    PngEncoder::new(&mut png)
        .write_image(&pixels, WIDTH, HEIGHT, image::ExtendedColorType::Rgb8)
        .map_err(|_| Fault::new("demo_generation_failed"))?;
    fixtures.extend([
        ("unknown-date.png", png),
        ("damaged.jpg", b"\xff\xd8\xff\xe0\x00\x00".to_vec()),
        // Formats Looment does not read (HEIC and MP4/MOV now are).
        ("unsupported.webp", b"RIFF\x0c\0\0\0WEBPVP8 ".to_vec()),
        (
            "unsupported.avif",
            b"\0\0\0\x14ftypavif\0\0\0\0avif".to_vec(),
        ),
    ]);
    let mut files = fixtures
        .into_iter()
        .map(|(name, bytes)| Ok(workspace.create_file(directory, name, &bytes)?))
        .collect::<Result<Vec<_>>>()?;
    if option_env!("LOOMENT_SYNTHETIC_TEST_NAMESPACE").is_some()
        && option_env!("LOOMENT_SYNTHETIC_TEST_WIDE").is_some()
    {
        for index in 0..50 {
            let month = 4 + index / 25;
            let day = 3 + index % 25;
            let capture = format!("2025:{month:02}:{day:02} 05:15:00");
            let bytes = jpeg(index % 6, index % 9, &capture)?;
            files.push(workspace.create_file(
                directory,
                &format!("review-{index:02}.jpg"),
                &bytes,
            )?);
        }
    }
    Ok(files)
}

#[cfg(feature = "synthetic-test")]
const WIDTH: u32 = 384;
#[cfg(feature = "synthetic-test")]
const HEIGHT: u32 = 288;

#[cfg(feature = "synthetic-test")]
fn pixels(scene: u32, tint: u32) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((WIDTH * HEIGHT * 3) as usize);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let (a, b, c) = match scene {
                0 => {
                    let coast = 116 + (x * 3 + x * x / 61) % 64;
                    let shade = ((x / 36 + y / 28) % 2) * 55;
                    if y < coast {
                        (30 + y / 2 + shade, 86 + y / 3 + shade, 126 + x / 6 + shade)
                    } else {
                        (
                            137 + x / 9 + shade,
                            104 + x / 17 + shade,
                            42 + y / 6 + shade,
                        )
                    }
                }
                1 => {
                    let cell = (x / 48 + 3 * (y / 36)) % 5;
                    (25 + 41 * cell, 22 + (2 * x + y) % 159, 121 + y / 4)
                }
                2 => {
                    let dx = x.abs_diff(170);
                    let dy = y.abs_diff(138);
                    let ring = ((dx * dx + dy * dy) / 1600) % 6;
                    (41 + 27 * ring, 24 + 33 * ring, 181 - 21 * ring)
                }
                3 => {
                    let skyline = ((x / 27) * 389) % 145 + 42;
                    if y < skyline {
                        (184, (x + 39) / 3, 61 + y / 3)
                    } else {
                        (30 + x % 26, 56 + y % 42, 68 + (x + y) % 25)
                    }
                }
                _ => {
                    let band = ((x / 11 + y / 29 + scene * (y / 52)) % 8) * 21;
                    (163 - band, 41 + band, 52 + (x + y / 3) % 82)
                }
            };
            for value in [a, b, c] {
                bytes.push((value + (x * 17 + y * 19) % 13 + tint).min(255) as u8);
            }
        }
    }
    bytes
}

#[cfg(feature = "synthetic-test")]
fn jpeg(scene: u32, tint: u32, capture: &str) -> Result<Vec<u8>> {
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 91)
        .write_image(
            &pixels(scene, tint),
            WIDTH,
            HEIGHT,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|_| Fault::new("demo_generation_failed"))?;
    let mut app1 = b"Exif\0\0II\x2a\0\x08\0\0\0".to_vec();
    // IFD0 points to EXIF IFD; ASCII DateTimeOriginal and inline OffsetTimeOriginal.
    app1.extend_from_slice(b"\x01\0\x69\x87\x04\0\x01\0\0\0\x1a\0\0\0\0\0\0\0");
    app1.extend_from_slice(b"\x02\0\x03\x90\x02\0\x14\0\0\0\x38\0\0\0");
    app1.extend_from_slice(b"\x11\x90\x02\0\x07\0\0\0\x4c\0\0\0\0\0\0\0");
    app1.extend_from_slice(capture.as_bytes());
    app1.extend_from_slice(b"\0+09:00\0");
    let mut result = vec![0xff, 0xd8, 0xff, 0xe1];
    result.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    result.extend(app1);
    result.extend_from_slice(&jpeg[2..]);
    Ok(result)
}
