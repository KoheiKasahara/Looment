//! Bounded MP4/MOV (ISO base media and QuickTime) metadata: the first video
//! track's size and rotation, the length, the codec, and when it was filmed.
//! Frames are decoded by the operating system (see `mf`), never here.

use std::io::{Read, Seek, SeekFrom};

use crate::Skip;

const MAX_BOXES: usize = 20_000;
const MAX_DEPTH: usize = 8;
/// Boxes whose contents are read into memory (never `mdat`).
const MAX_READ: u64 = 4 << 20;
/// Seconds between 1904-01-01 (QuickTime epoch) and 1970-01-01.
const QUICKTIME_EPOCH_OFFSET: i64 = 2_082_844_800;

/// When the clip was filmed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Filmed {
    /// Local wall time with its UTC offset in minutes (Apple's
    /// `com.apple.quicktime.creationdate`).
    Local {
        year: u16,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
        offset_minutes: i16,
    },
    /// Seconds since 1970-01-01 UTC from the movie header.
    Utc(i64),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VideoInfo {
    /// Major brand, such as `isom`, `mp42` or `qt  `.
    pub brand: [u8; 4],
    pub duration_ms: u64,
    /// Coded size of the first video track.
    pub width: u32,
    pub height: u32,
    /// Clockwise display rotation in quarter turns, from the track matrix.
    pub rotation: u8,
    pub codec: [u8; 4],
    pub filmed: Option<Filmed>,
}

impl VideoInfo {
    /// The equivalent Exif orientation for the display rotation.
    pub(crate) fn orientation(&self) -> u8 {
        match self.rotation % 4 {
            1 => 6,
            2 => 3,
            3 => 8,
            _ => 1,
        }
    }

    #[cfg(test)]
    pub(crate) fn displayed(&self) -> (u32, u32) {
        if self.rotation % 2 == 1 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}

/// The file name extension Windows expects for these leading bytes: QuickTime
/// files as `mov`, other ISO base media files as `mp4`.
pub fn extension(head: &[u8]) -> Option<&'static str> {
    if !sniff(head) {
        return None;
    }
    Some(
        if &head[4..8] != b"ftyp" || head.get(8..12) == Some(b"qt  ") {
            "mov"
        } else {
            "mp4"
        },
    )
}

/// Whether the leading bytes are an ISO base media / QuickTime file.
pub(crate) fn sniff(head: &[u8]) -> bool {
    head.len() >= 12
        && (&head[4..8] == b"ftyp"
            || matches!(&head[4..8], b"moov" | b"mdat" | b"wide" | b"free" | b"skip"))
}

struct Header {
    kind: [u8; 4],
    /// File offset of the body.
    body: u64,
    /// Length of the body.
    length: u64,
}

fn read_exact(input: &mut (impl Read + Seek), at: u64, length: usize) -> Result<Vec<u8>, Skip> {
    input
        .seek(SeekFrom::Start(at))
        .map_err(|_| Skip::ReadFailed)?;
    let mut bytes = vec![0; length];
    input.read_exact(&mut bytes).map_err(|_| Skip::Malformed)?;
    Ok(bytes)
}

/// The boxes directly inside `start..end` of the file.
fn children(
    input: &mut (impl Read + Seek),
    start: u64,
    end: u64,
    budget: &mut usize,
) -> Result<Vec<Header>, Skip> {
    let mut boxes = Vec::new();
    let mut at = start;
    while at + 8 <= end {
        *budget = budget.checked_sub(1).ok_or(Skip::MetadataLimit)?;
        let head = read_exact(input, at, 8)?;
        let mut size = u64::from(u32::from_be_bytes(head[0..4].try_into().unwrap()));
        let kind: [u8; 4] = head[4..8].try_into().unwrap();
        let mut header = 8;
        if size == 1 {
            let large = read_exact(input, at + 8, 8)?;
            size = u64::from_be_bytes(large.try_into().unwrap());
            header = 16;
        } else if size == 0 {
            size = end - at;
        }
        if size < header || at.checked_add(size).is_none_or(|stop| stop > end) {
            return Err(Skip::Malformed);
        }
        boxes.push(Header {
            kind,
            body: at + header,
            length: size - header,
        });
        at += size;
    }
    Ok(boxes)
}

