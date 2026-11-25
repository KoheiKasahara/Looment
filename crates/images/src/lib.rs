//! Local JPEG/PNG analysis with a shared admission budget. All source access is read-only.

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
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use header::Header;
use image::codecs::{jpeg::JpegDecoder, png::PngDecoder};
use image::{DynamicImage, ImageDecoder, Limits};
use sha2::{Digest, Sha256};

pub use inventory::{ExtensionCounts, count_extensions};
pub use metadata::{CaptureTime, ExifSource, ExifStatus, OffsetStatus};
pub use normalize::{
    Fit, HASH_VERSION, NORMALIZATION_VERSION, RENDER_NORMALIZATION_VERSION, fit_rgb,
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
        if bytes > WORKER_BUDGET_BYTES {
            return Err(Skip::WorkerBudget);
        }
        let previous = self
            .used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                (used + bytes <= WORKER_BUDGET_BYTES).then_some(used + bytes)
            })
            .map_err(|_| Skip::WorkerBusy)?;
        self.high_water
            .fetch_max(previous + bytes, Ordering::Relaxed);
        Ok(Reservation {
            budget: self,
            bytes,
        })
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
    thumbnail: Vec<u8>,
    reservation: Reservation<'a>,
}

impl Analysis<'_> {
    pub fn thumbnail_png(&self) -> &[u8] {
        &self.thumbnail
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
    let DecodedFile {
        header,
        pixels,
        metadata,
        sha256,
        reservation,
    } = decode_file(path, budget, None)?;
    let encoded_dimensions = (pixels.width(), pixels.height());
    let oriented_dimensions =
        normalize::oriented_dimensions(encoded_dimensions, metadata.orientation);
    let thumbnail = normalize::thumbnail(&pixels, metadata.orientation, oriented_dimensions);
    drop(pixels);
    let thumbnail_dimensions = thumbnail.dimensions();
    let (dhash, phash) = normalize::hashes(&thumbnail);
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
        thumbnail: normalize::encode(thumbnail)?,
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
    let thumbnail = normalize::thumbnail(&frame, orientation, oriented_dimensions);
    drop(frame);
    let thumbnail_dimensions = thumbnail.dimensions();
    let (dhash, phash) = normalize::hashes(&thumbnail);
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
        thumbnail: normalize::encode(thumbnail)?,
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
            let offset = local_offset_minutes();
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
fn local_offset_minutes() -> i16 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut zone = TIME_ZONE_INFORMATION::default();
    // 2 = TIME_ZONE_ID_DAYLIGHT; 0xFFFFFFFF = failure.
    let state = unsafe { GetTimeZoneInformation(&mut zone) };
    if state == u32::MAX {
        return 0;
    }
    let bias = zone.Bias
        + if state == 2 {
            zone.DaylightBias
        } else {
            zone.StandardBias
        };
    (-bias).clamp(-1439, 1439) as i16
}

#[cfg(not(windows))]
fn local_offset_minutes() -> i16 {
    0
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
        if !RENDER_DIMENSIONS.contains(&dimensions) {
            return Err(Skip::PixelLimit);
        }
        let decoded = self.decoded;
        let image = normalize::fit_frame(
            &decoded.pixels,
            decoded.metadata.orientation,
            dimensions,
            fit,
        );
        Ok(RenderPixels {
            image,
            _reservation: decoded.reservation,
        })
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
    Ok(VerifiedImage {
        decoded: decode_file(path, budget, Some(sha256))?,
    })
}

struct DecodedFile<'a> {
    header: Header,
    pixels: DynamicImage,
    metadata: metadata::Metadata,
    sha256: [u8; 32],
    reservation: Reservation<'a>,
}

// Covers the fitted RGB frame and downstream PNG encoding scratch once per worker.
const RENDER_SCRATCH: u64 = 32 * MIB;

