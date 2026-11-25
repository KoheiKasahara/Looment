//! Timeline composition for variable slide durations and transitions.
//!
//! Static frames reuse base PPM files via NTFS hard links (zero extra disk on
//! NTFS, with a safe copy fallback), while transition windows synthesize
//! blended/slid PPM frames deterministically at 10 fps (exact 100 ms ticks) so
//! FFmpeg's `fps=30` filter upsamples evenly (3x) to strict 30 fps output while
//! keeping software RGB->NV12 conversion fast and scratch disk usage bounded.

use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

use crate::{Control, Error, FPS, Phase, Transition, winfs::Directory, winjob::Runner};

const TRANSITION_INPUT_FPS: u32 = 10;
const FRAMES_PER_TICK: u32 = FPS / TRANSITION_INPUT_FPS; // 3 frames at 30 fps = 100 ms

pub(crate) struct TimelineSegment {
    pub base_ppm: PathBuf,
    pub duration_frames: u32,
}

/// Write a binary P6 PPM image to `path`.
pub(crate) fn write_ppm_file(
    path: &Path,
    pixels: &[u8],
    (width, height): (u32, u32),
) -> Result<(), Error> {
    let mut ppm = File::create_new(path)?;
    write!(ppm, "P6\n{width} {height}\n255\n")?;
    ppm.write_all(pixels)?;
    Ok(())
}