fn body(input: &mut (impl Read + Seek), header: &Header) -> Result<Vec<u8>, Skip> {
    if header.length > MAX_READ {
        return Err(Skip::MetadataLimit);
    }
    read_exact(input, header.body, header.length as usize)
}

fn be(bytes: &[u8], at: usize, size: usize) -> Result<u64, Skip> {
    let slice = bytes.get(at..at + size).ok_or(Skip::Malformed)?;
    Ok(slice
        .iter()
        .fold(0, |value, &byte| (value << 8) | u64::from(byte)))
}

/// Parse a whole MP4/MOV file of `size` bytes.
pub(crate) fn parse(input: &mut (impl Read + Seek), size: u64) -> Result<VideoInfo, Skip> {
    let head = read_exact(input, 0, 12.min(size as usize))?;
    if !sniff(&head) {
        return Err(Skip::UnsupportedFormat);
    }
    let mut budget = MAX_BOXES;
    let top = children(input, 0, size, &mut budget)?;
    let brand = match top.iter().find(|header| &header.kind == b"ftyp") {
        Some(ftyp) => body(input, ftyp)?
            .get(0..4)
            .ok_or(Skip::Malformed)?
            .try_into()
            .unwrap(),
        None => *b"qt  ",
    };
    if matches!(&brand, b"heic" | b"heix" | b"mif1" | b"avif" | b"msf1") {
        return Err(Skip::UnsupportedFormat);
    }
    let moov = top
        .iter()
        .find(|header| &header.kind == b"moov")
        .ok_or(Skip::Malformed)?;
    let moov_children = children(input, moov.body, moov.body + moov.length, &mut budget)?;

    let mut duration_ms = 0;
    let mut filmed = None;
    if let Some(mvhd) = moov_children.iter().find(|header| &header.kind == b"mvhd") {
        let data = body(input, mvhd)?;
        let version = *data.first().ok_or(Skip::Malformed)?;
        let (created, timescale, duration) = if version == 1 {
            (be(&data, 4, 8)?, be(&data, 20, 4)?, be(&data, 24, 8)?)
        } else {
            (be(&data, 4, 4)?, be(&data, 12, 4)?, be(&data, 16, 4)?)
        };
        if timescale > 0 && duration != u64::MAX && duration != u64::from(u32::MAX) {
            duration_ms = duration.saturating_mul(1000) / timescale;
        }
        // Ignore unset/camera-default dates and dates beyond the four-digit capture year.
        if let Some(unix) = i64::try_from(created)
            .ok()
            .map(|value| value - QUICKTIME_EPOCH_OFFSET)
            && (946_684_800..=253_402_300_799).contains(&unix)
        {
            filmed = Some(Filmed::Utc(unix));
        }
    }
    match apple_creation_date(input, &moov_children, &mut budget) {
        Ok(Some(local)) => filmed = Some(local),
        // A broken optional metadata box still leaves the movie header's time usable.
        Ok(None) | Err(Skip::Malformed) => {}
        Err(error) => return Err(error),
    }

    let mut video = None;
    for trak in moov_children
        .iter()
        .filter(|header| &header.kind == b"trak")
    {
        if let Some(track) = video_track(input, trak, &mut budget, 1)? {
            video = Some(track);
            break;
        }
    }
    let (width, height, rotation, codec, track_ms) = video.ok_or(Skip::UnsupportedFormat)?;
    if duration_ms == 0 {
        duration_ms = track_ms;
    }
    if width == 0 || height == 0 || duration_ms == 0 {
        return Err(Skip::Malformed);
    }
    Ok(VideoInfo {
        brand,
        duration_ms,
        width,
        height,
        rotation,
        codec,
        filmed,
    })
}

type Track = (u32, u32, u8, [u8; 4], u64);

