//! HEIF pixel decoding and JPEG native scaling through Windows Imaging Component.
//!
//! Windows decodes HEIC with the "HEIF Image Extensions" and "HEVC Video
//! Extensions" from the Microsoft Store. The bytes are decoded from memory, so
//! WIC never opens the user's file itself, and nothing is cached on disk.
//! The COM interfaces are declared here by hand (windows-sys has none); only
//! the methods used are called, through their documented vtable slots.

use std::ffi::c_void;
use std::ptr::null_mut;

use image::RgbImage;
use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows_sys::core::{GUID, HRESULT};

use crate::{OsDecoded, Skip, com::Apartment, normalize};

const CLSID_WIC_IMAGING_FACTORY: GUID = GUID::from_u128(0xcacaf262_9370_4615_a13b_9f5539da4c0a);
const IID_IWIC_IMAGING_FACTORY: GUID = GUID::from_u128(0xec5ec8a9_c395_4314_9c77_54d7a935ff70);
const GUID_WIC_PIXEL_FORMAT_24BPP_RGB: GUID =
    GUID::from_u128(0x6fddc324_4e03_4bfe_b185_3d77768dc90d);
const GUID_WIC_PIXEL_FORMAT_24BPP_BGR: GUID =
    GUID::from_u128(0x6fddc324_4e03_4bfe_b185_3d77768dc90c);
const GUID_WIC_PIXEL_FORMAT_32BPP_BGR: GUID =
    GUID::from_u128(0x6fddc324_4e03_4bfe_b185_3d77768dc90e);
const IID_IWIC_BITMAP_SOURCE_TRANSFORM: GUID =
    GUID::from_u128(0x3b16811b_6a43_4ec9_b713_3d5a0c13b940);
/// PROPVARIANT's type tag for an unsigned 16-bit integer.
const VT_UI2: u16 = 18;
/// The codec is missing: WINCODEC_ERR_COMPONENTNOTFOUND.
const WINCODEC_ERR_COMPONENTNOTFOUND: HRESULT = 0x88982F50_u32 as HRESULT;

type Unknown = *mut c_void;

#[repr(C)]
struct UnknownVtbl {
    query_interface: unsafe extern "system" fn(Unknown, *const GUID, *mut Unknown) -> HRESULT,
    add_ref: unsafe extern "system" fn(Unknown) -> u32,
    release: unsafe extern "system" fn(Unknown) -> u32,
}

/// IWICImagingFactory, slots 0..=14.
#[repr(C)]
struct FactoryVtbl {
    base: UnknownVtbl,
    create_decoder_from_filename: usize,
    create_decoder_from_stream:
        unsafe extern "system" fn(Unknown, Unknown, *const GUID, u32, *mut Unknown) -> HRESULT,
    create_decoder_from_file_handle: usize,
    create_component_info: usize,
    create_decoder: usize,
    create_encoder: usize,
    create_palette: usize,
    create_format_converter: unsafe extern "system" fn(Unknown, *mut Unknown) -> HRESULT,
    create_bitmap_scaler: usize,
    create_bitmap_clipper: usize,
    create_bitmap_flip_rotator: usize,
    create_stream: unsafe extern "system" fn(Unknown, *mut Unknown) -> HRESULT,
}

/// IWICStream (IStream, ISequentialStream), slots 0..=16.
#[repr(C)]
struct StreamVtbl {
    base: UnknownVtbl,
    read: usize,
    write: usize,
    seek: usize,
    set_size: usize,
    copy_to: usize,
    commit: usize,
    revert: usize,
    lock_region: usize,
    unlock_region: usize,
    stat: usize,
    clone: usize,
    initialize_from_istream: usize,
    initialize_from_filename: usize,
    initialize_from_memory: unsafe extern "system" fn(Unknown, *const u8, u32) -> HRESULT,
}

/// IWICBitmapDecoder, slots 0..=13.
#[repr(C)]
struct DecoderVtbl {
    base: UnknownVtbl,
    query_capability: usize,
    initialize: usize,
    get_container_format: usize,
    get_decoder_info: usize,
    copy_palette: usize,
    get_metadata_query_reader: usize,
    get_preview: usize,
    get_color_contexts: usize,
    get_thumbnail: usize,
    get_frame_count: unsafe extern "system" fn(Unknown, *mut u32) -> HRESULT,
    get_frame: unsafe extern "system" fn(Unknown, u32, *mut Unknown) -> HRESULT,
}

/// IWICBitmapSource, slots 0..=7 (shared by frames and converters).
#[repr(C)]
struct SourceVtbl {
    base: UnknownVtbl,
    get_size: unsafe extern "system" fn(Unknown, *mut u32, *mut u32) -> HRESULT,
    get_pixel_format: usize,
    get_resolution: usize,
    copy_palette: usize,
    copy_pixels: unsafe extern "system" fn(Unknown, *const c_void, u32, u32, *mut u8) -> HRESULT,
}

