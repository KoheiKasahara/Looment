use super::{MIB, Skip, header, heif, heif_pixels, normalize, wic};
use image::codecs::png::PngDecoder;
use image::{DynamicImage, GenericImageView, Limits};
use std::io::Cursor;

/// One low-priority worker reads only the handful of files on the visible page.
pub const MAX_EARLY_FILE_BYTES: u64 = 16 * MIB;
pub const MAX_EARLY_PNG_BYTES: usize = 80 * 1024;
const LIST_SIDE: u32 = 160;

/// Decode the primary frame's embedded WIC thumbnail for display. Optional
/// thumbnails, their colour and even their orientation can differ from the
/// primary item. They never feed selection or the persisted feature cache.
pub fn embedded_heic_preview(bytes: &[u8]) -> Result<Vec<u8>, Skip> {
    if bytes.len() as u64 > MAX_EARLY_FILE_BYTES {
        return Err(Skip::EncodedLimit);
    }
    let primary = header::heif(bytes)?.heif.ok_or(Skip::Malformed)?;
    let thumb = heif::embedded_thumbnail(bytes)?;
    if thumb.width.max(thumb.height) > 1024
        || thumb.orientation() != primary.orientation()
        || matches!(thumb.orientation(), 2..=4)
        || thumb.width == thumb.height && thumb.orientation() != 1
    {
        // In these cases the thumbnail's display transform cannot safely
        // be inferred from its shape. The regular catalog image will follow.
        return Err(Skip::UnsupportedFormat);
    }
    let decoded = wic::decode_source(
        bytes,
        (thumb.width, thumb.height),
        wic::Source::EmbeddedThumbnail,
    )?;
    let orientation =
        if thumb.width != thumb.height && decoded.frame_dimensions == (thumb.height, thumb.width) {
            1
        } else {
            thumb.orientation()
        };
    let pixels = heif_pixels(bytes, &thumb, decoded)?;
    list_png(&pixels, orientation)
}

/// Fit a verified catalog thumbnail in the same eight-tile response budget.
pub fn catalog_list_preview(bytes: &[u8]) -> Result<Vec<u8>, Skip> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(256);
    limits.max_image_height = Some(256);
    limits.max_alloc = Some(MIB);
    let decoder =
        PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(|_| Skip::Malformed)?;
    let pixels = DynamicImage::from_decoder(decoder).map_err(|_| Skip::Malformed)?;
    list_png(&pixels, 1)
}

fn list_png(pixels: &DynamicImage, orientation: u8) -> Result<Vec<u8>, Skip> {
    let dimensions = normalize::oriented_dimensions(pixels.dimensions(), orientation);
    let image = normalize::thumbnail_at_size(pixels, orientation, dimensions, LIST_SIDE);
    let png = normalize::encode(image)?;
    if png.len() > MAX_EARLY_PNG_BYTES {
        return Err(Skip::ThumbnailFailed);
    }
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn catalog_tiles_fit_the_page_and_keep_the_source_aspect_ratio() {
        let tile = |width, height| -> Result<(u32, u32), Skip> {
            let image =
                RgbImage::from_fn(width, height, |x, y| Rgb([x as u8, y as u8, (x ^ y) as u8]));
            let png = catalog_list_preview(&normalize::encode(image).unwrap())?;
            assert!(png.len() <= MAX_EARLY_PNG_BYTES);
            Ok(image::load_from_memory(&png).unwrap().dimensions())
        };
        assert_eq!(tile(192, 256), Ok((120, 160)));
        assert_eq!(tile(23, 8), Ok((23, 8)));
        assert!(tile(257, 32).is_err());
    }
}
