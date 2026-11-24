//! A user-selected local music file mixed into the export as AAC.
//!
//! The file is snapshotted by its exact bytes, decoded by the verified FFmpeg
//! suite into fixed 48 kHz stereo PCM and then muxed with the video. Every
//! value that changes the decoded PCM is fixed here and recorded in the
//! manifest and in the staging receipt.

use serde::{Deserialize, Serialize};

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

    pub(crate) fn demuxer(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::Mp4 => "mov",
            Self::Flac => "flac",
            Self::Wav => "wav",
        }
    }
}

/// Exact byte evidence of the music file, frozen into the render plan when
/// the export is requested. The path itself is never part of the plan.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Soundtrack {
    pub byte_length: u64,
    pub sha256: [u8; 32],
    pub format: SoundtrackFormat,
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
    pub(crate) fn new(seconds: u32, bitrate: &str) -> Self {
        Self {
            processing: SOUNDTRACK_PROCESSING.into(),
            codec: "aac_mf".into(),
            bitrate: bitrate.into(),
            sample_rate: SAMPLE_RATE,
            channels: CHANNELS,
            samples: seconds * SAMPLE_RATE,
            fade_out_samples: fade_out_samples(seconds),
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
}

/// Fade the last two seconds, or the second half of a shorter video.
pub(crate) fn fade_out_samples(seconds: u32) -> u32 {
    (FADE_OUT_SECONDS * SAMPLE_RATE).min(seconds * SAMPLE_RATE / 2)
}

pub(crate) fn pcm_bytes(seconds: u32) -> u64 {
    u64::from(seconds) * u64::from(SAMPLE_RATE) * u64::from(CHANNELS) * 2
}

#[cfg(test)]
mod tests {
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
        assert_eq!(fade_out_samples(1), 24_000);
        assert_eq!(fade_out_samples(3), 72_000);
        assert_eq!(fade_out_samples(4), 96_000);
        assert_eq!(fade_out_samples(120), 96_000);
        assert_eq!(pcm_bytes(120), 23_040_000);
        let output = SoundtrackOutput::new(5, "192k");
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
}
