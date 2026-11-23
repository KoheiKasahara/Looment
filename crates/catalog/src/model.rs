use std::{fmt, io};

pub type Result<T> = std::result::Result<T, CatalogError>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CatalogError {
    InvalidRequest,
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
    pub observed: u64,
    pub pending: u64,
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectionRow {
    pub media_id: MediaId,
    pub revision_id: RevisionId,
    pub available: bool,
    pub exact_content: Option<ExactContent>,
    pub capture: Option<TrustedCapture>,
    pub features: Option<FeatureRow>,
}

/// File paths stay in the trusted Rust host and renderer boundary.
pub struct ApprovedRenderSource {
    pub source_id: SourceId,
    pub root: std::path::PathBuf,
    pub relative: std::path::PathBuf,
    pub identity: [u8; 24],
    pub mtime_100ns: i64,
    pub evidence: ExactContent,
}

pub struct ProtectedRoot {
    pub source_id: SourceId,
    pub kind: SourceKind,
    pub root: std::path::PathBuf,
}