/// IWICBitmapSourceTransform, slots 0..=6.
#[repr(C)]
struct SourceTransformVtbl {
    base: UnknownVtbl,
    copy_pixels: unsafe extern "system" fn(
        Unknown,
        *const c_void,
        u32,
        u32,
        *const GUID,
        u32,
        u32,
        u32,
        *mut u8,
    ) -> HRESULT,
    get_closest_size: unsafe extern "system" fn(Unknown, *mut u32, *mut u32) -> HRESULT,
    get_closest_pixel_format: unsafe extern "system" fn(Unknown, *mut GUID) -> HRESULT,
    does_support_transform: unsafe extern "system" fn(Unknown, u32, *mut i32) -> HRESULT,
}

/// IWICBitmapFrameDecode: IWICBitmapSource plus slots 8..=10.
#[repr(C)]
struct FrameVtbl {
    source: SourceVtbl,
    get_metadata_query_reader: unsafe extern "system" fn(Unknown, *mut Unknown) -> HRESULT,
    get_color_contexts: usize,
    get_thumbnail: unsafe extern "system" fn(Unknown, *mut Unknown) -> HRESULT,
}

/// IWICMetadataQueryReader, slots 0..=5.
#[repr(C)]
struct QueryReaderVtbl {
    base: UnknownVtbl,
    get_container_format: usize,
    get_location: usize,
    get_metadata_by_name:
        unsafe extern "system" fn(Unknown, *const u16, *mut PropVariant) -> HRESULT,
}

/// PROPVARIANT: a type tag, three reserved words and a value that is as
/// wide as two pointers. Only the tag and a 16-bit value are read here.
#[repr(C)]
struct PropVariant {
    vt: u16,
    reserved: [u16; 3],
    value: [usize; 2],
}

#[link(name = "ole32", kind = "raw-dylib")]
unsafe extern "system" {
    fn PropVariantClear(value: *mut PropVariant) -> HRESULT;
}

/// IWICFormatConverter: IWICBitmapSource plus Initialize at slot 8.
#[repr(C)]
struct ConverterVtbl {
    source: SourceVtbl,
    initialize:
        unsafe extern "system" fn(Unknown, Unknown, *const GUID, i32, Unknown, f64, i32) -> HRESULT,
}

/// An owned COM pointer released on drop.
struct Com(Unknown);

impl Com {
    fn vtbl<T>(&self) -> &T {
        // SAFETY: every COM object begins with a pointer to its vtable; the
        // caller names the interface this pointer was obtained for.
        unsafe { &**(self.0 as *const *const T) }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { (self.vtbl::<UnknownVtbl>().release)(self.0) };
        }
    }
}

