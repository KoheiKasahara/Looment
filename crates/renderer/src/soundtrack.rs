//! A user-selected local music file mixed into the export as AAC.
//!
//! The file is snapshotted by its exact bytes, decoded by the verified FFmpeg
//! suite into fixed 48 kHz stereo PCM and then muxed with the video. Every
//! value that changes the decoded PCM is fixed here and recorded in the
//! manifest and in the staging receipt.

use std::io::{Read, Seek, SeekFrom};

use serde::{Deserialize, Serialize};

use crate::Error;

/// Largest music file the renderer snapshots and hashes.
pub const MAX_SOUNDTRACK_BYTES: u64 = 128 * 1024 * 1024;
pub(crate) const SAMPLE_RATE: u32 = 48_000;
pub(crate) const CHANNELS: u32 = 2;
const FADE_OUT_SECONDS: u32 = 2;
/// Bump when the decode, trim, pad or fade rules change.
pub(crate) const SOUNDTRACK_PROCESSING: &str = "s16le-48000-stereo-trim-pad-fadeout2s-v1";

/// Container recognized from the leading bytes, passed to FFmpeg as `-f`
/// so that no other enabled demuxer probes the file.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum SoundtrackFormat {
    Mp3,
    Mp4,
    Flac,
    Wav,
}

impl SoundtrackFormat {
    pub fn sniff(head: &[u8]) -> Option<Self> {
        match head {
            [b'I', b'D', b'3', ..] => Some(Self::Mp3),
            // MPEG audio frame sync, layer III, excluding the reserved version.
            [0xFF, second, ..]
                if second & 0xE0 == 0xE0
                    && (second >> 1) & 0b11 == 0b01
                    && (second >> 3) & 0b11 != 0b01 =>
            {
                Some(Self::Mp3)
            }
            [b'f', b'L', b'a', b'C', ..] => Some(Self::Flac),
            [
                b'R',
                b'I',
                b'F',
                b'F',
                _,
                _,
                _,
                _,
                b'W',
                b'A',
                b'V',
                b'E',
                ..,
            ] => Some(Self::Wav),
            [_, _, _, _, b'f', b't', b'y', b'p', ..] => Some(Self::Mp4),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::Mp4 => "mp4",
            Self::Flac => "flac",
            Self::Wav => "wav",
        }
    }

    pub(crate) fn demuxer(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::Mp4 => "mov",
            Self::Flac => "flac",
            Self::Wav => "wav",
        }
    }
}

/// Basic container and duration metadata extracted locally without FFmpeg.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SoundtrackInfo {
    pub format: SoundtrackFormat,
    pub duration_ms: u64,
}

/// Compact normalized waveform peaks (`0..=100`) for UI display.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Waveform {
    pub duration_ms: u64,
    pub peaks: Vec<u8>,
}

/// Exact byte evidence of the music file, frozen into the render plan when
/// the export is requested. The path itself is never part of the plan.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Soundtrack {
    pub byte_length: u64,
    pub sha256: [u8; 32],
    pub format: SoundtrackFormat,
}

/// How the music is cut and mixed. The default plays the first track from
/// its beginning at its own volume and does not repeat it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SoundtrackOptions {
    #[serde(default)]
    pub start_ms: u32,
    #[serde(default = "full_volume")]
    pub volume_percent: u16,
    #[serde(default)]
    pub loop_music: bool,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub crossfade_ms: u32,
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

fn full_volume() -> u16 {
    100
}

impl Default for SoundtrackOptions {
    fn default() -> Self {
        Self {
            start_ms: 0,
            volume_percent: 100,
            loop_music: false,
            crossfade_ms: 0,
        }
    }
}

impl SoundtrackOptions {
    pub(crate) fn frames(self) -> looment_frames::audio::AudioOptions {
        looment_frames::audio::AudioOptions {
            start_ms: self.start_ms,
            volume_percent: self.volume_percent,
            loop_music: self.loop_music,
            crossfade_ms: self.crossfade_ms,
        }
    }
}

