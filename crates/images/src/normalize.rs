use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::{
    DynamicImage, ExtendedColorType, GenericImageView, GrayImage, ImageEncoder, Luma, Rgb, RgbImage,
};
use image_hasher::{BitOrder, FilterType, HashAlg, HasherConfig};
use std::ops::Range;

use crate::Skip;

pub const NORMALIZATION_VERSION: &str = "looment-srgb8-fit256-v3";
pub const HASH_VERSION: &str = "looment-image-hash64-v1";
pub const RENDER_NORMALIZATION_VERSION: &str = "looment-srgb8-fit1080-area-v2";
pub(crate) const THUMBNAIL_SIDE: u32 = 256;

pub(crate) fn oriented_dimensions((width, height): (u32, u32), orientation: u8) -> (u32, u32) {
    if orientation >= 5 {
        (height, width)
    } else {
        (width, height)
    }
}

/// Black-matted RGB of one pixel, as every sampler in this module sums it.
fn matted([r, g, b, alpha]: [u8; 4]) -> [u64; 3] {
    [r, g, b].map(|channel| u64::from((u16::from(channel) * u16::from(alpha) + 127) / 255))
}

/// Sums black-matted RGB over rectangles given in oriented coordinates.
///
/// Every Exif orientation is a flip and/or a transpose, so an oriented
/// rectangle covers exactly one stored rectangle. Summing that stored
/// rectangle row by row adds the same pixels as visiting them one at a time
/// in oriented order, and integer sums do not depend on the order.
struct Sampler<'a> {
    source: &'a DynamicImage,
    width: u64,
    height: u64,
    orientation: u8,
}

impl<'a> Sampler<'a> {
    fn new(source: &'a DynamicImage, orientation: u8) -> Self {
        let (width, height) = source.dimensions();
        Self {
            source,
            width: u64::from(width),
            height: u64::from(height),
            orientation,
        }
    }

    /// The stored columns and rows covered by oriented columns `x` and rows `y`.
    fn stored(&self, x: Range<u64>, y: Range<u64>) -> (Range<u64>, Range<u64>) {
        let flip = |range: Range<u64>, side: u64| side - range.end..side - range.start;
        let (width, height) = (self.width, self.height);
        match self.orientation {
            2 => (flip(x, width), y),
            3 => (flip(x, width), flip(y, height)),
            4 => (x, flip(y, height)),
            5 => (y, x),
            6 => (y, flip(x, height)),
            7 => (flip(y, width), flip(x, height)),
            8 => (flip(y, width), x),
            _ => (x, y),
        }
    }

    fn sum(&self, x: Range<u64>, y: Range<u64>) -> [u64; 3] {
        let (columns, rows) = self.stored(x, y);
        let mut sums = [0_u64; 3];
        let row_span = |raw: &'a [u8], channels: u64, row: u64| {
            let start = (row * self.width + columns.start) * channels;
            let end = (row * self.width + columns.end) * channels;
            &raw[start as usize..end as usize]
        };
        match self.source {
            // Opaque RGB is its own matte: (c * 255 + 127) / 255 == c.
            DynamicImage::ImageRgb8(image) => {
                for row in rows {
                    for [r, g, b] in row_span(image.as_raw(), 3, row).as_chunks::<3>().0 {
                        sums[0] += u64::from(*r);
                        sums[1] += u64::from(*g);
                        sums[2] += u64::from(*b);
                    }
                }
            }
            DynamicImage::ImageRgba8(image) => {
                for row in rows {
                    for pixel in row_span(image.as_raw(), 4, row).as_chunks::<4>().0 {
                        let matted = matted(*pixel);
                        for (sum, value) in sums.iter_mut().zip(matted) {
                            *sum += value;
                        }
                    }
                }
            }
            source => {
                for row in rows {
                    for column in columns.clone() {
                        let matted = matted(source.get_pixel(column as u32, row as u32).0);
                        for (sum, value) in sums.iter_mut().zip(matted) {
                            *sum += value;
                        }
                    }
                }
            }
        }
        sums
    }
}

