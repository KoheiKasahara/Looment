use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::{Component, Path},
};

use image::{
    ColorType, ExtendedColorType, ImageDecoder, ImageEncoder, Limits,
    codecs::png::{CompressionType, FilterType, PngDecoder, PngEncoder},
};
use looment_images::{WorkerBudget, decode_verified};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    AssetKey, Error, Manifest, Slot, SourceLocation, VerifiedEncoder, overlaps,
    soundtrack::{
        SOUNDTRACK_PROCESSING, Soundtrack, SoundtrackReceipt, pcm_bytes, samples_for_duration_ms,
    },
    text, transfer,
    winfs::Directory,
    winjob::Runner,
    write_atomic,
};

const MAX_PNG: u64 = 16 * 1024 * 1024;

pub(crate) struct Stage<'a> {
    pub job: &'a Directory,
    pub attempt: &'a Directory,
    pub manifest: &'a Manifest,
    pub budget: &'a WorkerBudget,
    pub runner: &'a Runner<'a>,
    pub output: &'a Path,
    pub work_root: &'a Path,
    pub encoder_root: &'a Path,
}

impl Stage<'_> {
    pub(crate) fn process(
        &self,
        slot: &Slot,
        ppm_stem: &str,
        locate: &mut impl FnMut(AssetKey) -> Option<SourceLocation>,
    ) -> Result<bool, Error> {
        self.process_frame(slot, ppm_stem, locate, true)
    }

    /// The fitted photo without its caption or date, for frames that move
    /// under a fixed text overlay.
    pub(crate) fn process_base(
        &self,
        slot: &Slot,
        ppm_stem: &str,
        locate: &mut impl FnMut(AssetKey) -> Option<SourceLocation>,
    ) -> Result<bool, Error> {
        self.process_frame(slot, ppm_stem, locate, false)
    }

    /// Stage a side-by-side pair of two portrait photo slots into `{ppm_stem}.ppm`.
    pub(crate) fn process_pair(
        &self,
        left: &Slot,
        right: &Slot,
        ppm_stem: &str,
        locate: &mut impl FnMut(AssetKey) -> Option<SourceLocation>,
        with_text: bool,
    ) -> Result<(), Error> {
        let (width, height) = self.manifest.dimensions;
        let fit = self.manifest.plan.photo_fit;
        let panel_dims = looment_images::pair_panel_dimensions((width, height));
        let left_path = self.snapshot(left, locate)?;
        let left_img = decode_verified(left_path.as_ref(), left.sha256, self.budget)
            .map_err(|reason| Error::Image {
                position: left.position,
                reason,
            })?
            .into_panel(panel_dims, fit.image(), left.focus)
            .map_err(|reason| Error::Image {
                position: left.position,
                reason,
            })?
            .into_image();
        drop(left_path);
        let right_path = self.snapshot(right, locate)?;
        let right_img = decode_verified(right_path.as_ref(), right.sha256, self.budget)
            .map_err(|reason| Error::Image {
                position: right.position,
                reason,
            })?
            .into_panel(panel_dims, fit.image(), right.focus)
            .map_err(|reason| Error::Image {
                position: right.position,
                reason,
            })?
            .into_image();
        drop(right_path);
        let mut frame =
            looment_images::join_side_by_side(&left_img, &right_img, (width, height)).into_raw();
        if with_text {
            let caption =
                crate::combine_captions(left.caption.as_deref(), right.caption.as_deref());
            let label = left
                .capture_label
                .as_deref()
                .or(right.capture_label.as_deref());
            text::overlay_photo_text(&mut frame, (width, height), caption.as_deref(), label)?;
        }
        self.write_ppm(ppm_stem, &frame, (width, height))?;
        Ok(())
    }

    /// Copy a video slot's exact bytes into the attempt as `name`.
    pub(crate) fn snapshot_clip(
        &self,
        slot: &Slot,
        name: &str,
        locate: &mut impl FnMut(AssetKey) -> Option<SourceLocation>,
    ) -> Result<(), Error> {
        let path = self.snapshot(slot, locate)?;
        path.persist(self.attempt.path().join(name))
            .map_err(|error| Error::from(error.error))?;
        Ok(())
    }

    fn process_frame(
        &self,
        slot: &Slot,
        ppm_stem: &str,
        locate: &mut impl FnMut(AssetKey) -> Option<SourceLocation>,
        with_text: bool,
    ) -> Result<bool, Error> {
        let (width, height) = self.manifest.dimensions;
        let fit = self.manifest.plan.photo_fit;
        let overlay = |pixels: &mut Vec<u8>| -> Result<(), Error> {
            if with_text {
                text::overlay_photo_text(
                    pixels,
                    (width, height),
                    slot.caption.as_deref(),
                    slot.capture_label.as_deref(),
                )?;
            }
            Ok(())
        };
        let cache_stem = format!("{:06}", slot.position + 1);
        let png_name = format!("{cache_stem}.png");
        let receipt_name = format!("{cache_stem}.json");

        if let Some(mut pixels) = self.cache(&png_name, &receipt_name, slot) {
            overlay(&mut pixels)?;
            self.write_ppm(ppm_stem, &pixels, (width, height))?;
            return Ok(true);
        }

        let path = self.snapshot(slot, locate)?;
        let image = decode_verified(path.as_ref(), slot.sha256, self.budget).map_err(|reason| {
            Error::Image {
                position: slot.position,
                reason,
            }
        })?;
        let pixels = image
            .into_frame_at((width, height), fit.image(), slot.focus)
            .map_err(|reason| Error::Image {
                position: slot.position,
                reason,
            })?;

        let mut png = Vec::new();
        PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Adaptive)
            .write_image(pixels.as_rgb8(), width, height, ExtendedColorType::Rgb8)
            .map_err(|_| Error::InvalidVideo)?;
        let receipt = Receipt {
            original_sha256: slot.sha256,
            original_bytes: slot.byte_length,
            png_sha256: Sha256::digest(&png).into(),
            png_bytes: png.len() as u64,
            normalization: slot_normalization(fit, slot.focus),
            dimensions: (width, height),
        };
        let receipt = serde_json::to_vec(&receipt).map_err(|_| Error::InvalidManifest)?;
        self.runner.check()?;
        // A crash between these replacements leaves a mismatched receipt or
        // PNG, which cannot be used at restart.
        write_atomic(self.job, &png_name, &png, true)?;
        write_atomic(self.job, &receipt_name, &receipt, true)?;
        let mut frame = pixels.as_rgb8().to_vec();
        overlay(&mut frame)?;
        self.write_ppm(ppm_stem, &frame, (width, height))?;
        Ok(false)
    }

    /// Leave exactly the plan's duration of decoded PCM as `audio.pcm` in the
    /// attempt. Returns whether the job's verified PCM was reused. `paths`
    /// lists the main track and then each additional track, in plan order.
    pub(crate) fn soundtrack(
        &self,
        track: &Soundtrack,
        paths: &[&Path],
        encoder: &VerifiedEncoder,
    ) -> Result<bool, Error> {
        let plan = &self.manifest.plan;
        let tracks: Vec<&Soundtrack> = std::iter::once(track)
            .chain(plan.extra_soundtracks.iter())
            .collect();
        let options = plan.soundtrack_options.frames();
        let duration_ms = plan.total_duration_ms();
        let expected = pcm_bytes(duration_ms);
        let receipt = |pcm_sha256, pcm_bytes| SoundtrackReceipt {
            original_sha256: track.sha256,
            original_bytes: track.byte_length,
            format: track.format,
            processing: looment_frames::audio::processing_label(
                SOUNDTRACK_PROCESSING,
                tracks.len(),
                options,
            ),
            encoder_suite_sha256: encoder.provenance(),
            samples: samples_for_duration_ms(duration_ms),
            pcm_sha256,
            pcm_bytes,
            extra: plan
                .extra_soundtracks
                .iter()
                .map(|extra| (extra.byte_length, extra.sha256))
                .collect(),
        };
        if let Some(pcm) = self.soundtrack_cache(&receipt, expected) {
            self.runner.check()?;
            File::create_new(self.attempt.path().join("audio.pcm"))?.write_all(&pcm)?;
            return Ok(true);
        }

        if paths.len() != tracks.len() {
            return Err(Error::SoundtrackUnavailable);
        }
        let mut inputs = Vec::with_capacity(tracks.len());
        for (index, (track, path)) in tracks.iter().zip(paths).enumerate() {
            let name = soundtrack_input(index);
            self.snapshot_soundtrack(track, path, &name)?;
            inputs.push((track.format, name));
        }
        encoder
            .prepare_soundtrack(self.runner, self.attempt, &inputs, options, duration_ms)
            .map_err(|error| match error {
                Error::EncoderExit { .. } => Error::SoundtrackUnsupported,
                other => other,
            })?;
        for (_, name) in &inputs {
            fs::remove_file(self.attempt.path().join(name))?;
        }
        let mut pcm = Vec::new();
        self.attempt
            .read(OsStr::new("audio.pcm"))?
            .take(expected + 1)
            .read_to_end(&mut pcm)?;
        if pcm.len() as u64 != expected {
            return Err(Error::SoundtrackUnsupported);
        }
        let receipt = receipt(Sha256::digest(&pcm).into(), expected);
        let receipt = serde_json::to_vec(&receipt).map_err(|_| Error::InvalidManifest)?;
        self.runner.check()?;
        // As with the PNGs, a crash between the two writes leaves a receipt
        // that does not describe the PCM, which is then regenerated.
        write_atomic(self.job, "soundtrack.pcm", &pcm, true)?;
        write_atomic(self.job, "soundtrack.json", &receipt, true)?;
        Ok(false)
    }

    fn soundtrack_cache(
        &self,
        expected: &impl Fn([u8; 32], u64) -> SoundtrackReceipt,
        length: u64,
    ) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        self.job
            .read(OsStr::new("soundtrack.json"))
            .ok()?
            .take(8193)
            .read_to_end(&mut bytes)
            .ok()?;
        let saved: SoundtrackReceipt = serde_json::from_slice(&bytes).ok()?;
        if saved != expected(saved.pcm_sha256, length) {
            return None;
        }
        bytes.clear();
        self.job
            .read(OsStr::new("soundtrack.pcm"))
            .ok()?
            .take(length + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        let hash: [u8; 32] = Sha256::digest(&bytes).into();
        (bytes.len() as u64 == length && hash == saved.pcm_sha256).then_some(bytes)
    }

    fn snapshot_soundtrack(
        &self,
        track: &Soundtrack,
        path: &Path,
        copy: &str,
    ) -> Result<(), Error> {
        snapshot_music(
            self.runner,
            self.attempt,
            [self.work_root, self.encoder_root],
            track,
            path,
            copy,
        )
    }

    fn write_ppm(
        &self,
        stem: &str,
        pixels: &[u8],
        (width, height): (u32, u32),
    ) -> Result<(), Error> {
        self.runner.check()?;
        let mut ppm = File::create_new(self.attempt.path().join(format!("{stem}.ppm")))?;
        write!(ppm, "P6\n{width} {height}\n255\n")?;
        ppm.write_all(pixels)?;
        Ok(())
    }

    fn cache(&self, png: &str, receipt: &str, slot: &Slot) -> Option<Vec<u8>> {
        let receipt = self.job.read(OsStr::new(receipt)).ok()?;
        let mut bytes = Vec::new();
        receipt.take(4097).read_to_end(&mut bytes).ok()?;
        if bytes.len() > 4096 {
            return None;
        }
        let receipt: Receipt = serde_json::from_slice(&bytes).ok()?;
        if receipt.original_bytes != slot.byte_length
            || receipt.original_sha256 != slot.sha256
            || receipt.normalization != slot_normalization(self.manifest.plan.photo_fit, slot.focus)
            || receipt.dimensions != self.manifest.dimensions
            || !(1..=MAX_PNG).contains(&receipt.png_bytes)
        {
            return None;
        }
        let input = self.job.read(OsStr::new(png)).ok()?;
        bytes.clear();
        input
            .take(receipt.png_bytes + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        let hash: [u8; 32] = Sha256::digest(&bytes).into();
        if bytes.len() as u64 != receipt.png_bytes || hash != receipt.png_sha256 {
            return None;
        }
        let (width, height) = receipt.dimensions;
        decode_png(&bytes, width, height)
    }

    fn snapshot(
        &self,
        slot: &Slot,
        locate: &mut impl FnMut(AssetKey) -> Option<SourceLocation>,
    ) -> Result<tempfile::TempPath, Error> {
        let location = locate(slot.source).ok_or(Error::SourceUnavailable {
            position: slot.position,
        })?;
        snapshot_source(
            &location,
            slot.position,
            slot.byte_length,
            slot.sha256,
            self.attempt,
            &[self.output],
            &[self.work_root, self.encoder_root],
            self.runner,
        )
    }
}

