use std::{fmt, io};

pub type Result<T> = std::result::Result<T, CatalogError>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CatalogError {
    InvalidRequest,
    DumpPolicy,
    PrivacyGatePending,
    InvalidConfirmation,
    ContentChanged,
    Unavailable,
    IneligibleSource,
    Busy,
    Cancelled,
    TimedOut,
    WorkerFailed,
    Corrupt,
    Storage(io::ErrorKind),
    Database,
}

impl fmt::Display for CatalogError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(match self {
            Self::InvalidRequest => "invalid_catalog_request",
            Self::DumpPolicy => "privacy_policy",
            Self::PrivacyGatePending => "source_privacy_gate_pending",
            Self::InvalidConfirmation => "source_confirmation_invalid",
            Self::ContentChanged => "source_content_changed",
            Self::Unavailable => "source_unavailable",
            Self::IneligibleSource => "source_eligibility_unverified",
            Self::Busy => "catalog_busy",
            Self::Cancelled => "catalog_job_cancelled",
            Self::TimedOut => "catalog_worker_timed_out",
            Self::WorkerFailed => "catalog_worker_failed",
            Self::Corrupt => "catalog_integrity_error",
            Self::Storage(_) => "catalog_io_error",
            Self::Database => "catalog_database_error",
        })
    }
}

impl fmt::Debug for CatalogError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, output)
    }
}

impl std::error::Error for CatalogError {}

impl From<io::Error> for CatalogError {
    fn from(error: io::Error) -> Self {
        Self::Storage(error.kind())
    }
}