pub(crate) fn thumbnail(source: &DynamicImage, orientation: u8) -> RgbImage {
    let dimensions = oriented_dimensions(source.dimensions(), orientation);
    thumbnail_at_size(source, orientation, dimensions, THUMBNAIL_SIDE)
}

pub(crate) fn fitted_dimensions((width, height): (u32, u32), side_limit: u32) -> (u32, u32) {
    let dominant = width.max(height);
    (
        fit(width, dominant, side_limit),
        fit(height, dominant, side_limit),
    )
}

pub(crate) fn thumbnail_at_size(
    source: &DynamicImage,
    orientation: u8,
    original_dimensions: (u32, u32),
    side_limit: u32,
) -> RgbImage {
    let (thumbnail_width, thumbnail_height) = fitted_dimensions(original_dimensions, side_limit);
    let (width, height) = oriented_dimensions(source.dimensions(), orientation);
    let sampler = Sampler::new(source, orientation);

    RgbImage::from_fn(thumbnail_width, thumbnail_height, |x, y| {
        let top = u64::from(y) * u64::from(height) / u64::from(thumbnail_height);
        let bottom = u64::from(y + 1) * u64::from(height) / u64::from(thumbnail_height);
        let left = u64::from(x) * u64::from(width) / u64::from(thumbnail_width);
        let right = u64::from(x + 1) * u64::from(width) / u64::from(thumbnail_width);
        let samples = (right - left) * (bottom - top);
        let channels = sampler.sum(left..right, top..bottom);
        Rgb(channels.map(|sum| ((sum + samples / 2) / samples) as u8))
    })
}

/// How a photo fills an output frame whose shape differs from the photo.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Fit {
    /// Show the whole photo with black bars (the original behaviour).
    #[default]
    Letterbox,
    /// Show the whole photo over a blurred, darkened enlargement of itself.
    BlurredBackground,
    /// Fill the frame and crop the overflowing edges around the centre.
    Fill,
}

impl Fit {
    /// Cache key for fitted render frames. Letterbox keeps the original value
    /// so existing job caches stay valid.
    pub fn render_normalization(self) -> &'static str {
        match self {
            Self::Letterbox => RENDER_NORMALIZATION_VERSION,
            Self::BlurredBackground => "looment-srgb8-fit1080-area-blurbg-v1",
            Self::Fill => "looment-srgb8-fill1080-area-v1",
        }
    }
}

/// A rectangle in oriented source coordinates.
#[derive(Clone, Copy)]
struct Crop {
    x: u64,
    y: u64,
    width: u64,
    height: u64,
}

/// Area-average `crop` of the oriented source into an `out_width` x
/// `out_height` block of `output` starting at (`left`, `top`).
#[allow(clippy::too_many_arguments)]
fn area_sample(
    source: &DynamicImage,
    orientation: u8,
    crop: Crop,
    out_width: u32,
    out_height: u32,
    output: &mut RgbImage,
    left: u32,
    top: u32,
) {
    let sampler = Sampler::new(source, orientation);
    for output_y in 0..out_height {
        let y0 = crop.y + u64::from(output_y) * crop.height / u64::from(out_height);
        let y1 =
            (crop.y + u64::from(output_y + 1) * crop.height / u64::from(out_height)).max(y0 + 1);
        for output_x in 0..out_width {
            let x0 = crop.x + u64::from(output_x) * crop.width / u64::from(out_width);
            let x1 =
                (crop.x + u64::from(output_x + 1) * crop.width / u64::from(out_width)).max(x0 + 1);
            let channels = sampler.sum(x0..x1, y0..y1);
            let samples = (x1 - x0) * (y1 - y0);
            output.put_pixel(
                left + output_x,
                top + output_y,
                Rgb(channels.map(|sum| ((sum + samples / 2) / samples) as u8)),
            );
        }
    }
}

