//! Beat tracking for moving the cuts between photos onto the music.
//!
//! It reads the soundtrack exactly as it is muxed into the video (48 kHz
//! stereo signed 16-bit PCM), so the preview and the export analyse the same
//! samples and get the same cuts. The method follows the classic onset
//! envelope + tempo autocorrelation + dynamic programming beat tracker: an
//! energy-based onset strength every 10 ms in three bands, the most likely
//! steady tempo between 60 and 180 BPM, then the beat sequence that best
//! follows the onsets while keeping close to that tempo. Music without a
//! clear pulse (speech, ambient pads, silence) yields no beats, and the cuts
//! then stay where they were.

use crate::audio::SAMPLE_RATE;

/// Samples per envelope step: 10 ms.
const HOP: usize = SAMPLE_RATE as usize / 100;
const STEPS_PER_SECOND: f64 = 100.0;
/// 48 kHz samples per 30 fps video frame.
const SAMPLES_PER_FRAME: f64 = SAMPLE_RATE as f64 / 30.0;
const MIN_BPM: f64 = 60.0;
const MAX_BPM: f64 = 180.0;
/// How strongly the tracker keeps to the tempo between onsets.
const TIGHTNESS: f64 = 100.0;
/// The tempo peak must stand this far above the average periodicity.
const MIN_CLARITY: f64 = 1.25;
/// The longest a cut moves to reach a beat: 1 s.
const MAX_SHIFT_FRAMES: u32 = 30;

/// Builds the onset envelope from PCM handed over in pieces of any size.
pub struct OnsetEnvelope {
    pending: Vec<u8>,
    low: f64,
    high_base: f64,
    energy: [f64; 3],
    count: usize,
    previous: Option<[f64; 3]>,
    envelope: Vec<f64>,
}

impl Default for OnsetEnvelope {
    fn default() -> Self {
        Self::new()
    }
}

/// One-pole low-pass coefficient for a cut-off frequency.
fn smoothing(cutoff: f64) -> f64 {
    1.0 - (-2.0 * std::f64::consts::PI * cutoff / f64::from(SAMPLE_RATE)).exp()
}

impl OnsetEnvelope {
    pub fn new() -> Self {
        Self {
            pending: Vec::new(),
            low: 0.0,
            high_base: 0.0,
            energy: [0.0; 3],
            count: 0,
            previous: None,
            envelope: Vec::new(),
        }
    }

    /// Interleaved stereo s16le bytes; a piece may end mid-sample.
    pub fn push(&mut self, mut bytes: &[u8]) {
        let low_a = smoothing(150.0);
        let high_a = smoothing(3_000.0);
        if !self.pending.is_empty() {
            let need = 4 - self.pending.len();
            let take = need.min(bytes.len());
            self.pending.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.pending.len() < 4 {
                return;
            }
            let frame: [u8; 4] = self.pending[..4].try_into().expect("four bytes");
            self.pending.clear();
            self.sample(frame, low_a, high_a);
        }
        let mut frames = bytes.chunks_exact(4);
        for frame in &mut frames {
            self.sample(frame.try_into().expect("four bytes"), low_a, high_a);
        }
        self.pending.extend_from_slice(frames.remainder());
    }

    fn sample(&mut self, frame: [u8; 4], low_a: f64, high_a: f64) {
        let left = f64::from(i16::from_le_bytes([frame[0], frame[1]]));
        let right = f64::from(i16::from_le_bytes([frame[2], frame[3]]));
        let x = (left + right) / 65_536.0;
        self.low += low_a * (x - self.low);
        self.high_base += high_a * (x - self.high_base);
        let high = x - self.high_base;
        self.energy[0] += x * x;
        self.energy[1] += self.low * self.low;
        self.energy[2] += high * high;
        self.count += 1;
        if self.count == HOP {
            self.step();
        }
    }

    fn step(&mut self) {
        let levels = self.energy.map(|energy| (energy / HOP as f64 + 1e-6).ln());
        let onset = self.previous.map_or(0.0, |previous| {
            levels
                .iter()
                .zip(previous)
                .map(|(now, before)| (now - before).max(0.0))
                .sum()
        });
        self.previous = Some(levels);
        self.envelope.push(onset);
        self.energy = [0.0; 3];
        self.count = 0;
    }

