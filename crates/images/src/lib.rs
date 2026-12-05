//! Local JPEG/PNG analysis with a shared admission budget. All source access is read-only.

#[cfg(windows)]
mod com;
#[cfg(windows)]
pub use com::Apartment as DecoderApartment;
#[cfg(windows)]
mod early_preview;
mod header;
mod heif;
mod inventory;
mod metadata;
#[cfg(windows)]
mod mf;
mod normalize;
mod source;
mod video;
#[cfg(windows)]
mod wic;

use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Read, Seek};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use header::Header;
use image::codecs::{jpeg::JpegDecoder, png::PngDecoder};
use image::{DynamicImage, ImageDecoder, Limits};
use sha2::{Digest, Sha256};

#[cfg(windows)]
pub use early_preview::{
    MAX_EARLY_FILE_BYTES, MAX_EARLY_PNG_BYTES, catalog_list_preview, embedded_heic_preview,
};
pub use inventory::{ExtensionCounts, count_extensions};
pub use metadata::{CaptureTime, ExifSource, ExifStatus, OffsetStatus};
pub use normalize::{
    Fit, HASH_VERSION, NORMALIZATION_VERSION, PAIR_GAP_PX, RENDER_NORMALIZATION_VERSION,
    blur_backdrop_rgb, fit_rgb, fit_rgb_at, join_side_by_side, pair_panel_dimensions,
};
pub use source::write_new_thumbnail;
pub use video::extension as video_extension;

pub const MIB: u64 = 1024 * 1024;
pub const MAX_ENCODED_BYTES: u64 = 100 * MIB;
/// Largest video file analyzed or rendered (copied, never held in memory).
pub const MAX_VIDEO_BYTES: u64 = 4 * 1024 * MIB;
pub const MAX_PIXELS: u64 = 60_000_000;
pub const WORKER_BUDGET_BYTES: u64 = 512 * MIB;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Skip {
    ReadFailed,
    UnsafeSource,
    SourceChanged,
    EncodedLimit,
    PixelLimit,
    MetadataLimit,
    UnsupportedFormat,
    UnsupportedBitDepth,
    UnsupportedColor,
    Malformed,
    WorkerBudget,
    WorkerBusy,
    DecoderPanic,
    ThumbnailFailed,
    InventoryFailed,
    /// Windows lacks the codec (for HEIC: the HEIF/HEVC extensions).
    CodecUnavailable,
}

impl fmt::Display for Skip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ReadFailed => "read_failed",
            Self::UnsafeSource => "unsafe_source",
            Self::SourceChanged => "source_changed",
            Self::EncodedLimit => "encoded_limit",
            Self::PixelLimit => "pixel_limit",
            Self::MetadataLimit => "metadata_limit",
            Self::UnsupportedFormat => "unsupported_format",
            Self::UnsupportedBitDepth => "unsupported_bit_depth",
            Self::UnsupportedColor => "unsupported_color",
            Self::Malformed => "malformed",
            Self::WorkerBudget => "worker_budget",
            Self::WorkerBusy => "worker_busy",
            Self::DecoderPanic => "decoder_panic",
            Self::ThumbnailFailed => "thumbnail_failed",
            Self::InventoryFailed => "inventory_failed",
            Self::CodecUnavailable => "codec_unavailable",
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Jpeg,
    Png,
    Heic,
    /// An MP4/MOV clip, analyzed from one representative frame.
    Video,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Self::Jpeg => "jpeg",
            Self::Png => "png",
            Self::Heic => "heic",
            Self::Video => "video",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Color {
    TaggedSrgb,
    AssumedSrgb,
}

impl Color {
    pub fn name(self) -> &'static str {
        match self {
            Self::TaggedSrgb => "tagged_srgb",
            Self::AssumedSrgb => "assumed_srgb",
        }
    }
}

/// Share one instance among analysis workers. When the next job fits by itself
/// but the pool is full, the caller can retry after outstanding results are consumed.
#[derive(Default)]
pub struct WorkerBudget {
    used: AtomicU64,
    high_water: AtomicU64,
}

impl WorkerBudget {
    fn reserve(&self, bytes: u64) -> Result<Reservation<'_>, Skip> {
        let mut reservation = Reservation {
            budget: self,
            bytes: 0,
        };
        reservation.grow_to(bytes)?;
        Ok(reservation)
    }

    pub fn reserved_bytes(&self) -> u64 {
        self.used.load(Ordering::Acquire)
    }

    pub fn peak_reserved_bytes(&self) -> u64 {
        self.high_water.load(Ordering::Relaxed)
    }
}

struct Reservation<'a> {
    budget: &'a WorkerBudget,
    bytes: u64,
}

impl Reservation<'_> {
    fn grow_to(&mut self, total: u64) -> Result<(), Skip> {
        if total > WORKER_BUDGET_BYTES {
            return Err(Skip::WorkerBudget);
        }
        let extra = total - self.bytes;
        let previous = self
            .budget
            .used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                (used + extra <= WORKER_BUDGET_BYTES).then_some(used + extra)
            })
            .map_err(|_| Skip::WorkerBusy)?;
        self.bytes = total;
        self.budget
            .high_water
            .fetch_max(previous + extra, Ordering::Relaxed);
        Ok(())
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.budget.used.fetch_sub(self.bytes, Ordering::Release);
    }
}

