use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;

use crate::{Color, Format, MAX_PIXELS, MIB, Skip};

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_METADATA: u64 = MIB;
const MAX_EXIF: u64 = 256 * 1024;
const MAX_RECORDS: usize = 8192;

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Header {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    pub color: Color,
    pub exif: Option<Range<usize>>,
    pub jpeg_entropy: Option<usize>,
    pub jpeg_coefficients: u64,
    pub jpeg_icc: bool,
    pub jpeg_mpf: bool,
    /// Container details of a HEIF (HEIC) image.
    pub heif: Option<crate::heif::HeifInfo>,
}

pub(crate) fn probe(input: &mut (impl Read + Seek), size: u64) -> Result<Header, Skip> {
    seek(input, 0)?;
    let magic: [u8; 8] = read(input)?;
    if &magic == PNG_MAGIC {
        png(input, size)
    } else if magic.starts_with(b"\xff\xd8") {
        seek(input, 2)?;
        jpeg(input, size)
    } else if &magic[4..8] == b"ftyp" {
        heif(input, size)
    } else {
        Err(Skip::UnsupportedFormat)
    }
}

/// HEIF keeps its metadata in boxes that may follow the image data, so the
/// whole (size-limited) file is read once here.
fn heif(input: &mut (impl Read + Seek), size: u64) -> Result<Header, Skip> {
    seek(input, 0)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size as usize)
        .map_err(|_| Skip::WorkerBudget)?;
    bytes.resize(size as usize, 0);
    input.read_exact(&mut bytes).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            Skip::Malformed
        } else {
            Skip::ReadFailed
        }
    })?;
    if !crate::heif::sniff(&bytes) {
        return Err(Skip::UnsupportedFormat);
    }
    let info = crate::heif::parse(&bytes)?;
    dimensions(info.width, info.height)?;
    if info
        .exif
        .as_ref()
        .is_some_and(|range| range.len() as u64 > MAX_EXIF)
    {
        return Err(Skip::MetadataLimit);
    }
    Ok(Header {
        format: Format::Heic,
        width: info.width,
        height: info.height,
        color: if info.color == crate::heif::HeifColor::Unspecified {
            Color::AssumedSrgb
        } else {
            Color::TaggedSrgb
        },
        exif: info.exif.clone(),
        jpeg_entropy: None,
        jpeg_coefficients: 0,
        jpeg_icc: false,
        jpeg_mpf: false,
        heif: Some(info),
    })
}

fn dimensions(width: u32, height: u32) -> Result<(), Skip> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 {
        return Err(Skip::Malformed);
    }
    if pixels > MAX_PIXELS {
        return Err(Skip::PixelLimit);
    }
    Ok(())
}

fn read<const N: usize>(input: &mut impl Read) -> Result<[u8; N], Skip> {
    let mut bytes = [0; N];
    input.read_exact(&mut bytes).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            Skip::Malformed
        } else {
            Skip::ReadFailed
        }
    })?;
    Ok(bytes)
}

fn seek(input: &mut impl Seek, position: u64) -> Result<(), Skip> {
    input
        .seek(SeekFrom::Start(position))
        .map_err(|_| Skip::ReadFailed)?;
    Ok(())
}

fn span(start: u64, length: u64) -> Range<usize> {
    // The encoded file limit fits in usize on the target.
    start as usize..(start + length) as usize
}

fn count_metadata(total: &mut u64, length: u64) -> Result<(), Skip> {
    *total += length;
    if *total > MAX_METADATA {
        return Err(Skip::MetadataLimit);
    }
    Ok(())
}

fn set_exif(exif: &mut Option<Range<usize>>, start: u64, length: u64) -> Result<(), Skip> {
    if exif.is_some() {
        return Err(Skip::Malformed);
    }
    if length > MAX_EXIF {
        return Err(Skip::MetadataLimit);
    }
    *exif = Some(span(start, length));
    Ok(())
}