/// Build the `%06d.ppm` sequence in `attempt` and return the FFmpeg `-framerate`
/// expression (e.g. `"1"`, `"2/3"`, or `"10"`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn assemble_sequence(
    attempt: &Directory,
    segments: &[TimelineSegment],
    dimensions: (u32, u32),
    transition: Transition,
    transition_duration_ms: u32,
    has_opening: bool,
    has_ending: bool,
    runner: &Runner<'_>,
    control: &Control,
) -> Result<String, Error> {
    if segments.is_empty() {
        return Err(Error::InvalidManifest);
    }

    if transition == Transition::None {
        return assemble_cuts(attempt, segments, runner);
    }

    if segments
        .iter()
        .any(|seg| !seg.duration_frames.is_multiple_of(FRAMES_PER_TICK))
    {
        return Err(Error::InvalidManifest);
    }

    let seg_ticks: Vec<u32> = segments
        .iter()
        .map(|s| s.duration_frames / FRAMES_PER_TICK)
        .collect();
    let total_ticks: u32 = seg_ticks.iter().sum();
    let requested_ticks = transition_duration_ms / 100;
    let boundary_count = segments.len().saturating_sub(1);

    let mut black_ppm: Option<PathBuf> = None;
    let mut black_pixels: Option<Vec<u8>> = None;

    // Precompute transition ticks at each boundary i (between segment i and i+1).
    let mut boundary_pre = vec![0_u32; boundary_count];
    let mut boundary_post = vec![0_u32; boundary_count];
    for i in 0..boundary_count {
        let max_a = seg_ticks[i] / 2;
        let max_b = seg_ticks[i + 1] / 2;
        let len = requested_ticks.min(max_a).min(max_b);
        let pre = len / 2;
        let post = len - pre;
        boundary_pre[i] = pre;
        boundary_post[i] = post;
    }

    let opening_fade_in = if has_opening {
        requested_ticks.min(seg_ticks[0] / 3)
    } else {
        0
    };
    let ending_fade_out = if has_ending {
        requested_ticks.min(seg_ticks[segments.len() - 1] / 3)
    } else {
        0
    };

    let mut frame_index: u32 = 1;
    let mut unique_index: u32 = 1;
    let mut scratch = vec![0_u8; dimensions.0 as usize * dimensions.1 as usize * 3];

    let mut cached_pixels: Option<(usize, Vec<u8>)> = None;
    let load_segment =
        |idx: usize, cache: &mut Option<(usize, Vec<u8>)>| -> Result<Vec<u8>, Error> {
            if let Some((cached_idx, pixels)) = cache
                && *cached_idx == idx
            {
                return Ok(pixels.clone());
            }
            let pixels = read_ppm_rgb(&segments[idx].base_ppm, dimensions)?;
            *cache = Some((idx, pixels.clone()));
            Ok(pixels)
        };

    for i in 0..segments.len() {
        runner.check()?;
        let seg = &segments[i];
        let seg_len = seg_ticks[i];
        let head_trim = if i == 0 {
            opening_fade_in
        } else {
            boundary_post[i - 1]
        };
        let tail_trim = if i + 1 == segments.len() {
            ending_fade_out
        } else {
            boundary_pre[i]
        };

        // Opening fade-in from black.
        if i == 0 && opening_fade_in > 0 {
            let target = load_segment(0, &mut cached_pixels)?;
            ensure_black(attempt, dimensions, &mut black_ppm, &mut black_pixels)?;
            let black_path = black_ppm.as_deref().expect("black ppm");
            let black_ref = black_pixels.as_deref().expect("black pixels");
            emit_transition(
                attempt,
                black_ref,
                &target,
                black_path,
                dimensions,
                Transition::Crossfade,
                opening_fade_in,
                &mut scratch,
                &mut frame_index,
                &mut unique_index,
                runner,
            )?;
        }

        // Static hold portion of segment i (hard-linked, zero extra disk on NTFS).
        let hold_ticks = seg_len.saturating_sub(head_trim + tail_trim);
        for _ in 0..hold_ticks {
            runner.check()?;
            link_frame(attempt, &seg.base_ppm, frame_index)?;
            frame_index += 1;
        }
        control.set(
            Phase::Stage,
            (frame_index - 1).min(total_ticks),
            total_ticks,
        );

        // Transition between segment i and segment i + 1.
        if i + 1 < segments.len() {
            let trans_len = boundary_pre[i] + boundary_post[i];
            if trans_len > 0 {
                let pixels_a = load_segment(i, &mut cached_pixels)?;
                let pixels_b = load_segment(i + 1, &mut cached_pixels)?;
                let black_path = if transition == Transition::FadeBlack {
                    ensure_black(attempt, dimensions, &mut black_ppm, &mut black_pixels)?;
                    black_ppm.as_deref()
                } else {
                    None
                };
                emit_transition(
                    attempt,
                    &pixels_a,
                    &pixels_b,
                    black_path.unwrap_or(&seg.base_ppm),
                    dimensions,
                    transition,
                    trans_len,
                    &mut scratch,
                    &mut frame_index,
                    &mut unique_index,
                    runner,
                )?;
                control.set(
                    Phase::Stage,
                    (frame_index - 1).min(total_ticks),
                    total_ticks,
                );
            }
        } else if ending_fade_out > 0 {
            // Ending fade-out to black.
            let source = load_segment(i, &mut cached_pixels)?;
            ensure_black(attempt, dimensions, &mut black_ppm, &mut black_pixels)?;
            let black_path = black_ppm.as_deref().expect("black ppm");
            let black_ref = black_pixels.as_deref().expect("black pixels");
            emit_transition(
                attempt,
                &source,
                black_ref,
                black_path,
                dimensions,
                Transition::Crossfade,
                ending_fade_out,
                &mut scratch,
                &mut frame_index,
                &mut unique_index,
                runner,
            )?;
            control.set(
                Phase::Stage,
                (frame_index - 1).min(total_ticks),
                total_ticks,
            );
        }
    }

    if frame_index - 1 != total_ticks {
        return Err(Error::InvalidVideo);
    }

    Ok(TRANSITION_INPUT_FPS.to_string())
}

fn ensure_black(
    attempt: &Directory,
    dimensions: (u32, u32),
    black_ppm: &mut Option<PathBuf>,
    black_pixels: &mut Option<Vec<u8>>,
) -> Result<(), Error> {
    if black_ppm.is_none() {
        let path = attempt.path().join("black.ppm");
        let buf = vec![0_u8; dimensions.0 as usize * dimensions.1 as usize * 3];
        write_ppm_file(&path, &buf, dimensions)?;
        *black_pixels = Some(buf);
        *black_ppm = Some(path);
    }
    Ok(())
}