pub struct Analysis<'a> {
    pub format: Format,
    pub encoded_dimensions: (u32, u32),
    pub oriented_dimensions: (u32, u32),
    pub thumbnail_dimensions: (u32, u32),
    pub orientation: u8,
    pub color: Color,
    pub exif: ExifStatus,
    pub capture: CaptureTime,
    pub sha256: [u8; 32],
    pub dhash: [u8; 8],
    pub phash: [u8; 8],
    /// The recorded GPS position in 1/10,000 degree (latitude, longitude).
    /// Kept only in the catalog to tell places apart; never written to
    /// thumbnails or exported videos.
    pub gps_e4: Option<(i32, i32)>,
    thumbnail: Vec<u8>,
    thumbnail_luma: image::GrayImage,
    reservation: Reservation<'a>,
}

impl Analysis<'_> {
    pub fn thumbnail_png(&self) -> &[u8] {
        &self.thumbnail
    }

    /// The same luma samples used for the perceptual hashes and selection metrics.
    pub fn thumbnail_luma(&self) -> &image::GrayImage {
        &self.thumbnail_luma
    }

    pub fn reserved_bytes(&self) -> u64 {
        self.reservation.bytes
    }
}

fn estimate_bytes(size: u64, header: &Header) -> u64 {
    let pixels = u64::from(header.width) * u64::from(header.height);
    let variable = match header.format {
        // image's JPEG wrapper retains an owned copy beside the input snapshot.
        Format::Jpeg => 2 * size + 4 * pixels + header.jpeg_coefficients,
        // 4/pixel for output and up to 4/pixel in the PNG decoder's own allocation allowance.
        Format::Png => size + 8 * pixels,
        // The OS decoder's own buffers, the RGB copy and the colour transform.
        Format::Heic => 2 * size + 10 * pixels,
        Format::Video => 10 * pixels,
    };
    variable + 16 * MIB
}

/// Analyze an explicitly chosen, available local file. Library callers should
/// keep their platform's source eligibility checks and install their own redacted
/// panic hook. The CLI installs one before opening any input.
pub fn analyze<'a>(path: &Path, budget: &'a WorkerBudget) -> Result<Analysis<'a>, Skip> {
    let decoded = decode_open_file(source::open_source(path)?, budget, DecodePurpose::Analysis)?;
    finish_analysis(decoded)
}

/// Analyze an already-read, SHA-256-verified in-memory photo snapshot without
/// re-reading or re-hashing the file from disk.
pub fn analyze_bytes<'a>(
    snapshot: &[u8],
    sha256: [u8; 32],
    modified: Option<std::time::SystemTime>,
    budget: &'a WorkerBudget,
) -> Result<Analysis<'a>, Skip> {
    let size = snapshot.len() as u64;
    if size > MAX_ENCODED_BYTES {
        return Err(Skip::EncodedLimit);
    }
    let is_heif = !snapshot.starts_with(b"\xff\xd8") && snapshot.get(4..8) == Some(b"ftyp");
    let header = if is_heif {
        header::heif(snapshot)?
    } else {
        header::probe_jpeg_png(&mut Cursor::new(snapshot), size)?
    };
    let reservation = budget.reserve(estimate_bytes(size, &header))?;
    let primary_end = validate_container(snapshot, &header)?;
    let decoded = decode_snapshot(
        snapshot,
        header,
        primary_end,
        modified,
        sha256,
        reservation,
        DecodePurpose::Analysis,
    )?;
    finish_analysis(decoded)
}

fn finish_analysis<'a>(decoded: DecodedFile<'a>) -> Result<Analysis<'a>, Skip> {
    let DecodedFile {
        header,
        pixels,
        frame_dimensions: encoded_dimensions,
        metadata,
        sha256,
        reservation,
    } = decoded;
    let oriented_dimensions =
        normalize::oriented_dimensions(encoded_dimensions, metadata.orientation);
    let thumbnail = normalize::thumbnail_at_size(
        &pixels,
        metadata.orientation,
        oriented_dimensions,
        normalize::THUMBNAIL_SIDE,
    );
    drop(pixels);
    let thumbnail_dimensions = thumbnail.dimensions();
    let thumbnail_luma = normalize::luma(&thumbnail);
    let (dhash, phash) = normalize::hashes(&thumbnail_luma);
    Ok(Analysis {
        format: header.format,
        encoded_dimensions,
        oriented_dimensions,
        thumbnail_dimensions,
        orientation: metadata.orientation,
        color: metadata.color,
        exif: metadata.exif,
        capture: metadata.capture,
        sha256,
        dhash,
        phash,
        gps_e4: metadata.gps_e4,
        thumbnail: normalize::encode(thumbnail)?,
        thumbnail_luma,
        reservation,
    })
}

