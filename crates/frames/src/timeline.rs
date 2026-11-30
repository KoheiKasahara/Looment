//! Frame-by-frame recipe for a sequence of segments at 30 fps.
//!
//! The transition lengths follow the image-sequence renderer exactly (they
//! are computed in 100 ms ticks and never take more than half of either
//! neighbouring segment), so adding motion never changes a video's length.

/// Frames per 100 ms tick at 30 fps.
const FRAMES_PER_TICK: u32 = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransitionKind {
    Crossfade,
    FadeBlack,
    SlideLeft,
}

/// One picture taken from a segment. `local` is the frame index inside the
/// segment; transitions may ask for indices just before 0 or past the end,
/// which a moving picture can extrapolate and a still or clip clamps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layer {
    pub segment: usize,
    pub local: i64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mix {
    pub kind: TransitionKind,
    /// Progress through the transition in (0, 1).
    pub t: f64,
    /// `None` is black.
    pub from: Option<Layer>,
    pub to: Option<Layer>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Frame {
    Single(Layer),
    Mix(Mix),
}

#[derive(Clone, Debug)]
pub struct Timeline {
    frames: Vec<Frame>,
}

impl Timeline {
    /// `segments` holds each segment's length in 30 fps frames (multiples of
    /// 3). `transition` is `None` for hard cuts.
    pub fn new(
        segments: &[u32],
        transition: Option<(TransitionKind, u32)>,
        has_opening: bool,
        has_ending: bool,
    ) -> Option<Self> {
        if segments
            .iter()
            .any(|&len| !len.is_multiple_of(FRAMES_PER_TICK))
        {
            return None;
        }
        Self::with_frame_lengths(segments, transition, has_opening, has_ending)
    }

    /// As `new`, but segments may be any whole number of frames, as when cuts
    /// are moved onto beats. Transitions still last whole 100 ms ticks; the
    /// odd frames are held.
    pub fn with_frame_lengths(
        segments: &[u32],
        transition: Option<(TransitionKind, u32)>,
        has_opening: bool,
        has_ending: bool,
    ) -> Option<Self> {
        if segments.is_empty() || segments.contains(&0) {
            return None;
        }
        let total: u64 = segments.iter().map(|&len| u64::from(len)).sum();
        let mut frames = Vec::with_capacity(total as usize);
        let Some((kind, transition_ms)) = transition else {
            for (segment, &len) in segments.iter().enumerate() {
                for local in 0..len {
                    frames.push(Frame::Single(Layer {
                        segment,
                        local: i64::from(local),
                    }));
                }
            }
            return Some(Self { frames });
        };

        let ticks: Vec<u32> = segments.iter().map(|len| len / FRAMES_PER_TICK).collect();
        let requested = transition_ms / 100;
        let boundaries = segments.len() - 1;
        let mut pre = vec![0_u32; boundaries];
        let mut post = vec![0_u32; boundaries];
        for i in 0..boundaries {
            let len = requested.min(ticks[i] / 2).min(ticks[i + 1] / 2);
            pre[i] = (len / 2) * FRAMES_PER_TICK;
            post[i] = (len - len / 2) * FRAMES_PER_TICK;
        }
        let fade_in = if has_opening {
            requested.min(ticks[0] / 3) * FRAMES_PER_TICK
        } else {
            0
        };
        let fade_out = if has_ending {
            requested.min(ticks[segments.len() - 1] / 3) * FRAMES_PER_TICK
        } else {
            0
        };
        let progress = |f: u32, len: u32| (f64::from(f) + 0.5) / f64::from(len);

        for (i, &len) in segments.iter().enumerate() {
            let head = if i == 0 { fade_in } else { post[i - 1] };
            let tail = if i + 1 == segments.len() {
                fade_out
            } else {
                pre[i]
            };
            if i == 0 {
                for f in 0..fade_in {
                    frames.push(Frame::Mix(Mix {
                        kind: TransitionKind::Crossfade,
                        t: progress(f, fade_in),
                        from: None,
                        to: Some(Layer {
                            segment: 0,
                            local: i64::from(f),
                        }),
                    }));
                }
            }
            for local in head..len.saturating_sub(tail) {
                frames.push(Frame::Single(Layer {
                    segment: i,
                    local: i64::from(local),
                }));
            }
            if i + 1 < segments.len() {
                let span = pre[i] + post[i];
                for f in 0..span {
                    frames.push(Frame::Mix(Mix {
                        kind,
                        t: progress(f, span),
                        from: Some(Layer {
                            segment: i,
                            local: i64::from(len - pre[i] + f),
                        }),
                        to: Some(Layer {
                            segment: i + 1,
                            local: i64::from(f) - i64::from(pre[i]),
                        }),
                    }));
                }
            } else {
                for f in 0..fade_out {
                    frames.push(Frame::Mix(Mix {
                        kind: TransitionKind::Crossfade,
                        t: progress(f, fade_out),
                        from: Some(Layer {
                            segment: i,
                            local: i64::from(len - fade_out + f),
                        }),
                        to: None,
                    }));
                }
            }
        }
        (frames.len() as u64 == total).then_some(Self { frames })
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }

    /// The last output frame index that uses each segment, so a streaming
    /// consumer can release a segment's pixels as soon as possible.
    pub fn last_use(&self, segments: usize) -> Vec<usize> {
        let mut last = vec![0; segments];
        for (index, frame) in self.frames.iter().enumerate() {
            let mut touch = |layer: Option<Layer>| {
                if let Some(layer) = layer {
                    last[layer.segment] = index;
                }
            };
            match *frame {
                Frame::Single(layer) => touch(Some(layer)),
                Frame::Mix(mix) => {
                    touch(mix.from);
                    touch(mix.to);
                }
            }
        }
        last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_cover_every_frame_in_order() {
        let timeline = Timeline::new(&[6, 3], None, false, false).unwrap();
        assert_eq!(timeline.len(), 9);
        assert_eq!(
            timeline.frames()[6],
            Frame::Single(Layer {
                segment: 1,
                local: 0
            })
        );
    }

    #[test]
    fn transitions_keep_the_total_length() {
        for kind in [
            TransitionKind::Crossfade,
            TransitionKind::FadeBlack,
            TransitionKind::SlideLeft,
        ] {
            // 2.0 s + 1.5 s + 2.0 s, matching the image-sequence renderer test.
            let timeline = Timeline::new(&[60, 45, 60], Some((kind, 500)), true, true).unwrap();
            assert_eq!(timeline.len(), 165);
            let mixes = timeline
                .frames()
                .iter()
                .filter(|frame| matches!(frame, Frame::Mix(_)))
                .count();
            // Two 0.5 s transitions plus 0.5 s fade in and out, at 30 fps.
            assert_eq!(mixes, 15 * 4);
        }
    }

    #[test]
    fn transition_layers_run_continuously_across_the_boundary() {
        let timeline = Timeline::new(
            &[30, 30],
            Some((TransitionKind::Crossfade, 600)),
            false,
            false,
        )
        .unwrap();
        let mixes: Vec<_> = timeline
            .frames()
            .iter()
            .filter_map(|frame| match frame {
                Frame::Mix(mix) => Some(*mix),
                Frame::Single(_) => None,
            })
            .collect();
        // min(6 ticks, 10/2, 10/2) = 5 ticks: 2 before the cut, 3 after.
        assert_eq!(mixes.len(), 15);
        assert_eq!(mixes[0].from.unwrap().local, 24);
        assert_eq!(mixes[0].to.unwrap().local, -6);
        assert_eq!(mixes[14].from.unwrap().local, 38);
        assert_eq!(mixes[14].to.unwrap().local, 8);
        // The second segment's hold starts where its transition ended.
        let first_hold = timeline
            .frames()
            .iter()
            .find_map(|frame| match frame {
                Frame::Single(layer) if layer.segment == 1 => Some(layer.local),
                _ => None,
            })
            .unwrap();
        assert_eq!(first_hold, 9);
        assert!(mixes.windows(2).all(|pair| pair[0].t < pair[1].t));
    }

    #[test]
    fn rejects_partial_ticks() {
        assert!(Timeline::new(&[31], None, false, false).is_none());
        assert!(Timeline::new(&[], None, false, false).is_none());
    }

    #[test]
    fn beat_aligned_lengths_keep_every_frame() {
        // 1 s photos whose cuts moved by a frame or two.
        let lengths = [29, 32, 28, 31];
        for transition in [None, Some((TransitionKind::Crossfade, 500))] {
            let timeline = Timeline::with_frame_lengths(&lengths, transition, true, false).unwrap();
            assert_eq!(timeline.len(), 120);
            let last = timeline.last_use(4);
            assert_eq!(last[3], 119);
        }
        assert!(Timeline::with_frame_lengths(&[30, 0], None, false, false).is_none());
    }

    #[test]
    fn last_use_tracks_transition_overlap() {
        let timeline = Timeline::new(
            &[30, 30],
            Some((TransitionKind::Crossfade, 600)),
            false,
            false,
        )
        .unwrap();
        let last = timeline.last_use(2);
        assert_eq!(last[1], 59);
        assert_eq!(last[0], 24 + 14);
    }
}