    /// Track the beats of everything pushed so far.
    pub fn finish(self) -> Beats {
        track(self.envelope)
    }
}

/// Beat positions in 30 fps video frames (fractional), and the tempo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Beats {
    pub frames: Vec<f64>,
    pub tempo_bpm: Option<u32>,
}

fn track(raw: Vec<f64>) -> Beats {
    let steps = raw.len();
    let max_lag = (STEPS_PER_SECOND * 60.0 / MIN_BPM).round() as usize;
    let min_lag = (STEPS_PER_SECOND * 60.0 / MAX_BPM).round() as usize;
    if steps < 4 * max_lag {
        return Beats::default();
    }
    // Keep only rises above the local average (half a second each side),
    // scaled to unit deviation.
    let window = 50;
    let mut prefix = vec![0.0; steps + 1];
    for (index, value) in raw.iter().enumerate() {
        prefix[index + 1] = prefix[index] + value;
    }
    let mut onsets: Vec<f64> = (0..steps)
        .map(|index| {
            let start = index.saturating_sub(window);
            let end = (index + window + 1).min(steps);
            let mean = (prefix[end] - prefix[start]) / (end - start) as f64;
            (raw[index] - mean).max(0.0)
        })
        .collect();
    let mean = onsets.iter().sum::<f64>() / steps as f64;
    let deviation =
        (onsets.iter().map(|o| (o - mean) * (o - mean)).sum::<f64>() / steps as f64).sqrt();
    if deviation < 1e-4 {
        return Beats::default();
    }
    for onset in &mut onsets {
        *onset /= deviation;
    }

    // Periodicity, weighted towards 120 BPM (a lag of 50 steps).
    let correlation: Vec<f64> = (min_lag - 1..=max_lag + 1)
        .map(|lag| {
            onsets[lag..]
                .iter()
                .zip(&onsets)
                .map(|(a, b)| a * b)
                .sum::<f64>()
                / (steps - lag) as f64
        })
        .collect();
    let weighted = |index: usize| {
        let lag = (min_lag - 1 + index) as f64;
        let octaves = (lag / 50.0).log2();
        correlation[index] * (-0.5 * octaves * octaves).exp()
    };
    let best = (1..correlation.len() - 1)
        .max_by(|&a, &b| weighted(a).total_cmp(&weighted(b)).then(b.cmp(&a)))
        .expect("a lag range");
    let average =
        correlation[1..correlation.len() - 1].iter().sum::<f64>() / (correlation.len() - 2) as f64;
    if average <= 0.0 || correlation[best] / average < MIN_CLARITY {
        return Beats::default();
    }
    // Refine the period between whole steps.
    let (left, centre, right) = (weighted(best - 1), weighted(best), weighted(best + 1));
    let curvature = left - 2.0 * centre + right;
    let offset = if curvature < 0.0 {
        (0.5 * (left - right) / curvature).clamp(-0.5, 0.5)
    } else {
        0.0
    };
    let period = (min_lag - 1 + best) as f64 + offset;

    // Dynamic programming: each beat follows an earlier one about a period back.
    let mut score = onsets.clone();
    let mut previous = vec![usize::MAX; steps];
    let earliest = (period * 2.0).round() as usize;
    let latest = (period / 2.0).round().max(1.0) as usize;
    for now in 0..steps {
        let mut best_score = f64::NEG_INFINITY;
        let first = now.saturating_sub(earliest);
        let last = now.saturating_sub(latest - 1).min(now);
        for (before, prior) in (first..last).zip(&score[first..last]) {
            let gap = (now - before) as f64 / period;
            let candidate = prior - TIGHTNESS * gap.ln() * gap.ln();
            if candidate > best_score {
                best_score = candidate;
                previous[now] = before;
            }
        }
        if best_score.is_finite() {
            score[now] += best_score;
        }
    }
    let tail = steps - (period.round() as usize).min(steps);
    let mut beat = (tail..steps)
        .max_by(|&a, &b| score[a].total_cmp(&score[b]).then(b.cmp(&a)))
        .expect("a final period");
    let mut beats = vec![beat];
    while previous[beat] != usize::MAX {
        beat = previous[beat];
        beats.push(beat);
    }
    beats.reverse();
    // The chain reaches into a quiet intro or outro at the tempo; keep only
    // the span where beats coincide with real onsets.
    let strength = |step: usize| {
        onsets[step.saturating_sub(2)..(step + 3).min(steps)]
            .iter()
            .copied()
            .fold(0.0, f64::max)
    };
    let typical = beats.iter().map(|&step| strength(step)).sum::<f64>() / beats.len() as f64;
    let weak = |step: &usize| strength(*step) < 0.5 * typical;
    let first = beats.iter().position(|step| !weak(step)).unwrap_or(0);
    let last = beats.iter().rposition(|step| !weak(step)).unwrap_or(0);
    let beats = &beats[first..=last.max(first)];
    Beats {
        // An onset step describes the 10 ms that just ended.
        frames: beats
            .iter()
            .map(|&step| (step + 1) as f64 * HOP as f64 / SAMPLES_PER_FRAME)
            .collect(),
        tempo_bpm: Some((STEPS_PER_SECOND * 60.0 / period).round() as u32),
    }
}