fn video_track(
    input: &mut (impl Read + Seek),
    trak: &Header,
    budget: &mut usize,
    depth: usize,
) -> Result<Option<Track>, Skip> {
    if depth > MAX_DEPTH {
        return Err(Skip::MetadataLimit);
    }
    let parts = children(input, trak.body, trak.body + trak.length, budget)?;
    let Some(mdia) = parts.iter().find(|header| &header.kind == b"mdia") else {
        return Ok(None);
    };
    let media = children(input, mdia.body, mdia.body + mdia.length, budget)?;
    let handler = media
        .iter()
        .find(|header| &header.kind == b"hdlr")
        .map(|header| body(input, header))
        .transpose()?;
    if handler.as_deref().and_then(|data| data.get(8..12)) != Some(b"vide") {
        return Ok(None);
    }
    let mut track_ms = 0;
    if let Some(mdhd) = media.iter().find(|header| &header.kind == b"mdhd") {
        let data = body(input, mdhd)?;
        let (timescale, duration) = if data.first() == Some(&1) {
            (be(&data, 20, 4)?, be(&data, 24, 8)?)
        } else {
            (be(&data, 12, 4)?, be(&data, 16, 4)?)
        };
        track_ms = duration
            .saturating_mul(1000)
            .checked_div(timescale)
            .unwrap_or(0);
    }
    let tkhd = parts
        .iter()
        .find(|header| &header.kind == b"tkhd")
        .ok_or(Skip::Malformed)?;
    let data = body(input, tkhd)?;
    // The matrix and size are the last 44 bytes in both versions.
    if data.len() < 44 {
        return Err(Skip::Malformed);
    }
    let tail = data.len() - 44;
    let a = be(&data, tail, 4)? as u32 as i32;
    let b = be(&data, tail + 4, 4)? as u32 as i32;
    let width = (be(&data, tail + 36, 4)? >> 16) as u32;
    let height = (be(&data, tail + 40, 4)? >> 16) as u32;
    let one = 1 << 16;
    let rotation = match (a, b) {
        (a, 0) if a == one => 0,
        (0, b) if b == one => 1,
        (a, 0) if a == -one => 2,
        (0, b) if b == -one => 3,
        _ => 0,
    };

    let mut codec = *b"\0\0\0\0";
    if let Some(minf) = media.iter().find(|header| &header.kind == b"minf") {
        let info = children(input, minf.body, minf.body + minf.length, budget)?;
        if let Some(stbl) = info.iter().find(|header| &header.kind == b"stbl") {
            let table = children(input, stbl.body, stbl.body + stbl.length, budget)?;
            if let Some(stsd) = table.iter().find(|header| &header.kind == b"stsd") {
                let entry = read_exact(input, stsd.body, 16.min(stsd.length as usize))?;
                if entry.len() == 16 {
                    codec = entry[12..16].try_into().unwrap();
                }
            }
        }
    }
    Ok(Some((width, height, rotation, codec, track_ms)))
}

/// Look for keyed metadata in either the movie or its user-data box.
fn apple_creation_date(
    input: &mut (impl Read + Seek),
    moov: &[Header],
    budget: &mut usize,
) -> Result<Option<Filmed>, Skip> {
    if let Some(meta) = moov.iter().find(|header| &header.kind == b"meta") {
        match keyed_creation_date(input, meta, budget) {
            Ok(None) | Err(Skip::Malformed) => {}
            result => return result,
        }
    }
    let Some(udta) = moov.iter().find(|header| &header.kind == b"udta") else {
        return Ok(None);
    };
    let parts = children(input, udta.body, udta.body + udta.length, budget)?;
    let Some(meta) = parts.iter().find(|header| &header.kind == b"meta") else {
        return Ok(None);
    };
    keyed_creation_date(input, meta, budget)
}

fn keyed_creation_date(
    input: &mut (impl Read + Seek),
    meta: &Header,
    budget: &mut usize,
) -> Result<Option<Filmed>, Skip> {
    // QuickTime places child atoms directly in meta. ISO BMFF prefixes them
    // with a four-byte version and flags field.
    let mut start = meta.body;
    if meta.length >= 4 && read_exact(input, start, 4)? == [0; 4] {
        start += 4;
    }
    let parts = children(input, start, meta.body + meta.length, budget)?;
    let (Some(keys), Some(ilst)) = (
        parts.iter().find(|header| &header.kind == b"keys"),
        parts.iter().find(|header| &header.kind == b"ilst"),
    ) else {
        return Ok(None);
    };
    let keys = body(input, keys)?;
    let count = be(&keys, 4, 4)? as usize;
    let mut index = None;
    let mut at = 8;
    for position in 1..=count.min(256) {
        let size = be(&keys, at, 4)? as usize;
        if size < 8 || at + size > keys.len() {
            return Err(Skip::Malformed);
        }
        if &keys[at + 8..at + size] == b"com.apple.quicktime.creationdate" {
            index = Some(position as u32);
        }
        at += size;
    }
    let Some(index) = index else {
        return Ok(None);
    };
    for item in children(input, ilst.body, ilst.body + ilst.length, budget)? {
        if u32::from_be_bytes(item.kind) != index {
            continue;
        }
        for data in children(input, item.body, item.body + item.length, budget)? {
            if &data.kind == b"data" {
                let value = body(input, &data)?;
                return Ok(value.get(8..).and_then(parse_iso_date));
            }
        }
    }
    Ok(None)
}

