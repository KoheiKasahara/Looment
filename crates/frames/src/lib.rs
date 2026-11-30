//! Platform-independent frame math for the streaming renderer: the per-frame
//! timeline (cuts, transitions and fades), slow zoom-and-pan over still
//! photos, fixed text overlays applied on top of moving pictures, the
//! soundtrack filters, and beat tracking that moves cuts onto the music.
//!
//! Everything here works on packed RGB8 buffers or s16le PCM and is
//! deterministic, so the same plan always produces the same frames.

pub mod audio;
pub mod beats;
mod motion;
mod overlay;
mod timeline;

pub use motion::{KenBurns, sample_zoom};
pub use overlay::Overlay;
pub use timeline::{Frame, Layer, Mix, Timeline, TransitionKind};

/// Linear blend of two equal-length RGB buffers; `w_b` is 0..=256.
pub fn blend_rgb(a: &[u8], b: &[u8], w_b: u32, out: &mut [u8]) {
    let w_a = 256 - w_b.min(256);
    for ((dst, &pa), &pb) in out.iter_mut().zip(a.iter()).zip(b.iter()) {
        *dst = ((u32::from(pa) * w_a + u32::from(pb) * w_b.min(256) + 128) >> 8) as u8;
    }
}

/// Scale every channel by `factor`/256 (fade to or from black).
pub fn scale_rgb(src: &[u8], factor: u32, out: &mut [u8]) {
    for (dst, &p) in out.iter_mut().zip(src.iter()) {
        *dst = ((u32::from(p) * factor.min(256) + 128) >> 8) as u8;
    }
}

/// `a` moves out to the left while `b` enters from the right by `shift` pixels.
pub fn slide_left_rgb(a: &[u8], b: &[u8], (width, height): (u32, u32), shift: u32, out: &mut [u8]) {
    let shift = shift.min(width);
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

/// Decode size for a video clip of `source` size so that fitting it into
/// `frame` afterwards only pads (`cover == false`) or crops (`cover == true`).
/// Sizes are even, which keeps the scaler exact for 4:2:0 video.
pub fn clip_size((width, height): (u32, u32), (fw, fh): (u32, u32), cover: bool) -> (u32, u32) {
    let (w, h) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let contain = (f64::from(fw) / w).min(f64::from(fh) / h);
    let fill = (f64::from(fw) / w).max(f64::from(fh) / h);
    let scale = if cover { fill } else { contain };
    let even = |value: f64, limit: u32| -> u32 {
        let value = ((value / 2.0).round() as u32 * 2).max(2);
        if cover {
            value.max(limit)
        } else {
            value.min(limit)
        }
    };
    (even(w * scale, fw), even(h * scale, fh))
}

pub fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Mix two already rendered layers into `out` for one transition frame.
/// `None` stands for a black frame.
pub fn mix(
    kind: TransitionKind,
    t: f64,
    a: Option<&[u8]>,
    b: Option<&[u8]>,
    dimensions: (u32, u32),
    out: &mut [u8],
) {
    let eased = smoothstep(t);
    let black = |out: &mut [u8]| out.fill(0);
    match kind {
        TransitionKind::Crossfade => match (a, b) {
            (Some(a), Some(b)) => {
                blend_rgb(a, b, (eased * 256.0).round().clamp(0.0, 256.0) as u32, out)
            }
            (Some(a), None) => scale_rgb(a, ((1.0 - eased) * 256.0).round() as u32, out),
            (None, Some(b)) => scale_rgb(b, (eased * 256.0).round() as u32, out),
            (None, None) => black(out),
        },
        TransitionKind::FadeBlack => {
            if t < 0.5 {
                let keep = ((1.0 - smoothstep(t * 2.0)) * 256.0).round() as u32;
                match a {
                    Some(a) => scale_rgb(a, keep, out),
                    None => black(out),
                }
            } else {
                let keep = (smoothstep((t - 0.5) * 2.0) * 256.0).round() as u32;
                match b {
                    Some(b) => scale_rgb(b, keep, out),
                    None => black(out),
                }
            }
        }
        TransitionKind::SlideLeft => {
            let shift = (eased * f64::from(dimensions.0))
                .round()
                .clamp(0.0, f64::from(dimensions.0)) as u32;
            match (a, b) {
                (Some(a), Some(b)) => slide_left_rgb(a, b, dimensions, shift, out),
                _ => mix(TransitionKind::Crossfade, t, a, b, dimensions, out),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossfade_from_black_reaches_target() {
        let b = vec![200_u8; 12];
        let mut out = vec![0; 12];
        mix(
            TransitionKind::Crossfade,
            1.0,
            None,
            Some(&b),
            (2, 2),
            &mut out,
        );
        assert_eq!(out, b);
        mix(
            TransitionKind::Crossfade,
            0.0,
            None,
            Some(&b),
            (2, 2),
            &mut out,
        );
        assert!(out.iter().all(|&v| v == 0));
    }

    #[test]
    fn clip_sizes_fit_or_cover_the_frame() {
        // A portrait phone clip in a landscape movie.
        assert_eq!(clip_size((1080, 1920), (1920, 1080), false), (608, 1080));
        assert_eq!(clip_size((1080, 1920), (1920, 1080), true), (1920, 3414));
        // 4K landscape into 1080p keeps the frame size exactly.
        assert_eq!(clip_size((3840, 2160), (1920, 1080), false), (1920, 1080));
        // A square clip in a square frame.
        assert_eq!(clip_size((720, 720), (1080, 1080), true), (1080, 1080));
    }

    #[test]
    fn slide_shifts_rows() {
        let a = vec![10_u8; 4 * 3];
        let b = vec![90_u8; 4 * 3];
        let mut out = vec![0; 12];
        slide_left_rgb(&a, &b, (4, 1), 1, &mut out);
        assert_eq!(&out[..9], &[10; 9]);
        assert_eq!(&out[9..], &[90; 3]);
    }
}