fn check(result: HRESULT) -> Result<(), Skip> {
    match result {
        0 => Ok(()),
        WINCODEC_ERR_COMPONENTNOTFOUND => Err(Skip::CodecUnavailable),
        _ => Err(Skip::Malformed),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    FullFrame,
    Analysis,
    EmbeddedThumbnail,
    ReducedJpeg((u32, u32)),
}

pub(crate) fn reduced_jpeg(bytes: &[u8], dimensions: (u32, u32)) -> Option<RgbImage> {
    let (width, height) = dimensions;
    // Keep twice the final long side for the area average: scaling directly
    // to the thumbnail loses fine texture used by selection.
    let target = normalize::fitted_dimensions(dimensions, 2 * normalize::THUMBNAIL_SIDE);
    let size = [8, 4, 2]
        .map(|divisor| (width.div_ceil(divisor), height.div_ceil(divisor)))
        .into_iter()
        .find(|&(w, h)| w >= target.0 && h >= target.1 && (w, h) != dimensions)?;
    decode_source(bytes, dimensions, Source::ReducedJpeg(size))
        .ok()
        .map(|frame| frame.pixels)
}

pub(crate) fn decode_source(
    bytes: &[u8],
    expected: (u32, u32),
    request: Source,
) -> Result<OsDecoded, Skip> {
    let length = u32::try_from(bytes.len()).map_err(|_| Skip::EncodedLimit)?;
    let _apartment = Apartment::enter()?;
    unsafe {
        let mut raw = null_mut();
        if CoCreateInstance(
            &CLSID_WIC_IMAGING_FACTORY,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IWIC_IMAGING_FACTORY,
            &mut raw,
        ) != 0
        {
            return Err(Skip::CodecUnavailable);
        }
        let factory = Com(raw);
        let mut raw = null_mut();
        check((factory.vtbl::<FactoryVtbl>().create_stream)(
            factory.0, &mut raw,
        ))?;
        let stream = Com(raw);
        check((stream.vtbl::<StreamVtbl>().initialize_from_memory)(
            stream.0,
            bytes.as_ptr(),
            length,
        ))?;
        let mut raw = null_mut();
        // WICDecodeMetadataCacheOnDemand = 0; no preferred vendor.
        check((factory.vtbl::<FactoryVtbl>().create_decoder_from_stream)(
            factory.0,
            stream.0,
            std::ptr::null(),
            0,
            &mut raw,
        ))?;
        let decoder = Com(raw);
        let mut frames = 0;
        check((decoder.vtbl::<DecoderVtbl>().get_frame_count)(
            decoder.0,
            &mut frames,
        ))?;
        if frames == 0 {
            return Err(Skip::Malformed);
        }
        let mut raw = null_mut();
        check((decoder.vtbl::<DecoderVtbl>().get_frame)(
            decoder.0, 0, &mut raw,
        ))?;
        let frame = Com(raw);
        let thumbnail;
        // The frame's metadata describes the frame, not its thumbnail.
        let reported_orientation = match request {
            Source::FullFrame | Source::Analysis => reported_orientation(&frame),
            Source::EmbeddedThumbnail | Source::ReducedJpeg(_) => None,
        };
        let source = if request == Source::EmbeddedThumbnail {
            let mut raw = null_mut();
            check((frame.vtbl::<FrameVtbl>().get_thumbnail)(frame.0, &mut raw))?;
            if raw.is_null() {
                return Err(Skip::Malformed);
            }
            thumbnail = Com(raw);
            &thumbnail
        } else {
            &frame
        };
        let (mut width, mut height) = (0, 0);
        check((source.vtbl::<SourceVtbl>().get_size)(
            source.0,
            &mut width,
            &mut height,
        ))?;
        if (width, height) != expected && (height, width) != expected {
            return Err(Skip::Malformed);
        }
        let frame_dimensions = (width, height);
        let pixel_count = u64::from(width) * u64::from(height);
        if pixel_count == 0 || pixel_count > crate::MAX_PIXELS {
            return Err(Skip::PixelLimit);
        }
        if let Source::ReducedJpeg(size) = request {
            if frame_dimensions != expected {
                return Err(Skip::Malformed);
            }
            return Ok(OsDecoded {
                pixels: reduced_rgb(&frame, size).ok_or(Skip::UnsupportedFormat)?,
                frame_dimensions,
                reported_orientation: None,
            });
        }
        let target = normalize::fitted_dimensions(frame_dimensions, normalize::THUMBNAIL_SIDE);
        if request == Source::Analysis
            && target != frame_dimensions
            && let Some(pixels) = reduced_rgb(&frame, target)
        {
            return Ok(OsDecoded {
                frame_dimensions,
                pixels,
                reported_orientation,
            });
        }
        let mut raw = null_mut();
        check((factory.vtbl::<FactoryVtbl>().create_format_converter)(
            factory.0, &mut raw,
        ))?;
        let converter = Com(raw);
        // WICBitmapDitherTypeNone = 0, WICBitmapPaletteTypeCustom = 0.
        check((converter.vtbl::<ConverterVtbl>().initialize)(
            converter.0,
            source.0,
            &GUID_WIC_PIXEL_FORMAT_24BPP_RGB,
            0,
            null_mut(),
            0.0,
            0,
        ))?;
        check((converter.vtbl::<SourceVtbl>().get_size)(
            converter.0,
            &mut width,
            &mut height,
        ))?;
        if (width, height) != frame_dimensions {
            return Err(Skip::Malformed);
        }
        let stride = width.checked_mul(3).ok_or(Skip::PixelLimit)?;
        let size = stride.checked_mul(height).ok_or(Skip::PixelLimit)?;
        let mut buffer = Vec::new();
        buffer
            .try_reserve_exact(size as usize)
            .map_err(|_| Skip::WorkerBudget)?;
        buffer.resize(size as usize, 0);
        check((converter.vtbl::<SourceVtbl>().copy_pixels)(
            converter.0,
            std::ptr::null(),
            stride,
            size,
            buffer.as_mut_ptr(),
        ))?;
        Ok(OsDecoded {
            frame_dimensions,
            pixels: RgbImage::from_raw(width, height, buffer).ok_or(Skip::Malformed)?,
            reported_orientation,
        })
    }
}

fn same_guid(left: &GUID, right: &GUID) -> bool {
    left.data1 == right.data1
        && left.data2 == right.data2
        && left.data3 == right.data3
        && left.data4 == right.data4
}

/// Ask the primary frame for an exact reduced size. WIC codecs
/// may decline the interface, dimensions, pixel format or copy independently.
/// In each case the caller can still read the full frame from the same decoder.
fn reduced_rgb(frame: &Com, target: (u32, u32)) -> Option<RgbImage> {
    unsafe {
        let mut raw = null_mut();
        check((frame.vtbl::<UnknownVtbl>().query_interface)(
            frame.0,
            &IID_IWIC_BITMAP_SOURCE_TRANSFORM,
            &mut raw,
        ))
        .ok()?;
        if raw.is_null() {
            return None;
        }
        let transform = Com(raw);
        let vtbl = transform.vtbl::<SourceTransformVtbl>();
        let (mut width, mut height) = target;
        check((vtbl.get_closest_size)(
            transform.0,
            &mut width,
            &mut height,
        ))
        .ok()?;
        if (width, height) != target {
            return None;
        }
        let mut supported = 0;
        check((vtbl.does_support_transform)(
            transform.0,
            0,
            &mut supported,
        ))
        .ok()?;
        if supported == 0 {
            return None;
        }
        let mut format = GUID_WIC_PIXEL_FORMAT_24BPP_RGB;
        check((vtbl.get_closest_pixel_format)(transform.0, &mut format)).ok()?;
        let bgr24 = same_guid(&format, &GUID_WIC_PIXEL_FORMAT_24BPP_BGR);
        let channels = if bgr24 || same_guid(&format, &GUID_WIC_PIXEL_FORMAT_24BPP_RGB) {
            3
        } else if same_guid(&format, &GUID_WIC_PIXEL_FORMAT_32BPP_BGR) {
            4
        } else {
            return None;
        };
        let stride = width.checked_mul(channels)?;
        let size = stride.checked_mul(height)?;
        let mut buffer = vec![0; size as usize];
        check((vtbl.copy_pixels)(
            transform.0,
            std::ptr::null(),
            width,
            height,
            &format,
            0,
            stride,
            size,
            buffer.as_mut_ptr(),
        ))
        .ok()?;
        if channels == 4 {
            let rgb = buffer
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|&[b, g, r, _]| [r, g, b])
                .collect();
            RgbImage::from_raw(width, height, rgb)
        } else {
            if bgr24 {
                for pixel in buffer.as_chunks_mut::<3>().0 {
                    pixel.swap(0, 2);
                }
            }
            RgbImage::from_raw(width, height, buffer)
        }
    }
}