/// Analyze a copied MP4/MOV clip: its container metadata and one frame from
/// the middle, so it can be selected like a photo. `sha256` is the digest the
/// caller computed while copying; the clip is never read into memory.
pub fn analyze_video<'a>(
    path: &Path,
    sha256: [u8; 32],
    budget: &'a WorkerBudget,
) -> Result<Analysis<'a>, Skip> {
    let file = source::open_source(path)?;
    let size = file.metadata().map_err(|_| Skip::ReadFailed)?.len();
    if size > MAX_VIDEO_BYTES {
        return Err(Skip::EncodedLimit);
    }
    let info = video::parse(&mut BufReader::new(file), size)?;
    let pixels = u64::from(info.width) * u64::from(info.height);
    if pixels == 0 || pixels > MAX_PIXELS {
        return Err(Skip::PixelLimit);
    }
    let reservation = budget.reserve(10 * pixels + 48 * MIB)?;
    let middle_100ns = i64::try_from(info.duration_ms / 2 * 10_000).unwrap_or(0);
    let (width, height, rgb) = os_decode_video_frame(path, middle_100ns)?;
    let frame = catch_unwind(AssertUnwindSafe(|| {
        image::RgbImage::from_raw(width, height, rgb).map(DynamicImage::ImageRgb8)
    }))
    .map_err(|_| Skip::DecoderPanic)?
    .ok_or(Skip::Malformed)?;
    // Media Foundation returns the stored frame; rotate it for display unless
    // it already comes rotated (its size is then swapped).
    let orientation = if info.width != info.height && (width, height) == (info.height, info.width) {
        1
    } else {
        info.orientation()
    };
    let encoded_dimensions = (width, height);
    let oriented_dimensions = normalize::oriented_dimensions(encoded_dimensions, orientation);
    let thumbnail = normalize::thumbnail(&frame, orientation);
    drop(frame);
    let thumbnail_dimensions = thumbnail.dimensions();
    let thumbnail_luma = normalize::luma(&thumbnail);
    let (dhash, phash) = normalize::hashes(&thumbnail_luma);
    Ok(Analysis {
        format: Format::Video,
        encoded_dimensions,
        oriented_dimensions,
        thumbnail_dimensions,
        orientation,
        color: Color::AssumedSrgb,
        exif: ExifStatus::Missing,
        capture: video_capture(info.filmed),
        sha256,
        dhash,
        phash,
        gps_e4: None,
        thumbnail: normalize::encode(thumbnail)?,
        thumbnail_luma,
        reservation,
    })
}

/// When a clip was filmed, as the same trusted capture time photos use.
fn video_capture(filmed: Option<video::Filmed>) -> CaptureTime {
    let (year, month, day, hour, minute, second, offset) = match filmed {
        Some(video::Filmed::Local {
            year,
            month,
            day,
            hour,
            minute,
            second,
            offset_minutes,
        }) => (year, month, day, hour, minute, second, offset_minutes),
        Some(video::Filmed::Utc(unix)) => {
            // Only UTC is stored; show it in this PC's time zone.
            #[cfg(windows)]
            let offset = video::zone_offset_minutes(unix, None).unwrap_or(0);
            #[cfg(not(windows))]
            let offset = 0;
            let (year, month, day, hour, minute, second) = video::civil(unix, offset);
            (year, month, day, hour, minute, second, offset)
        }
        None => return CaptureTime::Unknown,
    };
    CaptureTime::Exif {
        source: ExifSource::Original,
        wall_time: exif::DateTime {
            year,
            month,
            day,
            hour,
            minute,
            second,
            nanosecond: None,
            offset: Some(offset),
        },
        offset_status: OffsetStatus::Valid,
    }
}

#[cfg(windows)]
fn os_decode_video_frame(path: &Path, position_100ns: i64) -> Result<(u32, u32, Vec<u8>), Skip> {
    mf::decode_frame(path, position_100ns)
}

/// Only Windows provides a video decoder to this crate.
#[cfg(not(windows))]
fn os_decode_video_frame(_path: &Path, _position_100ns: i64) -> Result<(u32, u32, Vec<u8>), Skip> {
    Err(Skip::CodecUnavailable)
}

/// A checked decode holding its memory reservation until the fitted output is consumed.
pub struct VerifiedImage<'a> {
    decoded: DecodedFile<'a>,
}

pub struct RenderPixels<'a> {
    image: image::RgbImage,
    _reservation: Reservation<'a>,
}

impl RenderPixels<'_> {
    pub fn as_rgb8(&self) -> &[u8] {
        self.image.as_raw()
    }

    /// Release the memory reservation and keep only the fitted frame.
    pub fn into_image(self) -> image::RgbImage {
        self.image
    }
}