/// Copy the exact approved bytes of a source file into `into`. The source
/// root may not contain any of `outputs` or overlap any of `private`.
#[allow(clippy::too_many_arguments)]
fn snapshot_source(
    location: &SourceLocation,
    position: u32,
    byte_length: u64,
    sha256: [u8; 32],
    into: &Directory,
    outputs: &[&Path],
    private: &[&Path],
    runner: &Runner<'_>,
) -> Result<tempfile::TempPath, Error> {
    let (mut input, _parent) =
        open_approved_source(location, position, byte_length, outputs, private)?;
    let changed = || Error::SourceChanged { position };
    let mut owned = tempfile::NamedTempFile::new_in(into.path())?;
    let digest =
        transfer(&mut input, &mut owned, byte_length, || runner.check()).map_err(|error| {
            if error == Error::InvalidManifest {
                changed()
            } else {
                error
            }
        })?;
    if digest != sha256 {
        return Err(changed());
    }
    owned.as_file().sync_all()?;
    Ok(owned.into_temp_path())
}

/// Hold the checked file and its ancestors through the read. Both the
/// in-memory preview and the export snapshot verify the bytes from this handle.
pub(crate) fn open_approved_source(
    location: &SourceLocation,
    position: u32,
    byte_length: u64,
    outputs: &[&Path],
    private: &[&Path],
) -> Result<(File, Directory), Error> {
    let unavailable = || Error::SourceUnavailable { position };
    let changed = || Error::SourceChanged { position };
    if !location
        .relative_file
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(Error::UnsafePath);
    }
    let root = Directory::open(&location.approved_root, true).map_err(|error| match error {
        Error::Io(_) => unavailable(),
        _ => error,
    })?;
    if let Some(identity) = &location.identity
        && root.identity()? != identity.root
    {
        return Err(changed());
    }
    if outputs.iter().any(|output| output.starts_with(root.path()))
        || private.iter().any(|path| overlaps(path, root.path()))
    {
        return Err(Error::UnsafePath);
    }
    let absolute = root.path().join(&location.relative_file);
    let parent = Directory::open(absolute.parent().ok_or(Error::UnsafePath)?, true)?;
    if !parent.path().starts_with(root.path()) {
        return Err(Error::UnsafePath);
    }
    let input = parent
        .read(absolute.file_name().ok_or(Error::UnsafePath)?)
        .map_err(|error| match error {
            Error::Io(_) => unavailable(),
            _ => error,
        })?;
    if let Some(identity) = &location.identity
        && crate::winfs::file_identity(&input)? != identity.file
    {
        return Err(changed());
    }
    if input.metadata()?.len() != byte_length {
        return Err(changed());
    }

    Ok((input, parent))
}