/// The largest size with the source's aspect ratio that fits in the frame.
fn contained(
    (width, height): (u32, u32),
    (oriented_width, oriented_height): (u32, u32),
) -> (u32, u32) {
    if u64::from(width) * u64::from(oriented_height)
        <= u64::from(height) * u64::from(oriented_width)
    {
        (
            width,
            ((u64::from(width) * u64::from(oriented_height) / u64::from(oriented_width)) as u32)
                .max(1),
        )
    } else {
        (
            ((u64::from(height) * u64::from(oriented_width) / u64::from(oriented_height)) as u32)
                .max(1),
            height,
        )
    }
}

/// The source region with the frame's aspect ratio centred around `focus`
/// (in permille, 0..=1000). `(500, 500)` matches the default centre crop.
fn covering_at(
    (width, height): (u32, u32),
    (oriented_width, oriented_height): (u32, u32),
    focus: Option<(u16, u16)>,
) -> Crop {
    let (ow, oh) = (u64::from(oriented_width), u64::from(oriented_height));
    let (w, h) = (u64::from(width), u64::from(height));
    let (crop_width, crop_height) = if ow * h > oh * w {
        ((oh * w / h).clamp(1, ow), oh)
    } else {
        (ow, (ow * h / w).clamp(1, oh))
    };
    let (x, y) = match focus {
        Some((fx, fy)) if (fx, fy) != (500, 500) => {
            let fx = u64::from(fx.min(1000));
            let fy = u64::from(fy.min(1000));
            let cx = ow * fx / 1000;
            let cy = oh * fy / 1000;
            (
                cx.saturating_sub(crop_width / 2)
                    .min(ow.saturating_sub(crop_width)),
                cy.saturating_sub(crop_height / 2)
                    .min(oh.saturating_sub(crop_height)),
            )
        }
        _ => ((ow - crop_width) / 2, (oh - crop_height) / 2),
    };
    Crop {
        x,
        y,
        width: crop_width,
        height: crop_height,
    }
}

/// The centred source region with the frame's aspect ratio (for cropping).
fn covering((width, height): (u32, u32), (oriented_width, oriented_height): (u32, u32)) -> Crop {
    covering_at((width, height), (oriented_width, oriented_height), None)
}

pub(crate) fn letterbox(
    source: &DynamicImage,
    orientation: u8,
    dimensions: (u32, u32),
) -> RgbImage {
    let (width, height) = dimensions;
    let oriented = oriented_dimensions(source.dimensions(), orientation);
    let (fit_width, fit_height) = contained(dimensions, oriented);
    let (pad_x, pad_y) = ((width - fit_width) / 2, (height - fit_height) / 2);
    let mut output = RgbImage::new(width, height);
    let full = Crop {
        x: 0,
        y: 0,
        width: u64::from(oriented.0),
        height: u64::from(oriented.1),
    };
    area_sample(
        source,
        orientation,
        full,
        fit_width,
        fit_height,
        &mut output,
        pad_x,
        pad_y,
    );
    output
}

#[cfg(test)]
pub(crate) fn fit_frame(
    source: &DynamicImage,
    orientation: u8,
    dimensions: (u32, u32),
    fit: Fit,
) -> RgbImage {
    fit_frame_at(source, orientation, dimensions, fit, None)
}