fn png(input: &mut (impl Read + Seek), size: u64) -> Result<Header, Skip> {
    if read::<8>(input)? != *b"\0\0\0\x0dIHDR" {
        return Err(Skip::Malformed);
    }
    let width = u32::from_be_bytes(read(input)?);
    let height = u32::from_be_bytes(read(input)?);
    dimensions(width, height)?;
    let [bit_depth, color_type, compression, filter, interlace] = read(input)?;
    if bit_depth == 16 {
        return Err(Skip::UnsupportedBitDepth);
    }
    let valid_depth = match color_type {
        0 | 3 => matches!(bit_depth, 1 | 2 | 4 | 8),
        2 | 4 | 6 => bit_depth == 8,
        _ => false,
    };
    if !valid_depth || compression != 0 || filter != 0 || interlace > 1 {
        return Err(Skip::Malformed);
    }

    let mut position = 33;
    let mut metadata = 0;
    let mut exif = None;
    let mut explicit_srgb = false;
    let mut legacy_color_matches = true;
    let mut seen_idat = false;
    let mut palette_entries = None;
    for _ in 0..MAX_RECORDS {
        seek(input, position)?;
        let length = u64::from(u32::from_be_bytes(read(input)?));
        let kind = read::<4>(input)?;
        let start = position + 8;
        let end = start + length + 4;
        if end > size {
            return Err(Skip::Malformed);
        }
        position = end;
        match &kind {
            b"IDAT" => {
                if color_type == 3 && palette_entries.is_none() {
                    return Err(Skip::Malformed);
                }
                seen_idat = true;
                continue;
            }
            b"IEND" if length == 0 && seen_idat && end == size => {
                if !explicit_srgb && !legacy_color_matches {
                    return Err(Skip::UnsupportedColor);
                }
                return Ok(Header {
                    format: Format::Png,
                    width,
                    height,
                    color: if explicit_srgb {
                        Color::TaggedSrgb
                    } else {
                        Color::AssumedSrgb
                    },
                    exif,
                    jpeg_entropy: None,
                    jpeg_coefficients: 0,
                    jpeg_icc: false,
                    heif: None,
                    jpeg_mpf: false,
                });
            }
            b"IHDR" | b"IEND" => return Err(Skip::Malformed),
            b"PLTE" => {
                // Validate the shape before png 0.18.1 examines the palette.
                if seen_idat
                    || palette_entries.is_some()
                    || matches!(color_type, 0 | 4)
                    || length == 0
                    || length > 768
                    || length % 3 != 0
                    || (color_type == 3 && length / 3 > 1_u64 << bit_depth)
                {
                    return Err(Skip::Malformed);
                }
                palette_entries = Some(length / 3);
            }
            b"tRNS" => {
                let valid = match color_type {
                    0 => length == 2,
                    2 => length == 6,
                    3 => palette_entries.is_some_and(|count| (1..=count).contains(&length)),
                    _ => false,
                };
                if seen_idat || !valid {
                    return Err(Skip::Malformed);
                }
            }
            b"iCCP" | b"mDCv" | b"cLLi" => return Err(Skip::UnsupportedColor),
            b"acTL" | b"fcTL" | b"fdAT" => return Err(Skip::UnsupportedFormat),
            b"eXIf" => set_exif(&mut exif, start, length)?,
            b"sRGB" if !seen_idat && length == 1 && read::<1>(input)?[0] <= 3 => {
                explicit_srgb = true;
            }
            b"cICP" if !seen_idat && length == 4 && read::<4>(input)? == [1, 13, 0, 1] => {
                explicit_srgb = true;
            }
            b"cICP" | b"sRGB" => return Err(Skip::UnsupportedColor),
            b"gAMA" if !seen_idat && length == 4 => {
                legacy_color_matches &= u32::from_be_bytes(read(input)?) == 45_455;
            }
            b"cHRM" if !seen_idat && length == 32 => {
                let srgb_xy = [
                    31_270, 32_900, 64_000, 33_000, 30_000, 60_000, 15_000, 6_000,
                ];
                for coordinate in srgb_xy {
                    legacy_color_matches &= u32::from_be_bytes(read(input)?) == coordinate;
                }
            }
            b"gAMA" | b"cHRM" => return Err(Skip::UnsupportedColor),
            _ => {}
        }
        count_metadata(&mut metadata, length)?;
    }
    Err(Skip::MetadataLimit)
}

#[derive(Debug)]
struct JpegFrame {
    width: u32,
    height: u32,
    components: u8,
    coefficients: u64,
    progressive: bool,
}

fn jpeg_marker(input: &mut impl Read, mut position: u64) -> Result<(u8, u64), Skip> {
    if read::<1>(input)?[0] != 0xff {
        return Err(Skip::Malformed);
    }
    // Capped marker fill so a claimed header cannot scan arbitrary compressed bytes.
    for _ in 0..256 {
        position += 1;
        let [marker] = read(input)?;
        if marker != 0xff {
            return Ok((marker, position + 1));
        }
    }
    Err(Skip::Malformed)
}