/// Output audio settings recorded in the manifest.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct SoundtrackOutput {
    pub processing: String,
    pub codec: String,
    pub bitrate: String,
    pub sample_rate: u32,
    pub channels: u32,
    pub samples: u32,
    pub fade_out_samples: u32,
}

impl SoundtrackOutput {
    pub(crate) fn new(duration_ms: u32, bitrate: &str) -> Self {
        Self {
            processing: SOUNDTRACK_PROCESSING.into(),
            codec: "aac_mf".into(),
            bitrate: bitrate.into(),
            sample_rate: SAMPLE_RATE,
            channels: CHANNELS,
            samples: samples_for_duration_ms(duration_ms),
            fade_out_samples: fade_out_samples(duration_ms),
        }
    }
}

/// Receipt for the decoded PCM kept in the job directory, so a retry does not
/// need the original music file.
#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct SoundtrackReceipt {
    pub original_sha256: [u8; 32],
    pub original_bytes: u64,
    pub format: SoundtrackFormat,
    pub processing: String,
    pub encoder_suite_sha256: [u8; 32],
    pub samples: u32,
    pub pcm_sha256: [u8; 32],
    pub pcm_bytes: u64,
    /// Length and SHA-256 of each additional track, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<(u64, [u8; 32])>,
}

/// Exact sample count at 48 kHz for any 100 ms duration multiple (`100 ms = 4,800 samples`).
pub(crate) fn samples_for_duration_ms(duration_ms: u32) -> u32 {
    (duration_ms / 100) * (SAMPLE_RATE / 10)
}

/// Fade the last two seconds, or the second half of a shorter video.
pub(crate) fn fade_out_samples(duration_ms: u32) -> u32 {
    let samples = samples_for_duration_ms(duration_ms);
    (FADE_OUT_SECONDS * SAMPLE_RATE).min(samples / 2)
}

pub(crate) fn pcm_bytes(duration_ms: u32) -> u64 {
    u64::from(samples_for_duration_ms(duration_ms)) * u64::from(CHANNELS) * 2
}

/// Parse the audio duration in milliseconds directly from a supported container
/// stream without invoking external binaries.
pub(crate) fn parse_duration_ms<R: Read + Seek>(
    reader: &mut R,
    byte_length: u64,
    format: SoundtrackFormat,
) -> Result<u64, Error> {
    reader.seek(SeekFrom::Start(0))?;
    let ms = match format {
        SoundtrackFormat::Wav => parse_wav_duration_ms(reader, byte_length),
        SoundtrackFormat::Flac => parse_flac_duration_ms(reader, byte_length),
        SoundtrackFormat::Mp4 => parse_mp4_duration_ms(reader, byte_length),
        SoundtrackFormat::Mp3 => parse_mp3_duration_ms(reader, byte_length),
    }?;
    // Require at least 100 ms and guard against implausible durations (> 24 hours).
    if ms < 100 || ms > 86_400_000 {
        return Err(Error::SoundtrackUnsupported);
    }
    Ok(ms)
}

fn read_exact_opt<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<bool, Error> {
    let mut filled = 0;
    while filled < buf.len() {
        let count = reader.read(&mut buf[filled..])?;
        if count == 0 {
            return Ok(false);
        }
        filled += count;
    }
    Ok(true)
}

