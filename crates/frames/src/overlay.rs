//! Fixed caption and date overlays for moving pictures.
//!
//! The text renderer only darkens and alpha-blends, so drawing the same text
//! onto an all-black and an all-white frame describes it completely as
//! `out = black + pixel * (white - black) / 255`. That lets the text be drawn
//! once and laid over every frame of a moving photo or video clip.

pub struct Overlay {
    offset: Vec<u8>,
    gain: Vec<u8>,
}

impl Overlay {
    /// Build from the same overlay drawn onto black and onto white frames.
    pub fn from_black_white(black: Vec<u8>, white: &[u8]) -> Option<Self> {
        if black.len() != white.len() || black.iter().zip(white).any(|(b, w)| w < b) {
            return None;
        }
        let gain = black.iter().zip(white).map(|(b, w)| w - b).collect();
        Some(Self {
            offset: black,
            gain,
        })
    }

    pub fn apply(&self, frame: &mut [u8]) {
        for ((px, &offset), &gain) in frame.iter_mut().zip(&self.offset).zip(&self.gain) {
            if gain == 255 && offset == 0 {
                continue;
            }
            *px =
                (u32::from(offset) + (u32::from(*px) * u32::from(gain) + 127) / 255).min(255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for the text renderer: darken by half, then paint a
    /// half-transparent white dot on pixel 1.
    fn draw(frame: &mut [u8]) {
        for px in frame.iter_mut() {
            *px /= 2;
        }
        for px in &mut frame[3..6] {
            *px = ((u32::from(*px) + 255) / 2) as u8;
        }
    }

    #[test]
    fn reproduces_affine_drawing_on_any_frame() {
        let mut black = vec![0_u8; 9];
        let mut white = vec![255_u8; 9];
        draw(&mut black);
        draw(&mut white);
        let overlay = Overlay::from_black_white(black, &white).unwrap();
        for value in [0_u8, 40, 128, 255] {
            let mut direct = vec![value; 9];
            draw(&mut direct);
            let mut layered = vec![value; 9];
            overlay.apply(&mut layered);
            for (d, l) in direct.iter().zip(&layered) {
                assert!(d.abs_diff(*l) <= 1, "{value}: {direct:?} vs {layered:?}");
            }
        }
    }
}
