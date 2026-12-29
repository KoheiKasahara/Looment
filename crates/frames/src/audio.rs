//! FFmpeg audio filter graphs for the soundtrack.
//!
//! The default (one track from its start, at its own volume, not looped)
//! keeps the original single-input filter so earlier exports stay identical.

use std::io::{self, Read};

pub const SAMPLE_RATE: u32 = 48_000;
pub const MIN_VOLUME_PERCENT: u16 = 10;
pub const MAX_VOLUME_PERCENT: u16 = 200;
pub const MAX_TRACKS: usize = 5;
pub const MAX_CROSSFADE_MS: u32 = 5_000;

/// How the music is cut and mixed. `start_ms` skips into the (joined) music.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioOptions {
    pub start_ms: u32,
    pub volume_percent: u16,
    pub loop_music: bool,
    pub crossfade_ms: u32,
}

impl Default for AudioOptions {
    fn default() -> Self {
        Self {
            start_ms: 0,
            volume_percent: 100,
            loop_music: false,
            crossfade_ms: 0,
        }
    }
}

impl AudioOptions {
    pub fn valid(&self) -> bool {
        self.start_ms <= 3_600_000
            && (MIN_VOLUME_PERCENT..=MAX_VOLUME_PERCENT).contains(&self.volume_percent)
            && self.crossfade_ms <= MAX_CROSSFADE_MS
    }
}

/// The filter for `tracks` inputs producing exactly `samples` stereo samples
/// with `fade` samples of fade-out. Returns whether it is a `-filter_complex`
/// graph (labelled output `[out]`) or a plain `-af` chain.
pub fn soundtrack_filter(
    tracks: usize,
    options: AudioOptions,
    samples: u32,
    fade: u32,
) -> Option<(String, bool)> {
    if tracks == 0 || tracks > MAX_TRACKS || !options.valid() || fade > samples {
        return None;
    }
    let normalize =
        format!("aresample={SAMPLE_RATE},aformat=sample_fmts=s16:channel_layouts=stereo");
    let finish = format!(
        "atrim=end_sample={samples},apad=whole_len={samples},afade=t=out:start_sample={}:nb_samples={fade}",
        samples - fade
    );
    if tracks == 1 && options == AudioOptions::default() {
        return Some((format!("{normalize},{finish}"), false));
    }
    let mut graph = String::new();
    for index in 0..tracks {
        graph.push_str(&format!("[{index}:a:0]{normalize}[t{index}];"));
    }
    if tracks > 1 {
        for index in 0..tracks {
            graph.push_str(&format!("[t{index}]"));
        }
        graph.push_str(&format!("concat=n={tracks}:v=0:a=1[joined];[joined]"));
    } else {
        graph.push_str("[t0]");
    }
    let mut steps = Vec::new();
    if options.start_ms > 0 {
        let start = u64::from(options.start_ms) * u64::from(SAMPLE_RATE) / 1000;
        steps.push(format!("atrim=start_sample={start}"));
        steps.push("asetpts=N/SR/TB".to_owned());
    }
    if options.loop_music {
        // Keeping the whole video's length is enough; a shorter input is
        // looped from what was read when it ends.
        steps.push(format!("aloop=loop=-1:size={samples}"));
    }
    if options.volume_percent != 100 {
        steps.push(format!(
            "volume={}.{:02}",
            options.volume_percent / 100,
            options.volume_percent % 100
        ));
    }
    steps.push(finish);
    graph.push_str(&steps.join(","));
    graph.push_str("[out]");
    Some((graph, true))
}

/// The receipt label for a decode, so cached PCM is reused only for the
/// same tracks and options.
pub fn processing_label(base: &str, tracks: usize, options: AudioOptions) -> String {
    if tracks == 1 && options == AudioOptions::default() {
        return base.to_owned();
    }
    let mut label = format!(
        "{base}+tracks{tracks}+start{}ms+vol{}+loop{}",
        options.start_ms,
        options.volume_percent,
        u8::from(options.loop_music)
    );
    if tracks > 1 && options.crossfade_ms > 0 {
        label.push_str(&format!("+xfade{}ms", options.crossfade_ms));
    }
    label
}