impl<'a> VerifiedImage<'a> {
    /// Normalize one fitted, opaque 1080p frame with black padding.
    pub fn into_letterbox(self, dimensions: (u32, u32)) -> Result<RenderPixels<'a>, Skip> {
        self.into_frame(dimensions, Fit::Letterbox)
    }

    /// Normalize one opaque 1080p frame using the requested fit.
    pub fn into_frame(self, dimensions: (u32, u32), fit: Fit) -> Result<RenderPixels<'a>, Skip> {
        self.into_frame_at(dimensions, fit, None)
    }

    /// Normalize one opaque 1080p frame with an optional focus point (permille) for `Fit::Fill`.
    pub fn into_frame_at(
        self,
        dimensions: (u32, u32),
        fit: Fit,
        focus: Option<(u16, u16)>,
    ) -> Result<RenderPixels<'a>, Skip> {
        if !RENDER_DIMENSIONS.contains(&dimensions) {
            return Err(Skip::PixelLimit);
        }
        Ok(self.fit_at(dimensions, fit, focus))
    }

    /// Normalize one panel of a side-by-side pair (within 1080p bounds).
    pub fn into_panel(
        self,
        dimensions: (u32, u32),
        fit: Fit,
        focus: Option<(u16, u16)>,
    ) -> Result<RenderPixels<'a>, Skip> {
        if dimensions.0 == 0 || dimensions.1 == 0 || dimensions.0 > 1920 || dimensions.1 > 1920 {
            return Err(Skip::PixelLimit);
        }
        Ok(self.fit_at(dimensions, fit, focus))
    }

    /// Sample directly at display resolution. A photo viewed on its own
    /// keeps its oriented aspect ratio without padding or upscaling.
    pub fn into_preview(
        self,
        movie: Option<((u32, u32), Fit)>,
        long_side: u32,
    ) -> Result<RenderPixels<'a>, Skip> {
        self.into_preview_at(movie, long_side, None)
    }

    /// As `into_preview`, with an optional focus point (permille) for `Fit::Fill`.
    pub fn into_preview_at(
        self,
        movie: Option<((u32, u32), Fit)>,
        long_side: u32,
        focus: Option<(u16, u16)>,
    ) -> Result<RenderPixels<'a>, Skip> {
        if !(1..=3200).contains(&long_side) {
            return Err(Skip::PixelLimit);
        }
        let (dimensions, fit) = match movie {
            Some((size, fit)) if RENDER_DIMENSIONS.contains(&size) => (size, fit),
            Some(_) => return Err(Skip::PixelLimit),
            None => (
                normalize::oriented_dimensions(
                    (self.decoded.pixels.width(), self.decoded.pixels.height()),
                    self.decoded.metadata.orientation,
                ),
                Fit::Letterbox,
            ),
        };
        let dominant = dimensions.0.max(dimensions.1);
        let target = long_side.min(dominant);
        let scale = |side| {
            ((u64::from(side) * u64::from(target) + u64::from(dominant / 2)) / u64::from(dominant))
                .max(1) as u32
        };
        Ok(self.fit_at((scale(dimensions.0), scale(dimensions.1)), fit, focus))
    }

    fn fit_at(
        self,
        dimensions: (u32, u32),
        fit: Fit,
        focus: Option<(u16, u16)>,
    ) -> RenderPixels<'a> {
        let decoded = self.decoded;
        let image = normalize::fit_frame_at(
            &decoded.pixels,
            decoded.metadata.orientation,
            dimensions,
            fit,
            focus,
        );
        RenderPixels {
            image,
            _reservation: decoded.reservation,
        }
    }
}

/// Output frame sizes the renderer may request.
pub const RENDER_DIMENSIONS: [(u32, u32); 3] = [(1920, 1080), (1080, 1920), (1080, 1080)];

/// Read and hash one bounded owned snapshot. Pixel decoding runs only for the
/// exact bytes approved by the caller. The caller owns source/root eligibility.
pub fn decode_verified<'a>(
    path: &Path,
    sha256: [u8; 32],
    budget: &'a WorkerBudget,
) -> Result<VerifiedImage<'a>, Skip> {
    decode_verified_file(source::open_source(path)?, sha256, budget)
}

/// Decode the approved bytes from a handle already checked by the caller.
/// The bounded in-memory snapshot is hashed before any pixel decoder runs.
pub fn decode_verified_file<'a>(
    mut file: File,
    sha256: [u8; 32],
    budget: &'a WorkerBudget,
) -> Result<VerifiedImage<'a>, Skip> {
    file.rewind().map_err(|_| Skip::ReadFailed)?;
    Ok(VerifiedImage {
        decoded: decode_open_file(file, budget, DecodePurpose::Render(sha256))?,
    })
}

struct DecodedFile<'a> {
    header: Header,
    /// Full dimensions as delivered by the codec, before the remaining EXIF transform.
    frame_dimensions: (u32, u32),
    pixels: DynamicImage,
    metadata: metadata::Metadata,
    sha256: [u8; 32],
    reservation: Reservation<'a>,
}

// Covers the fitted RGB frame and downstream PNG encoding scratch once per worker.
const RENDER_SCRATCH: u64 = 32 * MIB;

#[derive(Clone, Copy)]
enum DecodePurpose {
    Analysis,
    Render([u8; 32]),
}