/// Attempt file name of the `index`th music track (the first keeps its
/// original name).
/// Copy the music file into `attempt` and keep the copy only if the same
/// stream matches the frozen length and SHA-256. Files inside `forbidden`
/// (the work area and the encoder suite) are never read.
pub(crate) fn snapshot_music(
    runner: &Runner<'_>,
    attempt: &Directory,
    forbidden: [&Path; 2],
    track: &Soundtrack,
    path: &Path,
    copy: &str,
) -> Result<(), Error> {
    let local = |error| match error {
        Error::Io(_) => Error::SoundtrackUnavailable,
        Error::UnsafePath => Error::SoundtrackUnsafePath,
        other => other,
    };
    let name = path.file_name().ok_or(Error::SoundtrackUnsafePath)?;
    let parent =
        Directory::open(path.parent().ok_or(Error::SoundtrackUnsafePath)?, true).map_err(local)?;
    // Never feed the encoder its own binaries or another job's files.
    if forbidden.iter().any(|root| parent.path().starts_with(root)) {
        return Err(Error::SoundtrackUnsafePath);
    }
    let mut input = parent.read(name).map_err(local)?;
    if input.metadata()?.len() != track.byte_length {
        return Err(Error::SoundtrackChanged);
    }
    let mut copy = File::create_new(attempt.path().join(copy))?;
    let digest =
        transfer(&mut input, &mut copy, track.byte_length, || runner.check()).map_err(|error| {
            match error {
                Error::InvalidManifest => Error::SoundtrackChanged,
                other => other,
            }
        })?;
    if digest != track.sha256 {
        return Err(Error::SoundtrackChanged);
    }
    Ok(())
}