fn read_stereo_sample(pcm: &[u8], frame: usize) -> (i32, i32) {
    let i = frame * 4;
    (
        i32::from(i16::from_le_bytes([pcm[i], pcm[i + 1]])),
        i32::from(i16::from_le_bytes([pcm[i + 2], pcm[i + 3]])),
    )
}

fn write_stereo_sample(pcm: &mut [u8], frame: usize, left: i32, right: i32) {
    let i = frame * 4;
    let l = left.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
    let r = right.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
    pcm[i..i + 2].copy_from_slice(&l.to_le_bytes());
    pcm[i + 2..i + 4].copy_from_slice(&r.to_le_bytes());
}

/// Joins 48 kHz stereo s16le PCM tracks one at a time with an optional
/// crossfade between adjacent tracks, then applies the start offset, looping,
/// volume, exact length trim/padding and end fade-out.
///
/// Only the part of the joined music that can reach the output (from the
/// start offset for `samples` frames) is kept in memory; each track is read
/// from its reader in small chunks. The result is the same as joining the
/// whole tracks first: earlier frames are never played, and later ones are
/// only reached by looping when the joined music is shorter than that span.
pub struct PcmJoiner {
    options: AudioOptions,
    samples: u32,
    xfade: usize,
    /// First joined frame that is kept (the start offset).
    base: usize,
    /// End of the kept range: `base + samples`.
    keep: usize,
    /// Length in frames of everything joined so far, kept or not.
    len: usize,
    /// Joined frames `base..min(len, keep)`.
    kept: Vec<(i32, i32)>,
    tracks: usize,
}

const JOIN_CHUNK_FRAMES: usize = 64 * 1024;

impl PcmJoiner {
    pub fn new(options: AudioOptions, samples: u32) -> Option<Self> {
        if !options.valid() {
            return None;
        }
        let base = (u64::from(options.start_ms) * u64::from(SAMPLE_RATE) / 1000) as usize;
        Some(Self {
            options,
            samples,
            xfade: (u64::from(options.crossfade_ms) * u64::from(SAMPLE_RATE) / 1000) as usize,
            base,
            keep: base + samples as usize,
            len: 0,
            kept: Vec::new(),
            tracks: 0,
        })
    }