fn decode_open_file<'a>(
    file: File,
    budget: &'a WorkerBudget,
    purpose: DecodePurpose,
) -> Result<DecodedFile<'a>, Skip> {
    let before = file.metadata().map_err(|_| Skip::ReadFailed)?;
    if !before.is_file() || source::redirected(&before) {
        return Err(Skip::UnsafeSource);
    }
    let size = before.len();
    if size > MAX_ENCODED_BYTES {
        return Err(Skip::EncodedLimit);
    }
    let modified = before.modified().ok();
    let mut input = BufReader::new(file);
    let estimate = |header: &Header| {
        estimate_bytes(size, header)
            + match purpose {
                DecodePurpose::Analysis => 0,
                DecodePurpose::Render(_) => RENDER_SCRATCH,
            }
    };
    // JPEG and PNG dimensions can be checked before allocating their snapshot.
    // HEIF needs the whole container; read it once and admit pixel buffers once
    // its dimensions are known. Keep the encoded bytes charged throughout.
    let prefix = input.fill_buf().map_err(|_| Skip::ReadFailed)?;
    let is_heif = !prefix.starts_with(b"\xff\xd8") && prefix.get(4..8) == Some(b"ftyp");
    let initial_header = if is_heif {
        None
    } else {
        let header = header::probe_jpeg_png(&mut input, size)?;
        input.rewind().map_err(|_| Skip::ReadFailed)?;
        Some(header)
    };
    let mut reservation = budget.reserve(initial_header.as_ref().map_or(size, estimate))?;
    let mut snapshot = Vec::new();
    snapshot
        .try_reserve_exact(size as usize)
        .map_err(|_| Skip::WorkerBudget)?;
    snapshot.resize(size as usize, 0);
    input.read_exact(&mut snapshot).map_err(|error| {
        if error.kind() == std::io::ErrorKind::UnexpectedEof {
            Skip::SourceChanged
        } else {
            Skip::ReadFailed
        }
    })?;
    let after = input.get_ref().metadata().map_err(|_| Skip::ReadFailed)?;
    if after.len() != size || after.modified().ok() != modified {
        return Err(Skip::SourceChanged);
    }
    drop(input);

    let owned_header = if let Some(initial) = initial_header {
        let header = header::probe_jpeg_png(&mut Cursor::new(&snapshot), size)?;
        if header != initial {
            return Err(Skip::SourceChanged);
        }
        header
    } else {
        let header = header::heif(&snapshot)?;
        reservation.grow_to(estimate(&header))?;
        header
    };
    let primary_end = validate_container(&snapshot, &owned_header)?;
    let sha256 = Sha256::digest(&snapshot).into();
    if matches!(purpose, DecodePurpose::Render(expected) if expected != sha256) {
        return Err(Skip::SourceChanged);
    }
    decode_snapshot(
        &snapshot,
        owned_header,
        primary_end,
        modified,
        sha256,
        reservation,
        purpose,
    )
}

fn decode_snapshot<'a>(
    snapshot: &[u8],
    header: Header,
    primary_end: usize,
    modified: Option<std::time::SystemTime>,
    sha256: [u8; 32],
    reservation: Reservation<'a>,
    purpose: DecodePurpose,
) -> Result<DecodedFile<'a>, Skip> {
    let decoded = catch_unwind(AssertUnwindSafe(|| {
        let mut metadata = metadata::read(snapshot, &header, modified)?;
        let (pixels, frame_dimensions) = if let Some(info) = &header.heif {
            let decoded = os_decode_heif(snapshot, (info.width, info.height), purpose)?;
            metadata.orientation = remaining_heif_orientation(info, &decoded);
            let dimensions = decoded.frame_dimensions;
            (heif_pixels(snapshot, info, decoded)?, dimensions)
        } else {
            (
                decode_jpeg_png(&snapshot[..primary_end], &header, purpose)?,
                (header.width, header.height),
            )
        };
        Ok::<_, Skip>((pixels, frame_dimensions, metadata))
    }))
    .map_err(|_| Skip::DecoderPanic)??;
    let (pixels, frame_dimensions, metadata) = decoded;
    Ok(DecodedFile {
        header,
        frame_dimensions,
        pixels,
        metadata,
        sha256,
        reservation,
    })
}

fn validate_container(snapshot: &[u8], header: &Header) -> Result<usize, Skip> {
    if header.heif.is_some() {
        // The box structure was checked by the header probe.
        return Ok(snapshot.len());
    }
    if let Some(entropy) = header.jpeg_entropy {
        // MPF files may append auxiliary images after the primary JPEG.
        // Decode only the primary stream, but keep the full file for hashing.
        return Ok(entropy + header::jpeg_end(&snapshot[entropy..], header.jpeg_mpf)?);
    }
    let mut bytes = &snapshot[8..];
    while let [a, b, c, d, ..] = bytes {
        let data_end = 8 + u32::from_be_bytes([*a, *b, *c, *d]) as usize;
        let data = bytes.get(4..data_end).ok_or(Skip::Malformed)?;
        let checksum: [u8; 4] = bytes
            .get(data_end..data_end + 4)
            .ok_or(Skip::Malformed)?
            .try_into()
            .map_err(|_| Skip::Malformed)?;
        if crc32fast::hash(data) != u32::from_be_bytes(checksum) {
            return Err(Skip::Malformed);
        }
        bytes = &bytes[data_end + 4..];
    }
    if bytes.is_empty() {
        Ok(snapshot.len())
    } else {
        Err(Skip::Malformed)
    }
}