impl From<rusqlite::Error> for CatalogError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Database
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SourceId(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MediaId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RevisionId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JobId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LocationId(pub i64);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BackupId(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    NativeLocal,
    DriveMirror,
    DriveStream,
    UnverifiedProvider,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceGuidance {
    None,
    ReconnectLocalSource,
    PrepareLocalMirrorCopy,
    SaveSelectedFileOfflineThenCopyLocally,
    VerifyProviderBeforeReading,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    Succeeded,
    Blocked,
    Cancelled,
    Failed,
    Interrupted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceRow {
    pub id: SourceId,
    pub kind: SourceKind,
    pub available: bool,
    pub guidance: SourceGuidance,
    pub has_analyzed_photos: bool,
    pub observed: u64,
    pub pending: u64,
    pub unsupported: Option<u64>,
    pub skipped: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobRow {
    pub id: JobId,
    pub source: Option<SourceId>,
    pub state: JobState,
    pub observed: u64,
    pub changed: u64,
    pub missing: u64,
    pub processed: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExactContent {
    pub byte_length: u64,
    pub sha256: [u8; 32],
    pub byte_variant: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "runtime", derive(serde::Serialize, serde::Deserialize))]
pub struct TrustedCapture {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub millis: u32,
    pub offset_minutes: Option<i16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "runtime", derive(serde::Serialize, serde::Deserialize))]
pub enum MediaFormat {
    Jpeg,
    Png,
    Heic,
    Video,
    Other,
}

impl MediaFormat {
    pub fn code(self) -> &'static str {
        match self {
            Self::Jpeg => "jpeg",
            Self::Png => "png",
            Self::Heic => "heic",
            Self::Video => "video",
            Self::Other => "other",
        }
    }

    pub fn supports_analysis(self) -> bool {
        matches!(self, Self::Jpeg | Self::Png | Self::Heic | Self::Video)
    }

    /// Largest file of this format that is copied and analyzed.
    #[cfg(feature = "runtime")]
    pub fn byte_limit(self) -> u64 {
        if self == Self::Video {
            looment_images::MAX_VIDEO_BYTES
        } else {
            looment_images::MAX_ENCODED_BYTES
        }
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn for_path(path: &std::path::Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "jpeg" | "jpg" => Some(Self::Jpeg),
            "png" => Some(Self::Png),
            "heic" | "heif" | "heics" | "heifs" | "hif" => Some(Self::Heic),
            "mp4" | "mov" | "m4v" | "avi" | "mkv" | "wmv" | "webm" | "mts" | "m2ts" | "3gp"
            | "3g2" | "mpeg" | "mpg" => Some(Self::Video),
            "bmp" | "gif" | "tif" | "tiff" | "webp" | "avif" | "dng" => Some(Self::Other),
            _ => None,
        }
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn from_code(code: &str) -> Result<Self> {
        [Self::Jpeg, Self::Png, Self::Heic, Self::Video, Self::Other]
            .into_iter()
            .find(|format| format.code() == code)
            .ok_or(CatalogError::Corrupt)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "runtime", derive(serde::Serialize, serde::Deserialize))]
pub enum MediaIssue {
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
    /// Windows has no decoder for this file (HEIC needs Store extensions).
    CodecUnavailable,
}

impl MediaIssue {
    pub fn code(self) -> &'static str {
        match self {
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
        }
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn from_code(code: &str) -> Result<Self> {
        [
            Self::ReadFailed,
            Self::UnsafeSource,
            Self::SourceChanged,
            Self::EncodedLimit,
            Self::PixelLimit,
            Self::MetadataLimit,
            Self::UnsupportedFormat,
            Self::UnsupportedBitDepth,
            Self::UnsupportedColor,
            Self::Malformed,
            Self::WorkerBudget,
            Self::WorkerBusy,
            Self::DecoderPanic,
            Self::ThumbnailFailed,
            Self::InventoryFailed,
            Self::CodecUnavailable,
        ]
        .into_iter()
        .find(|issue| issue.code() == code)
        .ok_or(CatalogError::Corrupt)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryStatus {
    Pending,
    Ready,
    Unsupported,
    Skipped,
    Missing,
    Unavailable,
}

impl EntryStatus {
    pub fn code(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Ready => "ready",
            Self::Unsupported => "unsupported",
            Self::Skipped => "skipped",
            Self::Missing => "missing",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "runtime", derive(serde::Serialize, serde::Deserialize))]
pub enum CaptureProvenance {
    OriginalExif,
    DigitizedExif,
    ModifiedExif,
    FileMtime,
    Unknown,
}

impl CaptureProvenance {
    pub fn code(self) -> &'static str {
        match self {
            Self::OriginalExif => "original_exif",
            Self::DigitizedExif => "digitized_exif",
            Self::ModifiedExif => "modified_exif",
            Self::FileMtime => "file_mtime",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "runtime", derive(serde::Serialize, serde::Deserialize))]
pub enum CaptureOffsetStatus {
    Missing,
    Valid,
    Invalid,
}

impl CaptureOffsetStatus {
    pub fn code(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Valid => "valid",
            Self::Invalid => "invalid",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "runtime", derive(serde::Serialize, serde::Deserialize))]
pub struct CaptureMetadata {
    pub provenance: CaptureProvenance,
    pub wall_time: Option<TrustedCapture>,
    pub offset_status: Option<CaptureOffsetStatus>,
    pub source_mtime_100ns: Option<u64>,
}

impl CaptureMetadata {
    #[cfg(feature = "runtime")]
    pub(crate) fn from_mtime(mtime: i64) -> Self {
        let known = u64::try_from(mtime).ok().filter(|value| *value != 0);
        Self {
            provenance: if known.is_some() {
                CaptureProvenance::FileMtime
            } else {
                CaptureProvenance::Unknown
            },
            wall_time: None,
            offset_status: None,
            source_mtime_100ns: known,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceEntry {
    pub location_id: LocationId,
    pub source_id: SourceId,
    pub media_id: Option<MediaId>,
    pub revision_id: Option<RevisionId>,
    pub format: MediaFormat,
    pub status: EntryStatus,
    pub reason: Option<MediaIssue>,
    pub capture: CaptureMetadata,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "runtime", derive(serde::Serialize, serde::Deserialize))]
pub struct FeatureRow {
    pub normalization_version: String,
    pub image_hash_version: String,
    pub feature_version: String,
    pub configuration_version: u32,
    pub width: u32,
    pub height: u32,
    pub dhash: [u8; 8],
    pub phash: [u8; 8],
    pub sharpness: u16,
    pub exposure: u16,
    pub resolution: u16,
    pub high_frequency: u16,
    #[cfg_attr(feature = "runtime", serde(default))]
    pub motion: u16,
    pub interdecile_range: u8,
    pub edge_permille: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaRow {
    pub media_id: MediaId,
    pub revision_id: Option<RevisionId>,
    pub available: bool,
    pub pending_analysis: bool,
    pub has_thumbnail: bool,
    pub format: MediaFormat,
    pub reason: Option<MediaIssue>,
    pub capture: CaptureMetadata,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectionRow {
    pub media_id: MediaId,
    pub revision_id: RevisionId,
    pub available: bool,
    pub exact_content: Option<ExactContent>,
    pub capture: Option<TrustedCapture>,
    pub features: Option<FeatureRow>,
    /// Coarse GPS position (1/10,000 degree) recorded by the camera.
    pub place_e4: Option<(i32, i32)>,
}

/// Local ordering hints for undated media. Identifiers only have meaning within a snapshot.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FilenameOrder {
    pub folder: u32,
    pub sequence: Option<(u32, u64)>,
}

/// File paths stay in the trusted Rust host and renderer boundary.
pub struct ApprovedRenderSource {
    pub source_id: SourceId,
    pub root: std::path::PathBuf,
    pub relative: std::path::PathBuf,
    pub identity: [u8; 24],
    pub root_identity: [u8; 24],
    pub mtime_100ns: i64,
    pub evidence: ExactContent,
}

pub struct ProtectedRoot {
    pub source_id: SourceId,
    pub kind: SourceKind,
    pub root: std::path::PathBuf,
}