    /// Appends a track of `frames` stereo frames read from `reader`. Reading
    /// stops as soon as the rest of the track cannot reach the output.
    pub fn push_track(&mut self, frames: usize, mut reader: impl Read) -> io::Result<()> {
        if self.tracks == MAX_TRACKS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "too many soundtrack tracks",
            ));
        }
        self.tracks += 1;
        if frames == 0 {
            return Ok(());
        }
        let overlap = if self.len == 0 || self.xfade == 0 {
            0
        } else {
            self.xfade.min(self.len / 2).min(frames / 2)
        };
        let start = self.len - overlap;
        let mut chunk = vec![0_u8; JOIN_CHUNK_FRAMES.min(frames) * 4];
        let mut offset = 0;
        while offset < frames && start + offset < self.keep {
            let count = (frames - offset)
                .min(JOIN_CHUNK_FRAMES)
                .min(self.keep - (start + offset));
            let bytes = &mut chunk[..count * 4];
            reader.read_exact(bytes)?;
            for index in 0..count {
                let k = offset + index;
                let position = start + k;
                if position < self.base {
                    continue;
                }
                let (bl, br) = read_stereo_sample(bytes, index);
                if k < overlap {
                    let t = (k as f64 + 0.5) / overlap as f64;
                    // Equal-power crossfade avoids a perceived volume dip at the seam.
                    let w_out = (t * std::f64::consts::FRAC_PI_2).cos();
                    let w_in = (t * std::f64::consts::FRAC_PI_2).sin();
                    let (al, ar) = self.kept[position - self.base];
                    self.kept[position - self.base] = (
                        (f64::from(al) * w_out + f64::from(bl) * w_in).round() as i32,
                        (f64::from(ar) * w_out + f64::from(br) * w_in).round() as i32,
                    );
                } else {
                    debug_assert_eq!(self.base + self.kept.len(), position);
                    self.kept.push((bl, br));
                }
            }
            offset += count;
        }
        self.len = start + frames;
        Ok(())
    }

    /// The finished PCM: exactly `samples` frames with `fade` frames of fade-out.
    pub fn finish(self, fade: u32) -> Option<Vec<u8>> {
        if fade > self.samples {
            return None;
        }
        let slice = self.kept.as_slice();
        let target = self.samples as usize;
        let fade_start = target.saturating_sub(fade as usize);
        let volume = f64::from(self.options.volume_percent) / 100.0;
        let mut out = vec![0_u8; target * 4];
        for frame in 0..target {
            let (l, r) = if slice.is_empty() {
                (0, 0)
            } else if frame < slice.len() {
                slice[frame]
            } else if self.options.loop_music {
                slice[frame % slice.len()]
            } else {
                (0, 0)
            };
            let fade_gain = if fade > 0 && frame >= fade_start {
                let rem = target - frame;
                (rem as f64 - 0.5).max(0.0) / f64::from(fade)
            } else {
                1.0
            };
            let gain = volume * fade_gain;
            write_stereo_sample(
                &mut out,
                frame,
                (f64::from(l) * gain).round() as i32,
                (f64::from(r) * gain).round() as i32,
            );
        }
        Some(out)
    }
}

/// Join multiple 48 kHz stereo s16le PCM tracks held in memory. See
/// [`PcmJoiner`], which the export uses to read decoded tracks from files.
pub fn join_pcm_tracks(
    tracks: &[Vec<u8>],
    options: AudioOptions,
    samples: u32,
    fade: u32,
) -> Option<Vec<u8>> {
    if tracks.is_empty() || tracks.len() > MAX_TRACKS || fade > samples {
        return None;
    }
    let mut joiner = PcmJoiner::new(options, samples)?;
    for track in tracks {
        joiner.push_track(track.len() / 4, track.as_slice()).ok()?;
    }
    joiner.finish(fade)
}

/// Mix decoded video clip audio (`(start_sample, pcm_bytes)`) into the 48 kHz
/// stereo s16le master buffer. When `duck_bgm` is true, smoothly lowers the
/// existing BGM to 25% around each clip so speech and ambient sound stand out.
pub fn mix_clips_with_ducking(master: &mut [u8], clips: &[(usize, &[u8])], duck_bgm: bool) {
    let total_frames = master.len() / 4;
    if total_frames == 0 || clips.is_empty() {
        return;
    }
    let ramp_samples: usize = (SAMPLE_RATE as usize * 300) / 1000; // 300 ms BGM duck ramp
    let clip_fade: usize = (SAMPLE_RATE as usize * 80) / 1000; // 80 ms clip edge fade
    const DUCK_FLOOR: f64 = 0.25;

    if duck_bgm {
        for frame in 0..total_frames {
            let mut bgm_gain = 1.0_f64;
            for &(start, clip) in clips {
                let len = clip.len() / 4;
                if len == 0 {
                    continue;
                }
                let end = start.saturating_add(len);
                let g = if frame >= start && frame < end {
                    DUCK_FLOOR
                } else if frame < start && start - frame < ramp_samples {
                    let t = (start - frame) as f64 / ramp_samples as f64;
                    DUCK_FLOOR + (1.0 - DUCK_FLOOR) * t
                } else if frame >= end && frame - end < ramp_samples {
                    let t = (frame - end) as f64 / ramp_samples as f64;
                    DUCK_FLOOR + (1.0 - DUCK_FLOOR) * t
                } else {
                    1.0
                };
                bgm_gain = bgm_gain.min(g);
            }
            if bgm_gain < 0.9999 {
                let (l, r) = read_stereo_sample(master, frame);
                write_stereo_sample(
                    master,
                    frame,
                    (f64::from(l) * bgm_gain).round() as i32,
                    (f64::from(r) * bgm_gain).round() as i32,
                );
            }
        }
    }

    for &(start, clip) in clips {
        let len = clip.len() / 4;
        if len == 0 || start >= total_frames {
            continue;
        }
        let fade = clip_fade.min(len / 4);
        let limit = len.min(total_frames - start);
        for offset in 0..limit {
            let edge = if fade > 0 && offset < fade {
                (offset as f64 + 0.5) / fade as f64
            } else if fade > 0 && offset >= len - fade {
                ((len - offset) as f64 - 0.5).max(0.0) / fade as f64
            } else {
                1.0
            };
            let (ml, mr) = read_stereo_sample(master, start + offset);
            let (cl, cr) = read_stereo_sample(clip, offset);
            write_stereo_sample(
                master,
                start + offset,
                ml + (f64::from(cl) * edge).round() as i32,
                mr + (f64::from(cr) * edge).round() as i32,
            );
        }
    }
}