fn decode_jpeg_png(
    snapshot: &[u8],
    header: &Header,
    _purpose: DecodePurpose,
) -> Result<DynamicImage, Skip> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(header.width);
    limits.max_image_height = Some(header.height);
    limits.max_alloc = Some(4 * u64::from(header.width) * u64::from(header.height) + 8 * MIB);
    let cursor = Cursor::new(snapshot);
    match header.format {
        Format::Jpeg => {
            let mut decoder = JpegDecoder::new(cursor).map_err(|_| Skip::Malformed)?;
            decoder.set_limits(limits).map_err(|_| Skip::Malformed)?;
            let profile = if header.jpeg_icc {
                Some(
                    decoder
                        .icc_profile()
                        .map_err(|_| Skip::UnsupportedColor)?
                        .ok_or(Skip::UnsupportedColor)?,
                )
            } else {
                None
            };
            #[cfg(windows)]
            let reduced = if matches!(_purpose, DecodePurpose::Analysis)
                && decoder.dimensions() == (header.width, header.height)
                && decoder.color_type() == image::ColorType::Rgb8
            {
                wic::reduced_jpeg(snapshot, decoder.dimensions())
            } else {
                None
            };
            #[cfg(not(windows))]
            let reduced = None;
            let mut pixels = match reduced {
                Some(rgb) => DynamicImage::ImageRgb8(rgb),
                None => decode_checked(decoder, header)?,
            };
            if let Some(profile) = profile {
                normalize_jpeg_color(&mut pixels, &profile)?;
            }
            Ok(pixels)
        }
        Format::Png => {
            let decoder = PngDecoder::with_limits(cursor, limits).map_err(|_| Skip::Malformed)?;
            decode_checked(decoder, header)
        }
        _ => Err(Skip::UnsupportedFormat),
    }
}

/// Pixels from the operating system's HEIF codec, with the orientation it
/// reports for them (`None` when it reports none).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct OsDecoded {
    pub frame_dimensions: (u32, u32),
    pub pixels: image::RgbImage,
    pub reported_orientation: Option<u8>,
}

/// The display transform still to apply to a codec's HEIF pixels, so the
/// file's `irot`/`imir` is applied exactly once. The Windows codec applies it
/// and reports orientation 1; a codec that returns the stored image reports
/// the file's own orientation or none. A quarter turn of a non-square image
/// is also visible in the swapped size, which then decides; a half turn or a
/// mirror keeps the size, so only the codec's report can tell them apart.
fn remaining_heif_orientation(info: &heif::HeifInfo, decoded: &OsDecoded) -> u8 {
    let stored = info.orientation();
    let swapped = decoded.frame_dimensions == (info.height, info.width);
    match stored {
        1 => 1,
        5..=8 if info.width != info.height => {
            if swapped {
                1
            } else {
                stored
            }
        }
        _ if decoded.reported_orientation == Some(1) => 1,
        _ => stored,
    }
}

fn heif_pixels(
    snapshot: &[u8],
    info: &heif::HeifInfo,
    decoded: OsDecoded,
) -> Result<DynamicImage, Skip> {
    let mut pixels = DynamicImage::ImageRgb8(decoded.pixels);
    match &info.color {
        heif::HeifColor::Unspecified | heif::HeifColor::Primaries(1 | 2) => {}
        heif::HeifColor::Primaries(12) => {
            normalize_profile(&mut pixels, &moxcms::ColorProfile::new_display_p3())?
        }
        heif::HeifColor::Primaries(9) => {
            normalize_profile(&mut pixels, &moxcms::ColorProfile::new_bt2020())?
        }
        heif::HeifColor::Primaries(_) => return Err(Skip::UnsupportedColor),
        heif::HeifColor::Icc(range) => {
            let profile = snapshot.get(range.clone()).ok_or(Skip::Malformed)?;
            normalize_jpeg_color(&mut pixels, profile)?;
        }
    }
    Ok(pixels)
}

#[cfg(windows)]
fn os_decode_heif(
    snapshot: &[u8],
    dimensions: (u32, u32),
    purpose: DecodePurpose,
) -> Result<OsDecoded, Skip> {
    let source = match purpose {
        DecodePurpose::Analysis => wic::Source::Analysis,
        DecodePurpose::Render(_) => wic::Source::FullFrame,
    };
    wic::decode_source(snapshot, dimensions, source)
}

/// Only Windows provides a HEIC decoder to this crate.
#[cfg(not(windows))]
fn os_decode_heif(
    _snapshot: &[u8],
    _dimensions: (u32, u32),
    _purpose: DecodePurpose,
) -> Result<OsDecoded, Skip> {
    Err(Skip::CodecUnavailable)
}

fn normalize_jpeg_color(pixels: &mut DynamicImage, profile: &[u8]) -> Result<(), Skip> {
    let profile =
        moxcms::ColorProfile::new_from_slice(profile).map_err(|_| Skip::UnsupportedColor)?;
    normalize_profile(pixels, &profile)
}

