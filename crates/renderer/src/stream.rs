//! Frame-by-frame composition for moving photos and video clips.
//!
//! Every 30 fps output frame is composed here and written to the extended
//! encoder's standard input, so no per-frame files are stored. Still photos
//! are staged as fitted PPMs beforehand; clips are decoded one at a time
//! while the encoder runs, and each decoded clip is deleted once its last
//! frame (including transition overlap) has been written.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
};

use image::RgbImage;
use momentia_frames::{Frame, KenBurns, Layer, Overlay, Timeline, TransitionKind};

use crate::{
    Control, Error, Phase, PhotoFit, Preset, TitleSlide, Transition, VerifiedEncoder,
    compose::read_ppm_rgb, text, winfs::Directory, winjob::Runner,
};

pub(crate) struct Text {
    pub caption: Option<String>,
    pub capture_label: Option<String>,
}

pub(crate) enum Source {
    Slide(TitleSlide),
    Photo {
        ppm: PathBuf,
        text: Text,
        motion: Option<KenBurns>,
    },
    /// `name.bin` is the copied clip in the attempt directory.
    Clip { name: String, text: Text },
}

pub(crate) struct Job<'a> {
    pub encoder: &'a VerifiedEncoder,
    pub runner: &'a Runner<'a>,
    pub attempt: &'a Directory,
    pub preset: Preset,
    pub fit: PhotoFit,
    pub transition: Transition,
    pub transition_duration_ms: u32,
    pub has_opening: bool,
    pub has_ending: bool,
    pub soundtrack: bool,
    pub control: &'a Control,
}

enum Loaded {
    Still(Vec<u8>),
    Moving {
        base: Vec<u8>,
        overlay: Option<Overlay>,
        motion: KenBurns,
        frames: u32,
    },
    Clip {
        file: File,
        path: PathBuf,
        size: (u32, u32),
        count: u64,
        overlay: Option<Overlay>,
    },
}

pub(crate) fn render(job: &Job<'_>, sources: Vec<Source>, lengths: &[u32]) -> Result<(), Error> {
    let transition = match job.transition {
        Transition::None => None,
        Transition::Crossfade => Some(TransitionKind::Crossfade),
        Transition::FadeBlack => Some(TransitionKind::FadeBlack),
        Transition::SlideLeft => Some(TransitionKind::SlideLeft),
    }
    .map(|kind| (kind, job.transition_duration_ms));
    let timeline = Timeline::new(lengths, transition, job.has_opening, job.has_ending)
        .ok_or(Error::InvalidManifest)?;
    if sources.len() != lengths.len() {
        return Err(Error::InvalidManifest);
    }
    let total = u32::try_from(timeline.len()).map_err(|_| Error::InvalidManifest)?;
    let last_use = timeline.last_use(sources.len());
    job.encoder.encode_stream(
        job.runner,
        job.attempt,
        job.preset,
        total,
        job.soundtrack,
        |stdin| {
            let mut composer = Composer {
                job,
                sources: &sources,
                lengths,
                loaded: HashMap::new(),
                dimensions: job.preset.dimensions(),
            };
            let bytes = frame_bytes(job.preset.dimensions());
            let mut out = vec![0_u8; bytes];
            let mut from = vec![0_u8; bytes];
            let mut to = vec![0_u8; bytes];
            for (index, frame) in timeline.frames().iter().enumerate() {
                job.runner.check()?;
                match *frame {
                    Frame::Single(layer) => composer.layer(layer, &mut out)?,
                    Frame::Mix(mix) => {
                        let a = match mix.from {
                            Some(layer) => {
                                composer.layer(layer, &mut from)?;
                                Some(from.as_slice())
                            }
                            None => None,
                        };
                        let b = match mix.to {
                            Some(layer) => {
                                composer.layer(layer, &mut to)?;
                                Some(to.as_slice())
                            }
                            None => None,
                        };
                        momentia_frames::mix(mix.kind, mix.t, a, b, composer.dimensions, &mut out);
                    }
                }
                stdin.write_all(&out)?;
                job.control.set(Phase::Encode, index as u32 + 1, total);
                for (segment, &last) in last_use.iter().enumerate() {
                    if last == index {
                        composer.release(segment);
                    }
                }
            }
            stdin.flush()?;
            Ok(())
        },
    )
}

fn frame_bytes((width, height): (u32, u32)) -> usize {
    width as usize * height as usize * 3
}

struct Composer<'a> {
    job: &'a Job<'a>,
    sources: &'a [Source],
    lengths: &'a [u32],
    loaded: HashMap<usize, Loaded>,
    dimensions: (u32, u32),
}