/// `2024-05-01T10:20:30+0900` (also `+09:00` or `Z`).
fn parse_iso_date(text: &[u8]) -> Option<Filmed> {
    let text = std::str::from_utf8(text)
        .ok()?
        .trim_end_matches('\0')
        .trim();
    let number = |range: std::ops::Range<usize>| {
        let digits = text.get(range)?;
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse::<u16>().ok()
    };
    let bytes = text.as_bytes();
    if bytes.len() < 19
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    let mut zone = &text[19..];
    if let Some(rest) = zone.strip_prefix('.') {
        zone = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        if zone.len() == rest.len() {
            return None;
        }
    }
    let offset_minutes = match zone.as_bytes() {
        b"Z" => 0,
        [sign @ (b'+' | b'-'), h1, h2, m1, m2] | [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            if ![h1, h2, m1, m2].into_iter().all(u8::is_ascii_digit) {
                return None;
            }
            let hours = (h1 - b'0') * 10 + (h2 - b'0');
            let minutes = (m1 - b'0') * 10 + (m2 - b'0');
            if hours >= 24 || minutes >= 60 {
                return None;
            }
            let total = i16::from(hours) * 60 + i16::from(minutes);
            if *sign == b'-' { -total } else { total }
        }
        _ => return None,
    };
    (crate::metadata::valid_day(year, month as u8, day as u8)
        && hour < 24
        && minute < 60
        && second < 60)
        .then_some(Filmed::Local {
            year,
            month: month as u8,
            day: day as u8,
            hour: hour as u8,
            minute: minute as u8,
            second: second as u8,
            offset_minutes,
        })
}

/// Offset in effect at capture time, using the PC's zone when none is supplied.
#[cfg(windows)]
pub(crate) fn zone_offset_minutes(
    unix: i64,
    zone: Option<&windows_sys::Win32::System::Time::DYNAMIC_TIME_ZONE_INFORMATION>,
) -> Option<i16> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{
        FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTimeEx,
    };

    const WINDOWS_EPOCH_OFFSET: i64 = 11_644_473_600;
    const TICKS_PER_SECOND: i64 = 10_000_000;
    let ticks = unix
        .checked_add(WINDOWS_EPOCH_OFFSET)?
        .checked_mul(TICKS_PER_SECOND)?;
    let file_time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    let mut local_file_time = FILETIME::default();
    let zone = zone.map_or(std::ptr::null(), std::ptr::from_ref);
    // Interpret the local wall clock in the same epoch to measure the offset,
    // including when the local and UTC dates fall on different days.
    unsafe {
        if FileTimeToSystemTime(&file_time, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTimeEx(zone, &utc, &mut local) == 0
            || SystemTimeToFileTime(&local, &mut local_file_time) == 0
        {
            return None;
        }
    }
    let local_ticks = (i64::from(local_file_time.dwHighDateTime) << 32)
        | i64::from(local_file_time.dwLowDateTime);
    i16::try_from((local_ticks - ticks) / (60 * TICKS_PER_SECOND)).ok()
}