fn parse_wav_duration_ms<R: Read + Seek>(reader: &mut R, byte_length: u64) -> Result<u64, Error> {
    let mut head = [0_u8; 12];
    if !read_exact_opt(reader, &mut head)? || &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return Err(Error::SoundtrackUnsupported);
    }
    let mut byte_rate: Option<u32> = None;
    let mut data_size: Option<u64> = None;
    let mut pos: u64 = 12;
    let mut chunks = 0_u32;
    while pos + 8 <= byte_length && chunks < 2048 {
        chunks += 1;
        reader.seek(SeekFrom::Start(pos))?;
        let mut chunk = [0_u8; 8];
        if !read_exact_opt(reader, &mut chunk)? {
            break;
        }
        let id = &chunk[0..4];
        let size = u64::from(u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
        let payload_pos = pos + 8;
        if payload_pos
            .checked_add(size)
            .is_none_or(|end| end > byte_length)
        {
            // Allow a truncated trailing data chunk to use the remaining bytes.
            if id == b"data" && byte_length > payload_pos {
                data_size = Some(byte_length - payload_pos);
                break;
            }
            return Err(Error::SoundtrackUnsupported);
        }
        if id == b"fmt " && size >= 16 {
            let mut fmt = [0_u8; 16];
            if !read_exact_opt(reader, &mut fmt)? {
                return Err(Error::SoundtrackUnsupported);
            }
            let rate = u32::from_le_bytes([fmt[8], fmt[9], fmt[10], fmt[11]]);
            if rate > 0 {
                byte_rate = Some(rate);
            }
        } else if id == b"data" {
            data_size = Some(size);
        }
        if byte_rate.is_some() && data_size.is_some() {
            break;
        }
        let padded = size
            .checked_add(size & 1)
            .ok_or(Error::SoundtrackUnsupported)?;
        pos = payload_pos
            .checked_add(padded)
            .ok_or(Error::SoundtrackUnsupported)?;
    }
    let (Some(rate), Some(bytes)) = (byte_rate, data_size) else {
        return Err(Error::SoundtrackUnsupported);
    };
    if rate == 0 || bytes == 0 {
        return Err(Error::SoundtrackUnsupported);
    }
    let ms = (u128::from(bytes) * 1000) / u128::from(rate);
    u64::try_from(ms).map_err(|_| Error::SoundtrackUnsupported)
}

fn parse_flac_duration_ms<R: Read + Seek>(reader: &mut R, byte_length: u64) -> Result<u64, Error> {
    let mut magic = [0_u8; 4];
    if !read_exact_opt(reader, &mut magic)? || &magic != b"fLaC" {
        return Err(Error::SoundtrackUnsupported);
    }
    let mut pos: u64 = 4;
    for _ in 0..128 {
        if pos + 4 > byte_length {
            break;
        }
        reader.seek(SeekFrom::Start(pos))?;
        let mut header = [0_u8; 4];
        if !read_exact_opt(reader, &mut header)? {
            break;
        }
        let is_last = (header[0] & 0x80) != 0;
        let block_type = header[0] & 0x7F;
        let length =
            (u64::from(header[1]) << 16) | (u64::from(header[2]) << 8) | u64::from(header[3]);
        let payload_pos = pos + 4;
        if payload_pos
            .checked_add(length)
            .is_none_or(|end| end > byte_length)
        {
            return Err(Error::SoundtrackUnsupported);
        }
        if block_type == 0 {
            if length < 34 {
                return Err(Error::SoundtrackUnsupported);
            }
            let mut info = [0_u8; 34];
            if !read_exact_opt(reader, &mut info)? {
                return Err(Error::SoundtrackUnsupported);
            }
            let packed = u64::from_be_bytes([
                info[10], info[11], info[12], info[13], info[14], info[15], info[16], info[17],
            ]);
            let sample_rate = (packed >> 44) & 0xF_FFFF;
            let total_samples = packed & 0xF_FFFF_FFFF;
            if sample_rate == 0 || total_samples == 0 {
                return Err(Error::SoundtrackUnsupported);
            }
            let ms = (u128::from(total_samples) * 1000) / u128::from(sample_rate);
            return u64::try_from(ms).map_err(|_| Error::SoundtrackUnsupported);
        }
        if is_last {
            break;
        }
        pos = payload_pos + length;
    }
    Err(Error::SoundtrackUnsupported)
}

fn parse_mp4_duration_ms<R: Read + Seek>(reader: &mut R, byte_length: u64) -> Result<u64, Error> {
    let mut best_ms: Option<u64> = None;
    let mut visited = 0_u32;
    scan_mp4_boxes(reader, 0, byte_length, 0, &mut visited, &mut best_ms)?;
    best_ms.ok_or(Error::SoundtrackUnsupported)
}

