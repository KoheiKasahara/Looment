//! One representative video frame through Windows Media Foundation.
//!
//! The source reader opens the worker's private copy of the clip (never the
//! user's file), converts one frame to RGB32 with the built-in video
//! processor and returns it as packed RGB8. Media Foundation functions are
//! linked by name (windows-sys has no Media Foundation bindings) and its COM
//! interfaces are declared here with only the vtable slots that are called.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows_sys::core::{GUID, HRESULT};

use crate::Skip;

#[link(name = "mfplat.dll", kind = "raw-dylib", modifiers = "+verbatim")]
unsafe extern "system" {
    fn MFStartup(version: u32, flags: u32) -> HRESULT;
    fn MFShutdown() -> HRESULT;
    fn MFCreateAttributes(attributes: *mut Unknown, initial: u32) -> HRESULT;
    fn MFCreateMediaType(media_type: *mut Unknown) -> HRESULT;
}

#[link(name = "mfreadwrite.dll", kind = "raw-dylib", modifiers = "+verbatim")]
unsafe extern "system" {
    fn MFCreateSourceReaderFromURL(
        url: *const u16,
        attributes: Unknown,
        reader: *mut Unknown,
    ) -> HRESULT;
}

const MF_VERSION: u32 = 0x0002_0070;
const MFSTARTUP_LITE: u32 = 1;
const FIRST_VIDEO_STREAM: u32 = 0xFFFF_FFFC;
const ALL_STREAMS: u32 = 0xFFFF_FFFE;
const END_OF_STREAM: u32 = 0x2;
const RPC_E_CHANGED_MODE: HRESULT = 0x80010106_u32 as HRESULT;
/// The required codec (for example HEVC) is not installed.
const MF_E_TOPO_CODEC_NOT_FOUND: HRESULT = 0xC00D5212_u32 as HRESULT;
const MF_E_INVALIDMEDIATYPE: HRESULT = 0xC00D36B4_u32 as HRESULT;

const MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING: GUID =
    GUID::from_u128(0xfb394f3d_ccf1_42ee_bbb3_f9b845d5681d);
const MF_MT_MAJOR_TYPE: GUID = GUID::from_u128(0x48eba18e_f8c9_4687_bf11_0a74c9f96a8f);
const MF_MT_SUBTYPE: GUID = GUID::from_u128(0xf7e34c9a_42e8_4714_b74b_cb29d72c35e5);
const MF_MT_FRAME_SIZE: GUID = GUID::from_u128(0x1652c33d_d6b2_4012_b834_72030849a37d);
const MF_MT_DEFAULT_STRIDE: GUID = GUID::from_u128(0x644b4e48_1e02_4516_b0eb_c01ca9d49ac6);
const MF_MEDIA_TYPE_VIDEO: GUID = GUID::from_u128(0x73646976_0000_0010_8000_00aa00389b71);
const MF_VIDEO_FORMAT_RGB32: GUID = GUID::from_u128(0x00000016_0000_0010_8000_00aa00389b71);
const GUID_NULL: GUID = GUID::from_u128(0);

type Unknown = *mut c_void;

#[repr(C)]
struct UnknownVtbl {
    query_interface: unsafe extern "system" fn(Unknown, *const GUID, *mut Unknown) -> HRESULT,
    add_ref: unsafe extern "system" fn(Unknown) -> u32,
    release: unsafe extern "system" fn(Unknown) -> u32,
}

/// IMFAttributes, slots 0..=24 (IMFMediaType and IMFSample derive from it).
#[repr(C)]
struct AttributesVtbl {
    base: UnknownVtbl,
    get_item: usize,
    get_item_type: usize,
    compare_item: usize,
    compare: usize,
    get_uint32: unsafe extern "system" fn(Unknown, *const GUID, *mut u32) -> HRESULT,
    get_uint64: unsafe extern "system" fn(Unknown, *const GUID, *mut u64) -> HRESULT,
    get_double: usize,
    get_guid: usize,
    get_string_length: usize,
    get_string: usize,
    get_allocated_string: usize,
    get_blob_size: usize,
    get_blob: usize,
    get_allocated_blob: usize,
    get_unknown: usize,
    set_item: usize,
    delete_item: usize,
    delete_all_items: usize,
    set_uint32: unsafe extern "system" fn(Unknown, *const GUID, u32) -> HRESULT,
    set_uint64: usize,
    set_double: usize,
    set_guid: unsafe extern "system" fn(Unknown, *const GUID, *const GUID) -> HRESULT,
}