fn normalize_profile(
    pixels: &mut DynamicImage,
    profile: &moxcms::ColorProfile,
) -> Result<(), Skip> {
    use moxcms::{ColorProfile, Layout, TransformOptions};

    let rgb = pixels.as_mut_rgb8().ok_or(Skip::UnsupportedColor)?;
    let transform = profile
        .create_transform_8bit(
            Layout::Rgb,
            &ColorProfile::new_srgb(),
            Layout::Rgb,
            TransformOptions::default(),
        )
        .map_err(|_| Skip::UnsupportedColor)?;
    let (width, height) = rgb.dimensions();
    let row_bytes = width as usize * 3;
    let convert_rows = |rows: &mut [u8]| -> Result<(), Skip> {
        let mut buffer = vec![0; row_bytes];
        for row in rows.chunks_exact_mut(row_bytes) {
            transform
                .transform(row, &mut buffer)
                .map_err(|_| Skip::UnsupportedColor)?;
            row.copy_from_slice(&buffer);
        }
        Ok(())
    };
    // Each thread applies the same transform to whole rows in the existing
    // decoded buffer. A second decoder or full-size RGB copy is unnecessary.
    if u64::from(width) * u64::from(height) >= 4_000_000
        && row_bytes <= 64 * 1024
        && std::thread::available_parallelism().is_ok_and(|count| count.get() >= 4)
    {
        let (top, bottom) = rgb.as_mut().split_at_mut(height as usize / 2 * row_bytes);
        let result = std::thread::scope(|scope| {
            let other = std::thread::Builder::new()
                .spawn_scoped(scope, || convert_rows(bottom))
                .ok()?;
            let first = convert_rows(top);
            Some(first.and(other.join().unwrap_or(Err(Skip::DecoderPanic))))
        });
        if let Some(result) = result {
            return result;
        }
    }
    convert_rows(rgb.as_mut())
}