impl Composer<'_> {
    fn layer(&mut self, layer: Layer, out: &mut [u8]) -> Result<(), Error> {
        if !self.loaded.contains_key(&layer.segment) {
            let loaded = self.load(layer.segment)?;
            self.loaded.insert(layer.segment, loaded);
        }
        let dimensions = self.dimensions;
        let fit = self.job.fit;
        match self
            .loaded
            .get_mut(&layer.segment)
            .ok_or(Error::InvalidManifest)?
        {
            Loaded::Still(pixels) => out.copy_from_slice(pixels),
            Loaded::Moving {
                base,
                overlay,
                motion,
                frames,
            } => {
                let t = (layer.local as f64 + 0.5) / f64::from(*frames);
                let (zoom, center) = motion.at(t, dimensions);
                momentia_frames::sample_zoom(base, dimensions, zoom, center, out);
                if let Some(overlay) = overlay {
                    overlay.apply(out);
                }
            }
            Loaded::Clip {
                file,
                size,
                count,
                overlay,
                ..
            } => {
                let index = layer.local.clamp(0, *count as i64 - 1) as u64;
                let length = frame_bytes(*size);
                let mut raw = vec![0_u8; length];
                file.seek(SeekFrom::Start(index * length as u64))?;
                file.read_exact(&mut raw)?;
                let frame = RgbImage::from_raw(size.0, size.1, raw).ok_or(Error::VideoClip)?;
                let fitted = if *size == dimensions {
                    frame
                } else {
                    momentia_image_poc::fit_rgb(&frame, dimensions, fit.image())
                };
                out.copy_from_slice(fitted.as_raw());
                if let Some(overlay) = overlay {
                    overlay.apply(out);
                }
            }
        }
        Ok(())
    }

    fn release(&mut self, segment: usize) {
        if let Some(Loaded::Clip { file, path, .. }) = self.loaded.remove(&segment) {
            drop(file);
            let _ = fs::remove_file(path);
        }
    }

    fn load(&self, segment: usize) -> Result<Loaded, Error> {
        let dimensions = self.dimensions;
        match &self.sources[segment] {
            Source::Slide(slide) => Ok(Loaded::Still(text::render_title_slide(slide, dimensions)?)),
            Source::Photo { ppm, text, motion } => {
                let mut base = read_ppm_rgb(ppm, dimensions)?;
                let overlay = overlay(text, dimensions)?;
                match motion {
                    None => {
                        if let Some(overlay) = &overlay {
                            overlay.apply(&mut base);
                        }
                        Ok(Loaded::Still(base))
                    }
                    Some(motion) => Ok(Loaded::Moving {
                        base,
                        overlay,
                        motion: *motion,
                        frames: self.lengths[segment],
                    }),
                }
            }
            Source::Clip { name, text } => self.decode(segment, name, text),
        }
    }

    fn decode(&self, segment: usize, name: &str, text: &Text) -> Result<Loaded, Error> {
        let job = self.job;
        let input = format!("{name}.bin");
        let output = format!("{name}.rgb");
        let info = job.encoder.probe_clip(job.runner, job.attempt, &input)?;
        let frames = self.lengths[segment];
        let clip_ms = frames / 3 * 100;
        // Cut from the middle, where phone videos usually have the moment.
        let start_ms = info.duration_ms.saturating_sub(clip_ms) / 2;
        let size = clip_size((info.width, info.height), self.dimensions, job.fit);
        job.encoder.decode_clip(
            job.runner,
            job.attempt,
            &input,
            start_ms,
            frames,
            size,
            &output,
        )?;
        // The decoded frames are all that is needed from here on.
        fs::remove_file(job.attempt.path().join(&input))?;
        let path = job.attempt.path().join(&output);
        let file = File::open(&path)?;
        let count = file.metadata()?.len() / frame_bytes(size) as u64;
        if count == 0 {
            return Err(Error::VideoClip);
        }
        Ok(Loaded::Clip {
            file,
            path,
            size,
            count,
            overlay: overlay(text, self.dimensions)?,
        })
    }
}

/// Decode size for a clip: inside the frame, or covering it for `Fill`, so
/// the later fit only crops or pads. Even sizes keep the scaler exact.
fn clip_size((width, height): (u32, u32), (fw, fh): (u32, u32), fit: PhotoFit) -> (u32, u32) {
    let (w, h) = (f64::from(width), f64::from(height));
    let contain = (f64::from(fw) / w).min(f64::from(fh) / h);
    let cover = (f64::from(fw) / w).max(f64::from(fh) / h);
    let scale = if fit == PhotoFit::Fill { cover } else { contain };
    let even = |value: f64, limit: u32| -> u32 {
        let value = ((value / 2.0).round() as u32 * 2).max(2);
        if fit == PhotoFit::Fill {
            value.max(limit)
        } else {
            value.min(limit)
        }
    };
    (even(w * scale, fw), even(h * scale, fh))
}

/// The caption and date drawn once and kept as a layer over moving frames.
fn overlay(text: &Text, dimensions: (u32, u32)) -> Result<Option<Overlay>, Error> {
    if text.caption.is_none() && text.capture_label.is_none() {
        return Ok(None);
    }
    let bytes = frame_bytes(dimensions);
    let mut black = vec![0_u8; bytes];
    let mut white = vec![255_u8; bytes];
    for frame in [&mut black, &mut white] {
        text::overlay_photo_text(
            frame,
            dimensions,
            text.caption.as_deref(),
            text.capture_label.as_deref(),
        )?;
    }
    Overlay::from_black_white(black, &white)
        .map(Some)
        .ok_or(Error::InvalidVideo)
}