pub(crate) fn fit_frame_at(
    source: &DynamicImage,
    orientation: u8,
    dimensions: (u32, u32),
    fit: Fit,
    focus: Option<(u16, u16)>,
) -> RgbImage {
    let (width, height) = dimensions;
    let oriented = oriented_dimensions(source.dimensions(), orientation);
    match fit {
        Fit::Letterbox => letterbox(source, orientation, dimensions),
        Fit::Fill => {
            let mut output = RgbImage::new(width, height);
            area_sample(
                source,
                orientation,
                covering_at(dimensions, oriented, focus),
                width,
                height,
                &mut output,
                0,
                0,
            );
            output
        }
        Fit::BlurredBackground => {
            let (fit_width, fit_height) = contained(dimensions, oriented);
            if (fit_width, fit_height) == dimensions {
                return letterbox(source, orientation, dimensions);
            }
            let (small_width, small_height) = ((width / 24).max(4), (height / 24).max(4));
            let mut small = RgbImage::new(small_width, small_height);
            area_sample(
                source,
                orientation,
                covering(dimensions, oriented),
                small_width,
                small_height,
                &mut small,
                0,
                0,
            );
            let mut output = blurred_background(&small, dimensions);
            let full = Crop {
                x: 0,
                y: 0,
                width: u64::from(oriented.0),
                height: u64::from(oriented.1),
            };
            area_sample(
                source,
                orientation,
                full,
                fit_width,
                fit_height,
                &mut output,
                (width - fit_width) / 2,
                (height - fit_height) / 2,
            );
            output
        }
    }
}

/// Fit an already oriented RGB frame (for example a decoded video frame).
pub fn fit_rgb(frame: &RgbImage, dimensions: (u32, u32), fit: Fit) -> RgbImage {
    fit_rgb_at(frame, dimensions, fit, None)
}

/// Fit an already oriented RGB frame with an optional focus point (permille) for `Fit::Fill`.
pub fn fit_rgb_at(
    frame: &RgbImage,
    dimensions: (u32, u32),
    fit: Fit,
    focus: Option<(u16, u16)>,
) -> RgbImage {
    let source = DynamicImage::ImageRgb8(frame.clone());
    fit_frame_at(&source, 1, dimensions, fit, focus)
}

/// Produce a heavily blurred, darkened backdrop from an RGB image for title
/// and chapter slides, ensuring bright slide text stays legible over any photo.
pub fn blur_backdrop_rgb(frame: &RgbImage, dimensions: (u32, u32)) -> RgbImage {
    let (width, height) = dimensions;
    let source = DynamicImage::ImageRgb8(frame.clone());
    let (small_width, small_height) = ((width / 28).max(4), (height / 28).max(4));
    let mut small = RgbImage::new(small_width, small_height);
    area_sample(
        &source,
        1,
        covering(dimensions, frame.dimensions()),
        small_width,
        small_height,
        &mut small,
        0,
        0,
    );
    let mut blurred = small;
    for _ in 0..4 {
        blurred = box_blur(&blurred);
    }
    let (sw, sh) = (blurred.width() as f32, blurred.height() as f32);
    RgbImage::from_fn(width, height, |x, y| {
        let fx = ((x as f32 + 0.5) * sw / width as f32 - 0.5).clamp(0.0, sw - 1.0);
        let fy = ((y as f32 + 0.5) * sh / height as f32 - 0.5).clamp(0.0, sh - 1.0);
        let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
        let (x1, y1) = (
            (x0 + 1).min(blurred.width() - 1),
            (y0 + 1).min(blurred.height() - 1),
        );
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let mut pixel = [0_u8; 3];
        for (channel, value) in pixel.iter_mut().enumerate() {
            let top = f32::from(blurred.get_pixel(x0, y0)[channel]) * (1.0 - tx)
                + f32::from(blurred.get_pixel(x1, y0)[channel]) * tx;
            let bottom = f32::from(blurred.get_pixel(x0, y1)[channel]) * (1.0 - tx)
                + f32::from(blurred.get_pixel(x1, y1)[channel]) * tx;
            // Darken to ~42% so white slide titles stand out clearly.
            *value = ((top * (1.0 - ty) + bottom * ty) * 0.42).round() as u8;
        }
        Rgb(pixel)
    })
}