fn decode_file<'a>(
    path: &Path,
    budget: &'a WorkerBudget,
    expected: Option<[u8; 32]>,
) -> Result<DecodedFile<'a>, Skip> {
    let file = source::open_source(path)?;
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
    let initial_header = header::probe(&mut input, size)?;
    let estimated = estimate_bytes(size, &initial_header) + expected.map_or(0, |_| RENDER_SCRATCH);
    let reservation = budget.reserve(estimated)?;
    input
        .seek(SeekFrom::Start(0))
        .map_err(|_| Skip::ReadFailed)?;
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

    let owned_header = header::probe(&mut Cursor::new(&snapshot), size)?;
    if owned_header != initial_header {
        return Err(Skip::SourceChanged);
    }
    let primary_end = validate_container(&snapshot, &owned_header)?;
    let sha256 = Sha256::digest(&snapshot).into();
    if expected.is_some_and(|hash| hash != sha256) {
        return Err(Skip::SourceChanged);
    }
    let decoded = catch_unwind(AssertUnwindSafe(|| {
        let mut metadata = metadata::read(&snapshot, &owned_header, modified)?;
        let pixels = decode(&snapshot[..primary_end], &owned_header)?;
        metadata.orientation = heif_orientation(&owned_header, &pixels, metadata.orientation);
        Ok::<_, Skip>((pixels, metadata))
    }))
    .map_err(|_| Skip::DecoderPanic)??;
    let (pixels, metadata) = decoded;
    Ok(DecodedFile {
        header: owned_header,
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

fn decode(snapshot: &[u8], header: &Header) -> Result<DynamicImage, Skip> {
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
            let mut pixels = decode_checked(decoder, header)?;
            if let Some(profile) = profile {
                normalize_jpeg_color(&mut pixels, &profile)?;
            }
            Ok(pixels)
        }
        Format::Png => {
            let decoder = PngDecoder::with_limits(cursor, limits).map_err(|_| Skip::Malformed)?;
            decode_checked(decoder, header)
        }
        Format::Heic => decode_heif(snapshot, header),
        Format::Video => Err(Skip::UnsupportedFormat),
    }
}

/// Decode HEIC with the operating system and bring it to sRGB. Windows hands
/// back the stored (unrotated) image; if a decoder ever returns it already
/// rotated, the swapped size shows that and the rotation is not applied twice.
fn decode_heif(snapshot: &[u8], header: &Header) -> Result<DynamicImage, Skip> {
    let info = header.heif.as_ref().ok_or(Skip::Malformed)?;
    let (width, height, rgb) = os_decode_heif(snapshot)?;
    if (width, height) != (info.width, info.height) && (height, width) != (info.width, info.height)
    {
        return Err(Skip::Malformed);
    }
    let mut pixels = DynamicImage::ImageRgb8(
        image::RgbImage::from_raw(width, height, rgb).ok_or(Skip::Malformed)?,
    );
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
fn os_decode_heif(snapshot: &[u8]) -> Result<(u32, u32, Vec<u8>), Skip> {
    wic::decode_rgb(snapshot)
}

/// Only Windows provides a HEIC decoder to this crate.
#[cfg(not(windows))]
fn os_decode_heif(_snapshot: &[u8]) -> Result<(u32, u32, Vec<u8>), Skip> {
    Err(Skip::CodecUnavailable)
}

/// The orientation to apply after decoding (see `decode_heif`).
fn heif_orientation(header: &Header, pixels: &DynamicImage, metadata_orientation: u8) -> u8 {
    match &header.heif {
        Some(info)
            if info.width != info.height
                && (pixels.width(), pixels.height()) == (info.height, info.width) =>
        {
            1
        }
        _ => metadata_orientation,
    }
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
    let mut buffer = vec![0; rgb.width() as usize * 3];
    for row in rgb.as_mut().chunks_exact_mut(buffer.len()) {
        transform
            .transform(row, &mut buffer)
            .map_err(|_| Skip::UnsupportedColor)?;
        row.copy_from_slice(&buffer);
    }
    Ok(())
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
    fn heic_header_and_exif_are_read_before_any_decode() {
        // A big-endian TIFF with one IFD entry: DateTimeOriginal is not
        // needed here; an empty IFD is a valid Exif block.
        let tiff = b"MM\0*\0\0\0\x08\0\0\0\0\0\0";
        let file = heif::tests::synthetic(tiff, 3);
        let header = header::probe(&mut Cursor::new(&file), file.len() as u64).unwrap();
        assert_eq!(header.format, Format::Heic);
        assert_eq!((header.width, header.height), (4032, 3024));
        assert_eq!(header.color, Color::TaggedSrgb);
        let metadata = metadata::read(&file, &header, None).unwrap();
        assert_eq!(metadata.exif, metadata::ExifStatus::Valid);
        // irot 3 (270 degrees anticlockwise) is displayed like Exif 6.
        assert_eq!(metadata.orientation, 6);
        #[cfg(not(windows))]
        assert_eq!(
            decode_heif(&file, &header).err(),
            Some(Skip::CodecUnavailable)
        );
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
}