/// The frame's `System.Photo.Orientation` (1..=8), if the codec reports one.
unsafe fn reported_orientation(frame: &Com) -> Option<u8> {
    unsafe {
        let mut raw = null_mut();
        if (frame.vtbl::<FrameVtbl>().get_metadata_query_reader)(frame.0, &mut raw) != 0
            || raw.is_null()
        {
            return None;
        }
        let reader = Com(raw);
        let name: Vec<u16> = "System.Photo.Orientation"
            .encode_utf16()
            .chain([0])
            .collect();
        let mut value = PropVariant {
            vt: 0,
            reserved: [0; 3],
            value: [0; 2],
        };
        if (reader.vtbl::<QueryReaderVtbl>().get_metadata_by_name)(
            reader.0,
            name.as_ptr(),
            &mut value,
        ) != 0
        {
            return None;
        }
        let orientation = (value.vt == VT_UI2).then(|| value.value[0] as u16);
        PropVariantClear(&mut value);
        orientation
            .filter(|orientation| (1..=8).contains(orientation))
            .map(|orientation| orientation as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn jpeg_uses_native_dct_scale_and_preserves_rgb_order() {
        let original = RgbImage::from_pixel(2051, 1203, image::Rgb([217, 43, 16]));
        let mut encoded = Cursor::new(Vec::new());
        original
            .write_to(&mut encoded, image::ImageFormat::Jpeg)
            .unwrap();
        let reduced = reduced_jpeg(encoded.get_ref(), original.dimensions()).unwrap();
        assert_eq!(reduced.dimensions(), (513, 301));
        let [r, g, b] = reduced.get_pixel(100, 50).0;
        assert!(r.abs_diff(217) < 4 && g.abs_diff(43) < 4 && b.abs_diff(16) < 4);
    }

    #[test]
    fn analysis_falls_back_to_full_pixels_when_the_codec_cannot_downscale() {
        // Windows' PNG decoder has no native downscaling. Exercise the same
        // WIC frame/format converter fallback used by older HEIF codecs.
        let original = RgbImage::from_fn(720, 120, |x, y| image::Rgb([x as u8, y as u8, 173]));
        let mut encoded = Cursor::new(Vec::new());
        original
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        let frame =
            decode_source(encoded.get_ref(), original.dimensions(), Source::Analysis).unwrap();
        assert_eq!(frame.frame_dimensions, original.dimensions());
        assert_eq!(frame.pixels, original);
        assert!(matches!(
            decode_source(encoded.get_ref(), (360, 60), Source::Analysis),
            Err(Skip::Malformed)
        ));
    }
}