/// Civil date and time (UTC) for seconds since 1970, shifted by `offset`
/// minutes, without platform calls.
pub(crate) fn civil(unix: i64, offset_minutes: i16) -> (u16, u8, u8, u8, u8, u8) {
    let local = unix + i64::from(offset_minutes) * 60;
    let days = local.div_euclid(86_400);
    let seconds = local.rem_euclid(86_400);
    // Howard Hinnant's days-to-civil.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as u16;
    (
        year,
        month,
        day,
        (seconds / 3600) as u8,
        (seconds % 3600 / 60) as u8,
        (seconds % 60) as u8,
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Cursor;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    /// A synthetic phone clip: 1920x1080 H.264 rotated 90 degrees clockwise,
    /// 3.5 s long, filmed 2024-05-01 10:20:30 in Japan.
    pub(crate) fn synthetic(apple_date: bool) -> Vec<u8> {
        synthetic_with_meta(apple_date, false)
    }

    fn synthetic_with_meta(apple_date: bool, iso_meta: bool) -> Vec<u8> {
        let ftyp = boxed(b"ftyp", b"qt  \0\0\0\0qt  ");
        let mut mvhd = vec![0; 4];
        // 2024-05-01T01:20:30Z in seconds since 1904.
        mvhd.extend_from_slice(
            &((1_714_526_430_i64 + QUICKTIME_EPOCH_OFFSET) as u32).to_be_bytes(),
        );
        mvhd.extend_from_slice(&[0; 4]);
        mvhd.extend_from_slice(&600_u32.to_be_bytes());
        mvhd.extend_from_slice(&2100_u32.to_be_bytes());
        mvhd.extend_from_slice(&[0; 80]);
        let mvhd = boxed(b"mvhd", &mvhd);

        let mut tkhd = vec![0; 4 + 20 + 8 + 8];
        let one = 1_i32 << 16;
        for value in [0, one, 0, -one, 0, 0, 0, 0, 1 << 30] {
            tkhd.extend_from_slice(&value.to_be_bytes());
        }
        tkhd.extend_from_slice(&((1920_u32) << 16).to_be_bytes());
        tkhd.extend_from_slice(&((1080_u32) << 16).to_be_bytes());
        let tkhd = boxed(b"tkhd", &tkhd);
        let hdlr = boxed(b"hdlr", b"\0\0\0\0\0\0\0\0vide\0\0\0\0\0\0\0\0\0\0\0\0\0");
        let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
        stsd.extend_from_slice(&86_u32.to_be_bytes());
        stsd.extend_from_slice(b"avc1");
        stsd.extend_from_slice(&[0; 78]);
        let stbl = boxed(b"stbl", &boxed(b"stsd", &stsd));
        let minf = boxed(b"minf", &stbl);
        let mut mdia = hdlr;
        mdia.extend(minf);
        let mdia = boxed(b"mdia", &mdia);
        let mut trak = tkhd;
        trak.extend(mdia);
        let trak = boxed(b"trak", &trak);

        let mut moov = mvhd;
        moov.extend(trak);
        if apple_date {
            let key = b"com.apple.quicktime.creationdate";
            let mut keys = vec![0, 0, 0, 0];
            keys.extend_from_slice(&1_u32.to_be_bytes());
            keys.extend_from_slice(&((key.len() + 8) as u32).to_be_bytes());
            keys.extend_from_slice(b"mdta");
            keys.extend_from_slice(key);
            let mut data = vec![0, 0, 0, 1, 0, 0, 0, 0];
            data.extend_from_slice(b"2024-05-01T10:20:30+0900");
            let item = boxed(&1_u32.to_be_bytes(), &boxed(b"data", &data));
            let mut meta = if iso_meta { vec![0; 4] } else { Vec::new() };
            meta.extend(boxed(b"keys", &keys));
            meta.extend(boxed(b"ilst", &item));
            let meta = boxed(b"meta", &meta);
            if iso_meta {
                moov.extend(boxed(b"udta", &meta));
            } else {
                moov.extend(meta);
            }
        }
        let mut file = ftyp;
        file.extend(boxed(b"mdat", &[0; 64]));
        file.extend(boxed(b"moov", &moov));
        file
    }

    #[test]
    fn reads_size_rotation_length_codec_and_date() {
        let file = synthetic(true);
        let info = parse(&mut Cursor::new(&file), file.len() as u64).unwrap();
        assert_eq!(&info.brand, b"qt  ");
        assert_eq!((info.width, info.height, info.rotation), (1920, 1080, 1));
        assert_eq!(info.displayed(), (1080, 1920));
        assert_eq!(info.orientation(), 6);
        assert_eq!(info.duration_ms, 3500);
        assert_eq!(&info.codec, b"avc1");
        assert_eq!(
            info.filmed,
            Some(Filmed::Local {
                year: 2024,
                month: 5,
                day: 1,
                hour: 10,
                minute: 20,
                second: 30,
                offset_minutes: 540
            })
        );
    }

    #[test]
    fn reads_apple_creation_time_in_an_iso_meta_full_box() {
        let mut file = synthetic_with_meta(true, true);
        let info = parse(&mut Cursor::new(&file), file.len() as u64).unwrap();
        assert_eq!(info.filmed, parse_iso_date(b"2024-05-01T10:20:30+09:00"));

        // A malformed direct meta box must not hide a valid date in udta/meta.
        let moov = file
            .windows(4)
            .position(|window| window == b"moov")
            .unwrap()
            - 4;
        file.extend(boxed(b"meta", b"\0\0\0\x03keys"));
        let size = (file.len() - moov) as u32;
        file[moov..moov + 4].copy_from_slice(&size.to_be_bytes());
        assert_eq!(
            parse(&mut Cursor::new(&file), file.len() as u64)
                .unwrap()
                .filmed,
            info.filmed
        );
    }

    #[test]
    fn malformed_optional_creation_metadata_keeps_the_movie_header_time() {
        let mut file = synthetic_with_meta(true, true);
        let keys = file
            .windows(4)
            .position(|window| window == b"keys")
            .unwrap();
        file[keys - 4..keys].copy_from_slice(&3_u32.to_be_bytes());
        let info = parse(&mut Cursor::new(&file), file.len() as u64).unwrap();
        assert_eq!(info.filmed, Some(Filmed::Utc(1_714_526_430)));
    }

    #[test]
    #[cfg(windows)]
    fn applies_daylight_saving_at_the_recording_instant() {
        use windows_sys::Win32::System::Time::DYNAMIC_TIME_ZONE_INFORMATION;

        let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
        for (out, unit) in zone
            .TimeZoneKeyName
            .iter_mut()
            .zip("Eastern Standard Time".encode_utf16())
        {
            *out = unit;
        }
        // 2024-03-10, just before and at the 07:00 UTC transition.
        assert_eq!(zone_offset_minutes(1_710_053_999, Some(&zone)), Some(-300));
        assert_eq!(zone_offset_minutes(1_710_054_000, Some(&zone)), Some(-240));
        assert!(zone_offset_minutes(1_710_054_000, None).is_some());
    }

    #[test]
    fn falls_back_to_the_utc_movie_header() {
        let file = synthetic(false);
        let info = parse(&mut Cursor::new(&file), file.len() as u64).unwrap();
        let Some(Filmed::Utc(unix)) = info.filmed else {
            panic!("{:?}", info.filmed)
        };
        assert_eq!(civil(unix, 540), (2024, 5, 1, 10, 20, 30));
        assert_eq!(civil(unix, 0), (2024, 5, 1, 1, 20, 30));
    }

    #[test]
    fn rejects_truncated_and_non_video_files() {
        let file = synthetic(true);
        assert!(
            parse(
                &mut Cursor::new(&file[..file.len() - 10]),
                file.len() as u64 - 10
            )
            .is_err()
        );
        let heic = boxed(b"ftyp", b"heic\0\0\0\0mif1heic");
        assert_eq!(
            parse(&mut Cursor::new(&heic), heic.len() as u64),
            Err(Skip::UnsupportedFormat)
        );
    }

    #[test]
    fn parses_iso_dates() {
        assert_eq!(
            parse_iso_date(b"2023-12-31T23:59:59-05:00"),
            Some(Filmed::Local {
                year: 2023,
                month: 12,
                day: 31,
                hour: 23,
                minute: 59,
                second: 59,
                offset_minutes: -300
            })
        );
        assert!(parse_iso_date(b"2023-13-01T00:00:00Z").is_none());
        assert!(parse_iso_date(b"2023-02-29T12:00:00Z").is_none());
        assert!(parse_iso_date(b"2024-02-29T12:00:00.123Z").is_some());
        assert!(parse_iso_date(b"2024-05-01T10:00:00+09:60").is_none());
        assert!(parse_iso_date(b"2024-05-01T10:00:00Zjunk").is_none());
        assert!(parse_iso_date(b"garbage").is_none());
    }
}
