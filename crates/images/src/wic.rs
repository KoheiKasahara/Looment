//! HEIF pixel decoding through the Windows Imaging Component (WIC).
//!
//! Windows decodes HEIC with the "HEIF Image Extensions" and "HEVC Video
//! Extensions" from the Microsoft Store. The bytes are decoded from memory, so
//! WIC never opens the user's file itself, and nothing is cached on disk.
//! The COM interfaces are declared here by hand (windows-sys has none); only
//! the methods used are called, through their documented vtable slots.

use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows_sys::core::{GUID, HRESULT};

use crate::{OsDecoded, Skip, com::Apartment};

const CLSID_WIC_IMAGING_FACTORY: GUID = GUID::from_u128(0xcacaf262_9370_4615_a13b_9f5539da4c0a);
const IID_IWIC_IMAGING_FACTORY: GUID = GUID::from_u128(0xec5ec8a9_c395_4314_9c77_54d7a935ff70);
const GUID_WIC_PIXEL_FORMAT_24BPP_RGB: GUID =
    GUID::from_u128(0x6fddc324_4e03_4bfe_b185_3d77768dc90d);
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

/// Decode the first frame of an in-memory HEIF file to packed RGB8, with
/// the orientation the codec reports for those pixels. The Windows HEIF
/// codec applies the file's `irot`/`imir` itself and then reports 1.
pub(crate) fn decode_rgb(bytes: &[u8]) -> Result<OsDecoded, Skip> {
    decode_source(bytes, None)
}

/// Ask for the small image belonging to this frame. A codec without this
/// facility may decline; never substitute a decode of the main frame here.
pub(crate) fn decode_thumbnail(bytes: &[u8], dimensions: (u32, u32)) -> Result<OsDecoded, Skip> {
    decode_source(bytes, Some(dimensions))
}

fn decode_source(
    bytes: &[u8],
    thumbnail_dimensions: Option<(u32, u32)>,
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
        let reported_orientation = match thumbnail_dimensions {
            None => reported_orientation(&frame),
            Some(_) => None,
        };
        let source = if let Some(expected) = thumbnail_dimensions {
            let mut raw = null_mut();
            check((frame.vtbl::<FrameVtbl>().get_thumbnail)(frame.0, &mut raw))?;
            if raw.is_null() {
                return Err(Skip::Malformed);
            }
            thumbnail = Com(raw);
            let (mut width, mut height) = (0, 0);
            check((thumbnail.vtbl::<SourceVtbl>().get_size)(
                thumbnail.0,
                &mut width,
                &mut height,
            ))?;
            if (width, height) != expected && (height, width) != expected {
                return Err(Skip::Malformed);
            }
            &thumbnail
        } else {
            &frame
        };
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
        let (mut width, mut height) = (0, 0);
        check((converter.vtbl::<SourceVtbl>().get_size)(
            converter.0,
            &mut width,
            &mut height,
        ))?;
        let pixels = u64::from(width) * u64::from(height);
        if pixels == 0 || pixels > crate::MAX_PIXELS {
            return Err(Skip::PixelLimit);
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
            width,
            height,
            rgb: buffer,
            reported_orientation,
        })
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