/// Photo lengths after moving each cut between two photos onto the nearest
/// beat, if one is close. The first photo still starts at `start` and the
/// last still ends where it did, so the video keeps its length.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Aligned {
    pub lengths: Vec<u32>,
    /// Cuts placed on a beat.
    pub on_beat: u32,
}

pub fn align(photo_frames: u32, photos: usize, start: u32, beats: &[f64]) -> Aligned {
    let nominal = vec![photo_frames; photos];
    align_variable(&nominal, start, beats)
}

/// Move each cut between slots onto a nearby beat while supporting per-slot
/// nominal durations. Preserves the exact sum of `nominal_frames`.
pub fn align_variable(nominal_frames: &[u32], start: u32, beats: &[f64]) -> Aligned {
    let mut lengths = nominal_frames.to_vec();
    let photos = nominal_frames.len();
    if photos < 2 || beats.is_empty() || nominal_frames.iter().any(|&f| f < 3) {
        return Aligned {
            lengths,
            on_beat: 0,
        };
    }
    let windows: Vec<u32> = nominal_frames
        .iter()
        .map(|&f| (f * 2 / 5).clamp(1, MAX_SHIFT_FRAMES))
        .collect();
    let shortest: Vec<u32> = nominal_frames
        .iter()
        .zip(&windows)
        .map(|(&f, &w)| f - w)
        .collect();
    let mut suffix_shortest = vec![0_u64; photos + 1];
    for i in (0..photos).rev() {
        suffix_shortest[i] = suffix_shortest[i + 1] + u64::from(shortest[i]);
    }
    let total: u64 = nominal_frames.iter().map(|&f| u64::from(f)).sum();
    let end = u64::from(start) + total;
    let mut cut = u64::from(start);
    let mut nominal = u64::from(start);
    let mut on_beat = 0;
    for index in 0..photos - 1 {
        nominal += u64::from(nominal_frames[index]);
        let window = windows[index].min(windows[index + 1]);
        let low = (nominal - u64::from(window)).max(cut + u64::from(shortest[index]));
        let high = (nominal + u64::from(window)).min(end - suffix_shortest[index + 1]);
        let nearest = beats
            .iter()
            .map(|beat| beat.round().max(0.0) as u64)
            .filter(|beat| (low..=high).contains(beat))
            .min_by_key(|beat| (beat.abs_diff(nominal), *beat));
        let next = match nearest {
            Some(beat) => {
                on_beat += 1;
                beat
            }
            None => nominal.clamp(low, high),
        };
        lengths[index] = (next - cut) as u32;
        cut = next;
    }
    lengths[photos - 1] = (end - cut) as u32;
    Aligned { lengths, on_beat }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stereo PCM of `seconds` with a short decaying click every `period`
    /// seconds from `first`, over quiet noise.
    fn clicks(seconds: f64, period: f64, first: f64, noise: i16) -> Vec<u8> {
        let total = (seconds * f64::from(SAMPLE_RATE)) as usize;
        let mut seed = 0x2545_f491_u32;
        let mut bytes = Vec::with_capacity(total * 4);
        for n in 0..total {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let hiss = (seed % (2 * noise as u32 + 1)) as i32 - i32::from(noise);
            let t = n as f64 / f64::from(SAMPLE_RATE);
            let since = (t - first).rem_euclid(period);
            let click = if t >= first && since < 0.03 {
                (12_000.0
                    * (-since * 150.0).exp()
                    * (since * 2_000.0 * std::f64::consts::TAU).sin()) as i32
            } else {
                0
            };
            let value = (hiss + click).clamp(-32_768, 32_767) as i16;
            bytes.extend(value.to_le_bytes());
            bytes.extend(value.to_le_bytes());
        }
        bytes
    }

    fn analyse(bytes: &[u8]) -> Beats {
        let mut envelope = OnsetEnvelope::new();
        // Odd piece sizes exercise samples split between pushes.
        for piece in bytes.chunks(4_099) {
            envelope.push(piece);
        }
        envelope.finish()
    }

    #[test]
    fn finds_the_tempo_and_phase_of_a_click_track() {
        // 125 BPM (0.48 s), starting at 0.3 s.
        let beats = analyse(&clicks(20.0, 0.48, 0.3, 300));
        assert_eq!(beats.tempo_bpm, Some(125));
        assert!(beats.frames.len() >= 38, "{}", beats.frames.len());
        for frame in &beats.frames {
            let clicks = ((frame / 30.0 - 0.3) / 0.48).round();
            let nearest = (0.3 + 0.48 * clicks) * 30.0;
            assert!((frame - nearest).abs() <= 1.0, "{frame} vs {nearest}");
        }
    }

    #[test]
    fn follows_slow_and_fast_tempos() {
        for bpm in [90.0, 150.0] {
            let beats = analyse(&clicks(24.0, 60.0 / bpm, 0.1, 300));
            let found = f64::from(beats.tempo_bpm.unwrap());
            assert!((found - bpm).abs() <= 1.0, "{bpm}: {found}");
            let gaps: Vec<f64> = beats.frames.windows(2).map(|w| w[1] - w[0]).collect();
            let expected = 30.0 * 60.0 / bpm;
            assert!(
                gaps.iter().all(|gap| (gap - expected).abs() <= 1.0),
                "{bpm}: {gaps:?}"
            );
        }
    }

    #[test]
    fn no_pulse_means_no_beats() {
        assert_eq!(analyse(&clicks(20.0, 1e9, 1e9, 3_000)), Beats::default());
        assert_eq!(analyse(&vec![0; 48_000 * 4 * 20]), Beats::default());
        // Too short to judge a tempo.
        assert_eq!(analyse(&clicks(2.0, 0.5, 0.0, 300)), Beats::default());
    }

    #[test]
    fn cuts_snap_to_nearby_beats_and_keep_the_total() {
        // 1 s photos after a 3 s opening; beats every 0.48 s from 3.1 s.
        let beats: Vec<f64> = (0..40)
            .map(|i| (3.1 + 0.48 * f64::from(i)) * 30.0)
            .collect();
        let aligned = align(30, 6, 90, &beats);
        assert_eq!(aligned.lengths.iter().sum::<u32>(), 180);
        assert_eq!(aligned.on_beat, 5);
        let mut cut = 90.0;
        for length in &aligned.lengths[..5] {
            cut += f64::from(*length);
            assert!(beats.iter().any(|beat| (beat - cut).abs() <= 0.5), "{cut}");
        }
        assert!(aligned.lengths.iter().all(|&length| length >= 18));
    }

    #[test]
    fn cuts_stay_put_without_beats_or_far_from_them() {
        let uniform = align(45, 4, 0, &[]);
        assert_eq!(uniform.lengths, [45; 4]);
        assert_eq!(uniform.on_beat, 0);
        // The only beat is 1.5 s after the first cut: beyond the 1 s limit.
        let far = align(150, 3, 0, &[195.0]);
        assert_eq!(far.lengths, [150, 150, 150]);
        // A single photo has no cut to move.
        assert_eq!(align(30, 1, 0, &[10.0]).lengths, [30]);
    }

    #[test]
    fn short_photos_keep_most_of_their_time() {
        // 0.5 s photos with beats right before each nominal cut.
        let beats: Vec<f64> = (1..20).map(|i| f64::from(i) * 15.0 - 5.0).collect();
        let aligned = align(15, 10, 0, &beats);
        assert_eq!(aligned.lengths.iter().sum::<u32>(), 150);
        assert!(aligned.lengths.iter().all(|&length| length >= 9));
    }
}
