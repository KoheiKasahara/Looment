//! Slow zoom and pan ("Ken Burns") over a still frame.

/// Zoom and drift for one photo. Centres are fractions of the frame size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KenBurns {
    pub start_zoom: f64,
    pub end_zoom: f64,
    pub start_center: (f64, f64),
    pub end_center: (f64, f64),
}

/// Strongest zoom used. Kept small so photos stay sharp and nobody feels seasick.
const ZOOM: f64 = 1.12;

impl KenBurns {
    /// A fixed, varied pattern chosen by slot position so neighbouring photos
    /// move differently and the same plan always moves the same way.
    pub fn for_position(position: u32) -> Self {
        let drift = 0.025;
        match position % 4 {
            0 => Self {
                start_zoom: 1.0,
                end_zoom: ZOOM,
                start_center: (0.5, 0.5),
                end_center: (0.5 + drift, 0.5 - drift),
            },
            1 => Self {
                start_zoom: ZOOM,
                end_zoom: 1.0,
                start_center: (0.5 - drift, 0.5),
                end_center: (0.5, 0.5),
            },
            2 => Self {
                start_zoom: 1.0,
                end_zoom: ZOOM,
                start_center: (0.5, 0.5),
                end_center: (0.5 - drift, 0.5 + drift),
            },
            _ => Self {
                start_zoom: ZOOM,
                end_zoom: 1.0,
                start_center: (0.5 + drift, 0.5 + drift),
                end_center: (0.5, 0.5),
            },
        }
    }

    /// Zoom and centre (in pixels) at progress `t`. Values slightly outside
    /// 0..1 are allowed during transitions; the view never leaves the photo.
    pub fn at(&self, t: f64, (width, height): (u32, u32)) -> (f64, (f64, f64)) {
        let t = t.clamp(-0.25, 1.25);
        let eased = t; // Constant speed reads as calmer than easing for slow drifts.
        let zoom = (self.start_zoom + (self.end_zoom - self.start_zoom) * eased)
            .clamp(1.0, self.start_zoom.max(self.end_zoom));
        let fx = self.start_center.0 + (self.end_center.0 - self.start_center.0) * eased;
        let fy = self.start_center.1 + (self.end_center.1 - self.start_center.1) * eased;
        let (w, h) = (f64::from(width), f64::from(height));
        let half_w = w / (2.0 * zoom);
        let half_h = h / (2.0 * zoom);
        let cx = (fx * w).clamp(half_w, w - half_w);
        let cy = (fy * h).clamp(half_h, h - half_h);
        (zoom, (cx, cy))
    }
}

/// Bilinear zoom of `src` about `center` into `out` (both packed RGB8 of
/// `dimensions`). The mapping is axis-aligned, so coordinates are computed
/// once per row and column.
pub fn sample_zoom(
    src: &[u8],
    (width, height): (u32, u32),
    zoom: f64,
    (cx, cy): (f64, f64),
    out: &mut [u8],
) {
    let axis = |size: u32, center: f64| -> Vec<(usize, usize, u32)> {
        (0..size)
            .map(|i| {
                let s = center + (f64::from(i) + 0.5 - f64::from(size) / 2.0) / zoom - 0.5;
                let s = s.clamp(0.0, f64::from(size - 1));
                let i0 = s.floor() as usize;
                let i1 = (i0 + 1).min(size as usize - 1);
                let weight = ((s - i0 as f64) * 256.0).round() as u32;
                (i0, i1, weight.min(256))
            })
            .collect()
    };
    let columns = axis(width, cx);
    let rows = axis(height, cy);
    let stride = width as usize * 3;
    for (y, &(y0, y1, wy)) in rows.iter().enumerate() {
        let top = &src[y0 * stride..(y0 + 1) * stride];
        let bottom = &src[y1 * stride..(y1 + 1) * stride];
        let line = &mut out[y * stride..(y + 1) * stride];
        for (x, &(x0, x1, wx)) in columns.iter().enumerate() {
            for c in 0..3 {
                let a = u32::from(top[x0 * 3 + c]);
                let b = u32::from(top[x1 * 3 + c]);
                let d = u32::from(bottom[x0 * 3 + c]);
                let e = u32::from(bottom[x1 * 3 + c]);
                let upper = a * (256 - wx) + b * wx;
                let lower = d * (256 - wx) + e * wx;
                line[x * 3 + c] = ((upper * (256 - wy) + lower * wy + (1 << 15)) >> 16) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_zoom_copies_the_frame() {
        let dims = (6, 4);
        let src: Vec<u8> = (0..6 * 4 * 3).map(|v| (v * 3) as u8).collect();
        let mut out = vec![0; src.len()];
        sample_zoom(&src, dims, 1.0, (3.0, 2.0), &mut out);
        assert_eq!(out, src);
    }

    #[test]
    fn view_stays_inside_the_photo() {
        let motion = KenBurns::for_position(0);
        for step in -10..=30 {
            let t = f64::from(step) / 20.0;
            let (zoom, (cx, cy)) = motion.at(t, (1920, 1080));
            assert!((1.0..=ZOOM + 1e-9).contains(&zoom));
            assert!(cx - 960.0 / zoom >= -1e-6 && cx + 960.0 / zoom <= 1920.0 + 1e-6);
            assert!(cy - 540.0 / zoom >= -1e-6 && cy + 540.0 / zoom <= 1080.0 + 1e-6);
        }
    }

    #[test]
    fn zoom_enlarges_the_centre() {
        // A white dot in the middle of black grows when zoomed in.
        let dims = (40, 40);
        let mut src = vec![0_u8; 40 * 40 * 3];
        for y in 18..22 {
            for x in 18..22 {
                src[(y * 40 + x) * 3..(y * 40 + x) * 3 + 3].fill(255);
            }
        }
        let mut out = vec![0; src.len()];
        sample_zoom(&src, dims, 2.0, (20.0, 20.0), &mut out);
        let lit = |buf: &[u8]| buf.chunks(3).filter(|p| p[0] > 128).count();
        assert!(lit(&out) > lit(&src) * 3);
    }

    #[test]
    fn neighbours_move_differently() {
        assert_ne!(KenBurns::for_position(0), KenBurns::for_position(1));
        assert_eq!(KenBurns::for_position(2), KenBurns::for_position(6));
    }
}