fn decode_checked(decoder: impl ImageDecoder, header: &Header) -> Result<DynamicImage, Skip> {
    if decoder.dimensions() != (header.width, header.height)
        || decoder.color_type().bytes_per_pixel() > 4
    {
        return Err(Skip::Malformed);
    }
    DynamicImage::from_decoder(decoder).map_err(|_| Skip::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn large_profile_conversion_matches_individual_rows() {
        let width = 2003;
        let height = 2001;
        let samples = image::RgbImage::from_fn(width, 3, |x, y| {
            image::Rgb([
                (x * 31 + y) as u8,
                (x + y * 61) as u8,
                (x * 17 + y * 89) as u8,
            ])
        });
        let large = image::RgbImage::from_fn(width, height, |x, y| *samples.get_pixel(x, y % 3));
        let mut reference = DynamicImage::ImageRgb8(samples);
        let mut photo = DynamicImage::ImageRgb8(large);
        let profile = moxcms::ColorProfile::new_display_p3();
        normalize_profile(&mut reference, &profile).unwrap();
        normalize_profile(&mut photo, &profile).unwrap();
        let stride = width as usize * 3;
        let expected: Vec<_> = reference.as_bytes().chunks_exact(stride).collect();
        for (index, row) in photo.as_bytes().chunks_exact(stride).enumerate() {
            assert_eq!(row, expected[index % 3]);
        }
    }

    #[test]
    fn heic_header_and_exif_are_read_before_any_decode() {
        // A big-endian TIFF with one IFD entry: DateTimeOriginal is not
        // needed here; an empty IFD is a valid Exif block.
        let tiff = b"MM\0*\0\0\0\x08\0\0\0\0\0\0";
        let file = heif::tests::synthetic(tiff, 3);
        let header = header::heif(&file).unwrap();
        assert_eq!(header.format, Format::Heic);
        assert_eq!((header.width, header.height), (4032, 3024));
        assert_eq!(header.color, Color::TaggedSrgb);
        let metadata = metadata::read(&file, &header, None).unwrap();
        assert_eq!(metadata.exif, metadata::ExifStatus::Valid);
        // irot 3 (270 degrees anticlockwise) is displayed like Exif 6.
        assert_eq!(metadata.orientation, 6);
        #[cfg(not(windows))]
        assert_eq!(
            os_decode_heif(
                &file,
                (header.width, header.height),
                DecodePurpose::Analysis
            )
            .err(),
            Some(Skip::CodecUnavailable)
        );
    }

    #[test]
    fn heif_orientation_is_applied_exactly_once() {
        let info = |rotation| heif::HeifInfo {
            width: 4032,
            height: 3024,
            rotation,
            mirror: None,
            color: heif::HeifColor::Unspecified,
            exif: None,
        };
        let decoded = |width, height, reported_orientation| OsDecoded {
            frame_dimensions: (width, height),
            pixels: image::RgbImage::new(256, 192),
            reported_orientation,
        };
        let remaining = |rotation, width, height, reported| {
            remaining_heif_orientation(&info(rotation), &decoded(width, height, reported))
        };
        // A half turn keeps the size: the codec's own report decides
        // (Windows applies `irot` and reports 1).
        assert_eq!(remaining(2, 4032, 3024, Some(1)), 1);
        assert_eq!(remaining(2, 4032, 3024, Some(3)), 3);
        assert_eq!(remaining(2, 4032, 3024, None), 3);
        // A quarter turn is decided by the size, whatever is reported.
        assert_eq!(remaining(3, 3024, 4032, Some(1)), 1);
        assert_eq!(remaining(3, 3024, 4032, None), 1);
        assert_eq!(remaining(3, 4032, 3024, Some(6)), 6);
        assert_eq!(remaining(3, 4032, 3024, Some(1)), 6);
        assert_eq!(remaining(0, 4032, 3024, Some(1)), 1);
    }

    #[test]
    fn aggregate_reservation_is_atomic_and_recoverable() {
        let budget = WorkerBudget::default();
        let enter = Barrier::new(3);
        let leave = Barrier::new(3);
        std::thread::scope(|scope| {
            let attempt = || {
                enter.wait();
                let outcome = budget.reserve(300 * MIB);
                leave.wait();
                outcome.map(|_| ()).err()
            };
            let first = scope.spawn(attempt);
            let second = scope.spawn(attempt);
            enter.wait();
            leave.wait();
            let outcomes = [first.join().unwrap(), second.join().unwrap()];
            assert_eq!(outcomes.iter().filter(|result| result.is_none()).count(), 1);
            assert!(outcomes.contains(&Some(Skip::WorkerBusy)));
        });
        assert_eq!(budget.peak_reserved_bytes(), 300 * MIB);
        assert_eq!(budget.reserved_bytes(), 0);
        assert!(budget.reserve(WORKER_BUDGET_BYTES).is_ok());
        assert_eq!(
            budget.reserve(WORKER_BUDGET_BYTES + 1).err(),
            Some(Skip::WorkerBudget)
        );
    }

    #[test]
    fn heif_snapshot_stays_charged_while_admitting_its_decode() {
        let budget = WorkerBudget::default();
        let mut snapshot = budget.reserve(20 * MIB).unwrap();
        let other = budget.reserve(300 * MIB).unwrap();
        assert_eq!(snapshot.grow_to(300 * MIB), Err(Skip::WorkerBusy));
        assert_eq!(budget.reserved_bytes(), 320 * MIB);
        drop(other);
        assert_eq!(
            snapshot.grow_to(WORKER_BUDGET_BYTES + 1),
            Err(Skip::WorkerBudget)
        );
        snapshot.grow_to(300 * MIB).unwrap();
        assert_eq!(budget.reserved_bytes(), 300 * MIB);
        drop(snapshot);
        assert_eq!(budget.reserved_bytes(), 0);
    }

    #[test]
    fn analyze_bytes_matches_analyze_for_jpeg_and_png() {
        let jpeg = include_bytes!("../tests/fixtures/progressive-420.jpg");
        let mut png = Vec::new();
        image::RgbImage::from_fn(48, 32, |x, y| {
            image::Rgb([(x * 5) as u8, (y * 7) as u8, ((x + y) * 3) as u8])
        })
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
        let temp =
            std::env::temp_dir().join(format!("looment-analyze-bytes-test-{}", std::process::id()));
        std::fs::create_dir_all(&temp).unwrap();
        let budget = WorkerBudget::default();
        for (name, bytes) in [
            ("sample.jpg", jpeg.as_slice()),
            ("sample.png", png.as_slice()),
        ] {
            let path = temp.join(name);
            std::fs::write(&path, bytes).unwrap();
            let modified = std::fs::metadata(&path).unwrap().modified().ok();
            let digest: [u8; 32] = Sha256::digest(bytes).into();
            let from_file = analyze(&path, &budget).unwrap();
            let from_bytes = analyze_bytes(bytes, digest, modified, &budget).unwrap();
            assert_eq!(from_bytes.format, from_file.format);
            assert_eq!(from_bytes.encoded_dimensions, from_file.encoded_dimensions);
            assert_eq!(
                from_bytes.oriented_dimensions,
                from_file.oriented_dimensions
            );
            assert_eq!(
                from_bytes.thumbnail_dimensions,
                from_file.thumbnail_dimensions
            );
            assert_eq!(from_bytes.orientation, from_file.orientation);
            assert_eq!(from_bytes.color, from_file.color);
            assert_eq!(from_bytes.exif, from_file.exif);
            assert_eq!(from_bytes.sha256, from_file.sha256);
            assert_eq!(from_bytes.dhash, from_file.dhash);
            assert_eq!(from_bytes.phash, from_file.phash);
            assert_eq!(from_bytes.gps_e4, from_file.gps_e4);
            assert_eq!(from_bytes.thumbnail_png(), from_file.thumbnail_png());
            assert_eq!(
                from_bytes.thumbnail_luma().as_raw(),
                from_file.thumbnail_luma().as_raw()
            );
            let _ = std::fs::remove_file(&path);
        }
        let _ = std::fs::remove_dir(&temp);
        assert_eq!(budget.reserved_bytes(), 0);
    }
}