fn scan_mp4_boxes<R: Read + Seek>(
    reader: &mut R,
    start: u64,
    end: u64,
    depth: u32,
    visited: &mut u32,
    best_ms: &mut Option<u64>,
) -> Result<(), Error> {
    if depth > 6 {
        return Ok(());
    }
    let mut pos = start;
    while pos + 8 <= end && *visited < 4096 {
        *visited += 1;
        reader.seek(SeekFrom::Start(pos))?;
        let mut head = [0_u8; 8];
        if !read_exact_opt(reader, &mut head)? {
            break;
        }
        let raw_size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let kind = [head[4], head[5], head[6], head[7]];
        let (header_len, box_size) = match raw_size {
            0 => (8_u64, end - pos),
            1 => {
                if pos + 16 > end {
                    return Err(Error::SoundtrackUnsupported);
                }
                let mut ext = [0_u8; 8];
                if !read_exact_opt(reader, &mut ext)? {
                    return Err(Error::SoundtrackUnsupported);
                }
                let large = u64::from_be_bytes(ext);
                if large < 16 {
                    return Err(Error::SoundtrackUnsupported);
                }
                (16_u64, large)
            }
            n if n < 8 => return Err(Error::SoundtrackUnsupported),
            n => (8_u64, u64::from(n)),
        };
        let box_end = pos
            .checked_add(box_size)
            .filter(|&e| e <= end)
            .ok_or(Error::SoundtrackUnsupported)?;
        let payload_start = pos + header_len;
        let payload_len = box_end - payload_start;

        match &kind {
            b"moov" | b"trak" | b"mdia" => {
                scan_mp4_boxes(reader, payload_start, box_end, depth + 1, visited, best_ms)?;
                if &kind == b"moov" && best_ms.is_some() {
                    return Ok(());
                }
            }
            b"mvhd" | b"mdhd" => {
                if let Some(ms) = read_mp4_header_duration_ms(reader, payload_start, payload_len)? {
                    if &kind == b"mvhd" {
                        *best_ms = Some(ms);
                        return Ok(());
                    }
                    *best_ms = Some(best_ms.map_or(ms, |prev| prev.max(ms)));
                }
            }
            _ => {}
        }
        pos = box_end;
    }
    Ok(())
}

fn read_mp4_header_duration_ms<R: Read + Seek>(
    reader: &mut R,
    payload_start: u64,
    payload_len: u64,
) -> Result<Option<u64>, Error> {
    if payload_len < 20 {
        return Ok(None);
    }
    reader.seek(SeekFrom::Start(payload_start))?;
    let mut version_buf = [0_u8; 4];
    if !read_exact_opt(reader, &mut version_buf)? {
        return Ok(None);
    }
    let version = version_buf[0];
    let (timescale, duration): (u32, u64) = match version {
        0 => {
            if payload_len < 20 {
                return Ok(None);
            }
            let mut body = [0_u8; 16];
            if !read_exact_opt(reader, &mut body)? {
                return Ok(None);
            }
            let ts = u32::from_be_bytes([body[8], body[9], body[10], body[11]]);
            let dur = u32::from_be_bytes([body[12], body[13], body[14], body[15]]);
            (ts, u64::from(dur))
        }
        1 => {
            if payload_len < 32 {
                return Ok(None);
            }
            let mut body = [0_u8; 28];
            if !read_exact_opt(reader, &mut body)? {
                return Ok(None);
            }
            let ts = u32::from_be_bytes([body[16], body[17], body[18], body[19]]);
            let dur = u64::from_be_bytes([
                body[20], body[21], body[22], body[23], body[24], body[25], body[26], body[27],
            ]);
            (ts, dur)
        }
        _ => return Ok(None),
    };
    if timescale == 0 || duration == 0 {
        return Ok(None);
    }
    let ms = (u128::from(duration) * 1000) / u128::from(timescale);
    Ok(u64::try_from(ms).ok())
}