/// IMFSample: IMFAttributes (33 slots) then the sample methods.
#[repr(C)]
struct SampleVtbl {
    attributes: AttributesVtbl,
    set_string: usize,
    set_blob: usize,
    set_unknown: usize,
    lock_store: usize,
    unlock_store: usize,
    get_count: usize,
    get_item_by_index: usize,
    copy_all_items: usize,
    get_sample_flags: usize,
    set_sample_flags: usize,
    get_sample_time: usize,
    set_sample_time: usize,
    get_sample_duration: usize,
    set_sample_duration: usize,
    get_buffer_count: usize,
    get_buffer_by_index: usize,
    convert_to_contiguous_buffer: unsafe extern "system" fn(Unknown, *mut Unknown) -> HRESULT,
}

/// IMFMediaBuffer, slots 0..=5.
#[repr(C)]
struct BufferVtbl {
    base: UnknownVtbl,
    lock: unsafe extern "system" fn(Unknown, *mut *mut u8, *mut u32, *mut u32) -> HRESULT,
    unlock: unsafe extern "system" fn(Unknown) -> HRESULT,
    get_current_length: unsafe extern "system" fn(Unknown, *mut u32) -> HRESULT,
}

/// IMFSourceReader, slots 0..=9.
#[repr(C)]
struct ReaderVtbl {
    base: UnknownVtbl,
    get_stream_selection: usize,
    set_stream_selection: unsafe extern "system" fn(Unknown, u32, i32) -> HRESULT,
    get_native_media_type: usize,
    get_current_media_type: unsafe extern "system" fn(Unknown, u32, *mut Unknown) -> HRESULT,
    set_current_media_type: unsafe extern "system" fn(Unknown, u32, *mut u32, Unknown) -> HRESULT,
    set_current_position:
        unsafe extern "system" fn(Unknown, *const GUID, *const PropVariant) -> HRESULT,
    read_sample: unsafe extern "system" fn(
        Unknown,
        u32,
        u32,
        *mut u32,
        *mut u32,
        *mut i64,
        *mut Unknown,
    ) -> HRESULT,
}

/// PROPVARIANT holding a VT_I8 (24 bytes on x64).
#[repr(C)]
struct PropVariant {
    vt: u16,
    reserved: [u16; 3],
    value: i64,
    padding: i64,
}

struct Com(Unknown);

impl Com {
    fn vtbl<T>(&self) -> &T {
        // SAFETY: a COM object starts with a pointer to its vtable; callers
        // only name the interface this pointer was obtained for.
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

struct Session;

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { MFShutdown() };
    }
}

fn check(result: HRESULT) -> Result<(), Skip> {
    match result {
        0 => Ok(()),
        MF_E_TOPO_CODEC_NOT_FOUND | MF_E_INVALIDMEDIATYPE => Err(Skip::CodecUnavailable),
        _ => Err(Skip::Malformed),
    }
}