/// Compute `bars` normalized amplitude bars (`0..=100`) from stereo s16le PCM
/// for displaying a compact audio waveform in the UI.
pub fn waveform_peaks(pcm: &[u8], bars: usize) -> Vec<u8> {
    let bars = bars.clamp(1, 240);
    let frames = pcm.len() / 4;
    if frames == 0 {
        return vec![0; bars];
    }
    let mut raw = Vec::with_capacity(bars);
    let mut peak_max = 0.0_f64;
    for b in 0..bars {
        let start = b * frames / bars;
        let end = ((b + 1) * frames / bars).max(start + 1).min(frames);
        let mut sum_sq = 0.0_f64;
        let mut count = 0_usize;
        for f in start..end {
            let (l, r) = read_stereo_sample(pcm, f);
            let mono = (f64::from(l) + f64::from(r)) * 0.5 / 32_768.0;
            sum_sq += mono * mono;
            count += 1;
        }
        let rms = if count > 0 {
            (sum_sq / count as f64).sqrt()
        } else {
            0.0
        };
        if rms > peak_max {
            peak_max = rms;
        }
        raw.push(rms);
    }
    if peak_max < 1e-6 {
        return vec![0; bars];
    }
    raw.into_iter()
        .map(|v| ((v / peak_max) * 100.0).round().clamp(0.0, 100.0) as u8)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_keeps_the_original_chain() {
        let (filter, complex) =
            soundtrack_filter(1, AudioOptions::default(), 96_000, 48_000).unwrap();
        assert!(!complex);
        assert_eq!(
            filter,
            "aresample=48000,aformat=sample_fmts=s16:channel_layouts=stereo,\
             atrim=end_sample=96000,apad=whole_len=96000,\
             afade=t=out:start_sample=48000:nb_samples=48000"
        );
        assert_eq!(processing_label("base", 1, AudioOptions::default()), "base");
    }

    #[test]
    fn options_build_a_graph() {
        let options = AudioOptions {
            start_ms: 12_500,
            volume_percent: 80,
            loop_music: true,
            crossfade_ms: 0,
        };
        let (filter, complex) = soundtrack_filter(2, options, 480_000, 96_000).unwrap();
        assert!(complex);
        assert!(filter.starts_with("[0:a:0]aresample=48000"));
        assert!(
            filter
                .contains("[t0][t1]concat=n=2:v=0:a=1[joined];[joined]atrim=start_sample=600000,")
        );
        assert!(filter.contains("aloop=loop=-1:size=480000,volume=0.80,atrim=end_sample=480000"));
        assert!(filter.ends_with("nb_samples=96000[out]"));
        // Every token is a single command-line argument without spaces or quotes.
        assert!(filter.bytes().all(|b| b.is_ascii_graphic() && b != b'"'));
        assert_eq!(
            processing_label("base", 2, options),
            "base+tracks2+start12500ms+vol80+loop1"
        );
    }

    #[test]
    fn rejects_out_of_range_options() {
        let loud = AudioOptions {
            volume_percent: 250,
            ..AudioOptions::default()
        };
        assert!(soundtrack_filter(1, loud, 100, 10).is_none());
        assert!(soundtrack_filter(0, AudioOptions::default(), 100, 10).is_none());
        assert!(soundtrack_filter(MAX_TRACKS + 1, AudioOptions::default(), 100, 10).is_none());
    }

    /// The original join: whole tracks in memory, then offset/loop/volume/fade.
    fn reference_join(
        tracks: &[Vec<u8>],
        options: AudioOptions,
        samples: u32,
        fade: u32,
    ) -> Vec<u8> {
        let xfade_target =
            (u64::from(options.crossfade_ms) * u64::from(SAMPLE_RATE) / 1000) as usize;
        let mut joined: Vec<(i32, i32)> = Vec::new();
        for track in tracks {
            let frames = track.len() / 4;
            if frames == 0 {
                continue;
            }
            if joined.is_empty() || xfade_target == 0 {
                joined.extend((0..frames).map(|f| read_stereo_sample(track, f)));
            } else {
                let overlap = xfade_target.min(joined.len() / 2).min(frames / 2);
                let start = joined.len() - overlap;
                for k in 0..overlap {
                    let t = (k as f64 + 0.5) / overlap as f64;
                    let w_out = (t * std::f64::consts::FRAC_PI_2).cos();
                    let w_in = (t * std::f64::consts::FRAC_PI_2).sin();
                    let (al, ar) = joined[start + k];
                    let (bl, br) = read_stereo_sample(track, k);
                    joined[start + k] = (
                        (f64::from(al) * w_out + f64::from(bl) * w_in).round() as i32,
                        (f64::from(ar) * w_out + f64::from(br) * w_in).round() as i32,
                    );
                }
                joined.extend((overlap..frames).map(|f| read_stereo_sample(track, f)));
            }
        }
        let start_offset = (u64::from(options.start_ms) * u64::from(SAMPLE_RATE) / 1000) as usize;
        let slice = joined.get(start_offset..).unwrap_or(&[]);
        let target = samples as usize;
        let fade_start = target.saturating_sub(fade as usize);
        let volume = f64::from(options.volume_percent) / 100.0;
        let mut out = vec![0_u8; target * 4];
        for frame in 0..target {
            let (l, r) = if slice.is_empty() {
                (0, 0)
            } else if frame < slice.len() {
                slice[frame]
            } else if options.loop_music {
                slice[frame % slice.len()]
            } else {
                (0, 0)
            };
            let fade_gain = if fade > 0 && frame >= fade_start {
                ((target - frame) as f64 - 0.5).max(0.0) / f64::from(fade)
            } else {
                1.0
            };
            let gain = volume * fade_gain;
            write_stereo_sample(
                &mut out,
                frame,
                (f64::from(l) * gain).round() as i32,
                (f64::from(r) * gain).round() as i32,
            );
        }
        out
    }

    #[test]
    fn streaming_join_matches_joining_whole_tracks() {
        let mut seed = 0x9e37_79b9_u32;
        let mut track = |frames: usize| -> Vec<u8> {
            let mut out = vec![0_u8; frames * 4];
            for f in 0..frames {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let l = (seed % 60_001) as i32 - 30_000;
                let r = ((seed >> 7) % 60_001) as i32 - 30_000;
                write_stereo_sample(&mut out, f, l, r);
            }
            out
        };
        // Lengths around the 64 Ki-frame chunk and a 1.5 s crossfade.
        let tracks = vec![
            track(70_000),
            track(150_000),
            track(0),
            track(20_000),
            track(140_000),
        ];
        let total: usize = 70_000 + 150_000 + 20_000 + 140_000;
        for crossfade_ms in [0, 1_500, 5_000] {
            for start_ms in [0, 900, 2_600, 5_000, 8_000] {
                for loop_music in [false, true] {
                    for samples in [4_800_u32, 96_000, 240_000, (total * 2) as u32] {
                        let options = AudioOptions {
                            start_ms,
                            volume_percent: 80,
                            loop_music,
                            crossfade_ms,
                        };
                        let fade = samples / 10;
                        assert_eq!(
                            join_pcm_tracks(&tracks, options, samples, fade).unwrap(),
                            reference_join(&tracks, options, samples, fade),
                            "crossfade {crossfade_ms} start {start_ms} loop {loop_music} samples {samples}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn streaming_join_keeps_only_the_played_range() {
        let options = AudioOptions {
            start_ms: 1_000,
            crossfade_ms: 500,
            ..AudioOptions::default()
        };
        let mut joiner = PcmJoiner::new(options, 4_800).unwrap();
        // A one-minute track only needs its first 1.1 s.
        let long = vec![0_u8; 48_000 * 60 * 4];
        joiner.push_track(long.len() / 4, long.as_slice()).unwrap();
        assert_eq!(joiner.kept.len(), 4_800);
        // The next track starts after the played range and is not read at all.
        let mut unread: &[u8] = &[];
        joiner.push_track(48_000, &mut unread).unwrap();
        assert_eq!(joiner.finish(0).unwrap().len(), 4_800 * 4);
        let mut joiner = PcmJoiner::new(AudioOptions::default(), 10).unwrap();
        for _ in 0..MAX_TRACKS {
            joiner.push_track(0, &[][..]).unwrap();
        }
        assert!(joiner.push_track(0, &[][..]).is_err());
    }

    #[test]
    fn crossfade_join_ducking_and_waveform_work() {
        let make_const = |val: i16, frames: usize| -> Vec<u8> {
            let mut out = vec![0_u8; frames * 4];
            for f in 0..frames {
                write_stereo_sample(&mut out, f, i32::from(val), i32::from(val));
            }
            out
        };
        // Two 1-second tracks crossfaded by 500 ms => joined length is 1.5 s (72,000 samples).
        let t1 = make_const(10_000, 48_000);
        let t2 = make_const(20_000, 48_000);
        let opts = AudioOptions {
            crossfade_ms: 500,
            ..AudioOptions::default()
        };
        assert_eq!(
            processing_label("base", 2, opts),
            "base+tracks2+start0ms+vol100+loop0+xfade500ms"
        );
        let joined = join_pcm_tracks(&[t1, t2], opts, 72_000, 0).unwrap();
        assert_eq!(joined.len(), 72_000 * 4);
        // Before crossfade: ~10_000. After crossfade: ~20_000. Mid-crossfade: blended higher than 10_000.
        assert_eq!(read_stereo_sample(&joined, 1000).0, 10_000);
        assert!(read_stereo_sample(&joined, 36_000).0 > 15_000);
        assert_eq!(read_stereo_sample(&joined, 70_000).0, 20_000);

        // Ducking lowers master during the clip window and mixes the clip in.
        let mut master = make_const(20_000, 96_000);
        let clip = make_const(4_000, 24_000);
        mix_clips_with_ducking(&mut master, &[(24_000, &clip)], true);
        // Well before clip: untouched 20_000.
        assert_eq!(read_stereo_sample(&master, 1_000).0, 20_000);
        // Middle of clip: 20_000 * 0.25 + 4_000 = 9_000.
        assert!((read_stereo_sample(&master, 36_000).0 - 9_000).abs() <= 2);
        // Well after clip: returns to 20_000.
        assert_eq!(read_stereo_sample(&master, 90_000).0, 20_000);

        // Waveform reflects quiet vs loud sections.
        let mut wave_pcm = make_const(2_000, 24_000);
        wave_pcm.extend_from_slice(&make_const(20_000, 24_000));
        let bars = waveform_peaks(&wave_pcm, 4);
        assert_eq!(bars.len(), 4);
        assert!(bars[0] < 20 && bars[3] == 100);
    }
}