#[derive(Clone, Copy)]
struct Mp3FrameHeader {
    mpeg1: bool,
    mono: bool,
    sample_rate: u32,
    samples_per_frame: u32,
    frame_bytes: usize,
}

fn decode_mp3_header(header: [u8; 4]) -> Option<Mp3FrameHeader> {
    if header[0] != 0xFF || (header[1] & 0xE0) != 0xE0 {
        return None;
    }
    let version_bits = (header[1] >> 3) & 0b11;
    let layer_bits = (header[1] >> 1) & 0b11;
    if version_bits == 0b01 || layer_bits != 0b01 {
        // Reserved version or not Layer III.
        return None;
    }
    let mpeg1 = version_bits == 0b11;
    let mpeg25 = version_bits == 0b00;
    let bitrate_idx = usize::from((header[2] >> 4) & 0x0F);
    let sr_idx = usize::from((header[2] >> 2) & 0b11);
    let padding = usize::from((header[2] >> 1) & 0b1);
    let channel_mode = (header[3] >> 6) & 0b11;
    if bitrate_idx == 0 || bitrate_idx == 15 || sr_idx == 3 {
        return None;
    }
    const MPEG1_L3_BITRATES: [u32; 15] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    const MPEG2_L3_BITRATES: [u32; 15] =
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    const MPEG1_SR: [u32; 3] = [44_100, 48_000, 32_000];
    const MPEG2_SR: [u32; 3] = [22_050, 24_000, 16_000];
    const MPEG25_SR: [u32; 3] = [11_025, 12_000, 8_000];

    let bitrate_kbps = if mpeg1 {
        MPEG1_L3_BITRATES[bitrate_idx]
    } else {
        MPEG2_L3_BITRATES[bitrate_idx]
    };
    let sample_rate = if mpeg1 {
        MPEG1_SR[sr_idx]
    } else if mpeg25 {
        MPEG25_SR[sr_idx]
    } else {
        MPEG2_SR[sr_idx]
    };
    let samples_per_frame = if mpeg1 { 1152 } else { 576 };
    let factor = if mpeg1 { 144_000 } else { 72_000 };
    let frame_bytes = (factor * usize::try_from(bitrate_kbps).ok()?
        / usize::try_from(sample_rate).ok()?)
        + padding;
    if frame_bytes < 24 {
        return None;
    }
    Some(Mp3FrameHeader {
        mpeg1,
        mono: channel_mode == 0b11,
        sample_rate,
        samples_per_frame,
        frame_bytes,
    })
}

