use std::time::SystemTime;

use exif::{DateTime, Exif, In, Reader, Tag, Value};

use crate::{Color, Skip, header::Header};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExifStatus {
    Missing,
    Valid,
    Invalid,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExifSource {
    Original,
    Digitized,
    Modified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OffsetStatus {
    Missing,
    Valid,
    Invalid,
}

pub enum CaptureTime {
    Exif {
        source: ExifSource,
        wall_time: DateTime,
        offset_status: OffsetStatus,
    },
    FileModified(SystemTime),
    Unknown,
}

pub(crate) struct Metadata {
    pub orientation: u8,
    pub color: Color,
    pub exif: ExifStatus,
    pub capture: CaptureTime,
}

pub(crate) fn read(
    bytes: &[u8],
    header: &Header,
    modified: Option<SystemTime>,
) -> Result<Metadata, Skip> {
    let (raw, exif) = match &header.exif {
        Some(range) => match Reader::new().read_raw(bytes[range.clone()].to_vec()) {
            Ok(parsed) => (Some(parsed), ExifStatus::Valid),
            Err(_) => (None, ExifStatus::Invalid),
        },
        None => (None, ExifStatus::Missing),
    };
    let mut color = header.color;
    let mut orientation = 1;
    let mut capture = modified.map_or(CaptureTime::Unknown, CaptureTime::FileModified);
    if let Some(raw) = raw {
        if let Some(field) = raw.get_field(Tag::ColorSpace, In::PRIMARY) {
            // HEIF describes its colour in the container (checked when decoding).
            if field.value.get_uint(0) != Some(1) && !header.jpeg_icc && header.heif.is_none() {
                return Err(Skip::UnsupportedColor);
            }
            color = Color::TaggedSrgb;
        }
        orientation = raw
            .get_field(Tag::Orientation, In::PRIMARY)
            .and_then(|field| field.value.get_uint(0))
            .filter(|value| (1..=8).contains(value))
            .map_or(1, |value| value as u8);
        capture = read_capture(&raw).unwrap_or(capture);
    }
    if header.jpeg_icc {
        color = Color::TaggedSrgb;
    }
    // HEIF's own `irot`/`imir` boxes decide the display orientation.
    if let Some(info) = &header.heif {
        orientation = info.orientation();
    }
    Ok(Metadata {
        orientation,
        color,
        exif,
        capture,
    })
}

fn ascii(raw: &Exif, tag: Tag) -> Option<&[u8]> {
    match &raw.get_field(tag, In::PRIMARY)?.value {
        Value::Ascii(values) => values.first().map(Vec::as_slice),
        _ => None,
    }
}

fn read_capture(raw: &Exif) -> Option<CaptureTime> {
    let choices = [
        (
            ExifSource::Original,
            Tag::DateTimeOriginal,
            Tag::SubSecTimeOriginal,
            Tag::OffsetTimeOriginal,
        ),
        (
            ExifSource::Digitized,
            Tag::DateTimeDigitized,
            Tag::SubSecTimeDigitized,
            Tag::OffsetTimeDigitized,
        ),
        (
            ExifSource::Modified,
            Tag::DateTime,
            Tag::SubSecTime,
            Tag::OffsetTime,
        ),
    ];
    for (source, date, subseconds, offset) in choices {
        let Some(date) = ascii(raw, date).filter(|date| date.len() == 19) else {
            continue;
        };
        let Ok(mut wall_time) = DateTime::from_ascii(date) else {
            continue;
        };
        if !valid_date(&wall_time) {
            continue;
        }
        if let Some(digits) =
            ascii(raw, subseconds).filter(|value| value.iter().all(u8::is_ascii_digit))
        {
            let _ = wall_time.parse_subsec(digits);
        }
        let offset_status = match ascii(raw, offset) {
            Some(value) if valid_offset(value) && wall_time.parse_offset(value).is_ok() => {
                OffsetStatus::Valid
            }
            None if raw.get_field(offset, In::PRIMARY).is_none() => OffsetStatus::Missing,
            _ => OffsetStatus::Invalid,
        };
        return Some(CaptureTime::Exif {
            source,
            wall_time,
            offset_status,
        });
    }
    None
}

fn valid_date(date: &DateTime) -> bool {
    valid_day(date.year, date.month, date.day)
        && date.hour < 24
        && date.minute < 60
        && date.second < 60
}

pub(crate) fn valid_day(year: u16, month: u8, day: u8) -> bool {
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => 0,
    };
    year > 0 && (1..=days).contains(&day)
}

fn valid_offset(offset: &[u8]) -> bool {
    let [b'+' | b'-', first, second, b':', third, fourth] = offset else {
        return false;
    };
    [first, second, third, fourth]
        .into_iter()
        .all(u8::is_ascii_digit)
        && (*first - b'0') * 10 + (*second - b'0') < 24
        && *third < b'6'
}