fn jpeg(input: &mut (impl Read + Seek), size: u64) -> Result<Header, Skip> {
    let mut position = 2;
    let mut metadata = 0;
    let mut exif = None;
    let mut frame = None;
    let mut icc = false;
    let mut mpf = false;
    for _ in 0..MAX_RECORDS {
        seek(input, position)?;
        let (marker, after_marker) = jpeg_marker(input, position)?;
        if matches!(marker, 0x00 | 0x01 | 0xd0..=0xd9) {
            return Err(Skip::Malformed);
        }
        let length = u64::from(u16::from_be_bytes(read(input)?));
        let end = after_marker + length;
        if length < 2 || end > size {
            return Err(Skip::Malformed);
        }
        let payload = length - 2;
        let start = after_marker + 2;
        position = end;
        match marker {
            0xc0..=0xc2 if frame.is_none() => {
                frame = Some(jpeg_frame(input, payload, marker == 0xc2)?);
            }
            0xc0..=0xc3 | 0xc5..=0xcb | 0xcd..=0xcf => {
                return Err(Skip::UnsupportedFormat);
            }
            0xe1 if payload >= 6 && read::<6>(input)? == *b"Exif\0\0" => {
                set_exif(&mut exif, start + 6, payload - 6)?;
            }
            0xe2 if payload >= 4 => {
                let prefix = read::<4>(input)?;
                if prefix == *b"MPF\0" {
                    mpf = true;
                } else if prefix == *b"ICC_" && payload >= 12 && read::<8>(input)? == *b"PROFILE\0"
                {
                    icc = true;
                }
            }
            0xda => {
                let frame = frame.ok_or(Skip::Malformed)?;
                let [scan_components] = read(input)?;
                if scan_components == 0
                    || scan_components > frame.components
                    || payload != 4 + 2 * u64::from(scan_components)
                {
                    return Err(Skip::Malformed);
                }
                let full_coefficients = frame.progressive || scan_components != frame.components;
                return Ok(Header {
                    format: Format::Jpeg,
                    width: frame.width,
                    height: frame.height,
                    color: Color::AssumedSrgb,
                    exif,
                    jpeg_entropy: Some(end as usize),
                    jpeg_coefficients: if full_coefficients {
                        frame.coefficients
                    } else {
                        0
                    },
                    jpeg_icc: icc,
                    jpeg_mpf: mpf,
                    heif: None,
                });
            }
            _ => {}
        }
        count_metadata(&mut metadata, length)?;
    }
    Err(Skip::MetadataLimit)
}

fn jpeg_frame(input: &mut impl Read, payload: u64, progressive: bool) -> Result<JpegFrame, Skip> {
    if payload < 6 {
        return Err(Skip::Malformed);
    }
    let [depth] = read(input)?;
    let height = u32::from(u16::from_be_bytes(read(input)?));
    let width = u32::from(u16::from_be_bytes(read(input)?));
    dimensions(width, height)?;
    if depth != 8 {
        return Err(Skip::UnsupportedBitDepth);
    }
    let [components] = read(input)?;
    if !matches!(components, 1 | 3) {
        return Err(Skip::UnsupportedColor);
    }
    if payload != 6 + 3 * u64::from(components) {
        return Err(Skip::Malformed);
    }
    let mut max_h = 1;
    let mut max_v = 1;
    let mut blocks_per_mcu = 0;
    for component in 0..components {
        let [_, sampling, _] = read(input)?;
        let (h, v) = (u64::from(sampling >> 4), u64::from(sampling & 15));
        if !(1..=2).contains(&h)
            || !(1..=2).contains(&v)
            || ((component != 0 || components == 1) && (h, v) != (1, 1))
        {
            return Err(Skip::UnsupportedFormat);
        }
        max_h = max_h.max(h);
        max_v = max_v.max(v);
        blocks_per_mcu += h * v;
    }
    // Bound the padded i16 coefficient planes used by progressive and multi-scan JPEGs.
    let coefficients = u64::from(width).div_ceil(8 * max_h)
        * u64::from(height).div_ceil(8 * max_v)
        * blocks_per_mcu
        * 64
        * 2;
    Ok(JpegFrame {
        width,
        height,
        components,
        coefficients,
        progressive,
    })
}

pub(crate) fn jpeg_end(mut bytes: &[u8], allow_auxiliary_data: bool) -> Result<usize, Skip> {
    let length = bytes.len();
    // Byte stuffing and restart markers are part of entropy data. Segment payloads must
    // be skipped as units so their contents cannot be mistaken for markers.
    for _ in 0..MAX_RECORDS {
        loop {
            let offset = bytes
                .iter()
                .position(|byte| *byte == 0xff)
                .ok_or(Skip::Malformed)?;
            bytes = &bytes[offset + 1..];
            let marker = bytes
                .iter()
                .position(|byte| *byte != 0xff)
                .ok_or(Skip::Malformed)?;
            let (marker, remaining) = bytes[marker..].split_first().ok_or(Skip::Malformed)?;
            bytes = remaining;
            match marker {
                0x00 | 0xd0..=0xd7 => continue,
                0xd9 if bytes.is_empty() || allow_auxiliary_data => return Ok(length - bytes.len()),
                0xc4 | 0xda | 0xdb | 0xdd => {
                    let length = match bytes {
                        [high, low, ..] => usize::from(u16::from_be_bytes([*high, *low])),
                        _ => return Err(Skip::Malformed),
                    };
                    if length < 2 {
                        return Err(Skip::Malformed);
                    }
                    bytes = bytes.get(length..).ok_or(Skip::Malformed)?;
                    break;
                }
                0xe0..=0xef | 0xfe => return Err(Skip::UnsupportedFormat),
                _ => return Err(Skip::Malformed),
            }
        }
    }
    Err(Skip::MetadataLimit)
}