/// Beats of the prepared `audio.pcm` in `attempt`, read in pieces.
pub(crate) fn pcm_beats(attempt: &Directory) -> Result<looment_frames::beats::Beats, Error> {
    let mut pcm = attempt.read(OsStr::new("audio.pcm"))?;
    let mut envelope = looment_frames::beats::OnsetEnvelope::new();
    let mut buffer = vec![0_u8; 1 << 20];
    loop {
        let read = pcm.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        envelope.push(&buffer[..read]);
    }
    Ok(envelope.finish())
}

pub(crate) fn soundtrack_input(index: usize) -> String {
    if index == 0 {
        "soundtrack.bin".into()
    } else {
        format!("soundtrack-{}.bin", index + 1)
    }
}

fn slot_normalization(fit: crate::PhotoFit, focus: Option<(u16, u16)>) -> String {
    let base = fit.image().render_normalization();
    if fit == crate::PhotoFit::Fill
        && let Some((fx, fy)) = focus
        && (fx, fy) != (500, 500)
    {
        return format!("{base}+focus-{fx}-{fy}");
    }
    base.to_owned()
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    original_sha256: [u8; 32],
    original_bytes: u64,
    png_sha256: [u8; 32],
    png_bytes: u64,
    normalization: String,
    dimensions: (u32, u32),
}

fn decode_png(png: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    limits.max_alloc = Some(32 * 1024 * 1024);
    let image = PngDecoder::with_limits(Cursor::new(png), limits).ok()?;
    if image.dimensions() != (width, height) || image.color_type() != ColorType::Rgb8 {
        return None;
    }
    let mut pixels = vec![0; width as usize * height as usize * 3];
    image.read_image(&mut pixels).ok()?;
    Some(pixels)
}
