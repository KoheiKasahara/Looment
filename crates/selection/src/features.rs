use image::GrayImage;
use image::imageops::{self, FilterType};
use looment_images::Analysis;

pub const FEATURE_VERSION: &str = "looment-selection-metrics-v2";
const TILE_SIDE: usize = 32;
const PATCH_SIDE: usize = 8;

pub struct Features {
    pub dhash: [u8; 8],
    pub phash: [u8; 8],
    pub quality: Metrics,
    pub texture: Texture,
    pub tile: Option<Box<GrayTile>>,
}

impl Features {
    /// Copies only fixed-size features out of the bounded P0-C result. Optional
    /// luma tiles are for PoC comparisons and can be released immediately.
    pub fn from_analysis(analysis: &Analysis<'_>, keep_tile: bool) -> image::ImageResult<Self> {
        let grayscale = analysis.thumbnail_luma();
        let small = imageops::resize(
            grayscale,
            TILE_SIDE as u32,
            TILE_SIDE as u32,
            FilterType::Triangle,
        );
        let tile = GrayTile::new(small.into_raw().try_into().expect("fixed tile dimensions"));
        let quality = measure(grayscale, analysis.oriented_dimensions);
        Ok(Self {
            dhash: analysis.dhash,
            phash: analysis.phash,
            texture: tile.texture(),
            quality,
            tile: keep_tile.then(|| Box::new(tile)),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Metrics {
    pub sharpness: u16,
    pub exposure: u16,
    pub resolution: u16,
    pub high_frequency: u16,
    /// Agreement of edge directions across the frame (0–1000). High values
    /// together with low sharpness suggest camera shake.
    pub motion: u16,
}

impl Metrics {
    /// Base quality for comparing nearby alternatives.
    pub(crate) fn weighted(self) -> u32 {
        40 * u32::from(self.sharpness.min(1000))
            + 35 * u32::from(self.exposure.min(1000))
            + 25 * u32::from(self.resolution.min(1000))
    }

    /// Whether this picture looks smeared by camera shake. `sharpest` is the
    /// sharpness of the clearest nearby alternative (or this picture's own
    /// value when there is nothing to compare). A picture counts as shaken
    /// when its edges run in one direction and it is either very soft on its
    /// own or far softer than a nearby shot of the same moment.
    pub fn shaken(self, sharpest: u16) -> bool {
        self.motion >= SHAKE_MOTION
            && (self.sharpness <= SHAKE_SHARPNESS
                || u32::from(self.sharpness) * SHAKE_RELATIVE < u32::from(sharpest))
    }
}

const MOTION_GRID: u32 = 8;
const MOTION_MIN_ENERGY: i64 = 64;
const MOTION_MIN_VOTES: u32 = 4;
const SHAKE_MOTION: u16 = 450;
const SHAKE_SHARPNESS: u16 = 250;
const SHAKE_RELATIVE: u32 = 2;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Texture {
    pub interdecile_range: u8,
    pub edge_permille: u16,
}

impl Texture {
    pub(crate) fn usable(self) -> bool {
        self.interdecile_range >= 16 && self.edge_permille >= 24
    }
}

pub struct GrayTile([u8; TILE_SIDE * TILE_SIDE]);

impl GrayTile {
    pub fn new(samples: [u8; TILE_SIDE * TILE_SIDE]) -> Self {
        Self(samples)
    }

    pub fn texture(&self) -> Texture {
        let mut ordered = self.0;
        ordered.sort_unstable();
        let interdecile_range = ordered[ordered.len() * 9 / 10] - ordered[ordered.len() / 10];
        let mut edges = 0;
        for y in 1..TILE_SIDE {
            for x in 1..TILE_SIDE {
                let index = y * TILE_SIDE + x;
                let sample = self.0[index];
                edges += u16::from(
                    sample
                        .abs_diff(self.0[index - 1])
                        .max(sample.abs_diff(self.0[index - TILE_SIDE]))
                        >= 15,
                );
            }
        }
        Texture {
            interdecile_range,
            edge_permille: (u32::from(edges) * 1000 / 961) as u16,
        }
    }

    /// 32×32 uniformly weighted SSIM as a score from -1000 to 1000.
    pub fn global_ssim(&self, other: &Self) -> i16 {
        self.ssim(other, 0, 0, TILE_SIDE)
    }

    /// Minimum of a 4×4 grid of independent 8×8 SSIM windows.
    pub fn minimum_patch_ssim(&self, other: &Self) -> i16 {
        let mut minimum = 1000;
        for y in (0..TILE_SIDE).step_by(PATCH_SIDE) {
            for x in (0..TILE_SIDE).step_by(PATCH_SIDE) {
                minimum = minimum.min(self.ssim(other, x, y, PATCH_SIDE));
            }
        }
        minimum
    }

    fn ssim(&self, other: &Self, x: usize, y: usize, side: usize) -> i16 {
        let mut sum_a = 0;
        let mut sum_b = 0;
        let mut squares_a = 0;
        let mut squares_b = 0;
        let mut product = 0;
        for row in y..y + side {
            for col in x..x + side {
                let index = row * TILE_SIDE + col;
                let a = u32::from(self.0[index]);
                let b = u32::from(other.0[index]);
                sum_a += a;
                sum_b += b;
                squares_a += a * a;
                squares_b += b * b;
                product += a * b;
            }
        }
        let n = (side * side) as f64;
        let a = f64::from(sum_a) / n;
        let b = f64::from(sum_b) / n;
        let variance_a = (f64::from(squares_a) - n * a * a) / (n - 1.0);
        let variance_b = (f64::from(squares_b) - n * b * b) / (n - 1.0);
        let covariance = (f64::from(product) - n * a * b) / (n - 1.0);
        let c1 = 6.5025;
        let c2 = 58.5225;
        let score = (2.0 * a * b + c1) * (2.0 * covariance + c2)
            / ((a * a + b * b + c1) * (variance_a + variance_b + c2));
        (score * 1000.0).round().clamp(-1000.0, 1000.0) as i16
    }
}

pub fn hamming(left: [u8; 8], right: [u8; 8]) -> u8 {
    (u64::from_le_bytes(left) ^ u64::from_le_bytes(right)).count_ones() as u8
}

fn measure(gray: &GrayImage, dimensions: (u32, u32)) -> Metrics {
    let (width, height) = gray.dimensions();
    let pixels = u64::from(width) * u64::from(height);
    let clipped = gray
        .pixels()
        .filter(|pixel| pixel[0] <= 12 || pixel[0] >= 245)
        .count() as u64;
    let exposure = (1000 - clipped * 1000 / pixels) as u16;
    let (long, short) = (
        dimensions.0.max(dimensions.1),
        dimensions.0.min(dimensions.1),
    );
    let resolution = ((u64::from(long) * 1000 / 1920)
        .min(u64::from(short) * 1000 / 1080)
        .min(1000)) as u16;
    // Low-pass the image before measuring edge energy to reduce the effect of
    // isolated noise. The residual is reported separately as a diagnostic.
    let smoothed = imageops::blur(gray, 0.85);
    let mut laplacian_sum = 0_i64;
    let mut laplacian_squares = 0_i64;
    let mut high_frequency_sum = 0_u32;
    let mut samples = 0_u32;
    for y in 1..height.saturating_sub(1) {
        for x in 1..width.saturating_sub(1) {
            let center = smoothed.get_pixel(x, y)[0];
            let laplacian = 4 * i64::from(center)
                - i64::from(smoothed.get_pixel(x - 1, y)[0])
                - i64::from(smoothed.get_pixel(x + 1, y)[0])
                - i64::from(smoothed.get_pixel(x, y - 1)[0])
                - i64::from(smoothed.get_pixel(x, y + 1)[0]);
            laplacian_sum += laplacian;
            laplacian_squares += laplacian * laplacian;
            high_frequency_sum += u32::from(center.abs_diff(gray.get_pixel(x, y)[0]));
            samples += 1;
        }
    }
    let n = f64::from(samples.max(1));
    let variance = laplacian_squares as f64 / n - (laplacian_sum as f64 / n).powi(2);
    Metrics {
        sharpness: (variance.max(0.0).sqrt() * 40.0).round().min(1000.0) as u16,
        exposure,
        resolution,
        high_frequency: (u64::from(high_frequency_sum) * 1000 / (u64::from(samples.max(1)) * 255))
            as u16,
        motion: motion(&smoothed),
    }
}

/// How consistently edges across the picture point the same way, 0 to 1000.
///
/// A camera moving during exposure smears detail along one direction, so
/// every textured region loses the gradients parallel to the movement. Each
/// region gets one equal vote, which keeps a single horizon or a wall of
/// stripes from looking like the whole frame moved.
fn motion(gray: &GrayImage) -> u16 {
    let (width, height) = gray.dimensions();
    let side = (width.max(height) / MOTION_GRID).max(8);
    let at = |x: u32, y: u32| i64::from(gray.get_pixel(x, y)[0]);
    let (mut xx, mut yy, mut xy, mut votes) = (0.0_f64, 0.0_f64, 0.0_f64, 0_u32);
    for top in (0..height).step_by(side as usize) {
        for left in (0..width).step_by(side as usize) {
            let (mut txx, mut tyy, mut txy, mut count) = (0_i64, 0_i64, 0_i64, 0_i64);
            for y in top.max(1)..(top + side).min(height.saturating_sub(1)) {
                for x in left.max(1)..(left + side).min(width.saturating_sub(1)) {
                    // Sobel derivatives.
                    let gx = at(x + 1, y - 1) + 2 * at(x + 1, y) + at(x + 1, y + 1)
                        - at(x - 1, y - 1)
                        - 2 * at(x - 1, y)
                        - at(x - 1, y + 1);
                    let gy = at(x - 1, y + 1) + 2 * at(x, y + 1) + at(x + 1, y + 1)
                        - at(x - 1, y - 1)
                        - 2 * at(x, y - 1)
                        - at(x + 1, y - 1);
                    txx += gx * gx;
                    tyy += gy * gy;
                    txy += gx * gy;
                    count += 1;
                }
            }
            let trace = txx + tyy;
            // Ignore flat regions (sky, walls) whose direction is only noise.
            if count == 0 || trace < MOTION_MIN_ENERGY * count {
                continue;
            }
            let trace = trace as f64;
            xx += txx as f64 / trace;
            yy += tyy as f64 / trace;
            xy += txy as f64 / trace;
            votes += 1;
        }
    }
    if votes < MOTION_MIN_VOTES {
        return 0;
    }
    let coherence = ((xx - yy).powi(2) + 4.0 * xy * xy).sqrt() / (xx + yy);
    (coherence * 1000.0).round().clamp(0.0, 1000.0) as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Luma;

    #[test]
    fn maximal_thumbnail_edge_energy_and_extreme_aspect_ratios_fit_counters() {
        let checker = GrayImage::from_fn(256, 256, |x, y| {
            Luma([if (x + y) % 2 == 0 { 0 } else { 255 }])
        });
        let metrics = measure(&checker, (60_000_000, 1));
        assert_eq!(metrics.exposure, 0);
        assert_eq!(metrics.resolution, 0);
        assert!(metrics.high_frequency > 400);
    }

    fn mix(mut value: u64) -> u64 {
        value ^= value >> 33;
        value = value.wrapping_mul(0xff51_afd7_ed55_8ccd);
        value ^= value >> 33;
        value = value.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        value ^ (value >> 33)
    }

    /// Blotches at several scales, similar in spirit to foliage or gravel.
    fn texture(seed: u64) -> GrayImage {
        GrayImage::from_fn(256, 256, |x, y| {
            let mut value = 0;
            for (scale, weight) in [(32_u32, 4_u64), (12, 3), (5, 2), (2, 1)] {
                let cell = u64::from(x / scale) ^ (u64::from(y / scale) << 20);
                value += weight * (mix(seed ^ cell ^ (u64::from(scale) << 40)) % 64);
            }
            Luma([(value * 255 / 640) as u8])
        })
    }

    /// Average along a line, as a camera moving during the exposure would.
    fn shake(image: &GrayImage, (dx, dy): (i32, i32), length: i32) -> GrayImage {
        GrayImage::from_fn(image.width(), image.height(), |x, y| {
            let sum: u32 = (-length / 2..=length / 2)
                .map(|k| {
                    let px = (x as i32 + k * dx).clamp(0, 255) as u32;
                    let py = (y as i32 + k * dy).clamp(0, 255) as u32;
                    u32::from(image.get_pixel(px, py)[0])
                })
                .sum();
            Luma([(sum / (length as u32 / 2 * 2 + 1)) as u8])
        })
    }

    #[test]
    fn heavy_camera_shake_is_told_apart_from_sharp_and_defocused_pictures() {
        for seed in 1..=3 {
            let sharp = measure(&texture(seed), (4000, 3000));
            assert!(sharp.motion < 150, "{sharp:?}");
            assert!(!sharp.shaken(sharp.sharpness));
            for direction in [(1, 0), (0, 1), (1, 1), (1, -1)] {
                let shaken = measure(&shake(&texture(seed), direction, 15), (4000, 3000));
                assert!(shaken.motion >= SHAKE_MOTION, "{direction:?} {shaken:?}");
                assert!(shaken.shaken(sharp.sharpness), "{direction:?} {shaken:?}");
            }
            // Slight movement keeps the picture usable.
            let slight = measure(&shake(&texture(seed), (1, 0), 5), (4000, 3000));
            assert!(!slight.shaken(sharp.sharpness), "{slight:?}");
            // Out of focus is soft in every direction: the regular sharpness
            // weight handles it, not the shake rule.
            let defocused = measure(&imageops::blur(&texture(seed), 3.0), (4000, 3000));
            assert!(defocused.motion < 150, "{defocused:?}");
            assert!(!defocused.shaken(sharp.sharpness));
        }
    }

    #[test]
    fn one_strong_line_or_regular_stripes_are_not_shake() {
        let tile = texture(4);
        let sky = GrayImage::from_fn(256, 256, |x, y| {
            if y < 128 {
                Luma([150])
            } else {
                *tile.get_pixel(x, y)
            }
        });
        assert!(measure(&sky, (4000, 3000)).motion < 250);
        let stripes = GrayImage::from_fn(256, 256, |_, y| {
            Luma([if (y / 6) % 2 == 0 { 40 } else { 200 }])
        });
        let stripes = measure(&stripes, (4000, 3000));
        assert!(!stripes.shaken(stripes.sharpness), "{stripes:?}");
        let flat = measure(&GrayImage::from_pixel(256, 256, Luma([90])), (4000, 3000));
        assert_eq!(flat.motion, 0);
    }
}