fn assemble_cuts(
    attempt: &Directory,
    segments: &[TimelineSegment],
    runner: &Runner<'_>,
) -> Result<String, Error> {
    let mut step = segments[0].duration_frames;
    for seg in &segments[1..] {
        step = gcd(step, seg.duration_frames);
    }
    if step == 0 {
        return Err(Error::InvalidManifest);
    }

    let mut frame_index: u32 = 1;
    for seg in segments {
        runner.check()?;
        let repeats = seg.duration_frames / step;
        for _ in 0..repeats {
            link_frame(attempt, &seg.base_ppm, frame_index)?;
            frame_index += 1;
        }
    }

    let g = gcd(FPS, step);
    let num = FPS / g;
    let den = step / g;
    if den == 1 {
        Ok(num.to_string())
    } else {
        Ok(format!("{num}/{den}"))
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_transition(
    attempt: &Directory,
    a: &[u8],
    b: &[u8],
    black_ppm: &Path,
    dimensions: (u32, u32),
    transition: Transition,
    trans_len: u32,
    scratch: &mut [u8],
    frame_index: &mut u32,
    unique_index: &mut u32,
    runner: &Runner<'_>,
) -> Result<(), Error> {
    for f in 0..trans_len {
        runner.check()?;
        let t = (f64::from(f) + 0.5) / f64::from(trans_len);
        let eased = smoothstep(t);

        let frame_path = match transition {
            Transition::None => unreachable!(),
            Transition::Crossfade => {
                let w = (eased * 256.0).round().clamp(0.0, 256.0) as u32;
                blend_rgb(a, b, w, scratch);
                let path = attempt.path().join(format!("tr-{unique_index:06}.ppm"));
                *unique_index += 1;
                write_ppm_file(&path, scratch, dimensions)?;
                path
            }
            Transition::FadeBlack => {
                if t < 0.5 {
                    let local = smoothstep(t * 2.0);
                    let keep = ((1.0 - local) * 256.0).round().clamp(0.0, 256.0) as u32;
                    if keep == 0 {
                        black_ppm.to_path_buf()
                    } else {
                        scale_rgb(a, keep, scratch);
                        let path = attempt.path().join(format!("tr-{unique_index:06}.ppm"));
                        *unique_index += 1;
                        write_ppm_file(&path, scratch, dimensions)?;
                        path
                    }
                } else {
                    let local = smoothstep((t - 0.5) * 2.0);
                    let keep = (local * 256.0).round().clamp(0.0, 256.0) as u32;
                    if keep == 0 {
                        black_ppm.to_path_buf()
                    } else {
                        scale_rgb(b, keep, scratch);
                        let path = attempt.path().join(format!("tr-{unique_index:06}.ppm"));
                        *unique_index += 1;
                        write_ppm_file(&path, scratch, dimensions)?;
                        path
                    }
                }
            }
            Transition::SlideLeft => {
                let shift = (eased * f64::from(dimensions.0))
                    .round()
                    .clamp(0.0, f64::from(dimensions.0)) as u32;
                slide_left_rgb(a, b, dimensions, shift, scratch);
                let path = attempt.path().join(format!("tr-{unique_index:06}.ppm"));
                *unique_index += 1;
                write_ppm_file(&path, scratch, dimensions)?;
                path
            }
        };

        link_frame(attempt, &frame_path, *frame_index)?;
        *frame_index += 1;
    }
    Ok(())
}

fn link_frame(attempt: &Directory, source: &Path, frame_index: u32) -> Result<(), Error> {
    let dest = attempt.path().join(format!("{frame_index:06}.ppm"));
    if fs::hard_link(source, &dest).is_err() {
        fs::copy(source, &dest)?;
    }
    Ok(())
}

pub(crate) fn read_ppm_rgb(path: &Path, (width, height): (u32, u32)) -> Result<Vec<u8>, Error> {
    let header = format!("P6\n{width} {height}\n255\n");
    let data = fs::read(path)?;
    let expected_pixels = width as usize * height as usize * 3;
    if !data.starts_with(header.as_bytes()) || data.len() != header.len() + expected_pixels {
        return Err(Error::InvalidVideo);
    }
    Ok(data[header.len()..].to_vec())
}

fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn blend_rgb(a: &[u8], b: &[u8], w_b: u32, out: &mut [u8]) {
    let w_a = 256 - w_b;
    for ((dst, &pa), &pb) in out.iter_mut().zip(a.iter()).zip(b.iter()) {
        *dst = ((u32::from(pa) * w_a + u32::from(pb) * w_b + 128) >> 8) as u8;
    }
}

fn scale_rgb(src: &[u8], factor: u32, out: &mut [u8]) {
    for (dst, &p) in out.iter_mut().zip(src.iter()) {
        *dst = ((u32::from(p) * factor + 128) >> 8) as u8;
    }
}

fn slide_left_rgb(a: &[u8], b: &[u8], (width, height): (u32, u32), shift: u32, out: &mut [u8]) {
    let row_bytes = width as usize * 3;
    let shift_bytes = shift as usize * 3;
    let left_bytes = row_bytes - shift_bytes;
    for y in 0..height as usize {
        let row = y * row_bytes;
        if left_bytes > 0 {
            out[row..row + left_bytes].copy_from_slice(&a[row + shift_bytes..row + row_bytes]);
        }
        if shift_bytes > 0 {
            out[row + left_bytes..row + row_bytes].copy_from_slice(&b[row..row + shift_bytes]);
        }
    }
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    #[test]
    fn computes_exact_cut_framerates_and_hardlink_counts() {
        let dir = tempfile::tempdir().unwrap();
        let attempt = Directory::open(dir.path(), false).unwrap();
        let dims = (4, 4);
        let seg1 = dir.path().join("seg-1.ppm");
        let seg2 = dir.path().join("seg-2.ppm");
        write_ppm_file(&seg1, &vec![10; 48], dims).unwrap();
        write_ppm_file(&seg2, &vec![200; 48], dims).unwrap();

        let cancel = AtomicBool::new(false);
        let runner = Runner {
            cancel: &cancel,
            deadline: Instant::now() + Duration::from_secs(10),
        };
        // 3.0s opening (90f) + 1.5s photo (45f) => gcd = 45f => rate = 30/45 = 2/3, 3 linked frames.
        let rate = assemble_sequence(
            &attempt,
            &[
                TimelineSegment {
                    base_ppm: seg1,
                    duration_frames: 90,
                },
                TimelineSegment {
                    base_ppm: seg2,
                    duration_frames: 45,
                },
            ],
            dims,
            Transition::None,
            500,
            true,
            false,
            &runner,
            &Control::default(),
        )
        .unwrap();
        assert_eq!(rate, "2/3");
        assert!(dir.path().join("000001.ppm").exists());
        assert!(dir.path().join("000002.ppm").exists());
        assert!(dir.path().join("000003.ppm").exists());
        assert!(!dir.path().join("000004.ppm").exists());
    }

    #[test]
    fn transitions_preserve_exact_total_frame_count() {
        for transition in [
            Transition::Crossfade,
            Transition::FadeBlack,
            Transition::SlideLeft,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let attempt = Directory::open(dir.path(), false).unwrap();
            let dims = (8, 4);
            let seg1 = dir.path().join("seg-1.ppm");
            let seg2 = dir.path().join("seg-2.ppm");
            let seg3 = dir.path().join("seg-3.ppm");
            write_ppm_file(&seg1, &vec![20; 96], dims).unwrap();
            write_ppm_file(&seg2, &vec![120; 96], dims).unwrap();
            write_ppm_file(&seg3, &vec![240; 96], dims).unwrap();

            let cancel = AtomicBool::new(false);
            let runner = Runner {
                cancel: &cancel,
                deadline: Instant::now() + Duration::from_secs(10),
            };
            // 2.0s + 1.5s + 2.0s = 5.5s = 55 ticks at 10 fps (165 frames at 30 fps).
            let rate = assemble_sequence(
                &attempt,
                &[
                    TimelineSegment {
                        base_ppm: seg1,
                        duration_frames: 60,
                    },
                    TimelineSegment {
                        base_ppm: seg2,
                        duration_frames: 45,
                    },
                    TimelineSegment {
                        base_ppm: seg3,
                        duration_frames: 60,
                    },
                ],
                dims,
                transition,
                500,
                true,
                true,
                &runner,
                &Control::default(),
            )
            .unwrap();
            assert_eq!(rate, "10");
            assert!(dir.path().join("000055.ppm").exists());
            assert!(!dir.path().join("000056.ppm").exists());
        }
    }
}
