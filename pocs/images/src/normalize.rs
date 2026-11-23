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

pub(crate) fn letterbox(
    source: &DynamicImage,
    orientation: u8,
    (width, height): (u32, u32),
) -> RgbImage {
    let (source_width, source_height) = source.dimensions();
    let (oriented_width, oriented_height) = oriented_dimensions(source.dimensions(), orientation);
    let (fit_width, fit_height) = if u64::from(width) * u64::from(oriented_height)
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
    };
    let (pad_x, pad_y) = ((width - fit_width) / 2, (height - fit_height) / 2);
    let mut output = RgbImage::new(width, height);
    for output_y in 0..fit_height {
        let top = u64::from(output_y) * u64::from(oriented_height) / u64::from(fit_height);
        let bottom = (u64::from(output_y + 1) * u64::from(oriented_height) / u64::from(fit_height))
            .max(top + 1);
        for output_x in 0..fit_width {
            let left = u64::from(output_x) * u64::from(oriented_width) / u64::from(fit_width);
            let right = (u64::from(output_x + 1) * u64::from(oriented_width)
                / u64::from(fit_width))
            .max(left + 1);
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
            let samples = (right - left) * (bottom - top);
            output.put_pixel(
                pad_x + output_x,
                pad_y + output_y,
                Rgb(channels.map(|sum| ((sum + samples / 2) / samples) as u8)),
            );
        }
    }
    output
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
