//! Deterministic selection over a catalog snapshot. The engine neither changes catalog
//! records nor performs photo I/O. Exact verification takes caller-supplied streams.

mod allocate;
mod exact;
mod features;
mod group;
mod time;

pub use allocate::{
    Adjustment, ManualDecision, MediaAdjustment, Plan, Review, ReviewReason, Slot, SlotReason, plan,
};
pub use exact::{ExactCandidate, ExactGroup, ExactReport, IoStage, ReadStats, find_exact};
pub use features::{FEATURE_VERSION, Features, GrayTile, Metrics, Texture, hamming};
pub use group::{
    Burst, EventKey, GroupNote, GroupReason, Grouping, GroupingStats, Similarity, group,
};
pub use time::{Capture, CivilTime, Day, Period};

pub const SELECTION_VERSION: &str = "momentia-selection-v2-poc";
pub const IMAGE_NORMALIZATION_VERSION: &str = momentia_image_poc::NORMALIZATION_VERSION;
pub const IMAGE_HASH_VERSION: &str = momentia_image_poc::HASH_VERSION;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct MediaId(pub i64);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct RevisionId(pub i64);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ItemKey {
    pub media: MediaId,
    pub revision: RevisionId,
}

/// SHA-256 and byte length describe the source snapshot even when every copy is offline.
/// A nonzero variant is reserved for distinct byte streams with the same fingerprint.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ExactContent {
    pub byte_length: u64,
    pub sha256: [u8; 32],
    pub byte_variant: u32,
}

pub struct Candidate {
    pub key: ItemKey,
    pub content: ExactContent,
    pub capture: Capture,
    pub features: Features,
    pub available: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Settings {
    pub period: Period,
    pub target: u32,
    pub per_month: Option<u32>,
    pub per_day: u32,
    pub per_event: u32,
    pub similarity: Similarity,
    pub max_anchors: u16,
}

impl Settings {
    pub fn for_period(period: Period, target: u32) -> Self {
        Self {
            period,
            target,
            per_month: None,
            per_day: 3,
            per_event: 2,
            similarity: Similarity::Hashes {
                max_dhash: 4,
                max_phash: 4,
            },
            max_anchors: 32,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectionError {
    DuplicateMedia(MediaId),
    InvalidSettings,
}