fn parse_mp3_duration_ms<R: Read + Seek>(reader: &mut R, byte_length: u64) -> Result<u64, Error> {
    let mut pos: u64 = 0;
    // Skip any leading ID3v2 tags.
    for _ in 0..8 {
        if pos + 10 > byte_length {
            break;
        }
        reader.seek(SeekFrom::Start(pos))?;
        let mut tag = [0_u8; 10];
        if !read_exact_opt(reader, &mut tag)? || &tag[0..3] != b"ID3" {
            break;
        }
        if tag[6..10].iter().any(|&b| b >= 0x80) {
            return Err(Error::SoundtrackUnsupported);
        }
        let size = (u64::from(tag[6]) << 21)
            | (u64::from(tag[7]) << 14)
            | (u64::from(tag[8]) << 7)
            | u64::from(tag[9]);
        let footer = if (tag[5] & 0x10) != 0 { 10 } else { 0 };
        pos = pos
            .checked_add(10 + size + footer)
            .ok_or(Error::SoundtrackUnsupported)?;
        if pos >= byte_length {
            return Err(Error::SoundtrackUnsupported);
        }
    }

    // Locate the first valid MPEG Layer III frame within 128 KiB.
    let search_len = (byte_length - pos).min(128 * 1024) as usize;
    reader.seek(SeekFrom::Start(pos))?;
    let mut window = vec![0_u8; search_len];
    if !read_exact_opt(reader, &mut window)? || window.len() < 4 {
        return Err(Error::SoundtrackUnsupported);
    }
    let mut first_offset: Option<(usize, Mp3FrameHeader)> = None;
    for i in 0..=window.len() - 4 {
        if let Some(hdr) =
            decode_mp3_header([window[i], window[i + 1], window[i + 2], window[i + 3]])
        {
            // Confirm next frame or single-frame EOF to avoid false sync inside padding/garbage.
            let next_in_window = i + hdr.frame_bytes;
            let file_next = pos + next_in_window as u64;
            let looks_valid = if next_in_window + 4 <= window.len() {
                decode_mp3_header([
                    window[next_in_window],
                    window[next_in_window + 1],
                    window[next_in_window + 2],
                    window[next_in_window + 3],
                ])
                .is_some()
            } else {
                file_next <= byte_length
            };
            if looks_valid {
                first_offset = Some((i, hdr));
                break;
            }
        }
    }
    let Some((rel, first)) = first_offset else {
        return Err(Error::SoundtrackUnsupported);
    };
    let frame_start = pos + rel as u64;

    // Inspect the first frame for Xing / Info / VBRI VBR header.
    if frame_start + first.frame_bytes as u64 <= byte_length && first.frame_bytes <= 4096 {
        let mut frame = vec![0_u8; first.frame_bytes];
        reader.seek(SeekFrom::Start(frame_start))?;
        if read_exact_opt(reader, &mut frame)? {
            let xing_offset = match (first.mpeg1, first.mono) {
                (true, false) => 36,
                (true, true) | (false, false) => 21,
                (false, true) => 13,
            };
            if xing_offset + 12 <= frame.len()
                && (&frame[xing_offset..xing_offset + 4] == b"Xing"
                    || &frame[xing_offset..xing_offset + 4] == b"Info")
            {
                let flags = u32::from_be_bytes([
                    frame[xing_offset + 4],
                    frame[xing_offset + 5],
                    frame[xing_offset + 6],
                    frame[xing_offset + 7],
                ]);
                if (flags & 0x01) != 0 {
                    let frames = u32::from_be_bytes([
                        frame[xing_offset + 8],
                        frame[xing_offset + 9],
                        frame[xing_offset + 10],
                        frame[xing_offset + 11],
                    ]);
                    if frames > 0 {
                        let ms = (u128::from(frames) * u128::from(first.samples_per_frame) * 1000)
                            / u128::from(first.sample_rate);
                        return u64::try_from(ms).map_err(|_| Error::SoundtrackUnsupported);
                    }
                }
            }
            if 36 + 18 <= frame.len() && &frame[36..40] == b"VBRI" {
                let frames = u32::from_be_bytes([frame[50], frame[51], frame[52], frame[53]]);
                if frames > 0 {
                    let ms = (u128::from(frames) * u128::from(first.samples_per_frame) * 1000)
                        / u128::from(first.sample_rate);
                    return u64::try_from(ms).map_err(|_| Error::SoundtrackUnsupported);
                }
            }
        }
    }

    // No VBR header: walk frame headers sequentially across the file (works for CBR and headerless VBR).
    let mut cursor = frame_start;
    // This clock divides evenly by every supported MPEG sample rate, including 44.1 kHz.
    const TICKS_PER_SECOND: u64 = 14_112_000;
    let mut total_ticks = 0_u64;
    let mut frame_count: u32 = 0;
    const MAX_MP3_FRAMES: u32 = 2_000_000;
    while cursor + 4 <= byte_length && frame_count < MAX_MP3_FRAMES {
        reader.seek(SeekFrom::Start(cursor))?;
        let mut hdr_bytes = [0_u8; 4];
        if !read_exact_opt(reader, &mut hdr_bytes)? {
            break;
        }
        let Some(hdr) = decode_mp3_header(hdr_bytes) else {
            break;
        };
        if cursor + hdr.frame_bytes as u64 > byte_length {
            break;
        }
        total_ticks +=
            u64::from(hdr.samples_per_frame) * (TICKS_PER_SECOND / u64::from(hdr.sample_rate));
        cursor += hdr.frame_bytes as u64;
        frame_count += 1;
    }
    if frame_count == 0 {
        return Err(Error::SoundtrackUnsupported);
    }
    Ok(total_ticks / (TICKS_PER_SECOND / 1000))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn sniffs_supported_containers_only() {
        let cases: [(&[u8], Option<SoundtrackFormat>); 12] = [
            (b"ID3\x04\0\0\0\0\0\x21TI", Some(SoundtrackFormat::Mp3)),
            (
                &[0xFF, 0xFB, 0x90, 0x64, 0, 0, 0, 0, 0, 0, 0, 0],
                Some(SoundtrackFormat::Mp3),
            ),
            (
                &[0xFF, 0xF3, 0x90, 0x64, 0, 0, 0, 0, 0, 0, 0, 0],
                Some(SoundtrackFormat::Mp3),
            ),
            // ADTS AAC (layer 00) and the reserved MPEG version are not MP3.
            (&[0xFF, 0xF1, 0x50, 0x80, 0, 0, 0, 0, 0, 0, 0, 0], None),
            (&[0xFF, 0xEB, 0x90, 0x64, 0, 0, 0, 0, 0, 0, 0, 0], None),
            (b"fLaC\0\0\0\x22\x10\0\x10\0", Some(SoundtrackFormat::Flac)),
            (b"RIFF\x24\0\0\0WAVEfmt ", Some(SoundtrackFormat::Wav)),
            (b"RIFF\x24\0\0\0AVI LIST", None),
            (b"\0\0\0\x20ftypM4A \0\0", Some(SoundtrackFormat::Mp4)),
            (b"\0\0\0\x18ftypmp42\0\0", Some(SoundtrackFormat::Mp4)),
            (b"OggS\0\x02\0\0\0\0\0\0", None),
            (b"ID", None),
        ];
        for (head, expected) in cases {
            assert_eq!(SoundtrackFormat::sniff(head), expected, "{head:?}");
        }
    }

    #[test]
    fn fade_and_lengths_follow_the_video() {
        assert_eq!(fade_out_samples(1000), 24_000);
        assert_eq!(fade_out_samples(3000), 72_000);
        assert_eq!(fade_out_samples(4000), 96_000);
        assert_eq!(fade_out_samples(120_000), 96_000);
        assert_eq!(pcm_bytes(120_000), 23_040_000);
        assert_eq!(samples_for_duration_ms(1500), 72_000);
        let output = SoundtrackOutput::new(5000, "192k");
        assert_eq!((output.samples, output.fade_out_samples), (240_000, 96_000));
    }

    #[test]
    fn soundtrack_evidence_round_trips() {
        let track = Soundtrack {
            byte_length: 9,
            sha256: [3; 32],
            format: SoundtrackFormat::Flac,
        };
        let json = serde_json::to_string(&track).unwrap();
        assert_eq!(serde_json::from_str::<Soundtrack>(&json).unwrap(), track);
    }

    #[test]
    fn keeps_fractional_frame_time_for_44100_hz_mp3() {
        let mut frame = vec![0; 417];
        frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
        // 1,225 frames of 1,152 samples at 44,100 Hz last exactly 32 seconds.
        let track = frame.repeat(1225);
        assert_eq!(
            parse_duration_ms(
                &mut Cursor::new(&track),
                track.len() as u64,
                SoundtrackFormat::Mp3
            ),
            Ok(32_000)
        );
    }

    #[test]
    fn parses_wav_flac_mp4_and_mp3_durations() {
        // WAV: 48 kHz stereo 16-bit for 2.5 seconds => 2500 ms.
        let data_bytes = 48_000_u32 * 4 * 5 / 2;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&48_000_u32.to_le_bytes());
        wav.extend_from_slice(&(48_000_u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        wav.resize(wav.len() + data_bytes as usize, 0);
        let mut cur = Cursor::new(&wav);
        assert_eq!(
            parse_duration_ms(&mut cur, wav.len() as u64, SoundtrackFormat::Wav),
            Ok(2500)
        );

        // FLAC: 44,100 Hz, 441,000 samples => 10,000 ms.
        let mut flac = Vec::new();
        flac.extend_from_slice(b"fLaC");
        flac.extend_from_slice(&[0x80, 0x00, 0x00, 34]); // last block, STREAMINFO, 34 bytes
        let mut info = [0_u8; 34];
        let packed: u64 = (44_100_u64 << 44) | (1_u64 << 41) | (15_u64 << 36) | 441_000_u64;
        info[10..18].copy_from_slice(&packed.to_be_bytes());
        flac.extend_from_slice(&info);
        let mut cur = Cursor::new(&flac);
        assert_eq!(
            parse_duration_ms(&mut cur, flac.len() as u64, SoundtrackFormat::Flac),
            Ok(10_000)
        );

        // MP4/M4A: ftyp + moov(mvhd v0, timescale=1000, duration=92500) => 92,500 ms.
        let mut mvhd = Vec::new();
        mvhd.extend_from_slice(&28_u32.to_be_bytes());
        mvhd.extend_from_slice(b"mvhd");
        mvhd.extend_from_slice(&[0; 12]); // version=0, flags=0, creation, modification
        mvhd.extend_from_slice(&1000_u32.to_be_bytes());
        mvhd.extend_from_slice(&92_500_u32.to_be_bytes());
        let mut mp4 = Vec::new();
        mp4.extend_from_slice(&16_u32.to_be_bytes());
        mp4.extend_from_slice(b"ftypM4A \0\0\0\0");
        mp4.extend_from_slice(&((8 + mvhd.len()) as u32).to_be_bytes());
        mp4.extend_from_slice(b"moov");
        mp4.extend_from_slice(&mvhd);
        let mut cur = Cursor::new(&mp4);
        assert_eq!(
            parse_duration_ms(&mut cur, mp4.len() as u64, SoundtrackFormat::Mp4),
            Ok(92_500)
        );

        // MP3 with ID3v2 + Xing VBR header: MPEG1 L3 48kHz 128kbps stereo, 1000 frames => 24,000 ms.
        // Header: 0xFF 0xFB (MPEG1 L3 no-CRC), 0x94 (128kbps, 48kHz, pad=0), 0x00 (stereo).
        // Frame bytes = 144000 * 128 / 48000 = 384 bytes.
        let mut mp3_xing = Vec::new();
        mp3_xing.extend_from_slice(b"ID3\x03\x00\x00\x00\x00\x00\x0A"); // 10-byte ID3 body
        mp3_xing.extend_from_slice(&[0; 10]);
        let mut frame = vec![0_u8; 384];
        frame[0..4].copy_from_slice(&[0xFF, 0xFB, 0x94, 0x00]);
        frame[36..40].copy_from_slice(b"Xing");
        frame[40..44].copy_from_slice(&1_u32.to_be_bytes()); // frames flag
        frame[44..48].copy_from_slice(&1000_u32.to_be_bytes());
        mp3_xing.extend_from_slice(&frame);
        let mut cur = Cursor::new(&mp3_xing);
        assert_eq!(
            parse_duration_ms(&mut cur, mp3_xing.len() as u64, SoundtrackFormat::Mp3),
            Ok(24_000)
        );

        // Headerless CBR MP3: 50 frames at 48 kHz (1152 samples/frame) => 1200 ms.
        let mut mp3_cbr = Vec::new();
        let mut cbr_frame = vec![0_u8; 384];
        cbr_frame[0..4].copy_from_slice(&[0xFF, 0xFB, 0x94, 0x00]);
        for _ in 0..50 {
            mp3_cbr.extend_from_slice(&cbr_frame);
        }
        let mut cur = Cursor::new(&mp3_cbr);
        assert_eq!(
            parse_duration_ms(&mut cur, mp3_cbr.len() as u64, SoundtrackFormat::Mp3),
            Ok(1200)
        );
    }
}