/// Width of each half-frame panel when pairing two portrait photos side by side.
pub const PAIR_GAP_PX: u32 = 12;

pub fn pair_panel_dimensions((width, height): (u32, u32)) -> (u32, u32) {
    (width.saturating_sub(PAIR_GAP_PX) / 2, height)
}

/// Stitch two pre-fitted portrait panels side by side with a narrow divider gap.
pub fn join_side_by_side(
    left: &RgbImage,
    right: &RgbImage,
    (width, height): (u32, u32),
) -> RgbImage {
    let divider = Rgb([16_u8, 18, 20]);
    let mut output = RgbImage::from_pixel(width, height, divider);
    let lw = left.width().min(width);
    let lh = left.height().min(height);
    for y in 0..lh {
        for x in 0..lw {
            output.put_pixel(x, y, *left.get_pixel(x, y));
        }
    }
    let right_x = width.saturating_sub(right.width());
    let rw = right.width().min(width - right_x);
    let rh = right.height().min(height);
    for y in 0..rh {
        for x in 0..rw {
            output.put_pixel(right_x + x, y, *right.get_pixel(x, y));
        }
    }
    output
}

/// Blur a small cover-fitted copy, enlarge it bilinearly and darken it.
fn blurred_background(small: &RgbImage, (width, height): (u32, u32)) -> RgbImage {
    let mut blurred = small.clone();
    for _ in 0..3 {
        blurred = box_blur(&blurred);
    }
    let (sw, sh) = (blurred.width() as f32, blurred.height() as f32);
    RgbImage::from_fn(width, height, |x, y| {
        let fx = ((x as f32 + 0.5) * sw / width as f32 - 0.5).clamp(0.0, sw - 1.0);
        let fy = ((y as f32 + 0.5) * sh / height as f32 - 0.5).clamp(0.0, sh - 1.0);
        let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
        let (x1, y1) = (
            (x0 + 1).min(blurred.width() - 1),
            (y0 + 1).min(blurred.height() - 1),
        );
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let mut pixel = [0_u8; 3];
        for (channel, value) in pixel.iter_mut().enumerate() {
            let top = f32::from(blurred.get_pixel(x0, y0)[channel]) * (1.0 - tx)
                + f32::from(blurred.get_pixel(x1, y0)[channel]) * tx;
            let bottom = f32::from(blurred.get_pixel(x0, y1)[channel]) * (1.0 - tx)
                + f32::from(blurred.get_pixel(x1, y1)[channel]) * tx;
            // Darken so the sharp photo in front stands out.
            *value = ((top * (1.0 - ty) + bottom * ty) * 0.55).round() as u8;
        }
        Rgb(pixel)
    })
}

fn box_blur(image: &RgbImage) -> RgbImage {
    let (width, height) = image.dimensions();
    RgbImage::from_fn(width, height, |x, y| {
        let mut sums = [0_u32; 3];
        let mut count = 0;
        for dy in -1_i32..=1 {
            for dx in -1_i32..=1 {
                let sx = (x as i32 + dx).clamp(0, width as i32 - 1) as u32;
                let sy = (y as i32 + dy).clamp(0, height as i32 - 1) as u32;
                let pixel = image.get_pixel(sx, sy);
                for (sum, value) in sums.iter_mut().zip(pixel.0) {
                    *sum += u32::from(value);
                }
                count += 1;
            }
        }
        Rgb(sums.map(|sum| ((sum + count / 2) / count) as u8))
    })
}

fn fit(side: u32, dominant: u32, side_limit: u32) -> u32 {
    if dominant <= side_limit {
        return side;
    }
    let fitted = u64::from(side) * u64::from(side_limit) + u64::from(dominant / 2);
    ((fitted / u64::from(dominant)) as u32).max(1)
}

