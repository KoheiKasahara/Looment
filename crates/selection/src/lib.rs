//! Deterministic selection over a catalog snapshot. The engine neither changes catalog
//! records nor performs photo I/O. Exact verification takes caller-supplied streams.

mod allocate;
mod exact;
mod features;
mod group;
mod place;
mod spread;
mod time;

pub use allocate::{
    Adjustment, ManualDecision, MediaAdjustment, Plan, Review, ReviewReason, Slot, SlotDetail,
    SlotReason, plan,
};
pub use exact::{ExactCandidate, ExactGroup, ExactReport, IoStage, ReadStats, find_exact};
pub use features::{FEATURE_VERSION, Features, GrayTile, Metrics, Texture, hamming};
pub use group::{
    Burst, EventKey, GroupNote, GroupReason, Grouping, GroupingStats, SimilarScenes, Similarity,
    group,
};
pub use place::GeoPoint;
pub use time::{Capture, CivilTime, Day, Period};

pub const SELECTION_VERSION: &str = "looment-selection-v7";
pub const IMAGE_NORMALIZATION_VERSION: &str = looment_images::NORMALIZATION_VERSION;
pub const IMAGE_HASH_VERSION: &str = looment_images::HASH_VERSION;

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
    /// Opaque folder and camera-number series identifiers supplied by the catalog.
    pub folder: u32,
    pub sequence: Option<(u32, u64)>,
    /// Local detection hint. Zero also covers unavailable or unexamined thumbnails.
    pub people_score: u16,
    /// Where the picture was taken, when the camera recorded it.
    pub place: Option<GeoPoint>,
}

/// Added for pictures without heavy camera shake. Larger than every other
/// part of the score, so a shaken picture is used only when no steadier
/// alternative is available.
const STEADY_BONUS: u32 = 1 << 20;

impl Candidate {
    /// `sharpest` is the highest sharpness among the alternatives compared
    /// with this picture; pass its own sharpness when there are none.
    fn representative_score(&self, prefer_people: bool, sharpest: u16) -> u32 {
        let bonus = if prefer_people {
            self.people_score.min(1000)
        } else {
            0
        };
        let quality = self.features.quality;
        let steady = if quality.shaken(sharpest) {
            0
        } else {
            STEADY_BONUS
        };
        steady + quality.weighted() + 20 * u32::from(bonus)
    }

    fn own_score(&self, prefer_people: bool) -> u32 {
        self.representative_score(prefer_people, self.features.quality.sharpness)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SelectionStyle {
    #[default]
    Balanced,
    Variety,
    PhotoCount,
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
    pub style: SelectionStyle,
    pub prefer_people: bool,
    /// Fold similar compositions shot minutes apart in one scene, as well as
    /// bursts. `None` keeps every burst as its own candidate.
    pub similar_scenes: Option<SimilarScenes>,
    /// Start a new scene when the camera moved to another place.
    pub split_by_place: bool,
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
            style: SelectionStyle::Balanced,
            prefer_people: false,
            similar_scenes: None,
            split_by_place: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectionError {
    DuplicateMedia(MediaId),
    InvalidSettings,
}
