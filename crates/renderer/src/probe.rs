//! Checks of the ffprobe JSON for a finished MP4 before it is published.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{
    Error, FPS, Preset,
    soundtrack::{CHANNELS, SAMPLE_RATE, samples_for_duration_ms},
};

// Media Foundation AAC adds priming and padding that FFmpeg does not trim.
const SOUNDTRACK_SLACK_SAMPLES: i64 = SAMPLE_RATE as i64 / 10;

#[derive(Deserialize)]
struct Probe {
    frames: Vec<Frame>,
    streams: Vec<serde_json::Value>,
    chapters: Vec<serde_json::Value>,
    format: Container,
}

#[derive(Deserialize)]
struct Frame {
    #[serde(default)]
    stream_index: Option<u32>,
    best_effort_timestamp: i64,
    #[serde(default)]
    nb_samples: Option<u32>,
}

#[derive(Deserialize)]
struct Stream {
    codec_type: String,
    codec_name: String,
    codec_tag_string: String,
    pix_fmt: String,
    width: u32,
    height: u32,
    sample_aspect_ratio: String,
    r_frame_rate: String,
    avg_frame_rate: String,
    time_base: String,
    nb_read_frames: String,
    duration: String,
    #[serde(default)]
    tags: BTreeMap<String, String>,
    #[serde(default)]
    side_data_list: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct AudioStream {
    codec_type: String,
    codec_name: String,
    codec_tag_string: String,
    sample_rate: String,
    channels: u32,
    nb_read_frames: String,
    duration: String,
    #[serde(default)]
    tags: BTreeMap<String, String>,
    #[serde(default)]
    side_data_list: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct Container {
    duration: String,
    #[serde(default)]
    tags: BTreeMap<String, String>,
}

fn stream_tags_allowed(tags: &BTreeMap<String, String>) -> bool {
    tags.keys().all(|tag| {
        matches!(
            tag.as_str(),
            "language" | "handler_name" | "vendor_id" | "encoder"
        )
    })
}

pub(crate) fn verify(
    bytes: &[u8],
    preset: Preset,
    duration_ms: u32,
    soundtrack: bool,
) -> Result<(), Error> {
    let probe: Probe = serde_json::from_slice(bytes).map_err(|_| Error::InvalidVideo)?;
    let (stream, audio) = match (probe.streams.as_slice(), soundtrack) {
        ([video], false) => (video, None),
        ([video, audio], true) => (video, Some(audio)),
        _ => return Err(Error::InvalidVideo),
    };
    let stream: Stream = serde_json::from_value(stream.clone()).map_err(|_| Error::InvalidVideo)?;
    let expected = (duration_ms / 100) * 3;
    let expected_seconds = f64::from(duration_ms) / 1000.0;
    let video_frames: Vec<&Frame> = probe
        .frames
        .iter()
        .filter(|frame| !soundtrack || frame.stream_index == Some(0))
        .collect();
    // Media Foundation AAC may extend the container by its padding.
    let container_close = if soundtrack {
        within(
            &probe.format.duration,
            expected_seconds,
            SOUNDTRACK_SLACK_SAMPLES as f64 / f64::from(SAMPLE_RATE),
        )
    } else {
        within_one_frame(&probe.format.duration, expected_seconds)
    };
    if !probe.chapters.is_empty()
        || stream.codec_type != "video"
        || stream.codec_name != "h264"
        || stream.codec_tag_string != "avc1"
        || stream.pix_fmt != "yuv420p"
        || (stream.width, stream.height) != preset.dimensions()
        || stream.sample_aspect_ratio != "1:1"
        || !rate_is_fps(&stream.r_frame_rate)
        || !rate_is_fps(&stream.avg_frame_rate)
        || stream.nb_read_frames.parse::<u32>().ok() != Some(expected)
        || video_frames.len() != expected as usize
        || !within_one_frame(&stream.duration, expected_seconds)
        || !container_close
        || !stream.side_data_list.is_empty()
        || probe.format.tags.keys().any(|tag| {
            !matches!(
                tag.as_str(),
                "major_brand" | "minor_version" | "compatible_brands" | "encoder"
            )
        })
        || !stream_tags_allowed(&stream.tags)
    {
        return Err(Error::InvalidVideo);
    }
    let (num, denom) = fraction(&stream.time_base).ok_or(Error::InvalidVideo)?;
    if video_frames.iter().enumerate().any(|(index, frame)| {
        i128::from(frame.best_effort_timestamp) * i128::from(num) * i128::from(FPS)
            != index as i128 * i128::from(denom)
    }) {
        return Err(Error::InvalidVideo);
    }
    if let Some(audio) = audio {
        verify_audio(audio, &probe.frames, duration_ms)?;
    }
    Ok(())
}

fn verify_audio(
    stream: &serde_json::Value,
    frames: &[Frame],
    duration_ms: u32,
) -> Result<(), Error> {
    let stream: AudioStream =
        serde_json::from_value(stream.clone()).map_err(|_| Error::InvalidVideo)?;
    let audio: Vec<&Frame> = frames
        .iter()
        .filter(|frame| frame.stream_index == Some(1))
        .collect();
    let decoded: i64 = audio
        .iter()
        .map(|frame| frame.nb_samples.map_or(0, i64::from))
        .sum();
    let expected = i64::from(samples_for_duration_ms(duration_ms));
    let expected_seconds = f64::from(duration_ms) / 1000.0;
    if stream.codec_type != "audio"
        || stream.codec_name != "aac"
        || stream.codec_tag_string != "mp4a"
        || stream.sample_rate != SAMPLE_RATE.to_string()
        || stream.channels != CHANNELS
        || !stream.side_data_list.is_empty()
        || !stream_tags_allowed(&stream.tags)
        || audio.is_empty()
        || stream.nb_read_frames.parse::<usize>().ok() != Some(audio.len())
        || frames
            .iter()
            .any(|frame| !matches!(frame.stream_index, Some(0 | 1)))
        || audio
            .iter()
            .any(|frame| frame.nb_samples.is_none_or(|count| count == 0))
        || audio
            .windows(2)
            .any(|pair| pair[1].best_effort_timestamp <= pair[0].best_effort_timestamp)
        || (decoded - expected).abs() > SOUNDTRACK_SLACK_SAMPLES
        || !within(
            &stream.duration,
            expected_seconds,
            SOUNDTRACK_SLACK_SAMPLES as f64 / f64::from(SAMPLE_RATE),
        )
    {
        return Err(Error::InvalidVideo);
    }
    Ok(())
}

fn fraction(value: &str) -> Option<(u32, u32)> {
    let (num, denom) = value.split_once('/')?;
    let (num, denom): (u32, u32) = (num.parse().ok()?, denom.parse().ok()?);
    (num > 0 && denom > 0).then_some((num, denom))
}

fn rate_is_fps(value: &str) -> bool {
    fraction(value).is_some_and(|(num, denom)| u64::from(num) == u64::from(denom) * u64::from(FPS))
}

fn within_one_frame(value: &str, seconds: f64) -> bool {
    within(value, seconds, 1.0 / f64::from(FPS))
}

fn within(value: &str, seconds: f64, tolerance: f64) -> bool {
    value
        .parse::<f64>()
        .is_ok_and(|value| (value - seconds).abs() <= tolerance)
}