pub(crate) fn luma(thumbnail: &RgbImage) -> GrayImage {
    GrayImage::from_fn(thumbnail.width(), thumbnail.height(), |x, y| {
        let [r, g, b] = thumbnail.get_pixel(x, y).0.map(u32::from);
        Luma([((2126 * r + 7152 * g + 722 * b + 5000) / 10_000) as u8])
    })
}

pub(crate) fn hashes(gray: &GrayImage) -> ([u8; 8], [u8; 8]) {
    let config = || {
        HasherConfig::with_bytes_type::<[u8; 8]>()
            .hash_size(8, 8)
            .resize_filter(FilterType::Lanczos3)
            .bit_order(BitOrder::LsbFirst)
    };
    let dhash = config()
        .hash_alg(HashAlg::Gradient)
        .to_hasher()
        .hash_image(gray);
    let phash = config()
        .hash_alg(HashAlg::Median)
        .preproc_dct()
        .to_hasher()
        .hash_image(gray);
    (
        dhash.as_bytes().try_into().expect("fixed 64-bit dHash"),
        phash.as_bytes().try_into().expect("fixed 64-bit pHash"),
    )
}

pub(crate) fn encode(thumbnail: RgbImage) -> Result<Vec<u8>, Skip> {
    let mut result = Vec::new();
    PngEncoder::new_with_quality(&mut result, CompressionType::Fast, PngFilter::Adaptive)
        .write_image(
            thumbnail.as_raw(),
            thumbnail.width(),
            thumbnail.height(),
            ExtendedColorType::Rgb8,
        )
        .map_err(|_| Skip::ThumbnailFailed)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GrayAlphaImage, GrayImage, ImageBuffer, LumaA, Rgba, RgbaImage};

    /// The pixel-by-pixel walk the sampler replaced, kept as the reference.
    fn reference_sum(
        source: &DynamicImage,
        orientation: u8,
        x: Range<u64>,
        y: Range<u64>,
    ) -> [u64; 3] {
        let (width, height) = source.dimensions();
        let mut sums = [0_u64; 3];
        for oriented_y in y {
            for oriented_x in x.clone() {
                let (x, y) = (oriented_x as u32, oriented_y as u32);
                let (x, y) = match orientation {
                    2 => (width - 1 - x, y),
                    3 => (width - 1 - x, height - 1 - y),
                    4 => (x, height - 1 - y),
                    5 => (y, x),
                    6 => (y, height - 1 - x),
                    7 => (width - 1 - y, height - 1 - x),
                    8 => (width - 1 - y, x),
                    _ => (x, y),
                };
                for (sum, value) in sums.iter_mut().zip(matted(source.get_pixel(x, y).0)) {
                    *sum += value;
                }
            }
        }
        sums
    }

    fn images() -> Vec<DynamicImage> {
        let mut state = 0x2545_f491_u32;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        let (width, height) = (37, 23);
        vec![
            DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |_, _| {
                Rgb(next().to_le_bytes()[..3].try_into().unwrap())
            })),
            DynamicImage::ImageRgba8(RgbaImage::from_fn(width, height, |_, _| {
                Rgba(next().to_le_bytes())
            })),
            DynamicImage::ImageLuma8(GrayImage::from_fn(width, height, |_, _| {
                Luma([next() as u8])
            })),
            DynamicImage::ImageLumaA8(GrayAlphaImage::from_fn(width, height, |_, _| {
                let [luma, alpha, ..] = next().to_le_bytes();
                LumaA([luma, alpha])
            })),
            DynamicImage::ImageRgb16(ImageBuffer::from_fn(width, height, |_, _| {
                Rgb([next() as u16, next() as u16, next() as u16])
            })),
        ]
    }

    #[test]
    fn sampler_matches_pixel_by_pixel_sums_for_every_orientation() {
        for image in images() {
            for orientation in 1..=8 {
                let sampler = Sampler::new(&image, orientation);
                let (width, height) = oriented_dimensions(image.dimensions(), orientation);
                let (width, height) = (u64::from(width), u64::from(height));
                let mut rectangles = vec![(0..width, 0..height), (0..1, 0..1)];
                rectangles.push((width - 1..width, height - 1..height));
                for x0 in (0..width).step_by(5) {
                    for y0 in (0..height).step_by(4) {
                        let x1 = (x0 + 1 + (x0 * 7 + y0) % 9).min(width);
                        let y1 = (y0 + 1 + (y0 * 5 + x0) % 7).min(height);
                        rectangles.push((x0..x1, y0..y1));
                    }
                }
                for (x, y) in rectangles {
                    assert_eq!(
                        sampler.sum(x.clone(), y.clone()),
                        reference_sum(&image, orientation, x.clone(), y.clone()),
                        "{:?} orientation {orientation} at {x:?} x {y:?}",
                        image.color()
                    );
                }
            }
        }
    }

    #[test]
    fn thumbnails_and_render_frames_match_the_reference_walk() {
        let image = images().swap_remove(0);
        for orientation in 1..=8 {
            let oriented = oriented_dimensions(image.dimensions(), orientation);
            let fitted = thumbnail(&image, orientation);
            let (width, height) = (oriented.0, oriented.1);
            let expected = RgbImage::from_fn(width, height, |x, y| {
                let sums = reference_sum(
                    &image,
                    orientation,
                    u64::from(x)..u64::from(x) + 1,
                    u64::from(y)..u64::from(y) + 1,
                );
                Rgb(sums.map(|sum| sum as u8))
            });
            assert_eq!(fitted, expected, "orientation {orientation}");
            for fit in [Fit::Letterbox, Fit::Fill, Fit::BlurredBackground] {
                let frame = fit_frame(&image, orientation, (64, 36), fit);
                assert_eq!(frame.dimensions(), (64, 36));
            }
        }
    }

    #[test]
    fn focus_shifts_fill_crop_towards_top_or_bottom() {
        // Portrait 40x80 image: top half bright red, bottom half bright blue.
        let portrait = DynamicImage::ImageRgb8(RgbImage::from_fn(40, 80, |_, y| {
            if y < 40 {
                Rgb([240, 20, 20])
            } else {
                Rgb([20, 20, 240])
            }
        }));
        let top = fit_frame_at(&portrait, 1, (40, 20), Fit::Fill, Some((500, 100)));
        let bottom = fit_frame_at(&portrait, 1, (40, 20), Fit::Fill, Some((500, 900)));
        assert!(top.get_pixel(20, 10).0[0] > 200);
        assert!(bottom.get_pixel(20, 10).0[2] > 200);
        // Center focus matches default covering exactly.
        assert_eq!(
            fit_frame_at(&portrait, 1, (40, 20), Fit::Fill, Some((500, 500))),
            fit_frame(&portrait, 1, (40, 20), Fit::Fill)
        );
    }

    #[test]
    fn blur_backdrop_and_side_by_side_produce_expected_frames() {
        let src = RgbImage::from_pixel(64, 36, Rgb([200, 160, 120]));
        let backdrop = blur_backdrop_rgb(&src, (64, 36));
        assert_eq!(backdrop.dimensions(), (64, 36));
        assert!(backdrop.get_pixel(32, 18).0[0] < 100);

        let panel_dims = pair_panel_dimensions((1920, 1080));
        assert_eq!(panel_dims, (954, 1080));
        let left = RgbImage::from_pixel(24, 20, Rgb([200, 10, 10]));
        let right = RgbImage::from_pixel(24, 20, Rgb([10, 10, 200]));
        let joined = join_side_by_side(&left, &right, (60, 20));
        assert_eq!(joined.get_pixel(5, 10).0, [200, 10, 10]);
        assert_eq!(joined.get_pixel(30, 10).0, [16, 18, 20]);
        assert_eq!(joined.get_pixel(55, 10).0, [10, 10, 200]);
    }
}