/// Decode the frame at (or just after) `position_100ns` of the clip at
/// `path`. Returns its stored (unrotated) size and packed RGB8 pixels.
pub(crate) fn decode_frame(path: &Path, position_100ns: i64) -> Result<(u32, u32, Vec<u8>), Skip> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let init = CoInitializeEx(null_mut(), COINIT_MULTITHREADED as u32);
        if init < 0 && init != RPC_E_CHANGED_MODE {
            return Err(Skip::CodecUnavailable);
        }
        if MFStartup(MF_VERSION, MFSTARTUP_LITE) != 0 {
            return Err(Skip::CodecUnavailable);
        }
        let _session = Session;

        let mut raw = null_mut();
        check(MFCreateAttributes(&mut raw, 1))?;
        let attributes = Com(raw);
        check((attributes.vtbl::<AttributesVtbl>().set_uint32)(
            attributes.0,
            &MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
            1,
        ))?;
        let mut raw = null_mut();
        check(MFCreateSourceReaderFromURL(
            wide.as_ptr(),
            attributes.0,
            &mut raw,
        ))?;
        let reader = Com(raw);
        let calls = reader.vtbl::<ReaderVtbl>();
        check((calls.set_stream_selection)(reader.0, ALL_STREAMS, 0))?;
        check((calls.set_stream_selection)(
            reader.0,
            FIRST_VIDEO_STREAM,
            1,
        ))?;

        let mut raw = null_mut();
        check(MFCreateMediaType(&mut raw))?;
        let wanted = Com(raw);
        let set_guid = wanted.vtbl::<AttributesVtbl>().set_guid;
        check(set_guid(wanted.0, &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_VIDEO))?;
        check(set_guid(wanted.0, &MF_MT_SUBTYPE, &MF_VIDEO_FORMAT_RGB32))?;
        check((calls.set_current_media_type)(
            reader.0,
            FIRST_VIDEO_STREAM,
            null_mut(),
            wanted.0,
        ))?;

        let mut raw = null_mut();
        check((calls.get_current_media_type)(
            reader.0,
            FIRST_VIDEO_STREAM,
            &mut raw,
        ))?;
        let current = Com(raw);
        let mut size = 0_u64;
        check((current.vtbl::<AttributesVtbl>().get_uint64)(
            current.0,
            &MF_MT_FRAME_SIZE,
            &mut size,
        ))?;
        let (width, height) = ((size >> 32) as u32, size as u32);
        let pixels = u64::from(width) * u64::from(height);
        if pixels == 0 || pixels > crate::MAX_PIXELS {
            return Err(Skip::PixelLimit);
        }
        let mut stride_raw = 0_u32;
        let stride = if (current.vtbl::<AttributesVtbl>().get_uint32)(
            current.0,
            &MF_MT_DEFAULT_STRIDE,
            &mut stride_raw,
        ) == 0
        {
            stride_raw as i32
        } else {
            (width * 4) as i32
        };
        if stride.unsigned_abs() < width * 4 {
            return Err(Skip::Malformed);
        }

        if position_100ns > 0 {
            let position = PropVariant {
                vt: 20, // VT_I8
                reserved: [0; 3],
                value: position_100ns,
                padding: 0,
            };
            // A failed seek still lets the first frame stand in.
            let _ = (calls.set_current_position)(reader.0, &GUID_NULL, &position);
        }

        for _ in 0..240 {
            let (mut index, mut flags, mut time) = (0, 0, 0);
            let mut raw = null_mut();
            check((calls.read_sample)(
                reader.0,
                FIRST_VIDEO_STREAM,
                0,
                &mut index,
                &mut flags,
                &mut time,
                &mut raw,
            ))?;
            if flags & END_OF_STREAM != 0 && raw.is_null() {
                return Err(Skip::Malformed);
            }
            if raw.is_null() {
                continue;
            }
            let sample = Com(raw);
            let mut raw = null_mut();
            check((sample.vtbl::<SampleVtbl>().convert_to_contiguous_buffer)(
                sample.0, &mut raw,
            ))?;
            let buffer = Com(raw);
            let buffer_calls = buffer.vtbl::<BufferVtbl>();
            let (mut data, mut max, mut length) = (null_mut(), 0, 0);
            check((buffer_calls.lock)(
                buffer.0,
                &mut data,
                &mut max,
                &mut length,
            ))?;
            let needed =
                stride.unsigned_abs() as usize * (height as usize - 1) + width as usize * 4;
            let result = if data.is_null() || (length as usize) < needed {
                Err(Skip::Malformed)
            } else {
                let source = std::slice::from_raw_parts(data, length as usize);
                let mut rgb = vec![0_u8; pixels as usize * 3];
                for y in 0..height as usize {
                    // A negative stride means the rows are stored bottom-up.
                    let row = if stride < 0 {
                        (height as usize - 1 - y) * stride.unsigned_abs() as usize
                    } else {
                        y * stride as usize
                    };
                    let line = &source[row..row + width as usize * 4];
                    for (x, bgra) in line.as_chunks::<4>().0.iter().enumerate() {
                        let out = (y * width as usize + x) * 3;
                        rgb[out] = bgra[2];
                        rgb[out + 1] = bgra[1];
                        rgb[out + 2] = bgra[0];
                    }
                }
                Ok((width, height, rgb))
            };
            (buffer_calls.unlock)(buffer.0);
            return result;
        }
        Err(Skip::Malformed)
    }
}
