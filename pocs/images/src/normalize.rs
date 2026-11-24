use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::{
    DynamicImage, ExtendedColorType, GenericImageView, GrayImage, ImageEncoder, Luma, Rgb, RgbImage,
};
use image_hasher::{BitOrder, FilterType, HashAlg, HasherConfig};

use crate::Skip;

pub const NORMALIZATION_VERSION: &str = "momentia-srgb8-fit256-v1";
pub const HASH_VERSION: &str = "momentia-image-hash64-v1";
pub const RENDER_NORMALIZATION_VERSION: &str = "momentia-srgb8-fit1080-area-v1";
const THUMBNAIL_SIDE: u32 = 256;

pub(crate) fn oriented_dimensions((width, height): (u32, u32), orientation: u8) -> (u32, u32) {
    if orientation >= 5 {
        (height, width)
    } else {
        (width, height)
    }
}

fn original_coordinate(x: u32, y: u32, width: u32, height: u32, orientation: u8) -> (u32, u32) {
    match orientation {
        2 => (width - 1 - x, y),
        3 => (width - 1 - x, height - 1 - y),
        4 => (x, height - 1 - y),
        5 => (y, x),
        6 => (y, height - 1 - x),
        7 => (width - 1 - y, height - 1 - x),
        8 => (width - 1 - y, x),
        _ => (x, y),
    }
}

pub(crate) fn thumbnail(
    source: &DynamicImage,
    orientation: u8,
    (width, height): (u32, u32),
) -> RgbImage {
    let dominant = width.max(height);
    let thumbnail_width = fit(width, dominant);
    let thumbnail_height = fit(height, dominant);
    let (source_width, source_height) = source.dimensions();

    RgbImage::from_fn(thumbnail_width, thumbnail_height, |x, y| {
        let top = u64::from(y) * u64::from(height) / u64::from(thumbnail_height);
        let bottom = u64::from(y + 1) * u64::from(height) / u64::from(thumbnail_height);
        let left = u64::from(x) * u64::from(width) / u64::from(thumbnail_width);
        let right = u64::from(x + 1) * u64::from(width) / u64::from(thumbnail_width);
        let samples = (right - left) * (bottom - top);
        let mut channels = [0_u64; 3];
        for y in top..bottom {
            for x in left..right {
                let (x, y) = original_coordinate(
                    x as u32,
                    y as u32,
                    source_width,
                    source_height,
                    orientation,
                );
                let [r, g, b, alpha] = source.get_pixel(x, y).0;
                for (sum, channel) in channels.iter_mut().zip([r, g, b]) {
                    *sum += u64::from((u16::from(channel) * u16::from(alpha) + 127) / 255);
                }
            }
        }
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
            Self::BlurredBackground => "momentia-srgb8-fit1080-area-blurbg-v1",
            Self::Fill => "momentia-srgb8-fill1080-area-v1",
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
    let (source_width, source_height) = source.dimensions();
    for output_y in 0..out_height {
        let y0 = crop.y + u64::from(output_y) * crop.height / u64::from(out_height);
        let y1 =
            (crop.y + u64::from(output_y + 1) * crop.height / u64::from(out_height)).max(y0 + 1);
        for output_x in 0..out_width {
            let x0 = crop.x + u64::from(output_x) * crop.width / u64::from(out_width);
            let x1 =
                (crop.x + u64::from(output_x + 1) * crop.width / u64::from(out_width)).max(x0 + 1);
            let mut channels = [0_u64; 3];
            for y in y0..y1 {
                for x in x0..x1 {
                    let (x, y) = original_coordinate(
                        x as u32,
                        y as u32,
                        source_width,
                        source_height,
                        orientation,
                    );
                    let [r, g, b, alpha] = source.get_pixel(x, y).0;
                    for (sum, channel) in channels.iter_mut().zip([r, g, b]) {
                        *sum += u64::from((u16::from(channel) * u16::from(alpha) + 127) / 255);
                    }
                }
            }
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

/// The centred source region with the frame's aspect ratio (for cropping).
fn covering((width, height): (u32, u32), (oriented_width, oriented_height): (u32, u32)) -> Crop {
    let (ow, oh) = (u64::from(oriented_width), u64::from(oriented_height));
    let (w, h) = (u64::from(width), u64::from(height));
    let (crop_width, crop_height) = if ow * h > oh * w {
        ((oh * w / h).clamp(1, ow), oh)
    } else {
        (ow, (ow * h / w).clamp(1, oh))
    };
    Crop {
        x: (ow - crop_width) / 2,
        y: (oh - crop_height) / 2,
        width: crop_width,
        height: crop_height,
    }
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

pub(crate) fn fit_frame(
    source: &DynamicImage,
    orientation: u8,
    dimensions: (u32, u32),
    fit: Fit,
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
                covering(dimensions, oriented),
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
    let source = DynamicImage::ImageRgb8(frame.clone());
    fit_frame(&source, 1, dimensions, fit)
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

fn fit(side: u32, dominant: u32) -> u32 {
    if dominant <= THUMBNAIL_SIDE {
        return side;
    }
    let fitted = u64::from(side) * u64::from(THUMBNAIL_SIDE) + u64::from(dominant / 2);
    ((fitted / u64::from(dominant)) as u32).max(1)
}

pub(crate) fn hashes(thumbnail: &RgbImage) -> ([u8; 8], [u8; 8]) {
    let gray = GrayImage::from_fn(thumbnail.width(), thumbnail.height(), |x, y| {
        let [r, g, b] = thumbnail.get_pixel(x, y).0.map(u32::from);
        Luma([((2126 * r + 7152 * g + 722 * b + 5000) / 10_000) as u8])
    });
    let config = || {
        HasherConfig::with_bytes_type::<[u8; 8]>()
            .hash_size(8, 8)
            .resize_filter(FilterType::Lanczos3)
            .bit_order(BitOrder::LsbFirst)
    };
    let dhash = config()
        .hash_alg(HashAlg::Gradient)
        .to_hasher()
        .hash_image(&gray);
    let phash = config()
        .hash_alg(HashAlg::Median)
        .preproc_dct()
        .to_hasher()
        .hash_image(&gray);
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
